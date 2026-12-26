//! Conversões entre a engine e as mensagens do ModBridge: valores, vetores, estado de entidade,
//! papéis (jogador, companheiro, NPC), inventário e percepção. Unidades do ModBridge: metros,
//! graus, milissegundos, ids string.

use super::proto as mb;
use super::tarefas::Resumo;
use super::{ID_SESSAO, JOGO};
use crate::engine::{Engine, EntityView};
use crate::navegacao::{AlvoRota, look_rotation, yaw_pitch_of};
use game::JogoNoMundo;
use glam::Vec3;
use std::collections::HashMap;
use world::{HearingConfig, Value, ValueMap};

/// Etiquetas que marcam o jogador.
pub const TAGS_JOGADOR: &[&str] = &["jogador", "player"];
/// Etiquetas que marcam um companheiro.
pub const TAGS_COMPANHEIRO: &[&str] = &["companion", "companheiro"];
/// Etiquetas que marcam um NPC.
pub const TAGS_NPC: &[&str] = &["npc"];

/// Horário de parede, ms desde 1970.
pub fn agora_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `Vec3` → ModBridge.
pub fn vec3(v: Vec3) -> mb::Vec3 {
    mb::Vec3 {
        x: v.x as f64,
        y: v.y as f64,
        z: v.z as f64,
    }
}

/// ModBridge → `Vec3` (ausente = zero).
pub fn vec3_de(v: Option<&mb::Vec3>) -> Vec3 {
    v.map_or(Vec3::ZERO, |v| {
        Vec3::new(v.x as f32, v.y as f32, v.z as f32)
    })
}

/// Referência de entidade da sessão.
pub fn entity_ref(id: &str) -> mb::EntityRef {
    mb::EntityRef {
        game: JOGO.into(),
        session: ID_SESSAO.into(),
        id: id.to_string(),
    }
}

/// Valor da engine → ModBridge.
pub fn valor(v: &Value) -> mb::Value {
    use mb::value::Kind;
    let kind = match v {
        Value::Bool(b) => Kind::BoolValue(*b),
        Value::Int(i) => Kind::IntValue(*i),
        Value::Float(f) => Kind::DoubleValue(*f),
        Value::Text(s) => Kind::StringValue(s.clone()),
        Value::Vec3(v) => Kind::Vec3Value(vec3(*v)),
        Value::List(l) => Kind::ListValue(mb::ValueList {
            values: l.iter().map(valor).collect(),
        }),
        Value::Map(m) => Kind::MapValue(mb::ValueMap { fields: mapa(m) }),
    };
    mb::Value { kind: Some(kind) }
}

/// ModBridge → valor da engine (`None` = vazio; bytes viram lista de inteiros).
pub fn valor_de(v: &mb::Value) -> Option<Value> {
    use mb::value::Kind;
    Some(match v.kind.as_ref()? {
        Kind::BoolValue(b) => Value::Bool(*b),
        Kind::IntValue(i) => Value::Int(*i),
        Kind::DoubleValue(d) => Value::Float(*d),
        Kind::StringValue(s) => Value::Text(s.clone()),
        Kind::BytesValue(b) => Value::List(b.iter().map(|x| Value::Int(*x as i64)).collect()),
        Kind::Vec3Value(v) => Value::Vec3(vec3_de(Some(v))),
        Kind::ListValue(l) => Value::List(l.values.iter().filter_map(valor_de).collect()),
        Kind::MapValue(m) => Value::Map(mapa_de(&m.fields)),
    })
}

/// Mapa da engine → ModBridge.
pub fn mapa(m: &ValueMap) -> HashMap<String, mb::Value> {
    m.iter().map(|(k, v)| (k.clone(), valor(v))).collect()
}

/// Mapa do ModBridge → engine (ordenado).
pub fn mapa_de(m: &HashMap<String, mb::Value>) -> ValueMap {
    m.iter()
        .filter_map(|(k, v)| valor_de(v).map(|x| (k.clone(), x)))
        .collect()
}

