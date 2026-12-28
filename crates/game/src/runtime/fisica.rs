//! Consultas físicas das regras: corpo de acerto das entidades, raio, linha livre, empurrão e
//! movimento com colisão. Olha as partículas e os colisores do `Sim` (os corpos rígidos também
//! entram lá como colisores) e as cápsulas dos combatentes.

use super::GameRuntime;
use crate::rules::{Combatente, GameRules};
use glam::Vec3;
use sim_core::query::RayTarget;
use sim_core::{BodyId, Dim};
use world::{EntityKind, Value, World};

/// Cápsula vertical usada para mirar e acertar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Capsula {
    /// Ponto mais baixo, m.
    pub pes: Vec3,
    /// Altura total, m.
    pub altura: f32,
    /// Raio, m.
    pub raio: f32,
}

impl Capsula {
    /// Meio do corpo.
    pub fn centro(&self) -> Vec3 {
        self.pes + Vec3::Y * (self.altura * 0.5)
    }

    /// Altura dos olhos.
    pub fn olhos(&self) -> Vec3 {
        self.pes + Vec3::Y * (self.altura * 0.9)
    }

    fn eixo(&self) -> (Vec3, Vec3) {
        let r = self.raio.min(self.altura * 0.5);
        (
            self.pes + Vec3::Y * r,
            self.pes + Vec3::Y * (self.altura - r),
        )
    }

    /// Ponto do eixo mais perto de `p`.
    pub fn mais_perto(&self, p: Vec3) -> Vec3 {
        let (a, b) = self.eixo();
        Vec3::new(a.x, p.y.clamp(a.y, b.y), a.z)
    }

    /// Distância de `p` à superfície (0 dentro), m.
    pub fn distancia(&self, p: Vec3) -> f32 {
        (p.distance(self.mais_perto(p)) - self.raio).max(0.0)
    }

    /// Primeira entrada de um raio (direção unitária) na cápsula engordada de `folga`.
    pub fn raio_acerta(&self, o: Vec3, d: Vec3, alcance: f32, folga: f32) -> Option<f32> {
        let r = self.raio + folga;
        let (a, b) = self.eixo();
        if o.distance(self.mais_perto(o)) <= r {
            return Some(0.0);
        }
        let mut melhor: Option<f32> = None;
        let mut tentar = |t: f32| {
            if (0.0..=alcance).contains(&t) && melhor.is_none_or(|m| t < m) {
                melhor = Some(t);
            }
        };
        // lateral do cilindro vertical
        let (ox, oz) = (o.x - a.x, o.z - a.z);
        let qa = d.x * d.x + d.z * d.z;
        if qa > 1e-10 {
            let qb = ox * d.x + oz * d.z;
            let qc = ox * ox + oz * oz - r * r;
            let disc = qb * qb - qa * qc;
            if disc >= 0.0 {
                let t = (-qb - disc.sqrt()) / qa;
                let y = o.y + d.y * t;
                if (a.y..=b.y).contains(&y) {
                    tentar(t);
                }
            }
        }
        for c in [a, b] {
            let m = o - c;
            let qb = m.dot(d);
            let disc = qb * qb - (m.length_squared() - r * r);
            if disc >= 0.0 {
                tentar(-qb - disc.sqrt());
            }
        }
        melhor
    }
}

/// Rotação em pé que leva a frente de um modelo (-Z) para o rumo `d`.
pub(crate) fn rumo(d: Vec3) -> glam::Quat {
    glam::Quat::from_rotation_y((-d.x).atan2(-d.z))
}

/// O que um raio encontrou.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Acerto {
    /// Entidade atingida (`None` = cenário).
    pub entidade: Option<String>,
    /// Corpo rígido atingido que não pode ser ferido (caixote, porta).
    pub corpo: Option<String>,
    /// Material da superfície (vazio = não se sabe).
    pub material: String,
    /// Partícula atingida, quando foi uma.
    pub particula: Option<u32>,
    /// Ponto.
    pub ponto: Vec3,
    /// Normal.
    pub normal: Vec3,
    /// Distância, m.
    pub distancia: f32,
}

/// A entidade é um personagem ou veículo híbrido: quem a move é o mundo rígido.
pub(crate) fn movida_pelo_rigido(w: &World<GameRules>, id: &str) -> bool {
    match w.defs.get(id).map(|d| &d.kind) {
        Some(EntityKind::Modelo(m)) => m.personagem.is_some() || m.veiculo.is_some(),
        Some(EntityKind::Sprite(s)) => s.personagem.is_some(),
        _ => false,
    }
}

