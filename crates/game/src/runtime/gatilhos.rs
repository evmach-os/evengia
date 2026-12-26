//! Mortes, movimento simples, gatilhos, checkpoints, regras simples e spawns.

use super::exec::Ctx;
use super::fisica::movida_pelo_rigido;
use super::{EstadoGatilho, GameRuntime};
use crate::cond::tipo_casa;
use crate::regiao;
use crate::rules::{GameRules, Gatilho, TipoSpawn};
use glam::Vec3;
use sim_core::Dim;
use std::collections::BTreeSet;
use world::{Value, World, WorldEvent};

impl GameRuntime {
    /// Vida zerada vira morte; entidades marcadas como mortas por outros (corpos, scripts)
    /// geram `entity.died`; entidades que voltaram à vida saem da lista.
    pub(crate) fn processar_mortes(&mut self, w: &mut World<GameRules>) {
        let mut novas = Vec::new();
        let mut revividas = Vec::new();
        for (id, e) in &w.entities {
            let sem_vida = e.vivo
                && e.props
                    .get("vida")
                    .and_then(Value::as_f64)
                    .is_some_and(|v| v <= 0.0);
            if sem_vida {
                novas.push((id.clone(), "vida"));
            } else if !e.vivo && !self.estado.mortos.contains(id) {
                novas.push((id.clone(), "mundo"));
            } else if e.vivo && self.estado.mortos.contains(id) {
                revividas.push(id.clone());
            }
        }
        for id in revividas {
            self.estado.mortos.remove(&id);
        }
        for (id, causa) in novas {
            if let Some(e) = w.entity_mut(&id) {
                e.vivo = false;
            }
            self.registrar_morte(w, &id, causa);
        }
        let existentes: BTreeSet<String> = w.entities.keys().cloned().collect();
        self.estado.mortos.retain(|id| existentes.contains(id));
    }