/// Valor de texto.
pub fn texto(s: &str) -> mb::Value {
    mb::Value {
        kind: Some(mb::value::Kind::StringValue(s.to_string())),
    }
}

/// Valor real.
pub fn real(x: f64) -> mb::Value {
    mb::Value {
        kind: Some(mb::value::Kind::DoubleValue(x)),
    }
}

/// Valor inteiro.
pub fn inteiro(x: i64) -> mb::Value {
    mb::Value {
        kind: Some(mb::value::Kind::IntValue(x)),
    }
}

/// Valor booleano.
pub fn booleano(b: bool) -> mb::Value {
    mb::Value {
        kind: Some(mb::value::Kind::BoolValue(b)),
    }
}

fn tem_tag(v: &EntityView, tags: &[&str]) -> bool {
    v.tags.iter().any(|t| tags.contains(&t.as_str()))
}

/// Papel de uma entidade para o ModBridge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Papel {
    /// Protagonista.
    Jogador,
    /// Companheiro.
    Companheiro,
    /// NPC.
    Npc,
    /// Outra coisa (cenário, objeto).
    Outro,
}

/// Papel pela visão da entidade.
pub fn papel(v: &EntityView) -> Papel {
    if v.tipo == "player" || tem_tag(v, TAGS_JOGADOR) {
        Papel::Jogador
    } else if tem_tag(v, TAGS_COMPANHEIRO) {
        Papel::Companheiro
    } else if v.tipo == "npc" || tem_tag(v, TAGS_NPC) {
        Papel::Npc
    } else {
        Papel::Outro
    }
}

/// Jogadores, o principal primeiro (o jogador da regra de jogo, se houver; senão o primeiro
/// em ordem de id).
pub fn jogadores(e: &Engine) -> Vec<String> {
    let mut v: Vec<String> = e
        .entities("", "")
        .into_iter()
        .filter(|x| papel(x) == Papel::Jogador && x.vivo)
        .map(|x| x.id)
        .collect();
    if let Some(p) = game::runtime::player_id(e.world())
        && let Some(i) = v.iter().position(|x| *x == p)
    {
        let p = v.remove(i);
        v.insert(0, p);
    }
    v
}

/// Entidades de um papel (vivas), em ordem de id.
pub fn com_papel(e: &Engine, p: Papel) -> Vec<EntityView> {
    e.entities("", "")
        .into_iter()
        .filter(|x| papel(x) == p && x.vivo)
        .collect()
}

/// Tipo no formato do ModBridge (`evengia:<tipo>`; marcadores com o tipo do marcador).
pub fn tipo(e: &Engine, v: &EntityView) -> String {
    if let Some(world::scene::EntityKind::Marcador { tipo, .. }) =
        e.world().defs.get(&v.id).map(|d| &d.kind)
    {
        return format!("{JOGO}:{tipo}");
    }
    format!("{JOGO}:{}", v.tipo)
}

/// Velocidade da entidade: a do corpo rígido, a média das partículas ou a medida pela locomoção.
fn velocidade(e: &Engine, id: &str) -> Vec3 {
    let w = e.world();
    if let Some(v) = w.velocidade(id) {
        return v;
    }
    if let Some(ent) = w.entity(id)
        && !ent.particulas.is_empty()
    {
        let p = &w.sim.particles;
        let soma: Vec3 = ent
            .particulas
            .iter()
            .filter(|&&i| p.is_alive(i))
            .map(|&i| p.vel[i as usize])
            .sum();
        return soma / ent.particulas.len() as f32;
    }
    e.locomotion(id).map_or(Vec3::ZERO, |a| a.velocidade)
}

