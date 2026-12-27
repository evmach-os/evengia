//! Consultas e comandos do mundo híbrido, no [`World`]: raios, sobreposição, velocidades, impulso,
//! teleporte, animação e encaixe. A `api` só repassa.
//!
//! Os comandos mudam o mundo na hora. Vindos de fora do passo (scripts, editor, MCP), devem viajar
//! como entrada (`comando_*`, `InputEvent::Jogo` com o prefixo `rigidos.`) para entrar no replay.

use super::{
    Def, Encaixe, Ente, Estado, Jogavel, RigidosExtension, TipoCorpo, animacao, animacao::Clipes,
    dona_da_particula, numero, superficies,
};
use crate::quadro::{InstanciaLuz, QuadroMundo};
use crate::replay::InputEvent;
use crate::scene::{EntityKind, ModeloDef, SceneEntity, SceneGame};
use crate::value::{Value, ValueMap};
use crate::world::{World, WorldEvent};
use glam::{Mat4, Quat, Vec3};
use materials::CanalSuperficie;
use rigid::{Camadas, CorpoId, Filtro, Forma};
use sim_core::{BodyId, Dim, ParticleFlags, RayTarget, Transform};
use std::collections::BTreeSet;

/// Prefixo dos comandos que viajam como entrada.
pub const PREFIXO: &str = "rigidos.";

/// Acerto de raio ou de varredura no mundo inteiro (corpos rígidos, terreno e partículas).
#[derive(Clone, Debug, PartialEq)]
pub struct AcertoRaio {
    /// Entidade atingida (vazio = terreno ou material sem dono).
    pub entidade: String,
    /// Ponto.
    pub ponto: Vec3,
    /// Normal.
    pub normal: Vec3,
    /// Distância, m.
    pub distancia: f32,
    /// Nome do material atingido.
    pub material: String,
}

/// Para onde um personagem olha, em graus (yaw 0 = +Z, horário visto de cima; pitch +90 = baixo).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Olhar {
    /// Guinada.
    pub yaw: f32,
    /// Arfagem.
    pub pitch: f32,
}

impl Ente {
    /// Olhos do personagem: posição e rotação que leva +Z para onde ele olha, com a arfagem.
    pub(super) fn olhos(&self) -> Option<(Vec3, Quat)> {
        let j = self.jogavel.as_ref()?;
        Some((
            self.pose.translation + Vec3::Y * j.olhos,
            Quat::from_rotation_y(-j.yaw.to_radians())
                * Quat::from_rotation_x(j.pitch.to_radians()),
        ))
    }
}