    /// Movimento simples por ação nomeada (`andar`) para as entidades declaradas. Entidades
    /// com corpo articulado ficam com a extensão de corpos (que trata `andar`, `virar`,
    /// `parar` e `pular` com a marcha simulada).
    ///
    /// Entidades com partículas dinâmicas (uma pedra, um bloco solto) andam pela velocidade das
    /// partículas: o solver resolve os contatos, então elas empurram ou param no que encontram e
    /// não ficam enfiadas em outro corpo (antes, o teletransporte a cada passo as empurrava para
    /// dentro e, ao soltar a tecla, o contato as lançava de volta). Ao soltar, a velocidade
    /// comandada some (no plano do movimento). Entidades sem partículas dinâmicas (marcadores,
    /// protótipos) andam pela transformação, param no que encontram e deslizam pela superfície. Os
    /// personagens híbridos ficam com o mundo rígido.
    pub(crate) fn mover(&mut self, w: &mut World<GameRules>) {
        if w.game.movimento.is_empty() {
            return;
        }
        let dt = w.sim.config.dt;
        let d2 = w.scene.dim == Dim::D2;
        let jogador = regiao::jogador_id(w);
        for m in w.game.movimento.clone() {
            let mut alvos: Vec<String> = Vec::new();
            if let Some(e) = &m.entidade {
                let e = e.strip_prefix('/').unwrap_or(e);
                alvos.push(if e == "@jogador" {
                    jogador.clone().unwrap_or_default()
                } else {
                    e.to_string()
                });
            }
            if let Some(t) = &m.tag {
                alvos.extend(
                    w.entities
                        .values()
                        .filter(|e| e.tags.contains(t))
                        .map(|e| e.id.clone()),
                );
            }
            alvos.sort();
            alvos.dedup();
            for id in alvos {
                let Some(acoes) = w.acoes.get(&id) else {
                    continue;
                };
                let Some(a) = acoes.get(&m.acao) else {
                    continue;
                };
                let eixo = a.eixo.clamp_length_max(1.0);
                let parado = eixo.length_squared() < 1e-8;
                // a ação aplicada antes deste passo (o mover roda depois do passo)
                let solto_agora = parado && a.passo + 1 == w.sim.step_index;
                if parado && !solto_agora {
                    continue;
                }
                let correndo = acoes.get(&m.correr).is_some_and(|c| c.valor >= 0.5);
                let v = m.velocidade * if correndo { m.fator_corrida } else { 1.0 };
                let delta = if d2 {
                    Vec3::new(eixo.x, eixo.y, 0.0)
                } else {
                    Vec3::new(eixo.x, 0.0, -eixo.y)
                } * v
                    * dt;
                if regiao::tem_corpo(w, &id) {
                    continue;
                }
                if !w.entity(&id).is_some_and(|e| e.vivo) || movida_pelo_rigido(w, &id) {
                    continue;
                }
                let dinamicas: Vec<u32> = {
                    let p = &w.sim.particles;
                    w.entity_particles(&id)
                        .into_iter()
                        .filter(|&i| {
                            let k = i as usize;
                            p.is_alive(i)
                                && p.inv_mass[k] > 0.0
                                && !p.flags[k].contains(sim_core::ParticleFlags::FIXED)
                                && !p.flags[k].contains(sim_core::ParticleFlags::KINEMATIC)
                        })
                        .collect()
                };
                if !dinamicas.is_empty() {
                    let alvo = delta / dt.max(1e-6);
                    for i in dinamicas {
                        w.sim.wake(i);
                        let vel = &mut w.sim.particles.vel[i as usize];
                        if d2 {
                            vel.x = alvo.x;
                            // o vertical só quando comandado (sem anular a gravidade)
                            if eixo.y.abs() > 1e-4 {
                                vel.y = alvo.y;
                            }
                        } else {
                            vel.x = alvo.x;
                            vel.z = alvo.z;
                        }
                    }
                    continue;
                }
                if parado {
                    continue;
                }
                self.deslocar(w, &id, delta);
            }
        }
        self.cache_regioes.borrow_mut().clear();
    }

    fn guarda(&mut self, w: &mut World<GameRules>, g: &Gatilho, c: &Ctx) -> bool {
        self.avaliar_opt(w, g.se.as_ref(), c)
    }

