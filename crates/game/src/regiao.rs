//! Regiões nomeadas e consultas espaciais: gatilhos (declarados ou marcadores `gatilho`),
//! checkpoints, entidades com volume (pintura de material, marcador com `raio`/`meia`, caixa
//! estática) ou com partículas (caixa envolvente). Também resolve quem é o jogador e quem está
//! dentro de um gatilho.

use crate::rules::{Checkpoint, Effect, Filtro, GameRules, Gatilho, Volume};
use glam::Vec3;
use sim_core::{Aabb, Collider, Dim, Transform};
use std::collections::BTreeMap;
use world::{EntityKind, LiveEntity, Value, World};

/// Região resolvida.
#[derive(Clone, Debug, PartialEq)]
pub enum Regiao {
    /// Volume de gatilho/checkpoint/marcador.
    Volume(Volume),
    /// Região de pintura de material, com a transformação da entidade.
    Area {
        /// Região local.
        regiao: world::Region,
        /// Transformação.
        transform: Transform,
    },
    /// Caixa (envolvente das partículas de uma entidade).
    Caixa(Aabb),
}

impl Regiao {
    /// Contém o ponto (no 2D, Z é ignorado).
    pub fn contains(&self, p: Vec3, dim: Dim) -> bool {
        match self {
            Regiao::Volume(v) => v.contains(p, dim),
            Regiao::Area { regiao, transform } => {
                let mut q = p;
                if dim == Dim::D2 {
                    q.z = transform.translation.z;
                }
                regiao.contains_world(transform, q)
            }
            Regiao::Caixa(b) => {
                let mut q = p;
                if dim == Dim::D2 {
                    q.z = b.center().z;
                }
                b.contains(q)
            }
        }
    }

    /// Caixa envolvente.
    pub fn aabb(&self, dim: Dim) -> Aabb {
        let mut b = match self {
            Regiao::Volume(v) => return v.aabb(dim),
            Regiao::Area { regiao, transform } => regiao.world_aabb(transform),
            Regiao::Caixa(b) => *b,
        };
        if dim == Dim::D2 {
            b.min.z = -1.0e6;
            b.max.z = 1.0e6;
        }
        b
    }

    /// Centro.
    pub fn centro(&self) -> Vec3 {
        match self {
            Regiao::Volume(v) => v.centro(),
            Regiao::Area { regiao, transform } => regiao.world_aabb(transform).center(),
            Regiao::Caixa(b) => b.center(),
        }
    }
}

/// Entidade conta como ocupante de gatilho (não é câmera, luz, fonte, pintura nem região).
pub fn eh_candidato(e: &LiveEntity) -> bool {
    !matches!(
        e.tipo.as_str(),
        "camera" | "luz" | "fonte" | "pintura" | "regiao"
    )
}

/// A entidade é (ou contém, se for instância de prefab ou região) um corpo articulado: as
/// ações de movimento dela são da extensão de corpos.
pub fn tem_corpo(world: &World<GameRules>, id: &str) -> bool {
    if matches!(
        world.defs.get(id).map(|d| &d.kind),
        Some(EntityKind::Corpo { .. })
    ) {
        return true;
    }
    world
        .entities
        .get(id)
        .is_some_and(|e| e.filhos.iter().any(|f| tem_corpo(world, f)))
}

/// Id do jogador: o declarado nas regras (se estiver no mundo) ou a primeira entidade com a
/// etiqueta `jogador`.
pub fn jogador_id(world: &World<GameRules>) -> Option<String> {
    if let Some(j) = &world.game.jogador {
        let j = j.strip_prefix('/').unwrap_or(j);
        if world.entities.contains_key(j) {
            return Some(j.to_string());
        }
    }
    world
        .entities
        .values()
        .find(|e| e.tags.iter().any(|t| t == "jogador") && eh_candidato(e))
        .map(|e| e.id.clone())
        .or_else(|| world.game.jogador.clone())
}

fn volume_de_marcador(t: &Transform, props: &world::ValueMap) -> Volume {
    if let Some(meia) = props.get("meia").and_then(Value::as_vec3) {
        return Volume::Caixa {
            centro: t.translation,
            meia: meia * t.scale.abs(),
            rotacao: t.rotation,
        };
    }
    let raio = props.get("raio").and_then(Value::as_f32).unwrap_or(1.5);
    let s = t.scale.abs();
    Volume::Esfera {
        centro: t.translation,
        raio: raio * s.x.max(s.y).max(s.z),
    }
}

