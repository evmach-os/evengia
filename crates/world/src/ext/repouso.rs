//! Repouso de plantas e estruturas presas ao chão.
//!
//! Uma árvore que ninguém toca só balança. Aqui ela dorme na pose em que está, mesmo com as pontas
//! tremendo, e deixa de custar no solver; quem desenha soma o balanço do vento por cima da pose parada
//! ([`Balanco`]). Ao toque, calor, corte, enchente ou vento forte ela acorda inteira, na mesma pose, e
//! volta a repousar quando se aquieta.
//!
//! Entra quem tem forma própria e está preso ao chão por partículas fixas. Corpos articulados, material
//! solto e o que está caindo ficam de fora. A decisão só usa o estado da simulação, nunca o relógio.

use crate::ext::hash_bytes;
use crate::scene::{EntityKind, SceneEntity, SceneGame};
use crate::world::{World, WorldExtension};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sim_core::solver::params::AIR_DRAG_CD as ARRASTO;
use sim_core::sono::CALOR_SEM_SONO;
use sim_core::{Aabb, BodyId, ForceField, ParticleFlags as F, Phase, Sim};
use std::collections::BTreeMap;

/// Nome da extensão.
pub const NAME: &str = "repouso";

/// Passos entre duas conferências da mesma entidade.
const PERIODO: u64 = 8;
/// Tempo calma até repousar, s.
const CALMA_S: f32 = 1.5;
/// Tempo sem repousar depois de acordar, s: quem é tocado sem parar não fica trocando de estado.
const ACORDADA_S: f32 = 3.0;
/// Balanço: velocidade até a qual o tremor das pontas é só balanço, m/s.
const BALANCO_MS: f32 = 0.6;
/// Fração das partículas que pode passar de [`BALANCO_MS`].
const PONTAS: f32 = 0.1;
/// Quanto o centro pode andar por segundo, m: mais que isto está tombando ou escorregando. A rajada empurra a
/// copa inteira alguns centímetros para o lado e a solta; para baixo, só o que cai.
const DERIVA_MS: f32 = 0.08;
const DESCIDA_MS: f32 = 0.02;
/// Vento que verga de verdade, m/s: volta a ser simulado.
pub const VENTO_FORTE_MS: f32 = 9.0;
/// Solta do chão, acorda com o vento que empurra alguma parte dela com esta fração do peso: a lona, sim; a pedra, não.
const VENTO_LEVA: f32 = 0.2;
/// Alcance do calor de uma partícula em chamas, m.
const FOGO_M: f32 = 1.5;
/// Partículas de líquido junto do pé que contam como enchente, por partícula fixa.
const ENCHENTE: usize = 2;
/// Planta com o centro de massa abaixo desta fração da altura que ele já teve está caída ou cortada, e não balança.
/// Contar ligações não serve: a árvore perde folhas e gravetos à toa.
const CAIDA: f32 = 0.6;
/// Subida e descida do balanço desenhado, s.
const SOBE_S: f64 = 1.0;
const DESCE_S: f64 = 0.3;

/// Balanço a desenhar por cima da pose de uma entidade.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Balanco {
    /// 0 = a pose é a da simulação; 1 = balanço inteiro.
    pub peso: f32,
    /// Vento no lugar dela, m/s, arredondado a 0,25.
    pub vento: Vec3,
    /// Ponto preso ao chão, sem deslocamento.
    pub pe: Vec3,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Planta {
    /// Corpo de que este estado fala: refeita, a entidade começa de novo.
    corpo: BodyId,
    repousa: bool,
    /// Instante da última troca, s.
    troca_s: f64,
    /// Peso do balanço no instante da troca.
    peso: f32,
    /// Desde quando está calma, s (negativo = não está).
    calma_s: f64,
    /// Centro na última conferência, e quando.
    centro: Vec3,
    centro_s: f64,
    pe: Vec3,
    vento: Vec3,
    /// Balança ao vento: planta inteira. Casa, muro e planta caída repousam parados.
    balanca: bool,
    /// Maior altura do centro de massa sobre o pé, m.
    alto: f32,
    /// O que impediu o repouso na última conferência (só para mostrar).
    #[serde(skip)]
    motivo: String,
}

impl Planta {
    fn peso_em(&self, agora: f64) -> f32 {
        if !self.balanca {
            return 0.0;
        }
        let t = (agora - self.troca_s).max(0.0);
        let p = if self.repousa {
            f64::from(self.peso) + t / SOBE_S
        } else {
            f64::from(self.peso) - t / DESCE_S
        };
        p.clamp(0.0, 1.0) as f32
    }