/// Mais perto entre dois acertos.
fn menor(a: Option<AcertoRaio>, b: Option<AcertoRaio>) -> Option<AcertoRaio> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.distancia < a.distancia { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// Primeira partícula no caminho de uma esfera de raio `r` (0 = raio fino, com a espessura das
/// consultas do `Sim`).
fn raio_nas_particulas(
    sim: &sim_core::Sim,
    o: Vec3,
    d: Vec3,
    max: f32,
    r: f32,
    fora: &BTreeSet<BodyId>,
) -> Option<(u32, f32, Vec3)> {
    let p = &sim.particles;
    let mut melhor: Option<(u32, f32, Vec3)> = None;
    let mut ate = max;
    for i in p.alive() {
        let k = i as usize;
        let re = if r > 0.0 {
            p.radius[k] + r
        } else {
            p.radius[k] * sim_core::query::ESPESSURA_RAIO
        };
        let oc = p.pos[k] - o;
        let b = oc.dot(d);
        if b <= 0.0 || b - re > ate {
            continue;
        }
        let fora_do_eixo = oc.length_squared() - b * b;
        if fora_do_eixo > re * re
            || p.flags[k].contains(ParticleFlags::NO_COLLIDE)
            || p.phase[k] == sim_core::Phase::Gas
            || fora.contains(&p.body[k])
        {
            continue;
        }
        let t = (b - (re * re - fora_do_eixo).sqrt()).max(0.0);
        if t < ate {
            ate = t;
            let n = (o + d * t - p.pos[k]).normalize_or(-d);
            melhor = Some((i, t, n));
        }
    }
    melhor
}

impl<G: SceneGame> World<G> {
    /// Faz o que foi criado, tirado ou movido desde o último passo aparecer nas consultas ([`World::raio`]
    /// e as outras). O passo já faz isso; com o jogo parado, chame antes de consultar. Sem nada mexido, não
    /// custa nada.
    pub fn sincronizar_consultas(&mut self) {
        self.com_rigidos(|x, w| {
            if let Some(est) = &mut x.estado {
                est.levar_movidas(w);
                est.mundo.sincronizar();
            }
        });
    }

    fn rigidos(&self) -> Option<&Estado> {
        self.extension::<RigidosExtension>()?.estado.as_ref()
    }

    fn ente(&self, id: &str) -> Option<&Ente> {
        self.rigidos()?.entes.get(id)
    }

    fn filtro(&self, ignorar: &[&str]) -> Filtro {
        Filtro {
            // as células de partículas são aproximação: as partículas são testadas à parte
            camadas: Camadas::TODAS & !Camadas::PARTICULAS,
            ignorar: self.rigidos().map_or_else(Vec::new, |e| {
                ignorar
                    .iter()
                    .filter_map(|id| e.entes.get(*id)?.corpo)
                    .collect()
            }),
            sensores: false,
        }
    }

    fn acerto_rigido(&self, a: rigid::Acerto) -> AcertoRaio {
        let (entidade, material) = self.rigidos().map_or_else(Default::default, |e| {
            (
                e.entidade_do_corpo(self, a.corpo),
                e.material_do_corpo(self, a.corpo, a.ponto),
            )
        });
        AcertoRaio {
            entidade,
            ponto: a.ponto,
            normal: a.normal,
            distancia: a.distancia,
            material,
        }
    }

    fn acerto_particula(&self, i: u32, o: Vec3, d: Vec3, t: f32, normal: Vec3) -> AcertoRaio {
        let m = self.sim.particles.material[i as usize];
        AcertoRaio {
            entidade: dona_da_particula(self, i).unwrap_or_default(),
            ponto: o + d * t,
            normal,
            distancia: t,
            material: self.materiais.name(m).to_string(),
        }
    }

    fn lancar(
        &self,
        origem: Vec3,
        direcao: Vec3,
        alcance: f32,
        raio: f32,
        ignorar: &[&str],
    ) -> Option<AcertoRaio> {
        let d = direcao.normalize_or_zero();
        if d == Vec3::ZERO || !origem.is_finite() || alcance.is_nan() || alcance <= 0.0 {
            return None;
        }
        let corpos: BTreeSet<BodyId> = ignorar
            .iter()
            .filter_map(|id| self.entity(id).map(|e| e.corpo))
            .filter(|c| c.is_some())
            .collect();
        let Some(est) = self.rigidos().filter(|e| !e.entes.is_empty()) else {
            // sem corpo rígido, a consulta do `Sim` já vê tudo
            if raio <= 0.0 && corpos.len() <= 1 {
                let corpo = corpos.first().copied().unwrap_or(BodyId::NONE);
                let h = self.sim.raycast_ignoring(origem, d, alcance, corpo)?;
                return Some(match h.target {
                    RayTarget::Particle(i) => self.acerto_particula(i, origem, d, h.t, h.normal),
                    RayTarget::Collider(k) => {
                        let c = &self.sim.colliders[k];
                        AcertoRaio {
                            entidade: self
                                .entities
                                .values()
                                .find(|e| e.colisores.contains(c))
                                .map(|e| e.id.clone())
                                .unwrap_or_default(),
                            ponto: h.point,
                            normal: h.normal,
                            distancia: h.t,
                            material: self.materiais.name(c.material).to_string(),
                        }
                    }
                });
            }
            let p = raio_nas_particulas(&self.sim, origem, d, alcance, raio, &corpos)
                .map(|(i, t, n)| self.acerto_particula(i, origem, d, t, n));
            // esfera contra os colisores: distância com sinal ao longo do caminho
            let mut t = 0.0;
            let mut c = None;
            'marcha: for _ in 0..256 {
                let q = origem + d * t;
                let mut livre = f32::MAX;
                for x in &self.sim.colliders {
                    let (s, n) = x.shape.signed_distance(q);
                    if s - raio <= 1e-3 {
                        c = Some(AcertoRaio {
                            entidade: self
                                .entities
                                .values()
                                .find(|e| e.colisores.contains(x))
                                .map(|e| e.id.clone())
                                .unwrap_or_default(),
                            ponto: q - n * raio,
                            normal: n,
                            distancia: t,
                            material: self.materiais.name(x.material).to_string(),
                        });
                        break 'marcha;
                    }
                    livre = livre.min(s - raio);
                }
                t += (livre * 0.7).max(1e-3);
                if t > alcance {
                    break;
                }
            }
            return menor(p, c);
        };
        let f = self.filtro(ignorar);
        let r = if raio > 0.0 {
            est.mundo
                .varredura(&Forma::Esfera(raio), origem, Quat::IDENTITY, d, alcance, &f)
                .ok()
                .flatten()
        } else {
            est.mundo.raio(origem, d, alcance, &f)
        };
        let ate = r.map_or(alcance, |a| a.distancia);
        let p = raio_nas_particulas(&self.sim, origem, d, ate, raio, &corpos)
            .map(|(i, t, n)| self.acerto_particula(i, origem, d, t, n));
        menor(r.map(|a| self.acerto_rigido(a)), p)
    }

    /// Primeira coisa atingida por um raio: corpo rígido, terreno ou partícula.
    pub fn raio(
        &self,
        origem: Vec3,
        direcao: Vec3,
        alcance: f32,
        ignorar: &[&str],
    ) -> Option<AcertoRaio> {
        self.lancar(origem, direcao, alcance, 0.0, ignorar)
    }

    /// Como [`World::raio`], com uma esfera de raio `raio`.
    pub fn varredura(
        &self,
        origem: Vec3,
        direcao: Vec3,
        alcance: f32,
        raio: f32,
        ignorar: &[&str],
    ) -> Option<AcertoRaio> {
        self.lancar(origem, direcao, alcance, raio.max(0.0), ignorar)
    }

    fn sobrepostas(
        &self,
        forma: &Forma,
        centro: Vec3,
        dentro: impl Fn(Vec3, f32) -> bool,
    ) -> Vec<String> {
        let mut v: BTreeSet<String> = BTreeSet::new();
        if let Some(e) = self.rigidos() {
            let f = Filtro {
                sensores: true,
                ..self.filtro(&[])
            };
            if let Ok(c) = e.mundo.sobreposicao(forma, centro, Quat::IDENTITY, &f) {
                v.extend(c.into_iter().map(|c| e.entidade_do_corpo(self, c)));
            }
        }
        let p = &self.sim.particles;
        let corpos: BTreeSet<BodyId> = p
            .alive()
            .map(|i| i as usize)
            .filter(|&k| p.body[k].is_some() && dentro(p.pos[k], p.radius[k]))
            .map(|k| p.body[k])
            .collect();
        v.extend(
            self.entities
                .values()
                .filter(|e| corpos.contains(&e.corpo))
                .map(|e| e.id.clone()),
        );
        v.remove("");
        v.into_iter().collect()
    }

    /// A entidade cabe na pose `t`: nenhum corpo rígido dela, nem dos filhos, encostaria em outro. Quem não tem corpo
    /// rígido cabe em qualquer lugar.
    pub fn cabe(&self, id: &str, t: &Transform, ignorar: &[&str]) -> bool {
        let (Some(est), Some(raiz)) = (self.rigidos(), self.live_pose(id)) else {
            return true;
        };
        let leva = t.matrix() * raiz.matrix().inverse();
        let mut f = self.filtro(ignorar);
        let mut familia = vec![id.to_string()];
        let mut k = 0;
        while let Some(e) = familia.get(k).and_then(|id| self.entities.get(id)) {
            familia.extend(e.filhos.iter().cloned());
            k += 1;
        }
        let corpos: Vec<(rigid::CorpoId, Transform)> = (familia.iter())
            .filter_map(|id| Some((est.entes.get(id)?.corpo?, self.live_pose(id)?)))
            .collect();
        f.ignorar.extend(corpos.iter().map(|c| c.0));
        corpos.iter().all(|(c, pose)| {
            let (_, giro, em) = (leva * pose.matrix()).to_scale_rotation_translation();
            (est.mundo.tocaria(*c, em, giro, &f)).is_ok_and(|v| v.is_empty())
        })
    }

    /// Entidades que tocam uma esfera, em ordem de id (sensores inclusive).
    pub fn sobreposicao(&self, centro: Vec3, raio: f32) -> Vec<String> {
        if !centro.is_finite() || raio.is_nan() || raio <= 0.0 {
            return Vec::new();
        }
        self.sobrepostas(&Forma::Esfera(raio), centro, |p, r| {
            (p - centro).length_squared() <= (raio + r) * (raio + r)
        })
    }

    /// Entidades que tocam uma caixa alinhada aos eixos, em ordem de id (sensores inclusive).
    pub fn sobreposicao_caixa(&self, centro: Vec3, meia: Vec3) -> Vec<String> {
        if !centro.is_finite() || !meia.is_finite() || meia.min_element() <= 0.0 {
            return Vec::new();
        }
        self.sobrepostas(&Forma::Caixa(meia), centro, |p, r| {
            ((p - centro).abs() - meia).max_element() <= r
        })
    }

    /// Apoiada em alguma coisa. `None` = sem corpo rígido.
    pub fn no_chao(&self, id: &str) -> Option<bool> {
        let est = self.rigidos()?;
        let e = est.entes.get(id)?;
        let c = e.corpo?;
        if let Some(j) = &e.jogavel {
            return Some(j.p.no_chao);
        }
        if let Some(v) = &e.veiculo {
            return Some(v.rodas.iter().any(|r| r.no_chao));
        }
        if e.tipo == TipoCorpo::Estatico {
            return Some(true);
        }
        // quem acabou de saltar ainda está perto do chão, mas já não se apoia nele
        if e.velocidade.y > 0.5 || est.mundo.contatos(c).is_empty() {
            return Some(false);
        }
        let b = est.mundo.limites(c)?;
        let o = Vec3::new(b.center().x, b.min.y + 0.02, b.center().z);
        let toque = est.mundo.varredura(
            &Forma::Esfera(0.02),
            o,
            Quat::IDENTITY,
            -Vec3::Y,
            0.05,
            &Filtro::sem(c),
        );
        Some(toque.ok().flatten().is_some())
    }

    /// Nadando. `None` = não é personagem.
    pub fn nadando(&self, id: &str) -> Option<bool> {
        Some(self.ente(id)?.jogavel.as_ref()?.p.nadando)
    }

    /// Fração da entidade dentro de líquido, 0..1. `None` = sem corpo rígido.
    pub fn submerso(&self, id: &str) -> Option<f32> {
        self.ente(id)
            .filter(|e| e.corpo.is_some())
            .map(|e| e.submerso)
    }

    /// Velocidade, m/s. `None` = sem corpo rígido.
    pub fn velocidade(&self, id: &str) -> Option<Vec3> {
        self.ente(id)
            .filter(|e| e.corpo.is_some() || e.encaixe.is_some())
            .map(|e| e.velocidade)
    }

    /// A entidade é um personagem do mundo rígido: anda por `mover`, e ninguém deve mexer na
    /// transformação dela.
    pub fn e_personagem(&self, id: &str) -> bool {
        self.ente(id).is_some_and(|e| e.jogavel.is_some())
    }

    /// A entidade é um corpo dinâmico ou um veículo: a pose é da física, e escrevê-la é teleportar.
    pub fn movida_pela_fisica(&self, id: &str) -> bool {
        self.ente(id)
            .is_some_and(|e| e.corpo.is_some() && e.tipo == TipoCorpo::Dinamico)
    }

    /// Para onde um personagem olha.
    pub fn olhar_do_personagem(&self, id: &str) -> Option<Olhar> {
        let j = self.ente(id)?.jogavel.as_ref()?;
        Some(Olhar {
            yaw: j.yaw,
            pitch: j.pitch,
        })
    }

    /// Longe demais dos focos para a física: parada, ou andando sem ela se estiver agindo.
    pub fn suspensa(&self, id: &str) -> bool {
        self.ente(id).is_some_and(|e| e.suspenso)
    }

    /// Olhos de um personagem do mundo rígido: posição e rotação que leva +Z para onde ele olha.
    pub fn olhos_do_personagem(&self, id: &str) -> Option<(Vec3, Quat)> {
        self.ente(id)?.olhos()
    }

    fn com_rigidos<R>(
        &mut self,
        f: impl FnOnce(&mut RigidosExtension, &mut World<G>) -> R,
    ) -> Option<R> {
        self.with_extension::<RigidosExtension, _>(f)
    }

    /// Define a velocidade de um corpo dinâmico ou de um personagem. `false` = não tem.
    pub fn definir_velocidade(&mut self, id: &str, v: Vec3) -> bool {
        self.com_rigidos(|x, _| x.definir_velocidade(id, v))
            .unwrap_or(false)
    }

    /// Soma um impulso (N·s) a um corpo dinâmico ou personagem. `false` = não tem.
    pub fn impulso(&mut self, id: &str, impulso: Vec3) -> bool {
        self.impulso_em(id, impulso, None)
    }

    /// Como [`World::impulso`], num ponto do mundo (gera giro).
    pub fn impulso_em(&mut self, id: &str, impulso: Vec3, ponto: Option<Vec3>) -> bool {
        self.com_rigidos(|x, _| x.impulso(id, impulso, ponto))
            .unwrap_or(false)
    }

    /// Põe a entidade noutro lugar, parada, sem varrer o caminho. `false` = sem corpo rígido.
    pub fn teleportar(&mut self, id: &str, t: Transform) -> bool {
        self.com_rigidos(|x, w| x.teleportar(w, id, t))
            .unwrap_or(false)
    }

    /// Toca um clipe (ou papel) por cima dos automáticos até o fim, ou até outro se `repetir`.
    /// `false` = a entidade não tem o clipe.
    pub fn tocar_animacao(
        &mut self,
        id: &str,
        clipe: &str,
        velocidade: f32,
        repetir: bool,
    ) -> bool {
        self.com_rigidos(|x, w| x.tocar(w, id, clipe, velocidade, repetir))
            .unwrap_or(false)
    }

    /// Clipe que a entidade está tocando, ou em que parou.
    pub fn clipe_atual(&self, id: &str) -> Option<&str> {
        let a = self.ente(id)?.animador.as_ref()?;
        a.atual.as_ref().map(|t| t.clipe.as_str())
    }

    /// Larga a animação de comando: o papel automático volta. `false` = não tem animação.
    pub fn parar_animacao(&mut self, id: &str) -> bool {
        self.com_rigidos(|x, _| x.parar_animacao(id))
            .unwrap_or(false)
    }

    /// Leva o rosto de um modelo a uma expressão em `transicao` segundos. `nome` é o de uma forma do modelo
    /// (`sorrir`, `visema_a`) ou o de uma expressão (`feliz`, `raiva`, `neutro`...). `false` = o modelo não
    /// tem forma que corresponda.
    pub fn definir_expressao(&mut self, id: &str, nome: &str, peso: f32, transicao: f32) -> bool {
        self.com_rigidos(|x, w| x.expressar(w, id, nome, peso, transicao))
            .unwrap_or(false)
    }

    /// Troca o modelo, a física ou o veículo de uma entidade `Modelo` viva, no lugar: ficam a pose, a
    /// velocidade, o giro das rodas, as ações em curso, as etiquetas, as propriedades e quem se refere a ela.
    pub fn trocar_modelo(&mut self, id: &str, m: ModeloDef) -> Result<(), String> {
        self.com_rigidos(|x, w| x.trocar(w, id, m))
            .unwrap_or_else(|| Err("a extensão 'rigidos' não está no mundo".into()))
    }

    /// Prende uma entidade híbrida num nó do modelo de outra (arma na mão). O corpo dela fica
    /// desligado até [`World::desencaixar`]. `local` é a pose em relação ao nó.
    pub fn encaixar(
        &mut self,
        id: &str,
        alvo: &str,
        no: &str,
        local: Transform,
    ) -> Result<(), String> {
        self.com_rigidos(|x, w| x.encaixar(w, id, alvo, no, local))
            .unwrap_or_else(|| Err("a extensão 'rigidos' não está no mundo".into()))
    }

    /// Solta uma entidade encaixada: o corpo volta com o embalo que tinha. `false` = não estava.
    pub fn desencaixar(&mut self, id: &str) -> bool {
        self.com_rigidos(|x, _| x.desencaixar(id)).unwrap_or(false)
    }

    /// Alvo e nó em que a entidade está presa.
    pub fn encaixe(&self, id: &str) -> Option<(&str, &str)> {
        let x = self.ente(id)?.encaixe.as_ref()?;
        Some((&x.alvo, &x.no))
    }
}