    /// Gatilhos (declarados e de marcadores).
    pub(crate) fn processar_gatilhos(&mut self, w: &mut World<GameRules>) {
        let lista = regiao::todos_gatilhos(w);
        let ids: BTreeSet<String> = lista.iter().map(|g| g.id.clone()).collect();
        self.estado.gatilhos.retain(|k, _| ids.contains(k));
        let agora = w.sim.time;
        for g in &lista {
            let st = self.estado.gatilhos.get(&g.id).cloned().unwrap_or_default();
            let ativo = st.ativo.unwrap_or(g.ativo) && !st.esgotado;
            if !ativo {
                if !st.ocupantes.is_empty() {
                    let e = self.estado.gatilhos.entry(g.id.clone()).or_default();
                    e.ocupantes.clear();
                    e.permanencia.clear();
                    e.cond.clear();
                }
                continue;
            }
            let atuais: BTreeSet<String> = regiao::ocupantes(w, g)
                .into_iter()
                .map(|(id, _)| id)
                .collect();
            let base = Ctx::de(format!("gatilho:{}", g.id));
            let mut novo = EstadoGatilho {
                ocupantes: st
                    .ocupantes
                    .iter()
                    .filter(|(k, _)| atuais.contains(*k))
                    .map(|(k, v)| (k.clone(), *v))
                    .collect(),
                permanencia: st
                    .permanencia
                    .iter()
                    .filter(|(k, _)| atuais.contains(*k))
                    .map(|(k, v)| (k.clone(), *v))
                    .collect(),
                cond: st
                    .cond
                    .iter()
                    .filter(|k| atuais.contains(*k))
                    .cloned()
                    .collect(),
                cond_global: st.cond_global,
                esgotado: false,
                ativo: st.ativo,
            };
            let mut disparou = false;
            for (id, desde) in &st.ocupantes {
                if atuais.contains(id) {
                    continue;
                }
                w.emit(
                    WorldEvent::new("trigger.exit", &g.id, id)
                        .with("gatilho", g.id.as_str())
                        .with("entidade", id.as_str())
                        .with("segundos", agora - desde),
                );
                let c = base.clone().com_ator(Some(id.clone()));
                if !g.ao_sair.is_empty() && self.guarda(w, g, &c) {
                    self.executar(w, &g.ao_sair, &c);
                }
            }
            for id in &atuais {
                if st.ocupantes.contains_key(id) {
                    continue;
                }
                novo.ocupantes.insert(id.clone(), agora);
                w.emit(
                    WorldEvent::new("trigger.enter", &g.id, id)
                        .with("gatilho", g.id.as_str())
                        .with("entidade", id.as_str()),
                );
                disparou = true;
                let c = base.clone().com_ator(Some(id.clone()));
                if !g.ao_entrar.is_empty() && self.guarda(w, g, &c) {
                    self.executar(w, &g.ao_entrar, &c);
                }
            }
            if let Some(p) = &g.ao_permanecer {
                let ocup: Vec<(String, f64)> = novo
                    .ocupantes
                    .iter()
                    .map(|(k, v)| (k.clone(), *v))
                    .collect();
                for (id, desde) in ocup {
                    let tempo = agora - desde;
                    let deve = match novo.permanencia.get(&id) {
                        None => tempo + 1e-9 >= p.segundos as f64,
                        Some(u) => p.repetir && agora - u + 1e-9 >= p.segundos as f64,
                    };
                    if !deve {
                        continue;
                    }
                    novo.permanencia.insert(id.clone(), agora);
                    w.emit(
                        WorldEvent::new("trigger.stay", &g.id, &id)
                            .with("gatilho", g.id.as_str())
                            .with("segundos", tempo),
                    );
                    disparou = true;
                    let c = base.clone().com_ator(Some(id.clone()));
                    if self.guarda(w, g, &c) {
                        self.executar(w, &p.efeitos, &c);
                    }
                }
            }
            if let Some(cond) = &g.condicao {
                if g.condicao_sem_ocupante {
                    let v = self.avaliar(w, cond, &base);
                    if v && !novo.cond_global {
                        w.emit(
                            WorldEvent::new("trigger.condition", &g.id, "")
                                .with("gatilho", g.id.as_str())
                                .with("condicao", cond.as_str()),
                        );
                        disparou = true;
                        if self.guarda(w, g, &base) {
                            self.executar(w, &g.ao_condicao, &base);
                        }
                    }
                    novo.cond_global = v;
                } else {
                    let ocup: Vec<String> = novo.ocupantes.keys().cloned().collect();
                    for id in ocup {
                        let c = base.clone().com_ator(Some(id.clone()));
                        let v = self.avaliar(w, cond, &c);
                        let antes = novo.cond.contains(&id);
                        if v && !antes {
                            novo.cond.insert(id.clone());
                            w.emit(
                                WorldEvent::new("trigger.condition", &g.id, &id)
                                    .with("gatilho", g.id.as_str())
                                    .with("condicao", cond.as_str()),
                            );
                            disparou = true;
                            if self.guarda(w, g, &c) {
                                self.executar(w, &g.ao_condicao, &c);
                            }
                        } else if !v && antes {
                            novo.cond.remove(&id);
                        }
                    }
                }
            }
            let depois = self.estado.gatilhos.get(&g.id).cloned().unwrap_or_default();
            novo.ativo = depois.ativo;
            novo.esgotado = depois.esgotado || (g.uma_vez && disparou);
            self.estado.gatilhos.insert(g.id.clone(), novo);
        }
    }