    fn trocar(&mut self, repousa: bool, agora: f64) {
        self.peso = self.peso_em(agora);
        self.repousa = repousa;
        self.troca_s = agora;
        self.calma_s = -1.0;
    }
}

/// Extensão do repouso.
#[derive(Debug, Default)]
pub struct RepousoExtension {
    plantas: BTreeMap<String, Planta>,
}

/// Vento num ponto, com as rajadas regionais.
fn vento_em(sim: &Sim, p: Vec3) -> Vec3 {
    sim.force_fields
        .iter()
        .fold(sim.config.wind, |w, f| match f {
            ForceField::Wind { region, velocity } if region.contains(p) => w + *velocity,
            _ => w,
        })
}

/// O vento forte empurra alguma partícula móvel do corpo com mais de [`VENTO_LEVA`] do peso dela (a mesma conta de
/// arrasto do solver).
fn vento_leva(sim: &Sim, ids: &[u32], corpo: BodyId, centro: Vec3) -> bool {
    let v2 = vento_em(sim, centro).length_squared();
    if v2 <= VENTO_FORTE_MS * VENTO_FORTE_MS {
        return false;
    }
    let p = &sim.particles;
    let por_area = 0.5 * sim.config.air_density * ARRASTO * std::f32::consts::PI * v2;
    ids.iter().map(|&i| i as usize).any(|k| {
        p.is_alive(k as u32)
            && p.body[k] == corpo
            && por_area * p.radius[k] * p.radius[k] * p.inv_mass[k]
                > VENTO_LEVA * sim.config.gravity.length()
    })
}

/// A entidade é planta: balança ao vento.
pub(crate) fn balanca(e: &SceneEntity) -> bool {
    use crate::build::{ARVORE_CENARIO, MATA};
    let EntityKind::Gerador { tipo, .. } = &e.kind else {
        return false;
    };
    ["arvore", ARVORE_CENARIO, MATA].contains(&tipo.as_str())
}

/// Balanço de uma planta que não está no `Sim` (longe): inteiro, em volta da origem dela.
pub(crate) fn balanco_longe(sim: &Sim, pe: Vec3) -> Balanco {
    Balanco {
        peso: 1.0,
        vento: arredondar(vento_em(sim, pe)),
        pe,
    }
}

fn arredondar(v: Vec3) -> Vec3 {
    (v * 4.0).round() / 4.0
}

/// O que há no mundo que pode atingir uma planta sem encostar nela.
struct Perigos {
    fogo: Vec<Vec3>,
    liquido: Vec<Vec3>,
}

impl Perigos {
    fn de(sim: &Sim) -> Self {
        let p = &sim.particles;
        let mut s = Self {
            fogo: Vec::new(),
            liquido: Vec::new(),
        };
        for i in p.alive() {
            let k = i as usize;
            if p.flags[k].contains(F::BURNING) {
                s.fogo.push(p.pos[k]);
            } else if p.phase[k] == Phase::Liquid {
                s.liquido.push(p.pos[k]);
            }
        }
        s
    }

    fn perto(&self, caixa: &Aabb, pe: Vec3, fixas: usize) -> bool {
        let folga = Vec3::splat(FOGO_M);
        let quente = Aabb::new(caixa.min - folga, caixa.max + folga);
        self.fogo.iter().any(|x| quente.contains(*x))
            || self
                .liquido
                .iter()
                .filter(|x| {
                    let d = **x - pe;
                    (0.1..1.5).contains(&d.y) && Vec3::new(d.x, 0.0, d.z).length() < 0.8
                })
                .count()
                > ENCHENTE * fixas.max(8)
    }
}

/// O que se vê de uma planta num instante.
struct Vista {
    caixa: Aabb,
    centro: Vec3,
    /// Altura do centro de massa: folha que caiu quase não pesa.
    massa_y: f32,
    pe: Vec3,
    fixas: usize,
    livres: usize,
    /// Partículas mais rápidas que o balanço.
    rapidas: usize,
    /// Queimando ou longe da temperatura do ar.
    quente: bool,
    dormindo: usize,
}