/// Estado de uma entidade no formato do ModBridge. `principal` = id do jogador local.
pub fn estado(e: &Engine, id: &str, principal: Option<&str>) -> Option<mb::EntityState> {
    let v = e.entity(id).ok()?;
    let p = papel(&v);
    let mut tags: Vec<String> = Vec::new();
    match p {
        Papel::Jogador => {
            tags.push("player".into());
            if principal == Some(id) {
                tags.push("local".into());
            }
        }
        Papel::Companheiro => tags.push("companion".into()),
        Papel::Npc => tags.push("npc".into()),
        Papel::Outro => {}
    }
    for t in &v.tags {
        let t = match t.as_str() {
            "hostil" => "hostile",
            "passivo" => "passive",
            outro => outro,
        };
        if !tags.iter().any(|x| x == t) {
            tags.push(t.to_string());
        }
    }
    let (yaw, pitch) = angulos(e, id);
    let loco = e.locomotion(id);
    let pose = if !v.vivo {
        "dying"
    } else if loco
        .as_ref()
        .and_then(|a| a.mover)
        .is_some_and(|m| m.agachar)
    {
        "crouching"
    } else if e.world().nadando(id) == Some(true) {
        "swimming"
    } else {
        "standing"
    };
    let max_vida = v
        .props
        .get("vida_max")
        .and_then(Value::as_f64)
        .unwrap_or(100.0);
    let mut extra = ValueMap::new();
    extra.insert("tipo_mundo".into(), Value::Text(v.tipo_mundo.clone()));
    if let Some(g) = &v.grupo {
        extra.insert("grupo".into(), Value::Text(g.clone()));
    }
    if let Some(r) = loco.as_ref().and_then(|a| a.rota.as_ref()) {
        extra.insert("navegando".into(), Value::Bool(!r.esperando));
    }
    if let Some(x) = e.world().no_chao(id) {
        extra.insert("no_chao".into(), Value::Bool(x));
    }
    let mut parametros = v.props.clone();
    parametros.remove("origem");
    Some(mb::EntityState {
        r#ref: Some(entity_ref(id)),
        r#type: tipo(e, &v),
        name: if v.nome.is_empty() {
            v.id.clone()
        } else {
            v.nome.clone()
        },
        position: Some(vec3(v.transform.translation)),
        rotation: Some(mb::Rotation {
            yaw,
            pitch,
            roll: 0.0,
        }),
        velocity: Some(vec3(velocidade(e, id))),
        health: v.vida,
        max_health: max_vida,
        alive: v.vivo,
        tags,
        pose: pose.into(),
        animation: String::new(),
        target: loco
            .as_ref()
            .and_then(|a| a.alvo_ataque.as_deref())
            .map(entity_ref),
        goals: Vec::new(),
        world: e.scene_path().to_string(),
        extra: mapa(&extra),
        parameters: mapa(&parametros),
    })
}

/// Metas de IA de uma entidade (`EntityState.goals`), da mais para a menos prioritária (número
/// menor = vence): a ação longa do ModBridge, o alvo de ataque, a rota, o movimento contínuo, o olhar e
/// o controlador do corpo. É o que a engine está fazendo de fato; não há metas só disponíveis.
pub(crate) fn metas(e: &Engine, id: &str, tarefa: Option<&Resumo>) -> Vec<mb::AiGoal> {
    let meta =
        |nome: &str, prioridade: i32, ativa: bool, extra: Vec<(&str, mb::Value)>| mb::AiGoal {
            name: nome.to_string(),
            priority: prioridade,
            running: ativa,
            extra: extra.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        };
    let mut v = Vec::new();
    if let Some(t) = tarefa {
        v.push(meta(t.acao, 0, true, vec![("step", texto(t.etapa))]));
    }
    if let Some(a) = e.locomotion(id) {
        if let Some(alvo) = &a.alvo_ataque {
            v.push(meta("attack", 1, true, vec![("target", texto(alvo))]));
        }
        if let Some(r) = &a.rota {
            v.push(match &r.alvo {
                AlvoRota::Ponto(p) => meta(
                    "move_to",
                    2,
                    true,
                    vec![("position", valor(&Value::Vec3(*p)))],
                ),
                AlvoRota::Entidade { id, min, max } => meta(
                    "follow",
                    2,
                    !r.esperando,
                    vec![
                        ("target", texto(id)),
                        ("min_distance_m", real(*min as f64)),
                        ("max_distance_m", real(*max as f64)),
                    ],
                ),
            });
        }
        if a.mover.is_some() {
            v.push(meta("movement", 3, true, vec![]));
        }
        if let Some(alvo) = &a.olhar_alvo {
            v.push(meta("look_at", 4, true, vec![("target", texto(alvo))]));
        }
    }
    if let Some(world::scene::EntityKind::Corpo {
        controlador: Some(c),
        ..
    }) = e.world().defs.get(id).map(|d| &d.kind)
    {
        let vivo = e.world().entity(id).is_some_and(|x| x.vivo);
        v.push(meta("controller", 5, vivo, vec![("controlador", texto(c))]));
    }
    v
}