impl Estado {
    /// Leva os corpos das entidades movidas por fora ([`World::move_entity`]) para onde elas estão. O próximo
    /// passo faz o mesmo e cuida do resto (colisores no `Sim`, registro de quem moveu).
    fn levar_movidas<G: SceneGame>(&mut self, w: &World<G>) {
        for id in w.movidas.keys() {
            let (Some(e), Some(viva)) = (self.entes.get(id), w.entities.get(id)) else {
                continue;
            };
            let Some(c) = e.corpo.filter(|_| e.encaixe.is_none() && !e.suspenso) else {
                continue;
            };
            let t = viva.transform;
            let q = if e.jogavel.is_some() {
                Quat::IDENTITY
            } else {
                t.rotation
            };
            let no_lugar = self
                .mundo
                .estado(c)
                .is_some_and(|s| s.posicao == t.translation && s.rotacao == q);
            if !no_lugar && let Err(x) = self.mundo.teleportar(c, t.translation, q) {
                tracing::warn!("rigidos: '{id}': {x}");
            }
        }
    }
}

/// O miolo dos comandos, sobre a extensão fora da lista do mundo.
impl RigidosExtension {
    fn com_corpo<R>(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut Estado, CorpoId) -> Option<R>,
    ) -> Option<R> {
        let est = self.estado.as_mut()?;
        let c = est.entes.get(id)?.corpo?;
        f(est, c)
    }

    pub(super) fn parar_animacao(&mut self, id: &str) -> bool {
        self.estado
            .as_mut()
            .and_then(|e| e.entes.get_mut(id)?.animador.as_mut())
            .map(|a| a.soltar())
            .is_some()
    }

    pub(super) fn desencaixar(&mut self, id: &str) -> bool {
        self.estado.as_mut().is_some_and(|e| e.soltar(id))
    }

    pub(super) fn definir_velocidade(&mut self, id: &str, v: Vec3) -> bool {
        self.com_corpo(id, |est, c| {
            let e = est.entes.get_mut(id)?;
            if !v.is_finite() {
                return None;
            }
            if let Some(j) = &mut e.jogavel {
                j.p.velocidade = v;
                if v.y > 0.0 {
                    j.p.no_chao = false;
                }
            } else if e.tipo == TipoCorpo::Dinamico {
                let w = est.mundo.estado(c)?.angular;
                est.mundo.definir_velocidade(c, v, w).ok()?;
            } else {
                return None;
            }
            e.velocidade = v;
            Some(())
        })
        .is_some()
    }

    pub(super) fn impulso(&mut self, id: &str, impulso: Vec3, ponto: Option<Vec3>) -> bool {
        self.com_corpo(id, |est, c| {
            let e = est.entes.get_mut(id)?;
            if !impulso.is_finite() {
                return None;
            }
            if let Some(j) = &mut e.jogavel {
                j.p.velocidade += impulso / e.massa.max(0.1);
                if j.p.velocidade.y > 0.5 {
                    j.p.no_chao = false;
                }
                return Some(());
            }
            (e.tipo == TipoCorpo::Dinamico).then_some(())?;
            est.mundo.impulso(c, impulso, ponto).ok()
        })
        .is_some()
    }

    pub(super) fn teleportar<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        t: Transform,
    ) -> bool {
        self.com_corpo(id, |est, c| {
            if !t.translation.is_finite() || !t.rotation.is_finite() {
                return None;
            }
            let e = est.entes.get_mut(id)?;
            if e.tipo == TipoCorpo::Estatico {
                // os colisores no `Sim` acompanham no próximo passo
                w.entities.get_mut(id)?.transform = Transform {
                    scale: e.pose.scale,
                    ..t
                };
                return Some(());
            }
            let q = if let Some(j) = &mut e.jogavel {
                j.p.reiniciar();
                if w.sim.config.dim == Dim::D3 {
                    j.yaw = super::yaw_de(t.rotation * Vec3::NEG_Z);
                }
                Quat::IDENTITY
            } else {
                t.rotation
            };
            est.mundo.teleportar(c, t.translation, q).ok()?;
            if e.tipo == TipoCorpo::Dinamico {
                est.mundo
                    .definir_velocidade(c, Vec3::ZERO, Vec3::ZERO)
                    .ok()?;
            }
            e.velocidade = Vec3::ZERO;
            e.angular = Vec3::ZERO;
            e.pose = Transform {
                scale: e.pose.scale,
                ..t
            };
            w.entities.get_mut(id)?.transform = e.pose;
            est.mundo.sincronizar();
            Some(())
        })
        .is_some()
    }

    pub(super) fn trocar<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        m: ModeloDef,
    ) -> Result<(), String> {
        let mut d = w
            .defs
            .get(id)
            .cloned()
            .ok_or_else(|| format!("entidade '{id}' não existe"))?;
        match &d.kind {
            EntityKind::Modelo(v) if **v == m => return Ok(()),
            EntityKind::Modelo(_) => {}
            _ => return Err(format!("'{id}' não é um modelo")),
        }
        if m.personagem.is_some() && m.veiculo.is_some() {
            return Err("personagem e veículo não podem estar juntos".into());
        }
        // confere o arquivo antes de desmontar o que está lá
        let raiz = w.raiz.clone();
        if !m.caminho.starts_with("forma:") {
            self.modelos.carregar(raiz.as_deref(), &m)?;
        }
        d.kind = EntityKind::Modelo(m.into());
        // antes de refazer: quem consulta a definição já vê a nova
        let velha = w.defs.insert(id.to_string(), d.clone());
        let aviso = match self.remontar(w, &d) {
            Ok(a) => a,
            Err(e) => {
                if let Some(v) = velha {
                    w.defs.insert(id.to_string(), v);
                }
                return Err(e);
            }
        };
        let mut ev = WorldEvent::new("modelo.trocou", id, "");
        if let Some(a) = aviso {
            tracing::warn!("rigidos: '{id}': {a}");
            ev = ev.with("aviso", a);
        }
        w.emit(ev);
        Ok(())
    }

    /// Constrói de novo o corpo de uma entidade viva, no lugar, sem tirá-la do mundo. Devolve o aviso da
    /// construção.
    pub(super) fn remontar<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        d: &SceneEntity,
    ) -> Result<Option<String>, String> {
        let id = d.id.as_str();
        let antes = self.ente_guardado(id);
        let b = self.construir(w, d);
        if let Some(v) = w.entities.get_mut(id) {
            for c in std::mem::replace(&mut v.colisores, b.colisores) {
                if let Some(k) = w.sim.colliders.iter().position(|x| *x == c) {
                    w.sim.colliders.remove(k);
                }
            }
            w.sim.colliders.extend(v.colisores.iter().cloned());
        }
        if let Some(est) = &mut self.estado
            && let (Some(e), Some(a)) = (est.entes.get_mut(id), antes)
        {
            // a pose viva já é a certa: nada a repor
            e.repor = false;
            if let (Some(j), Some(v)) = (&mut e.jogavel, a.jogavel) {
                let mut p = j.p;
                p.continuar(&v.p);
                *j = Jogavel {
                    p,
                    olhos: j.olhos,
                    ..v
                };
            }
            if let (Some(v), Some(a)) = (&mut e.veiculo, &a.veiculo) {
                v.continuar(a);
            }
            if e.encaixe.is_some()
                && let Some(c) = e.corpo
            {
                est.mundo.ativar(c, false).map_err(|x| x.to_string())?;
            }
            est.mundo.sincronizar();
        }
        if let EntityKind::Modelo(m) = &d.kind {
            self.acompanhar(w, id, m);
        }
        Ok(b.aviso)
    }

    fn ente_guardado(&self, id: &str) -> Option<Ente> {
        self.estado.as_ref()?.entes.get(id).cloned()
    }

    pub(super) fn encaixar<G: SceneGame>(
        &mut self,
        w: &mut World<G>,
        id: &str,
        alvo: &str,
        no: &str,
        local: Transform,
    ) -> Result<(), String> {
        if id == alvo {
            return Err("uma entidade não encaixa nela mesma".into());
        }
        if !w.entities.contains_key(alvo) {
            return Err(format!("entidade '{alvo}' não existe"));
        }
        let x = self;
        if !no.is_empty() {
            let def = w.defs.get(alvo).and_then(|d| Def::de(&d.kind));
            let m = def
                .and_then(|d| d.modelo)
                .and_then(|m| {
                    x.modelos.garantir(w.raiz.as_deref(), m);
                    x.modelos.achar(m)
                })
                .ok_or_else(|| format!("'{alvo}' não tem modelo para encaixar"))?;
            if m.no(no).is_none() {
                return Err(format!("o modelo de '{alvo}' não tem o nó '{no}'"));
            }
        }
        let est = x
            .estado
            .as_mut()
            .ok_or_else(|| format!("entidade híbrida '{id}' não existe"))?;
        // um ciclo de encaixes não teria pose
        let mut quem = alvo.to_string();
        while let Some(e) = est.entes.get(&quem).and_then(|e| e.encaixe.as_ref()) {
            if e.alvo == id {
                return Err(format!("'{alvo}' já está preso a '{id}'"));
            }
            quem = e.alvo.clone();
        }
        let e = est
            .entes
            .get_mut(id)
            .ok_or_else(|| format!("entidade híbrida '{id}' não existe"))?;
        if let Some(c) = e.corpo {
            est.mundo.ativar(c, false).map_err(|x| x.to_string())?;
        }
        e.encaixe = Some(Encaixe {
            alvo: alvo.to_string(),
            no: no.to_string(),
            local: Transform {
                scale: e.pose.scale,
                ..local
            },
        });
        x.encaixar_todos(w);
        Ok(())
    }
}