    /// Checkpoints: o jogador vivo entra no volume → grava.
    pub(crate) fn processar_checkpoints(&mut self, w: &mut World<GameRules>) {
        let Some(j) = regiao::jogador_id(w) else {
            return;
        };
        if !w.entity(&j).is_some_and(|e| e.vivo) {
            return;
        }
        let Some(p) = w.entity_position(&j) else {
            return;
        };
        let dim = w.scene.dim;
        for cp in regiao::todos_checkpoints(w) {
            let st = self
                .estado
                .checkpoints
                .get(&cp.id)
                .cloned()
                .unwrap_or_default();
            let dentro = cp.volume.contains(p, dim);
            let c = Ctx::de(format!("checkpoint:{}", cp.id)).com_ator(Some(j.clone()));
            let pode = dentro && !st.dentro && !(cp.uma_vez && st.ativado);
            if pode && self.avaliar_opt(w, cp.condicao.as_ref(), &c) {
                let e = self.estado.checkpoints.entry(cp.id.clone()).or_default();
                e.ativado = true;
                e.dentro = true;
                self.salvar_checkpoint(w, &cp.id);
                self.executar(w, &cp.efeitos, &c);
            } else {
                self.estado
                    .checkpoints
                    .entry(cp.id.clone())
                    .or_default()
                    .dentro = dentro;
            }
        }
    }

    /// Regras simples (borda de subida da condição ou evento).
    pub(crate) fn processar_regras(&mut self, w: &mut World<GameRules>) {
        for r in w.game.regras.clone() {
            let st = self.estado.regras.get(&r.id).cloned().unwrap_or_default();
            if r.uma_vez && st.disparos > 0 {
                continue;
            }
            let base = Ctx::de(format!("regra:{}", r.id));
            let mut disparos = Vec::new();
            if let Some(ev) = &r.evento {
                let de =
                    r.de.as_ref()
                        .map(|d| d.strip_prefix('/').unwrap_or(d).to_string());
                let atores: Vec<String> = self
                    .eventos_passo
                    .iter()
                    .filter(|e| {
                        tipo_casa(ev, &e.tipo) && de.as_ref().is_none_or(|d| &e.origem == d)
                    })
                    .map(|e| e.origem.clone())
                    .collect();
                for a in atores {
                    let c = base.clone().com_ator(Some(a));
                    if self.avaliar_opt(w, r.quando.as_ref(), &c) {
                        disparos.push(c);
                        if r.uma_vez {
                            break;
                        }
                    }
                }
            } else if let Some(q) = &r.quando {
                let v = self.avaliar(w, q, &base);
                if v && !st.anterior {
                    disparos.push(base.clone());
                }
                self.estado.regras.entry(r.id.clone()).or_default().anterior = v;
            }
            for c in disparos {
                self.estado.regras.entry(r.id.clone()).or_default().disparos += 1;
                w.emit(
                    WorldEvent::new("rule.fired", &r.id, c.ator.as_deref().unwrap_or(""))
                        .with("regra", r.id.as_str()),
                );
                self.executar(w, &r.efeitos, &c);
            }
        }
    }