/// Categorias genéricas de um item que as regras do jogo deixam saber.
fn categorias(e: &Engine, item: &str) -> Vec<String> {
    let g = &e.world().game;
    let mut v = Vec::new();
    if super::receitas::e_comida(e, item) {
        v.push("food".to_string());
    }
    if g.armas.iter().any(|a| a.item.as_deref() == Some(item)) {
        v.push("weapon".to_string());
    }
    v
}

fn item(slot: i32, p: Option<&game::Pilha>, e: &Engine) -> mb::InventoryItem {
    let Some(p) = p else {
        return mb::InventoryItem {
            slot,
            ..Default::default()
        };
    };
    let def = e.world().game.itens.iter().find(|i| i.id == p.item);
    mb::InventoryItem {
        slot,
        id: p.item.clone(),
        name: def.map_or_else(|| p.item.clone(), |d| d.nome.clone()),
        count: p.quantidade as i32,
        max_count: def.map_or(99, |d| d.empilha.max(1) as i32),
        kinds: categorias(e, &p.item),
        durability: 0,
        max_durability: 0,
        extra: HashMap::new(),
    }
}

/// Barra de atalhos do inventário no formato do ModBridge (9 slots).
pub const SLOTS_BARRA: usize = 9;

/// Inventário de uma entidade: os 9 primeiros itens são a barra, o resto a mochila; mãos pelo
/// estado de locomoção (`selecionar_slot`, `trocar_maos`).
pub fn inventario(e: &Engine, id: &str, com_barra: bool) -> mb::InventoryState {
    let pilhas = e.inventory(id);
    let loco = e.locomotion(id);
    let sel = loco.as_ref().map_or(0, |a| a.slot).max(0);
    let sec = loco.as_ref().and_then(|a| a.mao_secundaria);
    let barra: Vec<mb::InventoryItem> = (0..SLOTS_BARRA)
        .map(|i| item(i as i32, pilhas.get(i), e))
        .collect();
    let mochila: Vec<mb::InventoryItem> = pilhas
        .iter()
        .enumerate()
        .skip(SLOTS_BARRA)
        .map(|(i, p)| item(i as i32, Some(p), e))
        .collect();
    let principal = item(sel, pilhas.get(sel as usize), e);
    let secundaria = match sec {
        Some(s) => {
            let mut it = item(s, pilhas.get(s.max(0) as usize), e);
            it.slot = -1;
            it
        }
        None => mb::InventoryItem {
            slot: -1,
            ..Default::default()
        },
    };
    let (food, max_food) = fome(e, id).unwrap_or_default();
    mb::InventoryState {
        player: Some(entity_ref(id)),
        hotbar: if com_barra { barra } else { Vec::new() },
        selected_slot: if com_barra { sel } else { 0 },
        main_hand: Some(principal),
        off_hand: Some(secundaria),
        armor: Vec::new(),
        backpack: if com_barra {
            mochila
        } else {
            pilhas
                .iter()
                .enumerate()
                .map(|(i, p)| item(i as i32, Some(p), e))
                .collect()
        },
        food,
        max_food,
        saturation: 0.0,
        extra: HashMap::new(),
    }
}

