//! Corrida: contagem, pontos de volta em ordem, voltas, tempos, posições, limite de tempo e
//! adversários que seguem a linha dos pontos (veículos por `acelerar`, `virar` e `freio_mao`; a pé,
//! pela navegação).

use super::GameRuntime;
use super::exec::Ctx;
use super::fisica::{capsula, rumo};
use super::jog::{EstadoCorredor, EstadoCorrida};
use super::visoes::{CorredorView, CorridaView};
use crate::error::GameError;
use crate::rules::{Adversario, Corrida, GameRules, Volume};
use glam::{Quat, Vec3};
use sim_core::Dim;
use world::{EntityKind, InputEvent, World, WorldEvent};

fn plano(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// O segmento do passo atravessou o volume (um carro rápido não pula o ponto de volta).
fn cruzou(v: &Volume, de: Vec3, ate: Vec3, dim: Dim) -> bool {
    let n = ((ate - de).length() / 0.5).ceil().clamp(1.0, 32.0) as u32;
    (0..=n).any(|i| v.contains(de.lerp(ate, i as f32 / n as f32), dim))
}

/// Menos que isto em [`AVANCO_S`] é estar preso. Medir o avanço, e não a velocidade, ignora o tremor contra a cerca.
const AVANCO_M: f32 = 0.7;
const AVANCO_S: f32 = 1.75;
/// Tempo com o próximo ponto atrás até manobrar, s.
const CONTRA_S: f32 = 2.0;
/// Maior duração da ré, s.
const RE_S: f32 = 2.2;
/// Deslocamento num passo que só um transporte faz, m.
const SALTO_M: f32 = 5.0;
/// Sem chegar ao próximo ponto por este tempo, mais o do trecho a um quarto da velocidade, volta à pista, s.
const PRAZO_DO_PONTO_S: f32 = 10.0;

/// Decisão de [`GameRuntime::manobra`].
#[derive(Clone, Copy, Debug, PartialEq)]
enum Manobra {
    Seguir,
    /// Ré, com o volante para este lado (-1 ou 1).
    Re(f32),
    Voltar,
}

impl GameRuntime {
    fn corredores_de(&self, w: &World<GameRules>, c: &Corrida) -> Vec<String> {
        let mut v: Vec<String> = c
            .corredores
            .iter()
            .map(|n| self.nome(w, n, &Ctx::default()))
            .chain(c.adversarios.iter().map(|a| {
                a.entidade
                    .strip_prefix('/')
                    .unwrap_or(&a.entidade)
                    .to_string()
            }))
            .filter(|id| !id.is_empty())
            .collect();
        v.sort();
        v.dedup();
        v
    }

    /// Começa (ou recomeça) uma corrida pela contagem.
    pub(crate) fn largar(&mut self, w: &mut World<GameRules>, id: &str) -> Result<(), GameError> {
        let c = w
            .game
            .corrida(id)
            .cloned()
            .ok_or_else(|| GameError::NaoExiste("corrida", id.to_string()))?;
        let largada = w.sim.time + c.contagem_s.max(0.0) as f64;
        let corredores = self
            .corredores_de(w, &c)
            .into_iter()
            .map(|x| {
                (
                    x,
                    EstadoCorredor {
                        inicio_volta: largada,
                        ..EstadoCorredor::default()
                    },
                )
            })
            .collect();
        self.jog.corridas.insert(
            id.to_string(),
            EstadoCorrida {
                largada,
                aviso: c.contagem_s.max(0.0).ceil() as u32 + 1,
                corredores,
                ..EstadoCorrida::default()
            },
        );
        Ok(())
    }

    /// Liga (com a habilidade) ou desliga o piloto automático de um corredor.
    pub(crate) fn piloto(
        &mut self,
        corrida: &str,
        id: &str,
        habilidade: Option<f32>,
    ) -> Result<(), GameError> {
        let x = self
            .jog
            .corridas
            .get_mut(corrida)
            .ok_or_else(|| GameError::NaoExiste("corrida em andamento", corrida.to_string()))?
            .corredores
            .get_mut(id)
            .ok_or_else(|| GameError::NaoExiste("corredor", id.to_string()))?;
        x.piloto = habilidade.map(|h| h.clamp(0.0, 1.0));
        Ok(())
    }

    /// Classificação: quem chegou (por tempo), depois mais pontos, depois mais perto do próximo.
    fn classificar(&self, w: &World<GameRules>, c: &Corrida, st: &EstadoCorrida) -> Vec<String> {
        let mut v: Vec<(String, f64, u32, f32)> = st
            .corredores
            .iter()
            .map(|(id, x)| {
                let prox = &c.pontos[(x.passados as usize + 1) % c.pontos.len()];
                let falta = w
                    .entity_position(id)
                    .map_or(f32::MAX, |p| p.distance(prox.centro()));
                (
                    id.clone(),
                    x.chegada.unwrap_or(f64::INFINITY),
                    x.passados,
                    falta,
                )
            })
            .collect();
        v.sort_by(|a, b| {
            a.1.total_cmp(&b.1)
                .then(b.2.cmp(&a.2))
                .then(a.3.total_cmp(&b.3))
                .then_with(|| a.0.cmp(&b.0))
        });
        v.into_iter().map(|x| x.0).collect()
    }

    /// Situação de uma corrida.
    pub fn race_view(&self, w: &World<GameRules>, id: &str) -> Option<CorridaView> {
        let c = w.game.corrida(id).filter(|c| c.pontos.len() >= 2)?;
        let st = self.jog.corridas.get(id)?;
        let agora = w.sim.time;
        let n = c.pontos.len() as u32;
        let corredores = self
            .classificar(w, c, st)
            .into_iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let x = st.corredores.get(&id)?;
                Some(CorredorView {
                    posicao: i as u32 + 1,
                    volta: (x.passados / n + 1).min(c.voltas),
                    proximo_ponto: (x.passados + 1) % n,
                    melhor_volta_s: x.melhor,
                    chegada_s: x.chegada,
                    entidade: id,
                })
            })
            .collect();
        Some(CorridaView {
            id: c.id.clone(),
            voltas: c.voltas,
            contagem_s: (st.largada - agora).max(0.0),
            tempo_s: (agora - st.largada).max(0.0),
            corredores,
        })
    }

    /// Posição de uma entidade na corrida (0 = não corre).
    pub(crate) fn posicao_na_corrida(&self, w: &World<GameRules>, id: &str, corrida: &str) -> u32 {
        self.race_view(w, corrida)
            .and_then(|v| v.corredores.into_iter().find(|c| c.entidade == id))
            .map_or(0, |c| c.posicao)
    }

    /// Voltas completas de uma entidade.
    pub(crate) fn voltas_completas(&self, w: &World<GameRules>, id: &str, corrida: &str) -> u32 {
        let n = w.game.corrida(corrida).map_or(1, |c| c.pontos.len().max(1)) as u32;
        self.jog
            .corridas
            .get(corrida)
            .and_then(|c| c.corredores.get(id))
            .map_or(0, |x| x.passados / n)
    }

    /// A entidade terminou a corrida.
    pub(crate) fn chegou(&self, id: &str, corrida: &str) -> bool {
        self.jog
            .corridas
            .get(corrida)
            .and_then(|c| c.corredores.get(id))
            .is_some_and(|x| x.chegada.is_some())
    }

    /// Um passo de todas as corridas.
    pub(crate) fn processar_corridas(&mut self, w: &mut World<GameRules>) {
        let dim = w.scene.dim;
        let agora = w.sim.time;
        let dt = w.sim.config.dt;
        for c in w.game.corridas.clone() {
            if c.pontos.len() < 2 || c.voltas == 0 {
                continue;
            }
            if !self.jog.corridas.contains_key(&c.id) {
                if !c.automatica {
                    continue;
                }
                if let Err(e) = self.largar(w, &c.id) {
                    self.erro(w, &c.id, e.to_string());
                    continue;
                }
            }
            let Some(mut st) = self.jog.corridas.get(&c.id).cloned() else {
                continue;
            };
            let base = Ctx::de(format!("corrida:{}", c.id));
            if agora + 1e-9 < st.largada {
                let resta = (st.largada - agora).ceil() as u32;
                if resta < st.aviso {
                    st.aviso = resta;
                    w.emit(
                        WorldEvent::new("race.countdown", &c.id, &c.id).with("resta", resta as i64),
                    );
                }
                for id in st.corredores.keys() {
                    self.segurar(w, id);
                }
                self.jog.corridas.insert(c.id.clone(), st);
                continue;
            }
            if !st.largou {
                st.largou = true;
                for id in st.corredores.keys() {
                    let pedal = self.jog.pedais.get(id).copied().unwrap_or(0.0);
                    self.comando_veiculo(w, id, pedal, 0.0, 0.0);
                }
                w.emit(WorldEvent::new("race.start", &c.id, &c.id));
                let ctx = base.clone().com_ator(crate::regiao::jogador_id(w));
                self.jog.corridas.insert(c.id.clone(), st.clone());
                self.executar(w, &c.ao_largar, &ctx);
            }
            let n = c.pontos.len() as u32;
            let total = n * c.voltas;
            let ids: Vec<String> = st.corredores.keys().cloned().collect();
            for id in ids {
                let Some(pos) = w.entity_position(&id) else {
                    continue;
                };
                let antes = self
                    .jog
                    .passos
                    .insert(format!("corrida|{id}"), (pos, 0.0))
                    .map_or(pos, |x| x.0);
                let Some(x) = st.corredores.get_mut(&id) else {
                    continue;
                };
                if x.chegada.is_some() {
                    continue;
                }
                // salto grande é volta ao ponto, não movimento
                let de = if antes.distance(pos) > 20.0 {
                    pos
                } else {
                    antes
                };
                let prox = &c.pontos[((x.passados + 1) % n) as usize];
                if cruzou(prox, de, pos, dim) {
                    x.passados += 1;
                    let tempo = agora - st.largada;
                    let volta = x.passados / n;
                    w.emit(
                        WorldEvent::new("race.point", &id, &c.id)
                            .with("ponto", (x.passados % n) as i64)
                            .with("volta", volta as i64)
                            .with("tempo_s", tempo),
                    );
                    if x.passados % n == 0 {
                        let dura = agora - x.inicio_volta;
                        x.inicio_volta = agora;
                        x.melhor = Some(x.melhor.map_or(dura, |m| m.min(dura)));
                        let fim = x.passados >= total;
                        if fim {
                            x.chegada = Some(tempo);
                        }
                        let ctx = base.clone().com_ator(Some(id.clone()));
                        w.emit(
                            WorldEvent::new("race.lap", &id, &c.id)
                                .with("volta", volta as i64)
                                .with("tempo_s", dura),
                        );
                        self.jog.corridas.insert(c.id.clone(), st.clone());
                        self.executar(w, &c.ao_completar_volta, &ctx);
                        if fim {
                            let p = self.posicao_na_corrida(w, &id, &c.id);
                            w.emit(
                                WorldEvent::new("race.finish", &id, &c.id)
                                    .with("posicao", p as i64)
                                    .with("tempo_s", tempo),
                            );
                            self.executar(w, &c.ao_chegar, &ctx);
                            self.segurar(w, &id);
                        }
                    }
                }
            }
            if c.limite_s > 0.0 && !st.estourou && agora - st.largada >= c.limite_s as f64 {
                st.estourou = true;
                w.emit(WorldEvent::new("race.timeout", &c.id, &c.id));
            }
            // quem está no piloto automático corre como adversário
            let mut pilotos = c.adversarios.clone();
            pilotos.extend(st.corredores.iter().filter_map(|(id, x)| {
                Some(Adversario {
                    entidade: id.clone(),
                    habilidade: x.piloto?,
                    desvio: 0.0,
                })
            }));
            for a in &pilotos {
                let id = a.entidade.strip_prefix('/').unwrap_or(&a.entidade);
                if let Some(mut x) = st.corredores.get(id).cloned()
                    && x.chegada.is_none()
                {
                    self.pilotar(w, &c, a, id, &mut x, dt);
                    st.corredores.insert(id.to_string(), x);
                }
            }
            self.jog.corridas.insert(c.id.clone(), st);
        }
    }

    fn segurar(&mut self, w: &mut World<GameRules>, id: &str) {
        self.comando_veiculo(w, id, 0.0, 0.0, 1.0);
    }

    fn comando_veiculo(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        acelerar: f32,
        virar: f32,
        freio: f32,
    ) {
        let eh_veiculo = matches!(
            w.defs.get(id).map(|d| &d.kind),
            Some(EntityKind::Modelo(m)) if m.veiculo.is_some()
        );
        if !eh_veiculo {
            return;
        }
        for (acao, valor) in [
            ("acelerar", acelerar),
            ("virar", virar),
            ("freio_mao", freio),
        ] {
            if let Err(e) = w.apply_input(&InputEvent::action(id, acao, valor)) {
                self.erro(w, id, format!("{acao}: {e}"));
            }
        }
    }

    /// Ponto da linha ideal com o desvio lateral do adversário.
    fn mira_da_linha(c: &Corrida, i: usize, desvio: f32) -> Vec3 {
        let n = c.pontos.len();
        let p = c.pontos[i % n].centro();
        let antes = c.pontos[(i + n - 1) % n].centro();
        let lado = plano(p - antes).normalize_or(Vec3::Z).cross(Vec3::Y);
        p + lado * desvio
    }

    /// Dirige um adversário: mira no próximo ponto, já virando para o seguinte ao chegar perto,
    /// freia pela curva à frente e manobra de ré quando fica preso ou virado para trás.
    fn pilotar(
        &mut self,
        w: &mut World<GameRules>,
        c: &Corrida,
        a: &Adversario,
        id: &str,
        x: &mut EstadoCorredor,
        dt: f32,
    ) {
        let Some(e) = w.entity(id) else {
            return;
        };
        let veiculo = match w.defs.get(id).map(|d| &d.kind) {
            Some(EntityKind::Modelo(m)) => m.veiculo.clone(),
            _ => None,
        };
        let pos = e.transform.translation;
        let rot: Quat = e.transform.rotation;
        let i = x.passados as usize + 1;
        let alvo = Self::mira_da_linha(c, i, a.desvio);
        let depois = Self::mira_da_linha(c, i + 1, a.desvio);
        let hab = a.habilidade.clamp(0.1, 1.0);
        let Some(v) = veiculo else {
            // a pé: a navegação leva
            let agora = w.sim.time;
            if x.parado_desde.is_none_or(|t| agora - t > 0.4) {
                x.parado_desde = Some(agora);
                self.mandar_andar(w, id, Some(alvo), 0.6 + 0.8 * hab, 0.2);
            }
            return;
        };
        let dist = plano(alvo - pos).length();
        let mistura = (1.0 - dist / 14.0).clamp(0.0, 0.6);
        let mira = alvo.lerp(depois, mistura);
        let frente = plano(rot * Vec3::NEG_Z).normalize_or(Vec3::NEG_Z);
        let para = plano(mira - pos).normalize_or(frente);
        // positivo = alvo à direita
        let lado = para.dot(frente.cross(Vec3::Y));
        let erro = lado.atan2(para.dot(frente));
        let chave = format!("piloto|{id}");
        let (antes, _) = self.jog.passos.get(&chave).copied().unwrap_or((pos, 0.0));
        self.jog.passos.insert(chave, (pos, 0.0));
        let salto = plano(pos - antes).length();
        let vel = salto / dt.max(1e-6);
        let curva = plano(depois - alvo)
            .normalize_or(para)
            .angle_between(plano(alvo - pos).normalize_or(para));
        let maxima = v.velocidade_max * (0.55 + 0.45 * hab);
        let na_curva = maxima * (1.0 - 0.75 * (curva / std::f32::consts::PI)).max(0.25);
        // começa a frear a uma distância que depende da velocidade
        let perto = (1.0 - dist / (6.0 + vel * (1.6 - 0.6 * hab))).clamp(0.0, 1.0);
        let mut desejada =
            (maxima + (na_curva - maxima) * perto) * (1.0 - 0.5 * erro.abs().min(1.0));
        if erro.abs() > 1.6 {
            // o ponto ficou para trás: devagar, a volta é curta e não raspa na mureta
            desejada = desejada.min(6.0);
        }
        let mut acelerar = ((desejada - vel) / 3.0).clamp(-1.0, 1.0);
        let mut virar = (erro / v.angulo_max.to_radians().max(0.1)).clamp(-1.0, 1.0);
        let trecho = plano(alvo - Self::mira_da_linha(c, i - 1, a.desvio)).length();
        let prazo = PRAZO_DO_PONTO_S + trecho / (maxima * 0.25).max(1.0);
        match self.manobra(id, x.passados, pos, erro, dt, prazo) {
            Manobra::Seguir => {}
            Manobra::Re(lado) => (acelerar, virar) = (-1.0, lado),
            Manobra::Voltar => {
                self.voltar_a_pista(w, id);
                return;
            }
        }
        self.comando_veiculo(w, id, acelerar, virar, 0.0);
    }

    /// O que fazer com um carro que não avança. As contagens ficam em `passos`, que vai no save:
    /// `vigia|` (de onde se mede o avanço, há quanto tempo), `contra|` (tempo com o próximo ponto atrás),
    /// `re|` (de onde a ré começou, tempo que resta com o sinal do volante) e `ponto|` (pontos passados, há quanto tempo).
    fn manobra(
        &mut self,
        id: &str,
        passados: u32,
        pos: Vec3,
        erro: f32,
        dt: f32,
        prazo: f32,
    ) -> Manobra {
        let chaves = ["vigia", "contra", "re", "ponto"].map(|k| format!("{k}|{id}"));
        let p = &mut self.jog.passos;
        let le = |k: usize| p.get(&chaves[k]).copied();
        let feitos = Vec3::X * passados as f32;
        let (mut de, mut parado) = le(0).unwrap_or((pos, 0.0));
        let mut contra = le(1).map_or(0.0, |v| v.1);
        let mut re = le(2);
        let mut ponto = le(3).filter(|v| v.0 == feitos).map_or(0.0, |v| v.1);
        if plano(pos - de).length() > SALTO_M {
            // foi levado a outro lugar
            (de, parado, contra, re, ponto) = (pos, 0.0, 0.0, None, 0.0);
        }
        ponto += dt;
        let mut faz = Manobra::Seguir;
        if ponto > prazo {
            (parado, contra, re, ponto) = (0.0, 0.0, None, 0.0);
            faz = Manobra::Voltar;
        } else if let Some((inicio, resta)) = re {
            let lado = resta.signum();
            let resta = resta.abs() - dt;
            let andou = plano(pos - inicio).length();
            let pronto = andou > 1.5 && erro.abs() < 0.6 || andou > 6.0;
            re = (resta > 0.0 && !pronto).then_some((inicio, lado * resta));
            (de, parado, contra) = (pos, 0.0, 0.0);
            faz = Manobra::Re(lado);
        } else {
            parado += dt;
            if plano(pos - de).length() >= AVANCO_M {
                (de, parado) = (pos, 0.0);
            }
            contra = if erro.abs() > 1.6 { contra + dt } else { 0.0 };
            if parado > AVANCO_S || contra > CONTRA_S {
                // de ré, o volante ao contrário leva o bico para o lado do ponto
                let lado = if erro < 0.0 { 1.0 } else { -1.0 };
                re = Some((pos, lado * RE_S));
                faz = Manobra::Re(lado);
            }
        }
        let [vigia, k_contra, k_re, k_ponto] = chaves;
        p.insert(vigia, (de, parado));
        p.insert(k_contra, (Vec3::ZERO, contra));
        p.insert(k_ponto, (feitos, ponto));
        match re {
            Some(r) => p.insert(k_re, r),
            None => p.remove(&k_re),
        };
        faz
    }

    /// Põe o corredor no último ponto passado, virado para o seguinte.
    pub(crate) fn voltar_a_pista(&mut self, w: &mut World<GameRules>, id: &str) {
        let Some((p, r)) = self.ultimo_ponto(w, id) else {
            return;
        };
        let Some(mut t) = w.entity(id).map(|e| e.transform) else {
            return;
        };
        (t.translation, t.rotation) = (p, r);
        w.emit(WorldEvent::new("race.return", id, "").with("ponto", p));
        if let Err(e) = w.move_entity(id, t) {
            self.erro(w, id, e.to_string());
        }
    }

    /// Ponto de volta mais recente de um corredor, para voltar à pista: posição e guinada.
    pub(crate) fn ultimo_ponto(&self, w: &World<GameRules>, id: &str) -> Option<(Vec3, Quat)> {
        self.jog.corridas.iter().find_map(|(cid, st)| {
            let x = st.corredores.get(id)?;
            let c = w.game.corrida(cid).filter(|c| c.pontos.len() >= 2)?;
            let n = c.pontos.len();
            let i = x.passados as usize % n;
            let mut p = c.pontos[i].centro();
            let d = plano(c.pontos[(i + 1) % n].centro() - p).normalize_or(Vec3::Z);
            if let Some(h) = w.ground_height(p.x, p.z) {
                p.y = h + capsula(w, id, None).map_or(0.5, |c| (c.altura * 0.5).min(1.0));
            }
            Some((p, rumo(d)))
        })
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// Segundos até a primeira manobra que não seja seguir, com a posição e o erro de cada passo.
    fn ate_manobrar(r: &mut GameRuntime, f: impl Fn(u32) -> (Vec3, f32)) -> Option<(f32, Manobra)> {
        (0..1800).find_map(|k| {
            let (pos, erro) = f(k);
            let m = r.manobra("a", 0, pos, erro, DT, 20.0);
            (m != Manobra::Seguir).then_some((k as f32 * DT, m))
        })
    }

    #[test]
    fn tremor_contra_a_cerca_da_re_e_andar_devagar_nao() {
        // 7 mm para lá e para cá a cada passo: 0,42 m/s sem sair do lugar
        let treme = |k: u32| (Vec3::X * 0.007 * (k % 2) as f32, 0.5);
        let (t, m) = ate_manobrar(&mut GameRuntime::new(), treme).expect("preso");
        assert!(
            (1.5..2.0).contains(&t) && m == Manobra::Re(-1.0),
            "{t} {m:?}"
        );
        // na lama, a 0,6 m/s, segue até o prazo do ponto
        let lento = |k: u32| (Vec3::X * 0.01 * k as f32, 0.0);
        let (t, m) = ate_manobrar(&mut GameRuntime::new(), lento).expect("prazo");
        assert!(
            (19.9..20.1).contains(&t) && m == Manobra::Voltar,
            "{t} {m:?}"
        );
    }

    #[test]
    fn contramao_manobra_e_mantem_o_lado_do_volante() {
        let r = &mut GameRuntime::new();
        let corre = |k: u32| (Vec3::X * 0.2 * k as f32, 3.0);
        let (t, m) = ate_manobrar(r, corre).expect("contramão");
        assert!(
            (1.9..2.1).contains(&t) && m == Manobra::Re(-1.0),
            "{t} {m:?}"
        );
        // o erro passa por 180 graus e troca de sinal: o volante não
        let n = (0..600)
            .take_while(|k| {
                let e = if k % 2 == 0 { 3.1 } else { -3.1 };
                r.manobra("a", 0, Vec3::X * 24.0, e, DT, 20.0) == Manobra::Re(-1.0)
            })
            .count() as f32;
        assert!((2.0..2.3).contains(&(n * DT)), "{n}");
    }
}
