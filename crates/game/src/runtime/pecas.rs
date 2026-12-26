//! Peças de quebra-cabeça com partículas (sensores, emissão, calor, peças que deslizam), sons de
//! passo e a execução dos efeitos de jogabilidade.

use super::GameRuntime;
use super::combate::Ferimento;
use super::exec::Ctx;
use super::fisica::{capsula, tem_pes};
use super::jog::{Deslize, PedidoAtaque};
use crate::regiao::{self, Regiao};
use crate::rules::{Effect, GameRules, Medida, RegrasPasso, SensorParticulas};
use glam::Vec3;
use sim_core::builders::particle_of;
use sim_core::particle::ParticleDesc;
use sim_core::{BodyId, Dim, RayTarget};
use world::ext::rigidos::superficies::CanalSuperficie;
use world::{Value, World, WorldEvent};

/// Partículas que um efeito pode criar de uma vez.
const MAX_EMISSAO: u32 = 2000;

/// Mancha dada no espaço da entidade, levada ao mundo.
fn mancha(w: &World<GameRules>, id: &str, ponto: Option<Vec3>, raio: f32) -> Option<(Vec3, f32)> {
    let t = w.entity(id)?.transform;
    let p = t.translation + t.rotation * (ponto? * t.scale);
    Some((p, raio.max(0.01)))
}

impl GameRuntime {
    /// Nada mudou (material que aguenta, já limpo) não é erro; entidade ou parte que não existe é.
    fn avisar_superficie(&mut self, w: &mut World<GameRules>, onde: &str, r: Result<bool, String>) {
        if let Err(e) = r {
            self.erro(w, onde, e);
        }
    }

    /// Valor medido por um sensor agora.
    pub(crate) fn medir(&self, w: &World<GameRules>, s: &SensorParticulas) -> f32 {
        let r = Regiao::Volume(s.volume.clone());
        let mut ps = regiao::particulas_em(w, &r);
        if !s.material.is_empty() {
            let m = w.material_id(&s.material);
            ps.retain(|&i| w.sim.particles.material[i as usize] == m);
        }
        let p = &w.sim.particles;
        let media = |v: &[f32], vazio: f32| {
            if ps.is_empty() {
                vazio
            } else {
                ps.iter().map(|&i| v[i as usize]).sum::<f32>() / ps.len() as f32
            }
        };
        match s.medida {
            Medida::Massa => ps.iter().map(|&i| p.mass(i)).sum(),
            Medida::Quantidade => ps.len() as f32,
            Medida::Profundidade => regiao::profundidade_liquido(w, &ps),
            Medida::Temperatura => {
                media(&p.temperature, w.climate_at(s.volume.centro()).temperatura)
            }
            Medida::Umidade => media(&p.moisture, 0.0),
        }
    }