/// Parâmetros de percepção com os padrões do ModBridge (fov 120°, visão 24 m, audição 16 m,
/// oclusão, limiar 0,05).
pub fn percepcao_padrao() -> mb::PerceptionParams {
    mb::PerceptionParams {
        fov_deg: 120.0,
        vision_range_m: 24.0,
        hearing_range_m: 16.0,
        occlusion: true,
        hearing_threshold: 0.05,
    }
}

/// Junta parâmetros novos aos atuais (campo ≤ 0 mantém o anterior; `occlusion` vale como
/// enviado).
pub fn juntar_percepcao(
    atual: &mb::PerceptionParams,
    novo: &mb::PerceptionParams,
) -> mb::PerceptionParams {
    mb::PerceptionParams {
        fov_deg: if novo.fov_deg > 0.0 {
            novo.fov_deg.min(360.0)
        } else {
            atual.fov_deg
        },
        vision_range_m: if novo.vision_range_m > 0.0 {
            novo.vision_range_m
        } else {
            atual.vision_range_m
        },
        hearing_range_m: if novo.hearing_range_m > 0.0 {
            novo.hearing_range_m
        } else {
            atual.hearing_range_m
        },
        occlusion: novo.occlusion,
        hearing_threshold: if novo.hearing_threshold > 0.0 {
            novo.hearing_threshold.min(1.0)
        } else {
            atual.hearing_threshold
        },
    }
}

/// Categoria genérica de um som pelo tipo do evento.
fn categoria_som(tipo: &str) -> &'static str {
    match tipo {
        "dialog.line" => "voice",
        "body.step" => "neutral",
        t if t.starts_with("physics.") => "block",
        t if t.starts_with("climate.") => "ambient",
        t if t.starts_with("music.") => "music",
        _ => "neutral",
    }
}

/// Ângulos do olhar (yaw, pitch), graus: os do personagem rígido, que gira também por fora da
/// navegação, ou os da engine.
pub fn angulos(e: &Engine, id: &str) -> (f32, f32) {
    e.world()
        .olhar_do_personagem(id)
        .map_or_else(|| e.look_angles(id), |o| (o.yaw, o.pitch))
}

/// Fome da entidade como (atual, máxima), se o jogo tiver essa necessidade.
pub(crate) fn fome(e: &Engine, id: &str) -> Option<(f64, f64)> {
    let w = e.world();
    let n = w
        .game_runtime()?
        .needs_view(w, id)
        .into_iter()
        .find(|n| matches!(n.id.as_str(), "fome" | "comida" | "food" | "hunger"))?;
    Some((f64::from(n.valor), f64::from(n.maximo)))
}

/// Olhos e rotação do observador: cabeça do corpo ou olhos do personagem; sem corpo, a posição + a altura dos olhos e
/// o olhar da locomoção.
pub fn olhos(e: &Engine, id: &str) -> Option<(Vec3, glam::Quat)> {
    let w = e.world();
    let tem_corpo = w
        .extension::<world::BodiesExtension>()
        .and_then(|b| b.body(id))
        .is_some_and(|r| r.ativo);
    if tem_corpo {
        return world::head_eye_pose(w, id);
    }
    if let Some(o) = w.olhos_do_personagem(id) {
        return Some(o);
    }
    let p = w.entity_position(id)?;
    let altura = w
        .extension::<crate::navegacao::NavExtension>()
        .map_or(1.6, |n| n.settings().altura_olhos);
    let (yaw, pitch) = angulos(e, id);
    Some((p + Vec3::Y * altura, look_rotation(yaw, pitch)))
}