/// Gatilhos implícitos dos marcadores `Marcador(tipo: "gatilho", props: {...})` da cena:
/// `raio` ou `meia` (volume), `evento` (tipo do evento ao entrar), `tag` (filtro; padrão
/// `jogador`), `condicao` e `uma_vez`.
pub fn gatilhos_de_marcadores(world: &World<GameRules>) -> Vec<Gatilho> {
    world
        .defs
        .values()
        .filter_map(|d| match &d.kind {
            EntityKind::Marcador { tipo, props }
                if tipo == "gatilho"
                    && world.entities.contains_key(&d.id)
                    && world.game.gatilho(&d.id).is_none() =>
            {
                let t = world
                    .entities
                    .get(&d.id)
                    .map_or(d.transform, |e| e.transform);
                let mut g = Gatilho::new(&d.id, volume_de_marcador(&t, props));
                g.nome = d.nome.clone();
                if let Some(tag) = props.get("tag").and_then(Value::as_str) {
                    g.filtro = Filtro::tag(tag);
                }
                if let Some(ev) = props.get("evento").and_then(Value::as_str) {
                    g.ao_entrar.push(Effect::Evento {
                        tipo: ev.to_string(),
                        origem: d.id.clone(),
                        alvo: "@ator".into(),
                        dados: world::ValueMap::new(),
                    });
                }
                g.condicao = props
                    .get("condicao")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                g.uma_vez = props
                    .get("uma_vez")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                Some(g)
            }
            _ => None,
        })
        .collect()
}

/// Checkpoints implícitos dos marcadores `Marcador(tipo: "checkpoint", props: {"raio": 4.0})`.
pub fn checkpoints_de_marcadores(world: &World<GameRules>) -> Vec<Checkpoint> {
    world
        .defs
        .values()
        .filter_map(|d| match &d.kind {
            EntityKind::Marcador { tipo, props }
                if tipo == "checkpoint"
                    && world.entities.contains_key(&d.id)
                    && world.game.checkpoint(&d.id).is_none() =>
            {
                let t = world
                    .entities
                    .get(&d.id)
                    .map_or(d.transform, |e| e.transform);
                Some(Checkpoint {
                    id: d.id.clone(),
                    nome: d.nome.clone(),
                    volume: volume_de_marcador(&t, props),
                    condicao: None,
                    uma_vez: true,
                    efeitos: Vec::new(),
                })
            }
            _ => None,
        })
        .collect()
}

/// Ponto de nascimento do jogador marcado na cena: `Marcador(tipo: "spawn", props: {"quem":
/// "jogador"})`.
pub fn spawn_de_marcador(world: &World<GameRules>) -> Option<Vec3> {
    world.defs.values().find_map(|d| match &d.kind {
        EntityKind::Marcador { tipo, props }
            if tipo == "spawn" && props.get("quem").and_then(Value::as_str) == Some("jogador") =>
        {
            Some(d.transform.translation)
        }
        _ => None,
    })
}

/// Gatilho declarado ou de marcador.
pub fn gatilho_efetivo(world: &World<GameRules>, id: &str) -> Option<Gatilho> {
    let id = id.strip_prefix('/').unwrap_or(id);
    world.game.gatilho(id).cloned().or_else(|| {
        gatilhos_de_marcadores(world)
            .into_iter()
            .find(|g| g.id == id)
    })
}

/// Todos os gatilhos (declarados e de marcadores), em ordem estável.
pub fn todos_gatilhos(world: &World<GameRules>) -> Vec<Gatilho> {
    let mut v = world.game.gatilhos.clone();
    v.extend(gatilhos_de_marcadores(world));
    v
}

/// Todos os checkpoints (declarados e de marcadores).
pub fn todos_checkpoints(world: &World<GameRules>) -> Vec<Checkpoint> {
    let mut v = world.game.checkpoints.clone();
    v.extend(checkpoints_de_marcadores(world));
    v
}

/// Volume atual do gatilho (com `seguir` aplicado). `None` se a entidade seguida sumiu.
pub fn volume_atual(world: &World<GameRules>, g: &Gatilho) -> Option<Volume> {
    match &g.seguir {
        Some(e) => {
            let e = e.strip_prefix('/').unwrap_or(e);
            let p = world.entity_position(e)?;
            Some(g.volume.translated(p))
        }
        None => Some(g.volume.clone()),
    }
}

fn aabb_das_particulas(world: &World<GameRules>, id: &str) -> Option<Aabb> {
    let ps = world.entity_particles(id);
    if ps.is_empty() {
        return None;
    }
    let mut b = Aabb::EMPTY;
    for &i in &ps {
        let k = i as usize;
        if world.sim.particles.is_alive(i) {
            let r = world.sim.particles.radius[k];
            b.grow(world.sim.particles.pos[k] - Vec3::splat(r));
            b.grow(world.sim.particles.pos[k] + Vec3::splat(r));
        }
    }
    (b.min.x <= b.max.x).then_some(b)
}