    /// Calor entre materiais que se tocam (água fervendo na lava). Cada partícula fria troca com a quente
    /// mais próxima do material preferido; passar do equilíbrio entre as duas não é possível.
    pub(crate) fn processar_trocas(&mut self, w: &mut World<GameRules>) {
        let dt = w.sim.config.dt;
        for t in w.game.trocas_calor.clone() {
            let ps = regiao::particulas_em(w, &Regiao::Volume(t.volume.clone()));
            let ids: Vec<_> = t.quentes.iter().map(|m| w.material_id(m)).collect();
            let frio = w.material_id(&t.frio);
            let p = &w.sim.particles;
            let quentes: Vec<(usize, usize)> = ps
                .iter()
                .filter_map(|&i| {
                    let m = p.material[i as usize];
                    ids.iter().position(|&q| q == m).map(|k| (k, i as usize))
                })
                .collect();
            if quentes.is_empty() {
                continue;
            }
            let capacidade = |i: usize, w: &World<GameRules>| {
                let p = &w.sim.particles;
                let c = w.sim.materials.get(p.material[i]).specific_heat;
                (p.mass(i as u32) * c).max(1e-6)
            };
            let frias: Vec<usize> = ps
                .iter()
                .map(|&i| i as usize)
                .filter(|&i| p.material[i] == frio)
                .collect();
            for i in frias {
                let p = &w.sim.particles;
                let (x, r) = (p.pos[i], p.radius[i]);
                let achada = quentes
                    .iter()
                    .filter(|&&(_, j)| p.temperature[j] > p.temperature[i])
                    .filter_map(|&(k, j)| {
                        let folga = p.pos[j].distance(x) - r - p.radius[j];
                        (folga <= t.alcance).then_some((k, folga, j))
                    })
                    .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
                let Some((_, _, j)) = achada else {
                    continue;
                };
                let (ti, tj) = (p.temperature[i], p.temperature[j]);
                let area = std::f32::consts::PI * r.min(p.radius[j]).powi(2);
                let (ci, cj) = (capacidade(i, w), capacidade(j, w));
                let equilibrio = (tj - ti) * ci * cj / (ci + cj);
                let q = (t.coeficiente * area * (tj - ti) * dt).min(equilibrio);
                let p = &mut w.sim.particles;
                p.temperature[i] += q / ci;
                p.temperature[j] -= q / cj;
                w.sim.wake(i as u32);
                w.sim.wake(j as u32);
            }
        }
    }

    /// O sensor está ativo.
    pub fn sensor_on(&self, id: &str) -> bool {
        self.jog.sensores.get(id).is_some_and(|s| s.ativo)
    }

    /// Última medida de um sensor.
    pub fn sensor_value(&self, id: &str) -> f32 {
        self.jog.sensores.get(id).map_or(0.0, |s| s.valor)
    }

    pub(crate) fn processar_sensores(&mut self, w: &mut World<GameRules>) {
        let agora = w.sim.time;
        for s in w.game.sensores.clone() {
            let mut st = self.jog.sensores.get(&s.id).cloned().unwrap_or_default();
            if st.ativo && s.trava {
                continue;
            }
            st.valor = self.medir(w, &s);
            let na_faixa =
                s.minimo.is_none_or(|m| st.valor >= m) && s.maximo.is_none_or(|m| st.valor <= m);
            let mudou = if na_faixa {
                let desde = *st.desde.get_or_insert(agora);
                !st.ativo && agora - desde + 1e-9 >= s.segurar_s as f64
            } else {
                st.desde = None;
                st.ativo
            };
            if mudou {
                st.ativo = na_faixa;
            }
            let valor = st.valor;
            self.jog.sensores.insert(s.id.clone(), st);
            if mudou {
                let (tipo, efeitos) = if na_faixa {
                    ("sensor.on", &s.ao_ativar)
                } else {
                    ("sensor.off", &s.ao_desativar)
                };
                w.emit(WorldEvent::new(tipo, &s.id, "").with("valor", valor));
                let c = Ctx::de(format!("sensor:{}", s.id)).com_ator(regiao::jogador_id(w));
                self.executar(w, efeitos, &c);
            }
        }
    }