fn ver(sim: &Sim, ids: &[u32], corpo: BodyId) -> Vista {
    let p = &sim.particles;
    let amb = sim.config.ambient_temperature;
    let mut v = Vista {
        caixa: Aabb::EMPTY,
        centro: Vec3::ZERO,
        massa_y: 0.0,
        pe: Vec3::ZERO,
        fixas: 0,
        livres: 0,
        rapidas: 0,
        quente: false,
        dormindo: 0,
    };
    let mut massa = 0.0;
    for &i in ids {
        let k = i as usize;
        if !p.is_alive(i) || p.body[k] != corpo {
            continue;
        }
        let f = p.flags[k];
        v.caixa.grow(p.pos[k]);
        v.quente |= f.contains(F::BURNING) || (p.temperature[k] - amb).abs() >= CALOR_SEM_SONO;
        if f.contains(F::FIXED) || p.inv_mass[k] <= 0.0 {
            v.fixas += 1;
            v.pe += p.pos[k];
            continue;
        }
        v.livres += 1;
        v.centro += p.pos[k];
        let m = 1.0 / p.inv_mass[k];
        massa += m;
        v.massa_y += m * p.pos[k].y;
        v.rapidas += usize::from(p.vel[k].length() > BALANCO_MS);
        v.dormindo += usize::from(f.contains(F::SLEEPING));
    }
    if v.fixas > 0 {
        v.pe /= v.fixas as f32;
    }
    if v.livres > 0 {
        v.centro /= v.livres as f32;
        v.massa_y /= massa;
    }
    v
}

impl RepousoExtension {
    /// Extensão vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// Balanço a desenhar numa entidade (`None` = não é planta nem estrutura acompanhada).
    pub fn balanco(&self, id: &str, agora_s: f64) -> Option<Balanco> {
        let p = self.plantas.get(id)?;
        Some(Balanco {
            peso: p.peso_em(agora_s),
            vento: p.vento,
            pe: p.pe,
        })
    }

    /// Entidades acompanhadas: se repousam e, se não, o que impede.
    pub fn situacao(&self) -> impl Iterator<Item = (&str, bool, &str)> {
        self.plantas
            .iter()
            .map(|(id, p)| (id.as_str(), p.repousa, p.motivo.as_str()))
    }

    /// Entidades repousando agora.
    pub fn repousando(&self) -> impl Iterator<Item = &str> {
        self.plantas
            .iter()
            .filter(|(_, p)| p.repousa)
            .map(|(id, _)| id.as_str())
    }

    /// Quem pode repousar: objeto com forma, vivo, com partículas próprias no `Sim`.
    fn candidata<G: SceneGame>(world: &World<G>, id: &str) -> bool {
        let Some(e) = world.entities.get(id) else {
            return false;
        };
        e.vivo
            && e.corpo.is_some()
            && !e.particulas.is_empty()
            && world.defs.get(id).is_some_and(|d| {
                matches!(
                    d.kind,
                    EntityKind::Gerador { .. } | EntityKind::Asset { .. } | EntityKind::Sdf { .. }
                )
            })
    }
}

/// Põe `ids` para dormir na pose em que estão.
fn repousar(sim: &mut Sim, ids: &[u32], corpo: BodyId) {
    for &i in ids {
        let k = i as usize;
        if sim.particles.is_alive(i)
            && sim.particles.body[k] == corpo
            && sim.particles.inv_mass[k] > 0.0
        {
            sim.sleep(i);
            sim.particles.prev[k] = sim.particles.pos[k];
        }
    }
}

impl<G: SceneGame> WorldExtension<G> for RepousoExtension {
    fn name(&self) -> &str {
        NAME
    }

    /// Antes do passo: a rajada que chega acorda quem repousa no mesmo instante, e não na próxima conferência.
    fn antes_da_fisica(&mut self, world: &mut World<G>) {
        let agora = world.sim.time;
        for (id, planta) in self.plantas.iter_mut().filter(|(_, p)| p.repousa) {
            if vento_em(&world.sim, planta.centro).length() > VENTO_FORTE_MS
                && let Some(e) = world.entities.get(id)
            {
                planta.trocar(false, agora);
                world.sim.acordar_particulas(&e.particulas);
            }
        }
    }

    /// Logo depois do passo: quem foi tocado em qualquer ponto acorda inteiro, antes de o quadro sair.
    fn depois_da_fisica(&mut self, world: &mut World<G>) {
        let agora = world.sim.time;
        for (id, planta) in self.plantas.iter_mut().filter(|(_, p)| p.repousa) {
            let Some(e) = world.entities.get(id) else {
                continue;
            };
            let p = &world.sim.particles;
            let tocada = e.particulas.iter().any(|&i| {
                let k = i as usize;
                p.is_alive(i)
                    && p.body[k] == planta.corpo
                    && p.inv_mass[k] > 0.0
                    && !p.flags[k].contains(F::SLEEPING)
            });
            if tocada {
                planta.trocar(false, agora);
                world.sim.acordar_particulas(&e.particulas);
            }
        }
    }