    /// Spawns: liberação (ao abrir ou por condição), atraso, levas e ondas.
    pub(crate) fn processar_spawns(&mut self, w: &mut World<GameRules>) {
        let agora = w.sim.time;
        for s in w.game.spawns.clone() {
            let mut st = self.estado.spawns.get(&s.id).cloned().unwrap_or_default();
            st.vivos.retain(|id| w.entity(id).is_some_and(|e| e.vivo));
            if !st.liberado {
                let liberar = match &s.condicao {
                    None => true,
                    Some(c) => {
                        let v = self.avaliar(w, c, &Ctx::de(format!("spawn:{}", s.id)));
                        let borda = v && !st.cond_anterior;
                        st.cond_anterior = v;
                        borda
                    }
                };
                if liberar {
                    st.liberado = true;
                    st.proxima = Some(agora + s.atraso_s as f64);
                }
            }
            let total_ondas = s.ondas.as_ref().map_or(1, |o| o.quantidade.max(1));
            self.estado.spawns.insert(s.id.clone(), st.clone());
            if let Some(t) = st.proxima
                && agora + 1e-9 >= t
                && st.ondas_feitas < total_ondas
            {
                let esperar =
                    s.ondas.as_ref().is_some_and(|o| o.esperar_limpar) && !st.vivos.is_empty();
                if s.tipo == TipoSpawn::Jogador
                    && regiao::jogador_id(w).is_some_and(|j| w.entities.contains_key(&j))
                {
                    let e = self.estado.spawns.entry(s.id.clone()).or_default();
                    e.ondas_feitas = total_ondas;
                    e.proxima = None;
                    continue;
                }
                if esperar {
                    continue;
                }
                self.spawnar_leva(w, &s.id);
                let e = self.estado.spawns.entry(s.id.clone()).or_default();
                e.proxima = if e.ondas_feitas < total_ondas {
                    Some(agora + s.ondas.as_ref().map_or(0.0, |o| o.intervalo_s) as f64)
                } else {
                    None
                };
            }
        }
    }

    /// Cria uma leva de um spawn agora.
    pub(crate) fn spawnar_leva(&mut self, w: &mut World<GameRules>, id: &str) {
        let Some(s) = w.game.spawn(id).cloned() else {
            self.erro(w, "spawn", format!("spawn '{id}' não existe"));
            return;
        };
        let mut st = self.estado.spawns.get(id).cloned().unwrap_or_default();
        st.vivos.retain(|x| w.entity(x).is_some_and(|e| e.vivo));
        st.ondas_feitas += 1;
        st.liberado = true;
        let d2 = w.scene.dim == Dim::D2;
        let mut criados = Vec::new();
        for _ in 0..s.quantidade.max(1) {
            if s.max_vivos.is_some_and(|m| st.vivos.len() as u32 >= m) {
                break;
            }
            st.contador += 1;
            let base = if s.tipo == TipoSpawn::Jogador {
                w.game
                    .jogador
                    .clone()
                    .unwrap_or_else(|| format!("{}_{}", s.id, st.contador))
            } else {
                format!("{}_{}", s.id, st.contador)
            };
            let mut ponto = s.ponto;
            if s.espalhar > 0.0 {
                let ang = self.estado.rng.next_f32() * std::f32::consts::TAU;
                let r = s.espalhar * self.estado.rng.next_f32().sqrt();
                if d2 {
                    ponto.x += r * ang.cos();
                } else {
                    ponto.x += r * ang.cos();
                    ponto.z += r * ang.sin();
                }
            }
            let mut tags = s.tags.clone();
            if s.tipo == TipoSpawn::Jogador && !tags.iter().any(|t| t == "jogador") {
                tags.push("jogador".into());
            }
            if let Some(novo) =
                self.criar_entidade(w, &base, &s.modelo, ponto, s.guinada_graus, &tags)
            {
                st.vivos.push(novo.clone());
                criados.push(novo);
            }
        }
        self.estado.spawns.insert(id.to_string(), st);
        let tipo = match s.tipo {
            TipoSpawn::Jogador => "jogador",
            TipoSpawn::Npc => "npc",
            TipoSpawn::Objeto => "objeto",
        };
        for novo in criados {
            w.emit(
                WorldEvent::new("entity.spawned", &novo, "")
                    .with("spawn", s.id.as_str())
                    .with("tipo", tipo),
            );
            let c = Ctx::de(format!("spawn:{}", s.id)).com_ator(Some(novo.clone()));
            self.executar(w, &s.ao_spawnar, &c);
        }
    }
}