    /// Avança as entidades que deslizam.
    pub(crate) fn processar_deslizes(&mut self, w: &mut World<GameRules>) {
        let agora = w.sim.time;
        for (id, d) in self.jog.deslizes.clone() {
            let Some(e) = w.entity(&id) else {
                self.jog.deslizes.remove(&id);
                continue;
            };
            let f = if d.segundos > 0.0 {
                ((agora - d.inicio) as f32 / d.segundos).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let mut t = e.transform;
            t.translation = d.de.lerp(d.ate, f);
            if let Err(err) = w.move_entity(&id, t) {
                self.erro(w, "deslizar", format!("'{id}': {err}"));
                self.jog.deslizes.remove(&id);
                continue;
            }
            self.cache_regioes.borrow_mut().clear();
            if f >= 1.0 {
                self.jog.deslizes.remove(&id);
                w.emit(WorldEvent::new("slide.end", &id, ""));
            }
        }
    }

    /// Material sob os pés e se ele escoa (`None` = no ar).
    fn pisa(&self, w: &World<GameRules>, id: &str, pes: Vec3) -> Option<(String, bool)> {
        if w.no_chao(id) == Some(false) {
            return None;
        }
        let corpo = w.entity(id).map_or(BodyId::NONE, |e| e.corpo);
        let h = w
            .sim
            .raycast_ignoring(pes + Vec3::Y * 0.25, Vec3::NEG_Y, 0.5, corpo)?;
        let (m, escoa) = match h.target {
            RayTarget::Particle(i) => (
                w.sim.particles.material[i as usize],
                w.sim.particles.escoa(i),
            ),
            RayTarget::Collider(k) => (w.sim.colliders.get(k)?.material, false),
        };
        Some((w.materiais.name(m).to_string(), escoa))
    }

    /// Som de passo das entidades sem corpo articulado (os corpos já emitem `body.step`).
    pub(crate) fn processar_passos(&mut self, w: &mut World<GameRules>) {
        let regras = w.game.passos.clone();
        let jogador = regiao::jogador_id(w);
        let quem: Vec<String> = w
            .entities
            .values()
            .filter(|e| {
                e.vivo
                    && regiao::eh_candidato(e)
                    && regras.quem.aceita(&e.id, &e.tags, jogador.as_deref())
            })
            .map(|e| e.id.clone())
            .filter(|id| !regiao::tem_corpo(w, id))
            .collect();
        // quem tem pés avisa a pisada (`personagem.pisou`): o som sai no instante e no lugar dela
        let (com_pes, quem): (Vec<String>, Vec<String>) =
            quem.into_iter().partition(|id| tem_pes(w, id));
        let pisadas: Vec<(String, Vec3)> = self
            .eventos_passo
            .iter()
            .filter(|e| e.tipo == "personagem.pisou" && com_pes.contains(&e.origem))
            .filter_map(|e| Some((e.origem.clone(), e.dados.get("pos")?.as_vec3()?)))
            .collect();
        for (k, (id, pos)) in pisadas.iter().enumerate() {
            // quem cai bate todos os pés juntos: um som só
            if k == 0 || pisadas[k - 1].0 != *id {
                self.soar_passo(w, &regras, id, *pos);
            }
        }
        self.jog
            .passos
            .retain(|k, _| k.contains('|') || quem.contains(k));
        let passada = if regras.passada > 0.0 {
            regras.passada
        } else {
            0.75
        };
        for id in quem {
            let Some(c) = capsula(w, &id, self.combatente(w, &id)) else {
                continue;
            };
            let (antes, soma) = self.jog.passos.get(&id).copied().unwrap_or((c.pes, 0.0));
            let d = c.pes - antes;
            let andou = Vec3::new(d.x, 0.0, d.z).length();
            // teleporte não é passo
            let mut soma = if andou > 2.0 { 0.0 } else { soma + andou };
            if soma >= passada {
                soma = 0.0;
                self.soar_passo(w, &regras, &id, c.pes);
            }
            self.jog.passos.insert(id, (c.pes, soma));
        }
    }

    /// Som de uma pisada em `pos`, pelo material que está ali.
    fn soar_passo(&mut self, w: &mut World<GameRules>, regras: &RegrasPasso, id: &str, pos: Vec3) {
        let Some((m, escoa)) = self.pisa(w, id, pos) else {
            return;
        };
        match regras.sons.get(&m) {
            Some(s) => self.tocar_som(w, s, id, Some(pos), 0.6, 1.0),
            None => w.emit(
                WorldEvent::new("body.step", id, "")
                    .with("pos", pos)
                    .with("material", m.as_str())
                    .with("liquido", escoa)
                    .with("massa", 70.0),
            ),
        }
    }

    fn emitir_particulas(&mut self, w: &mut World<GameRules>, e: &Effect, onde: &str) {
        let Effect::EmitirParticulas {
            material,
            ponto,
            raio,
            quantidade,
            tamanho,
            velocidade,
            temperatura,
        } = e
        else {
            return;
        };
        let Some(m) = w.materiais.try_id(material) else {
            self.erro(w, onde, format!("material '{material}' não existe"));
            return;
        };
        if !(ponto.is_finite() && *raio >= 0.0 && *tamanho > 0.0) {
            self.erro(w, onde, "EmitirParticulas com números inválidos");
            return;
        }
        let d2 = w.scene.dim == Dim::D2;
        // grade regular dentro da esfera: não nascem umas dentro das outras
        let passo = tamanho * 2.0;
        let n = (raio / passo).ceil() as i32;
        let mut pontos: Vec<Vec3> = Vec::new();
        for y in -n..=n {
            for x in -n..=n {
                for z in if d2 { 0..=0 } else { -n..=n } {
                    let q = Vec3::new(x as f32, y as f32, z as f32) * passo;
                    if q.length() <= *raio {
                        pontos.push(q);
                    }
                }
            }
        }
        pontos.sort_by(|a, b| a.length_squared().total_cmp(&b.length_squared()));
        for q in pontos
            .into_iter()
            .take((*quantidade).min(MAX_EMISSAO) as usize)
        {
            let base = particle_of(&w.sim, m, BodyId::NONE);
            let mut pos = *ponto + q;
            let mut vel = *velocidade;
            if d2 {
                pos.z = w.scene.sim.plane_z;
                vel.z = 0.0;
            }
            w.sim.spawn_particle(ParticleDesc {
                pos,
                vel,
                radius: *tamanho,
                temperature: temperatura.unwrap_or(base.temperature),
                ..base
            });
        }
        self.cache_regioes.borrow_mut().clear();
    }

    /// Efeitos das regras de jogabilidade.
    pub(crate) fn efeito_jogabilidade(&mut self, w: &mut World<GameRules>, e: &Effect, c: &Ctx) {
        match e {
            Effect::TocarSom {
                som,
                entidade,
                ponto,
                volume,
                tom,
            } => {
                let id = self.nome(w, entidade, c);
                let pos = ponto.or_else(|| w.entity_position(&id));
                let origem = if id.is_empty() { c.origem.clone() } else { id };
                self.tocar_som(w, som, &origem, pos, *volume, *tom);
            }
            Effect::PararSom { som, entidade } => {
                let id = self.nome(w, entidade, c);
                let origem = if id.is_empty() { c.origem.clone() } else { id };
                Self::parar_som(w, som, &origem);
            }
            Effect::Atacar { entidade, alvo } => {
                let id = self.nome(w, entidade, c);
                let pedido = PedidoAtaque {
                    alvo: self.nome(w, alvo, c),
                    ..PedidoAtaque::default()
                };
                self.atacar(w, &id, &pedido, 0.0);
            }
            Effect::AplicarEstado {
                entidade,
                estado,
                segundos,
            } => {
                let id = self.nome(w, entidade, c);
                self.aplicar_estado(w, &id, estado, *segundos, &c.origem);
            }
            Effect::TirarEstado { entidade, estado } => {
                let id = self.nome(w, entidade, c);
                self.tirar_estado(w, &id, estado);
            }
            Effect::Turbo {
                entidade,
                aceleracao,
                segundos,
            } => {
                let id = self.nome(w, entidade, c);
                let ate = w.sim.time + f64::from(segundos.max(0.0));
                self.jog.turbos.insert(id, (*aceleracao, ate));
            }
            Effect::Tremer { forca, segundos } => {
                w.emit(
                    WorldEvent::new("camera.shake", &c.origem, "")
                        .with("forca", forca.clamp(0.0, 1.0))
                        .with("segundos", segundos.max(0.0)),
                );
            }
            Effect::Amassar {
                entidade,
                energia,
                ponto,
                direcao,
            } => {
                let id = self.nome(w, entidade, c);
                let Some(t) = w.entity(&id).map(|e| e.transform) else {
                    self.erro(w, &c.origem, format!("entidade '{id}' não existe"));
                    return;
                };
                let onde = t.translation + t.rotation * (*ponto * t.scale);
                let r = w.amassar(&id, onde, t.rotation * *direcao, energia.max(0.0));
                self.avisar_superficie(w, &c.origem, r);
            }
            Effect::Reparar { entidade, parte } => {
                let id = self.nome(w, entidade, c);
                let parte = Some(parte.as_str()).filter(|p| !p.is_empty());
                let r = w.reparar(&id, parte);
                self.avisar_superficie(w, &c.origem, r);
            }
            Effect::SoltarParte { entidade, parte } => {
                let id = self.nome(w, entidade, c);
                let r = w.soltar_parte(&id, parte);
                self.avisar_superficie(w, &c.origem, r);
            }
            Effect::Sujar {
                entidade,
                canal,
                quanto,
                cor,
                ponto,
                raio,
            } => {
                let id = self.nome(w, entidade, c);
                let cor = cor.map(|c| c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8));
                let onde = mancha(w, &id, *ponto, *raio);
                let r = w.sujar(&id, Some(*canal), quanto.clamp(0.0, 1.0), onde, cor);
                self.avisar_superficie(w, &c.origem, r);
            }
            Effect::Limpar {
                entidade,
                canal,
                quanto,
                ponto,
                raio,
            } => {
                let id = self.nome(w, entidade, c);
                let onde = mancha(w, &id, *ponto, *raio);
                let r = w.sujar(&id, *canal, -quanto.clamp(0.0, 1.0), onde, None);
                self.avisar_superficie(w, &c.origem, r);
            }
            Effect::Molhar {
                entidade,
                quanto,
                ponto,
                raio,
            } => {
                let id = self.nome(w, entidade, c);
                let onde = mancha(w, &id, *ponto, *raio);
                let r = w.sujar(
                    &id,
                    Some(CanalSuperficie::Molhado),
                    quanto.clamp(0.0, 1.0),
                    onde,
                    None,
                );
                self.avisar_superficie(w, &c.origem, r);
            }
            Effect::Secar { entidade, quanto } => {
                let id = self.nome(w, entidade, c);
                let seca = -quanto.clamp(0.0, 1.0);
                let r = w.sujar(&id, Some(CanalSuperficie::Molhado), seca, None, None);
                self.avisar_superficie(w, &c.origem, r);
            }
            Effect::TirarParticulas { regiao, material } => {
                let id = self.nome(w, regiao, c);
                let Some(r) = regiao::resolver_regiao(w, &id) else {
                    self.erro(w, &c.origem, format!("região '{id}' não existe"));
                    return;
                };
                let mut ps = regiao::particulas_em(w, &r);
                if !material.is_empty() {
                    let m = w.material_id(material);
                    ps.retain(|&i| w.sim.particles.material[i as usize] == m);
                }
                w.sim.despawn_particles(&ps);
                self.cache_regioes.borrow_mut().clear();
            }
            Effect::Equipar { entidade, arma } => {
                let id = self.nome(w, entidade, c);
                if let Err(err) = self.equipar(w, &id, arma, true) {
                    self.erro(w, &c.origem, err.to_string());
                }
            }
            Effect::Ferir {
                entidade,
                quantidade,
                tipo,
                autor,
            } => {
                let id = self.nome(w, entidade, c);
                let autor = self.nome(w, autor, c);
                let ponto = w.entity_position(&id).unwrap_or_default();
                self.ferir(
                    w,
                    &id,
                    &Ferimento {
                        quantidade: *quantidade,
                        tipo,
                        autor: &autor,
                        ponto,
                        ..Ferimento::default()
                    },
                );
            }
            Effect::Empurrar {
                entidade,
                velocidade,
            } => {
                let id = self.nome(w, entidade, c);
                self.empurrar(w, &id, *velocidade);
            }
            Effect::Invulneravel { entidade, segundos } => {
                let id = self.nome(w, entidade, c);
                let ate = w.sim.time + segundos.max(0.0) as f64;
                let l = self.jog.lutas.entry(id).or_default();
                l.invulneravel_ate = l.invulneravel_ate.max(ate);
            }
            Effect::Explodir {
                entidade,
                ponto,
                explosao,
            } => {
                let id = self.nome(w, entidade, c);
                let centro = if id.is_empty() {
                    Some(*ponto)
                } else {
                    capsula(w, &id, self.combatente(w, &id)).map(|k| k.centro() + *ponto)
                };
                match centro {
                    Some(p) => {
                        let autor = c.ator.clone().unwrap_or_default();
                        self.explodir(w, p, explosao, &autor, "");
                    }
                    None => self.erro(w, &c.origem, format!("Explodir: '{id}' não existe")),
                }
            }
            Effect::Alertar { grupo, entidade } => {
                let id = self.nome(w, entidade, c);
                self.alertar_grupo(w, grupo, &id);
            }
            Effect::Repor {
                necessidade,
                quantidade,
            } => self.repor(w, necessidade, *quantidade, &c.origem),
            Effect::Largar { corrida } => {
                let id = corrida.strip_prefix('/').unwrap_or(corrida).to_string();
                if let Err(err) = self.largar(w, &id) {
                    self.erro(w, &c.origem, err.to_string());
                }
            }
            Effect::EmitirParticulas { .. } => self.emitir_particulas(w, e, &c.origem),
            Effect::Aquecer { regiao, graus } => {
                let id = self.nome(w, regiao, c);
                // personagem ou objeto sem volume próprio: a cápsula dele, com meio metro de folga
                let r = regiao::resolver_regiao(w, &id).or_else(|| {
                    let k = capsula(w, &id, self.combatente(w, &id))?;
                    let (alto, folga) = (Vec3::Y * k.altura, k.raio + 0.5);
                    Some(Regiao::Volume(crate::rules::Volume::Capsula {
                        a: k.pes,
                        b: k.pes + alto,
                        raio: folga,
                    }))
                });
                let Some(r) = r else {
                    self.erro(w, &c.origem, format!("região '{regiao}' não existe"));
                    return;
                };
                for i in regiao::particulas_em(w, &r) {
                    let t = &mut w.sim.particles.temperature[i as usize];
                    *t = (*t + graus).max(-273.15);
                    w.sim.wake(i);
                }
            }
            Effect::Emitir { entidade, ligado } => {
                let id = self.nome(w, entidade, c);
                let agora = w.sim.time;
                let Some(e) = w.entity_mut(&id) else {
                    self.erro(w, &c.origem, format!("Emitir: '{id}' não existe"));
                    return;
                };
                e.props.insert("emitindo".into(), Value::Bool(*ligado));
                if *ligado {
                    let n = e.props.get("disparos").and_then(Value::as_i64).unwrap_or(0);
                    e.props.insert("disparos".into(), Value::Int(n + 1));
                    e.props.insert("emite_desde".into(), Value::Float(agora));
                }
            }
            Effect::Deslizar {
                entidade,
                ponto,
                segundos,
            } => {
                let id = self.nome(w, entidade, c);
                let Some(e) = w.entity(&id) else {
                    self.erro(w, &c.origem, format!("Deslizar: '{id}' não existe"));
                    return;
                };
                let mut ate = *ponto;
                if w.scene.dim == Dim::D2 {
                    ate.z = w.scene.sim.plane_z;
                }
                let d = Deslize {
                    de: e.transform.translation,
                    ate,
                    inicio: w.sim.time,
                    segundos: *segundos,
                };
                self.jog.deslizes.insert(id, d);
            }
            // os demais são tratados em `executar`
            outro => self.erro(
                w,
                &c.origem,
                format!("efeito '{}' fora do lugar", outro.nome()),
            ),
        }
    }

    /// Valor de texto de um comando.
    pub(crate) fn dado_texto(dados: &world::ValueMap, k: &str) -> String {
        dados
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }
}