/// Tem pés próprios (`personagem.pisou`).
pub(crate) fn tem_pes(w: &World<GameRules>, id: &str) -> bool {
    match w.defs.get(id).map(|d| &d.kind) {
        Some(EntityKind::Modelo(m)) => m.personagem.is_some(),
        Some(EntityKind::Sprite(s)) => s.personagem.is_some(),
        _ => false,
    }
}

/// Corpo de acerto de uma entidade viva.
pub(crate) fn capsula(
    w: &World<GameRules>,
    id: &str,
    regra: Option<&Combatente>,
) -> Option<Capsula> {
    let e = w.entity(id)?;
    let personagem = match w.defs.get(id).map(|d| &d.kind) {
        Some(EntityKind::Modelo(m)) => m.personagem.as_ref(),
        Some(EntityKind::Sprite(s)) => s.personagem.as_ref(),
        _ => None,
    };
    if let Some(p) = personagem {
        return Some(Capsula {
            pes: e.transform.translation,
            altura: p.altura,
            raio: p.raio,
        });
    }
    let (altura, raio) = regra.map_or((1.0, 0.4), |c| (c.altura, c.raio));
    let pos = w.entity_position(id)?;
    let ps = w.entity_particles(id);
    if ps.is_empty() {
        return Some(Capsula {
            pes: pos,
            altura,
            raio,
        });
    }
    let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
    for &i in &ps {
        let k = i as usize;
        if w.sim.particles.is_alive(i) {
            min = min.min(w.sim.particles.pos[k].y - w.sim.particles.radius[k]);
            max = max.max(w.sim.particles.pos[k].y + w.sim.particles.radius[k]);
        }
    }
    if min > max {
        return None;
    }
    Some(Capsula {
        pes: Vec3::new(pos.x, min, pos.z),
        altura: (max - min).max(0.1),
        raio,
    })
}

fn corpo_de(w: &World<GameRules>, id: &str) -> BodyId {
    w.entity(id).map_or(BodyId::NONE, |e| e.corpo)
}

/// Folga para o próprio colisor do alvo não contar como parede.
const FOLGA: f32 = 0.05;