/// Região pelo nome: gatilho, checkpoint ou entidade.
pub fn resolver_regiao(world: &World<GameRules>, nome: &str) -> Option<Regiao> {
    let nome = nome.strip_prefix('/').unwrap_or(nome);
    if let Some(g) = gatilho_efetivo(world, nome) {
        return volume_atual(world, &g).map(Regiao::Volume);
    }
    if let Some(c) = todos_checkpoints(world).into_iter().find(|c| c.id == nome) {
        return Some(Regiao::Volume(c.volume));
    }
    if let Some(s) = world.game.sensor(nome) {
        return Some(Regiao::Volume(s.volume.clone()));
    }
    let viva = world.entities.get(nome)?;
    if let Some(d) = world.defs.get(nome) {
        match &d.kind {
            EntityKind::PinturaMaterial { regiao, .. } => {
                return Some(Regiao::Area {
                    regiao: regiao.clone(),
                    transform: viva.transform,
                });
            }
            EntityKind::Marcador { props, .. }
                if props.contains_key("raio") || props.contains_key("meia") =>
            {
                return Some(Regiao::Volume(volume_de_marcador(&viva.transform, props)));
            }
            _ => {}
        }
    }
    if let Some(b) = aabb_das_particulas(world, nome) {
        return Some(Regiao::Caixa(b));
    }
    viva.colisores.iter().find_map(|c| match &c.shape {
        Collider::Box {
            center,
            half,
            rotation,
        } => Some(Regiao::Volume(Volume::Caixa {
            centro: *center,
            meia: *half,
            rotacao: *rotation,
        })),
        Collider::Sphere { center, radius } => Some(Regiao::Volume(Volume::Esfera {
            centro: *center,
            raio: *radius,
        })),
        Collider::Capsule { a, b, radius } => Some(Regiao::Volume(Volume::Capsula {
            a: *a,
            b: *b,
            raio: *radius,
        })),
        _ => None,
    })
}

/// Partículas vivas dentro da região, em ordem crescente.
pub fn particulas_em(world: &World<GameRules>, r: &Regiao) -> Vec<u32> {
    let dim = world.scene.dim;
    let b = r.aabb(dim);
    let p = &world.sim.particles;
    p.alive()
        .filter(|&i| {
            let x = p.pos[i as usize];
            b.contains(x) && r.contains(x, dim)
        })
        .collect()
}

/// Maior altura de coluna de líquido (ver `sim_core::Particles::escoa`: líquidos e granulares encharcados) entre as partículas dadas, m.
pub fn profundidade_liquido(world: &World<GameRules>, ps: &[u32]) -> f32 {
    let p = &world.sim.particles;
    let liquidas: Vec<u32> = ps.iter().copied().filter(|&i| p.escoa(i)).collect();
    if liquidas.is_empty() {
        return 0.0;
    }
    let r_medio =
        liquidas.iter().map(|&i| p.radius[i as usize]).sum::<f32>() / liquidas.len() as f32;
    let celula = (2.0 * r_medio).max(0.01);
    let d2 = world.scene.dim == Dim::D2;
    let mut colunas: BTreeMap<(i64, i64), (f32, f32)> = BTreeMap::new();
    for &i in &liquidas {
        let k = i as usize;
        let x = p.pos[k];
        let r = p.radius[k];
        let chave = (
            (x.x / celula).floor() as i64,
            if d2 { 0 } else { (x.z / celula).floor() as i64 },
        );
        let e = colunas
            .entry(chave)
            .or_insert((f32::INFINITY, f32::NEG_INFINITY));
        e.0 = e.0.min(x.y - r);
        e.1 = e.1.max(x.y + r);
    }
    colunas
        .values()
        .map(|(a, b)| (b - a).max(0.0))
        .fold(0.0, f32::max)
}

/// Entidades (aceitas pelo filtro, vivas) dentro do gatilho agora, em ordem de id, com a
/// posição.
pub fn ocupantes(world: &World<GameRules>, g: &Gatilho) -> Vec<(String, Vec3)> {
    let Some(vol) = volume_atual(world, g) else {
        return Vec::new();
    };
    let dim = world.scene.dim;
    let jogador = jogador_id(world);
    world
        .entities
        .values()
        .filter(|e| e.vivo && eh_candidato(e))
        .filter(|e| g.filtro.aceita(&e.id, &e.tags, jogador.as_deref()))
        .filter(|e| g.seguir.as_deref().map(|s| s.trim_start_matches('/')) != Some(e.id.as_str()))
        .filter_map(|e| {
            let p = world.entity_position(&e.id)?;
            vol.contains(p, dim).then(|| (e.id.clone(), p))
        })
        .collect()
}