/// O que o observador vê e ouve agora, com os parâmetros do ModBridge.
pub fn perceber(
    e: &Engine,
    id: &str,
    params: &mb::PerceptionParams,
) -> Option<mb::PerceptionReport> {
    let w = e.world();
    let (eye, rot) = olhos(e, id)?;
    let proprio = w.entity(id).map_or(sim_core::BodyId::NONE, |x| x.corpo);
    let frente = rot * Vec3::Z;
    let meio_fov = (params.fov_deg.clamp(1.0, 360.0) * 0.5).to_radians();
    let alcance = params.vision_range_m as f32;
    let mut vistos = Vec::new();
    for ent in w.entities.values() {
        if ent.id == id
            || !ent.vivo
            || ent.grupo.as_deref() == Some(id)
            || matches!(
                ent.tipo.as_str(),
                "camera" | "luz" | "fonte" | "pintura" | "regiao" | "prefab"
            )
        {
            continue;
        }
        let Some(pos) = w.entity_position(&ent.id) else {
            continue;
        };
        let delta = pos - eye;
        let d = delta.length();
        if d > alcance || d < 1e-4 {
            continue;
        }
        let ang = frente.angle_between(delta / d);
        if ang > meio_fov {
            continue;
        }
        let los = !params.occlusion
            || w.raio(eye, delta / d, (d - 0.05).max(0.0), &[id])
                .is_none_or(|h| h.entidade == ent.id);
        if !los {
            continue;
        }
        let t = e
            .entity(&ent.id)
            .map(|v| tipo(e, &v))
            .unwrap_or_else(|_| format!("{JOGO}:{}", ent.tipo));
        vistos.push(mb::SeenEntity {
            entity: Some(entity_ref(&ent.id)),
            distance: d as f64,
            angle_deg: ang.to_degrees(),
            line_of_sight: los,
            position: Some(vec3(pos)),
            r#type: t,
        });
    }
    vistos.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    // sons dos últimos 2 s
    let agora = w.sim.step_index;
    let janela = (2.0 / w.sim.config.dt.max(1e-4)) as u64;
    let eventos: Vec<world::WorldEvent> = w
        .log
        .steps()
        .filter(|(p, _)| *p + janela >= agora)
        .flat_map(|(_, ev)| ev.iter().cloned())
        .collect();
    let cfg = HearingConfig {
        limiar_db: params.hearing_threshold.clamp(0.0, 1.0) * 130.0,
        perda_oclusao_db: if params.occlusion { 15.0 } else { 0.0 },
        alcance: params.hearing_range_m as f32,
    };
    let dt = w.sim.config.dt as f64;
    let base_ms = agora_ms() - (w.sim.time * 1000.0) as i64;
    let ouvidos = world::senses::hear(w, eye, proprio, &cfg, &eventos)
        .into_iter()
        .map(|s| mb::HeardSound {
            sound: s.tipo.clone(),
            position: Some(vec3(s.pos)),
            distance: s.distancia as f64,
            volume: (s.nivel_db / 130.0).clamp(0.0, 1.0),
            source_volume: (s.nivel_fonte_db / 130.0).clamp(0.0, 1.0),
            source: (!s.fonte.is_empty()).then(|| entity_ref(&s.fonte)),
            timestamp_ms: base_ms + (s.passo as f64 * dt * 1000.0) as i64,
            occluded: s.ocluido,
            category: categoria_som(&s.tipo).into(),
        })
        .collect();
    Some(mb::PerceptionReport {
        observer: Some(entity_ref(id)),
        seen: vistos,
        heard: ouvidos,
        params: Some(*params),
        timestamp_ms: agora_ms(),
    })
}

/// Yaw/pitch para olhar de `de` para `para`.
pub fn mirar(de: Vec3, para: Vec3) -> (f32, f32) {
    yaw_pitch_of(para - de)
}