impl GameRuntime {
    /// Regra de combate que vale para a entidade.
    pub(crate) fn combatente<'a>(
        &self,
        w: &'a World<GameRules>,
        id: &str,
    ) -> Option<&'a Combatente> {
        let e = w.entity(id)?;
        w.game.combatentes.iter().find(|c| {
            c.entidade.as_deref().is_some_and(|x| {
                let x = x.strip_prefix('/').unwrap_or(x);
                if x == "@jogador" {
                    crate::regiao::jogador_id(w).as_deref() == Some(id)
                } else {
                    x == id
                }
            }) || c.tag.as_ref().is_some_and(|t| e.tags.contains(t))
        })
    }

    /// Entidades vivas que podem ser feridas: combatentes e quem tem a propriedade `vida`.
    pub(crate) fn feriveis(&self, w: &World<GameRules>) -> Vec<(String, Capsula)> {
        w.entities
            .values()
            .filter(|e| e.vivo && crate::regiao::eh_candidato(e))
            .filter_map(|e| {
                let regra = self.combatente(w, &e.id);
                if regra.is_none() && e.props.get("vida").and_then(Value::as_f64).is_none() {
                    return None;
                }
                capsula(w, &e.id, regra).map(|c| (e.id.clone(), c))
            })
            .collect()
    }

    /// Primeira coisa no caminho de um raio (com `folga` = raio de uma esfera varrida):
    /// entidade ferível ou cenário. `quem` é ignorado.
    pub(crate) fn raio_jogo(
        &self,
        w: &World<GameRules>,
        origem: Vec3,
        direcao: Vec3,
        alcance: f32,
        folga: f32,
        quem: &str,
        ignorar: &std::collections::BTreeSet<String>,
    ) -> Option<Acerto> {
        let d = direcao.normalize_or_zero();
        if d == Vec3::ZERO || alcance <= 0.0 {
            return None;
        }
        let mut melhor: Option<Acerto> = None;
        for (id, c) in self.feriveis(w) {
            if id == quem || ignorar.contains(&id) {
                continue;
            }
            if let Some(t) = c.raio_acerta(origem, d, alcance, folga)
                && melhor.as_ref().is_none_or(|m| t < m.distancia)
            {
                let ponto = origem + d * t;
                melhor = Some(Acerto {
                    normal: (ponto - c.mais_perto(ponto)).normalize_or(-d),
                    entidade: Some(id),
                    corpo: None,
                    material: String::new(),
                    particula: None,
                    ponto,
                    distancia: t,
                });
            }
        }
        // o cenário só vence se estiver claramente antes: o colisor do próprio alvo coincide com
        // a cápsula dele
        let ate = melhor.as_ref().map_or(alcance, |m| m.distancia - FOLGA);
        if let Some(h) = w
            .sim
            .raycast_ignoring(origem, d, ate, corpo_de(w, quem))
            .filter(|h| !self.toca_colisor_de(w, h.point, quem, ignorar))
        {
            melhor = Some(Acerto {
                entidade: None,
                corpo: None,
                material: match h.target {
                    RayTarget::Particle(j) => w.sim.particles.material.get(j as usize).copied(),
                    RayTarget::Collider(c) => w.sim.colliders.get(c).map(|c| c.material),
                }
                .map(|m| w.materiais.name(m).to_string())
                .unwrap_or_default(),
                particula: match h.target {
                    RayTarget::Particle(j) => Some(j),
                    RayTarget::Collider(_) => None,
                },
                ponto: h.point,
                normal: h.normal,
                distancia: h.t,
            });
        }
        // corpo no chão não barra ninguém, mas o tiro ainda o acerta (marca, som)
        let ate = melhor.as_ref().map_or(alcance, |m| m.distancia);
        if let Some((t, id, centro)) = self.morto_no_caminho(w, origem, d, ate) {
            let ponto = origem + d * t;
            melhor = Some(Acerto {
                entidade: None,
                corpo: Some(id),
                material: "carne".into(),
                particula: None,
                ponto,
                normal: (ponto - centro).normalize_or(-d),
                distancia: t,
            });
        }
        // corpos que se movem só existem no mundo rígido; ele vence quando está claramente antes
        let ate = melhor.as_ref().map_or(alcance, |m| m.distancia - FOLGA);
        let fora: Vec<&str> = std::iter::once(quem)
            .chain(ignorar.iter().map(String::as_str))
            .filter(|x| !x.is_empty())
            .collect();
        let rigido = if folga > 0.0 {
            w.varredura(origem, d, ate, folga, &fora)
        } else {
            w.raio(origem, d, ate, &fora)
        };
        if let Some(h) = rigido {
            let feriu = self.ferivel(w, &h.entidade);
            let corpo = (!feriu && !h.entidade.is_empty()).then(|| h.entidade.clone());
            melhor = Some(Acerto {
                entidade: feriu.then_some(h.entidade),
                corpo,
                material: h.material,
                particula: None,
                ponto: h.ponto,
                normal: h.normal,
                distancia: h.distancia,
            });
        }
        melhor
    }

    /// Primeiro morto estendido no chão que o raio atinge: distância, id e centro da parte atingida.
    fn morto_no_caminho(
        &self,
        w: &World<GameRules>,
        origem: Vec3,
        d: Vec3,
        alcance: f32,
    ) -> Option<(f32, String, Vec3)> {
        const RAIO: f32 = 0.24;
        let mut melhor: Option<(f32, String, Vec3)> = None;
        for (id, l) in &self.jog.lutas {
            let Some(e) = w.entity(id).filter(|_| l.deitado) else {
                continue;
            };
            let altura = self.combatente(w, id).map_or(1.75, |c| c.altura);
            // o quadril cai onde ele estava; a queda escolhida diz para que lado ficou estendido
            let de_lado = w
                .clipe_atual(id)
                .is_some_and(|c| matches!(c, "morrer_direita" | "morrer_esquerda"));
            let ao_longo_de = if de_lado { Vec3::X } else { Vec3::Z };
            let eixo = e.transform.rotation * ao_longo_de * altura * 0.5;
            for k in -2_i32..=2 {
                let c = e.transform.translation + Vec3::Y * 0.18 + eixo * (k as f32 * 0.5);
                let m = c - origem;
                let ao_longo = m.dot(d);
                let fora = m.length_squared() - ao_longo * ao_longo;
                if ao_longo <= 0.0 || fora > RAIO * RAIO {
                    continue;
                }
                let t = ao_longo - (RAIO * RAIO - fora).sqrt();
                if t > 0.0 && t < alcance && melhor.as_ref().is_none_or(|b| t < b.0) {
                    melhor = Some((t, id.clone(), c));
                }
            }
        }
        melhor
    }

    /// A entidade está viva e pode ser ferida.
    pub(crate) fn ferivel(&self, w: &World<GameRules>, id: &str) -> bool {
        w.entity(id).is_some_and(|e| {
            e.vivo
                && (self.combatente(w, id).is_some()
                    || e.props.get("vida").and_then(Value::as_f64).is_some())
        })
    }

    /// O ponto está na superfície do corpo de `quem` (ou de um ignorado).
    fn toca_colisor_de(
        &self,
        w: &World<GameRules>,
        p: Vec3,
        quem: &str,
        ignorar: &std::collections::BTreeSet<String>,
    ) -> bool {
        std::iter::once(quem)
            .chain(ignorar.iter().map(String::as_str))
            .filter(|id| !id.is_empty())
            .any(|id| {
                capsula(w, id, self.combatente(w, id)).is_some_and(|c| c.distancia(p) <= FOLGA)
            })
    }

    /// Nada do cenário entre dois pontos (ignora os corpos das duas entidades).
    pub(crate) fn linha_livre(
        &self,
        w: &World<GameRules>,
        de: Vec3,
        ate: Vec3,
        a: &str,
        b: &str,
    ) -> bool {
        let delta = ate - de;
        let dist = delta.length();
        if dist < 0.05 {
            return true;
        }
        let fora: Vec<&str> = [a, b].into_iter().filter(|x| !x.is_empty()).collect();
        // outro personagem no meio não tapa a visão; caixote e porta tapam
        if w.raio(de, delta / dist, dist - FOLGA, &fora)
            .is_some_and(|h| !h.entidade.is_empty() && !w.e_personagem(&h.entidade))
        {
            return false;
        }
        let Some(h) = w
            .sim
            .raycast_ignoring(de, delta / dist, dist - FOLGA, corpo_de(w, a))
        else {
            return true;
        };
        if let RayTarget::Particle(j) = h.target {
            let cb = corpo_de(w, b);
            if cb.is_some() && w.sim.particles.body[j as usize] == cb {
                return true;
            }
        }
        [a, b].iter().any(|id| {
            !id.is_empty()
                && capsula(w, id, self.combatente(w, id))
                    .is_some_and(|c| c.distancia(h.point) <= FOLGA)
        })
    }

    /// Para onde a entidade olha (unitário): o último `olhar`, ou a rotação dela.
    pub(crate) fn olhar_de(&self, w: &World<GameRules>, id: &str) -> Vec3 {
        if let Some(d) = self.jog.olhares.get(id) {
            return *d;
        }
        if w.scene.dim == Dim::D2 {
            return Vec3::X;
        }
        // modelos têm a frente em -Z; marcadores seguem a convenção de olhar da navegação (+Z)
        let frente = if movida_pelo_rigido(w, id) {
            Vec3::NEG_Z
        } else {
            Vec3::Z
        };
        w.entity(id).map_or(frente, |e| {
            (e.transform.rotation * frente).normalize_or(frente)
        })
    }

    /// Soma velocidade a uma entidade: no corpo rígido, nas partículas soltas dela ou, sem nenhum
    /// dos dois, no empurrão que o jogo aplica com colisão até parar.
    pub(crate) fn empurrar(&mut self, w: &mut World<GameRules>, id: &str, v: Vec3) {
        if v.length_squared() < 1e-6 || !v.is_finite() {
            return;
        }
        if let Some(atual) = w.velocidade(id) {
            // corpo parado (parede, estátua) recusa, e fica onde está
            w.definir_velocidade(id, atual + v);
            return;
        }
        let soltas: Vec<u32> = w
            .entity_particles(id)
            .into_iter()
            .filter(|&i| w.sim.particles.is_alive(i) && w.sim.particles.inv_mass[i as usize] > 0.0)
            .collect();
        // um objeto montado (prefab): quem anda são as peças com corpo rígido
        let mut pecas = w.entity(id).map_or_else(Vec::new, |e| e.filhos.clone());
        pecas.retain(|p| w.movida_pela_fisica(p));
        if soltas.is_empty() && !pecas.is_empty() {
            for p in pecas {
                let atual = w.velocidade(&p).unwrap_or_default();
                w.definir_velocidade(&p, atual + v);
            }
            return;
        }
        if soltas.is_empty() {
            if w.entities.contains_key(id) {
                *self
                    .jog
                    .empurroes
                    .entry(id.to_string())
                    .or_insert(Vec3::ZERO) += v;
            }
            return;
        }
        for i in soltas {
            w.sim.wake(i);
            w.sim.particles.vel[i as usize] += v;
        }
    }

    /// Aplica e amortece os empurrões das entidades sem partículas.
    pub(crate) fn aplicar_empurroes(&mut self, w: &mut World<GameRules>) {
        if self.jog.empurroes.is_empty() {
            return;
        }
        let dt = w.sim.config.dt;
        let resta = (-6.0 * dt).exp();
        for (id, v) in std::mem::take(&mut self.jog.empurroes) {
            if !w.entities.contains_key(&id) {
                continue;
            }
            let plano = Vec3::new(v.x, 0.0, v.z);
            self.deslocar(w, &id, plano * dt);
            let novo = plano * resta;
            if novo.length() > 0.2 {
                self.jog.empurroes.insert(id, novo);
            }
        }
    }

    /// Move uma entidade sem corpo próprio parando no que encontra e deslizando pela superfície
    /// (nunca atravessa parede). Devolve quanto andou.
    pub(crate) fn deslocar(&mut self, w: &mut World<GameRules>, id: &str, delta: Vec3) -> Vec3 {
        let Some(e) = w.entity(id) else {
            return Vec3::ZERO;
        };
        let mut t = e.transform;
        let corpo = e.corpo;
        let proprios = e.colisores.clone();
        let c = capsula(w, id, self.combatente(w, id)).unwrap_or(Capsula {
            pes: t.translation,
            altura: 1.0,
            raio: 0.3,
        });
        let mut resto = delta;
        let mut andou = Vec3::ZERO;
        for _ in 0..3 {
            let d = resto.length();
            if d < 1e-6 {
                break;
            }
            let dir = resto / d;
            let mut livre = d;
            let mut normal = None;
            // três alturas: canela (acima de degrau baixo), meio e cabeça
            for f in [0.25, 0.5, 0.9] {
                let o = c.pes + andou + Vec3::Y * (c.altura * f);
                if let Some(h) = w.sim.raycast_ignoring(o, dir, d + c.raio, corpo) {
                    let proprio = match h.target {
                        RayTarget::Collider(k) => {
                            w.sim.colliders.get(k).is_some_and(|x| proprios.contains(x))
                        }
                        RayTarget::Particle(_) => false,
                    };
                    let folga = (h.t - c.raio).max(0.0);
                    if !proprio && h.normal.dot(dir) < 0.0 && folga < livre {
                        livre = folga;
                        normal = Some(h.normal);
                    }
                }
            }
            andou += dir * livre;
            let Some(n) = normal else {
                break;
            };
            let sobra = resto - dir * livre;
            let n = if delta.y == 0.0 {
                Vec3::new(n.x, 0.0, n.z).normalize_or_zero()
            } else {
                n
            };
            resto = sobra - n * sobra.dot(n).min(0.0);
        }
        if andou != Vec3::ZERO {
            t.translation += andou;
            if w.scene.dim == Dim::D2 {
                t.translation.z = w.scene.sim.plane_z;
            }
            if let Err(err) = w.move_entity(id, t) {
                self.erro(w, "movimento", format!("'{id}': {err}"));
                return Vec3::ZERO;
            }
            self.cache_regioes.borrow_mut().clear();
        }
        andou
    }

    /// Direção sorteada num cone (meio ângulo em graus) em volta de `d`.
    pub(crate) fn dispersar(&mut self, d: Vec3, graus: f32, d2: bool) -> Vec3 {
        if graus <= 0.0 {
            return d;
        }
        let ang = graus.to_radians() * self.estado.rng.next_f32().sqrt();
        let giro = self.estado.rng.next_f32() * std::f32::consts::TAU;
        if d2 {
            let s = if giro < std::f32::consts::PI {
                ang
            } else {
                -ang
            };
            return (glam::Quat::from_rotation_z(s) * d).normalize_or(d);
        }
        let u = d.any_orthonormal_vector();
        let v = d.cross(u);
        (d * ang.cos() + (u * giro.cos() + v * giro.sin()) * ang.sin()).normalize_or(d)
    }
}