fn entrada(tipo: &str, alvo: &str, dados: ValueMap) -> InputEvent {
    InputEvent::Jogo {
        tipo: format!("{PREFIXO}{tipo}"),
        origem: "api".into(),
        alvo: alvo.to_string(),
        dados,
    }
}

fn mapa<const N: usize>(v: [(&str, Value); N]) -> ValueMap {
    v.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn pose_em_valor(t: &Transform) -> Value {
    let (a, w) = (t.rotation.xyz(), t.rotation.w);
    mapa([
        ("posicao", t.translation.into()),
        ("eixo", a.into()),
        ("w", w.into()),
    ])
    .into()
}

fn pose_de_valor(v: Option<&Value>) -> Option<Transform> {
    let m = v?.as_map()?;
    let a = m.get("eixo")?.as_vec3()?;
    let q = Quat::from_xyzw(a.x, a.y, a.z, numero(m, "w")?);
    let t = m.get("posicao")?.as_vec3()?;
    (t.is_finite() && q.is_finite() && q.length_squared() > 1e-6).then(|| Transform {
        translation: t,
        rotation: q.normalize(),
        scale: Vec3::ONE,
    })
}

/// Entrada de [`World::impulso_em`].
pub fn comando_impulso(id: &str, impulso: Vec3, ponto: Option<Vec3>) -> InputEvent {
    let mut d = mapa([("impulso", impulso.into())]);
    if let Some(p) = ponto {
        d.insert("ponto".into(), p.into());
    }
    entrada("impulso", id, d)
}

/// Entrada de [`World::definir_velocidade`].
pub fn comando_velocidade(id: &str, v: Vec3) -> InputEvent {
    entrada("velocidade", id, mapa([("velocidade", v.into())]))
}

/// Entrada de [`World::teleportar`].
pub fn comando_teleportar(id: &str, t: &Transform) -> InputEvent {
    entrada("teleportar", id, mapa([("pose", pose_em_valor(t))]))
}

/// Entrada de [`World::tocar_animacao`] (`clipe` vazio = [`World::parar_animacao`]).
pub fn comando_animacao(id: &str, clipe: &str, velocidade: f32, repetir: bool) -> InputEvent {
    entrada(
        "animacao",
        id,
        mapa([
            ("clipe", clipe.into()),
            ("velocidade", velocidade.into()),
            ("repetir", repetir.into()),
        ]),
    )
}

/// Entrada de [`World::definir_expressao`].
pub fn comando_expressao(id: &str, nome: &str, peso: f32, transicao: f32) -> InputEvent {
    entrada(
        "expressao",
        id,
        mapa([
            ("nome", nome.into()),
            ("peso", peso.into()),
            ("transicao", transicao.into()),
        ]),
    )
}

/// Entrada de [`World::encaixar`].
pub fn comando_encaixar(id: &str, alvo: &str, no: &str, local: &Transform) -> InputEvent {
    entrada(
        "encaixar",
        id,
        mapa([
            ("alvo", alvo.into()),
            ("no", no.into()),
            ("local", pose_em_valor(local)),
        ]),
    )
}

/// Entrada de [`World::trocar_modelo`].
pub fn comando_trocar(id: &str, m: &ModeloDef) -> Result<InputEvent, String> {
    let texto = ron::to_string(m).map_err(|e| e.to_string())?;
    Ok(entrada("trocar", id, mapa([("modelo", texto.into())])))
}

/// Entrada de [`World::amassar`].
pub fn comando_amassar(id: &str, ponto: Vec3, direcao: Vec3, energia: f32) -> InputEvent {
    let v = [
        ("ponto", ponto.into()),
        ("direcao", direcao.into()),
        ("energia", energia.into()),
    ];
    entrada("amassar", id, mapa(v))
}

/// Entrada de [`World::reparar`] (parte vazia = tudo).
pub fn comando_reparar(id: &str, parte: &str) -> InputEvent {
    entrada("reparar", id, mapa([("parte", parte.into())]))
}

/// Entrada de [`World::soltar_parte`].
pub fn comando_soltar_parte(id: &str, parte: &str) -> InputEvent {
    entrada("soltar_parte", id, mapa([("parte", parte.into())]))
}

/// Entrada de [`World::sujar`]: `fracao` negativa limpa, `canal` `None` = todos.
pub fn comando_sujar(
    id: &str,
    canal: Option<CanalSuperficie>,
    fracao: f32,
    onde: Option<(Vec3, f32)>,
    cor: Option<[u8; 3]>,
) -> InputEvent {
    let mut d = mapa([("fracao", fracao.into())]);
    if let Some(c) = canal {
        d.insert("canal".into(), c.nome().into());
    }
    if let Some((p, r)) = onde {
        d.insert("ponto".into(), p.into());
        d.insert("raio".into(), r.into());
    }
    if let Some(c) = cor {
        d.insert("cor".into(), Vec3::from_array(c.map(f32::from)).into());
    }
    entrada("sujar", id, d)
}

/// Entrada de [`World::desencaixar`].
pub fn comando_desencaixar(id: &str) -> InputEvent {
    entrada("desencaixar", id, ValueMap::new())
}

/// Executa um comando que chegou como entrada.
pub(super) fn comando<G: SceneGame>(
    x: &mut RigidosExtension,
    w: &mut World<G>,
    tipo: &str,
    alvo: &str,
    d: &ValueMap,
) -> Result<bool, String> {
    let texto = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let vetor = |k: &str| d.get(k).and_then(Value::as_vec3);
    let r = match tipo.strip_prefix(PREFIXO).unwrap_or(tipo) {
        "impulso" => Ok(x.impulso(alvo, vetor("impulso").unwrap_or_default(), vetor("ponto"))),
        "velocidade" => Ok(x.definir_velocidade(alvo, vetor("velocidade").unwrap_or_default())),
        "teleportar" => Ok(pose_de_valor(d.get("pose")).is_some_and(|t| x.teleportar(w, alvo, t))),
        "animacao" => {
            let clipe = texto("clipe");
            Ok(if clipe.is_empty() {
                x.parar_animacao(alvo)
            } else {
                let v = numero(d, "velocidade").filter(|v| *v > 0.0).unwrap_or(1.0);
                x.tocar(w, alvo, &clipe, v, super::liga(d, "repetir"))
            })
        }
        "expressao" => Ok(x.expressar(
            w,
            alvo,
            &texto("nome"),
            numero(d, "peso").unwrap_or(1.0),
            numero(d, "transicao").unwrap_or(0.0),
        )),
        "encaixar" => {
            let local = pose_de_valor(d.get("local")).unwrap_or_default();
            x.encaixar(w, alvo, &texto("alvo"), &texto("no"), local)
                .map(|()| true)
        }
        "desencaixar" => Ok(x.desencaixar(alvo)),
        "amassar" => x.amassar(
            w,
            alvo,
            vetor("ponto").unwrap_or_default(),
            vetor("direcao").unwrap_or_default(),
            numero(d, "energia").unwrap_or(0.0),
        ),
        "reparar" => {
            let p = texto("parte");
            x.reparar(w, alvo, Some(p.as_str()).filter(|p| !p.is_empty()))
        }
        "soltar_parte" => x.soltar_parte(w, alvo, &texto("parte")),
        "sujar" => {
            let nome = texto("canal");
            let canal = CanalSuperficie::do_nome(&nome);
            if canal.is_none() && !nome.is_empty() {
                Err(format!("canal de superfície desconhecido '{nome}'"))
            } else {
                x.sujar(
                    w,
                    alvo,
                    canal,
                    numero(d, "fracao").unwrap_or(0.0),
                    vetor("ponto").map(|p| (p, numero(d, "raio").unwrap_or(0.0))),
                    vetor("cor").map(|c| c.to_array().map(|x| x as u8)),
                )
            }
        }
        "trocar" => ron::from_str(&texto("modelo"))
            .map_err(|e| format!("modelo ilegível: {e}"))
            .and_then(|m| x.trocar(w, alvo, m))
            .map(|()| true),
        outro => Err(format!("comando desconhecido '{outro}'")),
    };
    match &r {
        Ok(true) => {}
        Ok(false) => tracing::warn!("rigidos: '{tipo}' não se aplica a '{alvo}'"),
        Err(e) => tracing::warn!("rigidos: '{tipo}' em '{alvo}': {e}"),
    }
    r
}

impl RigidosExtension {
    /// Poses, matrizes de nós e de pele e quadros de sprite.
    pub(super) fn completar_quadro<G: SceneGame>(&self, w: &World<G>, q: &mut QuadroMundo) {
        let Some(est) = &self.estado else {
            return;
        };
        let d2 = w.sim.config.dim == Dim::D2;
        // as duas listas estão em ordem de id: andam juntas uma vez só, sem cópia nem busca
        let mut entes = est.entes.iter().peekable();
        let achados: Vec<Option<(&String, &Ente)>> = q
            .entidades
            .lista
            .iter()
            .map(|x| {
                while entes.next_if(|(id, _)| **id < x.id).is_some() {}
                entes.next_if(|(id, _)| **id == x.id)
            })
            .collect();
        for (achado, s) in achados.iter().zip(&mut q.estados) {
            if let Some(o) = achado.and_then(|(_, e)| e.olhos()) {
                s.olhos = Some(o);
            }
        }
        let achar = |k: u32| achados.get(k as usize).copied().flatten();
        for k in 0..q.modelos.len() {
            let entidade = q.modelos[k].entidade;
            let Some((id, e)) = achar(entidade) else {
                continue;
            };
            q.definir_pose(entidade, e.pose, e.velocidade);
            let Some(d) = w.defs.get(id).and_then(|d| Def::de(&d.kind)) else {
                continue;
            };
            let Some(m) = d.modelo.and_then(|m| self.modelos.achar(m)) else {
                continue;
            };
            q.modelos[k].modelo = Some(m.clone());
            if let Some(x) = d.modelo {
                self.superficie_no_quadro(q, k, e, x, m);
            }
            let apenas = d.modelo.map_or("", |x| x.apenas.as_str());
            // quase todo modelo está inteiro: só quem pode ter perdido um nó paga a lista
            let faltam =
                !apenas.is_empty() || e.superficie.as_ref().is_some_and(|s| !s.partes.is_empty());
            let presentes =
                faltam.then(|| superficies::nos_presentes(m, apenas, e.superficie.as_deref()));
            let inteiro = presentes.as_ref().is_none_or(|p| p.iter().all(|x| *x));
            let luzes = d.modelo.map_or(&[][..], |m| self.modelos.luzes(m));
            let anima = e.animador.as_ref().is_some_and(|a| a.atual.is_some());
            // as formas prontas têm a origem no meio, e a do personagem são os pés: sobem para pisar no chão
            let sobe = d.personagem.is_some()
                && d.modelo.is_some_and(|x| x.caminho.starts_with("forma:"))
                && m.limites.min.y < -1e-3;
            if !anima
                && e.veiculo.is_none()
                && e.rosto.is_none()
                && luzes.is_empty()
                && !sobe
                && inteiro
            {
                continue;
            }
            let pose = e.pose_dos_nos(&d, m, d2);
            let globais = animacao::globais(m, &pose);
            if let Some(viva) = w.entities.get(id) {
                let numero = |k: &str| viva.props.get(k).and_then(Value::as_f32);
                let ligada = viva.vivo
                    && q.modelos[k].visivel
                    && viva.props.get("ligada").is_none_or(Value::truthy);
                // `intensidade` da entidade é a fração da luz do arquivo
                let brilho = numero("intensidade")
                    .filter(|v| v.is_finite())
                    .unwrap_or(1.0);
                let dona = e.pose.matrix();
                for l in luzes {
                    let (_, r, t) = (dona * globais[l.no]).to_scale_rotation_translation();
                    q.luzes.push(InstanciaLuz {
                        entidade,
                        def: l.def.clone(),
                        pose: Transform {
                            translation: t,
                            rotation: r * l.giro,
                            scale: Vec3::ONE,
                        },
                        interno_deg: l.interno_deg,
                        intensidade: l.def.intensidade * brilho,
                        ligada,
                    });
                }
            }
            if !anima && e.veiculo.is_none() && e.rosto.is_none() && !sobe && inteiro {
                continue;
            }
            let base = Mat4::from_translation(if sobe {
                Vec3::Y * -m.limites.min.y
            } else {
                Vec3::ZERO
            });
            // nó ausente: matriz nula, que não desenha nada
            let globais = globais.into_iter().enumerate().map(|(i, g)| {
                if presentes.as_ref().is_none_or(|p| p[i]) {
                    g
                } else {
                    Mat4::ZERO
                }
            });
            q.modelos[k].pesos = q.guardar_pesos(pose.pesos.iter().flatten().copied());
            let nos = q.guardar_matrizes(globais.map(|g| base * g));
            let pele = q.guardar_matrizes(
                (0..m.esqueletos.len()).flat_map(|s| visual::matrizes_de_pele(m, s, &pose)),
            );
            q.modelos[k].nos = nos;
            q.modelos[k].pele = pele;
        }
        for k in 0..q.sprites.len() {
            let entidade = q.sprites[k].entidade;
            let Some((_, e)) = achar(entidade) else {
                continue;
            };
            q.definir_pose(entidade, e.pose, e.velocidade);
            let s = &mut q.sprites[k];
            s.espelhado = e.espelhado;
            let Some(a) = e.animador.as_ref().and_then(|a| a.atual.as_ref()) else {
                continue;
            };
            if let Some((primeiro, n, fps)) = s.def.animacoes.get(&a.clipe)
                && s.def.animacoes.achar(&a.clipe).is_some()
            {
                let i = (a.t * fps).floor().max(0.0) as u32;
                let i = if a.repetir {
                    i % (*n).max(1)
                } else {
                    i.min(n.saturating_sub(1))
                };
                s.quadro = primeiro + i;
            }
        }
    }
}