    fn on_step(&mut self, world: &mut World<G>) {
        let agora = world.sim.time;
        let passo = world.sim.step_index;
        self.plantas.retain(|id, p| {
            world
                .entities
                .get(id)
                .is_some_and(|e| e.corpo == p.corpo && !e.particulas.is_empty())
        });
        let mut perigos: Option<Perigos> = None;
        let ids: Vec<String> = world
            .entities
            .keys()
            .enumerate()
            // cada uma num passo diferente
            .filter(|(k, _)| (passo + *k as u64).is_multiple_of(PERIODO))
            .map(|(_, id)| id.clone())
            .collect();
        for id in ids {
            if !Self::candidata(world, &id) {
                continue;
            }
            let e = &world.entities[&id];
            let (corpo, particulas) = (e.corpo, e.particulas.clone());
            let v = ver(&world.sim, &particulas, corpo);
            // só quem está preso ao chão; o resto o sono comum resolve
            if v.fixas == 0 || v.livres == 0 {
                self.plantas.remove(&id);
                if v.dormindo > 0 && vento_leva(&world.sim, &particulas, corpo, v.centro) {
                    world.sim.acordar_particulas(&particulas);
                }
                continue;
            }
            let nova = !self.plantas.contains_key(&id);
            let balanca = world.defs.get(&id).is_some_and(balanca);
            let planta = self.plantas.entry(id.clone()).or_default();
            if nova {
                *planta = Planta {
                    corpo,
                    calma_s: -1.0,
                    troca_s: agora - f64::from(ACORDADA_S),
                    centro: v.centro,
                    centro_s: agora,
                    balanca,
                    ..Planta::default()
                };
            }
            planta.pe = v.pe;
            let alto = v.massa_y - v.pe.y;
            planta.alto = planta.alto.max(alto);
            if planta.balanca && alto < CAIDA * planta.alto {
                planta.peso = planta.peso_em(agora);
                planta.troca_s = agora;
                planta.balanca = false;
            }
            let vento = vento_em(&world.sim, v.centro);
            if (vento - planta.vento).length() > 0.25 {
                planta.vento = arredondar(vento);
            }
            let p = perigos.get_or_insert_with(|| Perigos::de(&world.sim));
            let perto = p.perto(&v.caixa, v.pe, v.fixas);
            let ameacada = v.quente || vento.length() > VENTO_FORTE_MS || perto;
            if planta.repousa {
                if ameacada {
                    planta.trocar(false, agora);
                    world.sim.acordar_particulas(&particulas);
                }
                continue;
            }
            // a árvore firme mal se mexe na ventania e dormiria: acordada, a rajada ainda pode quebrá-la
            if vento.length() > VENTO_FORTE_MS && v.dormindo > 0 {
                world.sim.acordar_particulas(&particulas);
            }
            let dt = (agora - planta.centro_s).max(1e-6);
            let andou = (v.centro - planta.centro) / dt as f32;
            let deriva = andou.length();
            // o balanço vai e volta: a deriva é medida por pelo menos meio segundo
            let mediu = dt >= 0.5;
            if mediu {
                planta.centro = v.centro;
                planta.centro_s = agora;
            }
            if ameacada
                || v.rapidas as f32 > PONTAS * v.livres as f32
                || (mediu && (deriva > DERIVA_MS || -andou.y > DESCIDA_MS))
            {
                planta.calma_s = -1.0;
                planta.motivo = format!(
                    "quente {}, fogo ou enchente perto {perto}, vento {:.1} m/s, {} de {} rápidas, \
                     centro a {:.3} m/s",
                    v.quente,
                    vento.length(),
                    v.rapidas,
                    v.livres,
                    if mediu { deriva } else { 0.0 }
                );
                continue;
            }
            if planta.calma_s < 0.0 {
                planta.calma_s = agora;
            }
            let calma = agora - planta.calma_s >= f64::from(CALMA_S)
                && agora - planta.troca_s >= f64::from(ACORDADA_S);
            // quem já dorme sozinha também balança no desenho
            let ja_dorme = v.dormindo == v.livres;
            if !ja_dorme && !calma {
                continue;
            }
            // com passo em voo na placa, só a `sim` põe alguém para dormir. Sem isto, umas poucas partículas que tremem
            // na base mantinham a casa inteira acordada
            let dormiu = ja_dorme
                || if world.sim.motor.motor == sim_core::Motor::Cpu {
                    repousar(&mut world.sim, &particulas, corpo);
                    true
                } else {
                    let p = &world.sim.particles;
                    let dela: Vec<u32> = (particulas.iter().copied())
                        .filter(|&i| p.is_alive(i) && p.body[i as usize] == corpo)
                        .collect();
                    world.sim.repousar(&dela).is_some()
                };
            if dormiu && let Some(planta) = self.plantas.get_mut(&id) {
                planta.trocar(true, agora);
            }
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&self.plantas).map_err(|e| e.to_string())
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.plantas = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        Some(hash_bytes(
            &postcard::to_allocvec(&self.plantas).unwrap_or_default(),
        ))
    }
}
