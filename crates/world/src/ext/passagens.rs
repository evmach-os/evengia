//! Pontes que dormem longe do jogador continuam servindo de chão.
//!
//! Uma construção fora das regiões ativas não está no `Sim`: ainda não foi construída, ou está guardada, na memória ou
//! no disco ([`crate::ext::lod`]). Quem anda por conta própria, longe do jogador, cairia no rio onde há uma ponte, e a
//! navegação não a acharia. Aqui fica o lugar de cada partícula dela enquanto dorme, para as duas. Acordada, vale a do
//! `Sim`; cortada ou queimada, vale como ela ficou.
//!
//! É passagem a construção com `montagem` `ponte` e qualquer entidade de partículas com a etiqueta [`TAG`].
//!
//! Nada disto vai no save: tudo sai da definição e do que os níveis de detalhe guardam.

use crate::Value;
use crate::WorldResult;
use crate::scene::{EntityKind, SceneEntity, SceneGame};
use crate::tarefa::Tarefa;
use crate::world::{World, WorldExtension};
use glam::Vec3;
use materials::MaterialRegistry;
use sim_core::{Aabb, BodyId, Collider, MaterialId, ParticleFlags, Phase, Sim};
use sim_lod::PreservedSet;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Nome da extensão.
pub const NAME: &str = "passagens";

/// Etiqueta de uma entidade de partículas por onde se passa: continua servindo de chão quando dorme.
pub const TAG: &str = "passagem";

/// Lado das células em que as partículas são achadas, m.
pub(crate) const CELULA: f32 = 1.0;

/// De quantos em quantos passos se confere se alguma passagem entrou, saiu ou mudou.
const CONFERE: u64 = 30;

/// Raio em volta de uma entidade marcada com a etiqueta, m: a forma dela só se sabe depois de gerada.
const RAIO_MARCADA: f32 = 32.0;

/// Partícula parada que serve de chão.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grao {
    /// Centro.
    pub pos: Vec3,
    /// Raio, m.
    pub raio: f32,
    /// Material.
    pub material: MaterialId,
}

/// Partículas de uma passagem que dorme.
#[derive(Debug, Default)]
pub struct Graos {
    lista: Vec<Grao>,
    celulas: BTreeMap<[i32; 3], Vec<u32>>,
}

impl Graos {
    fn novo(set: &PreservedSet, corpo: Option<BodyId>, materiais: &MaterialRegistry) -> Self {
        let ids: Vec<MaterialId> = set.palette.iter().map(|p| materiais.id(&p.name)).collect();
        let fora = [
            ParticleFlags::NO_COLLIDE,
            ParticleFlags::FLUIDA,
            ParticleFlags::DEAD,
        ];
        let mut g = Self::default();
        for p in &set.particles {
            if corpo.is_some_and(|c| c != p.body)
                || p.phase != Phase::Solid
                || fora.iter().any(|f| p.flags.contains(*f))
            {
                continue;
            }
            let c = (p.pos / CELULA).floor().as_ivec3().to_array();
            g.celulas.entry(c).or_default().push(g.lista.len() as u32);
            g.lista.push(Grao {
                pos: p.pos,
                raio: p.radius,
                material: ids
                    .get(p.material as usize)
                    .copied()
                    .unwrap_or(MaterialId::UNKNOWN),
            });
        }
        g
    }

    /// Todas.
    pub fn lista(&self) -> &[Grao] {
        &self.lista
    }

    pub(crate) fn na_celula(&self, c: [i32; 3]) -> impl Iterator<Item = Grao> + '_ {
        (self.celulas.get(&c).into_iter().flatten()).map(|i| self.lista[*i as usize])
    }
}

/// Onde a passagem está.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Onde {
    /// No `Sim`: não há nada a guardar aqui.
    Acordada,
    /// Ainda não construída.
    PorConstruir,
    /// Fora do `Sim`, com a assinatura do conjunto.
    Guardada(u64),
    /// Em nenhum dos dois: no disco.
    Disco,
}

/// Uma passagem da cena.
#[derive(Debug)]
struct Passagem {
    def: SceneEntity,
    area: Aabb,
    onde: Onde,
    graos: Option<Tarefa<Arc<Graos>>>,
}

fn texto<'a>(p: &'a Value, k: &str) -> &'a str {
    p.get(k).and_then(Value::as_str).unwrap_or("")
}

/// A área de uma passagem vista de cima, com folga. `None` = a entidade não é uma.
fn area(d: &SceneEntity) -> Option<Aabb> {
    let ponte = match &d.kind {
        EntityKind::Gerador { tipo, params } => {
            (matches!(tipo.as_str(), "construcao" | "construção")
                && texto(params, "montagem").eq_ignore_ascii_case("ponte"))
            .then_some(params)
        }
        _ => None,
    };
    let t = &d.transform;
    let raio = match ponte {
        Some(p) => {
            let lado = p.get_f32("comprimento", 8.0) * t.scale.x.abs();
            let outro = p.get_f32("largura", 2.0) * t.scale.z.abs();
            lado.hypot(outro) * 0.5 + 3.0
        }
        None if d.tags.iter().any(|x| x == TAG) => RAIO_MARCADA,
        None => return None,
    };
    Some(Aabb::new(
        t.translation - Vec3::splat(raio),
        t.translation + Vec3::splat(raio),
    ))
}

/// A entidade é uma passagem.
pub(crate) fn e_passagem(d: &SceneEntity) -> bool {
    area(d).is_some()
}

/// Prende ao terreno o que a passagem recém-construída tem enterrado nele: as cabeceiras de uma ponte entram no
/// barranco, e soltas seriam expulsas com força bastante para lançar a ponte inteira.
///
/// Escavar o barranco não as solta, como não solta a fundação de uma casa.
pub(crate) fn fincar(set: &mut PreservedSet, sim: &Sim) {
    for p in &mut set.particles {
        let enterrada = sim.colliders.iter().any(|c| match &c.shape {
            Collider::Heightfield(h) => {
                h.covers(p.pos.x, p.pos.z) && p.pos.y < h.height_at(p.pos.x, p.pos.z)
            }
            _ => false,
        });
        if enterrada {
            p.inv_mass = 0.0;
            p.vel = Vec3::ZERO;
            p.flags.insert(ParticleFlags::FIXED);
        }
    }
}

fn assinatura(s: &PreservedSet) -> u64 {
    let n = s.particles.len();
    let mut b = (n as u64).to_le_bytes().to_vec();
    for k in [0, n / 3, n / 2, n - n.min(1)] {
        if let Some(p) = s.particles.get(k) {
            b.extend(p.pos.to_array().into_iter().flat_map(f32::to_le_bytes));
        }
    }
    super::hash_bytes(&b)
}

/// Extensão das passagens.
#[derive(Default)]
pub struct PassagensExtension {
    itens: BTreeMap<String, Passagem>,
}

impl PassagensExtension {
    /// Extensão vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// Passagens da cena, acordadas ou não: id e área vista de cima.
    pub fn todas(&self) -> impl Iterator<Item = (&String, &Aabb)> {
        self.itens.iter().map(|(id, p)| (id, &p.area))
    }

    /// As que dormem e cuja área passa em `f`. Quem lê o resultado de uma que ainda não foi construída pode ter de
    /// esperar a forma dela.
    pub fn dormindo(&self, f: impl Fn(&Aabb) -> bool) -> Vec<Tarefa<Arc<Graos>>> {
        (self.itens.values())
            .filter(|p| f(&p.area))
            .filter_map(|p| p.graos.clone())
            .collect()
    }

    /// As que dormem ao alcance de alguma das caixas.
    pub(crate) fn perto<'a>(
        &self,
        caixas: impl Iterator<Item = &'a Aabb> + Clone,
    ) -> Vec<Arc<Graos>> {
        let toca = |a: &Aabb| {
            caixas.clone().any(|b| {
                a.min.x <= b.max.x && a.max.x >= b.min.x && a.min.z <= b.max.z && a.max.z >= b.min.z
            })
        };
        (self.dormindo(toca).iter())
            .filter_map(|t| t.esperar().cloned())
            .collect()
    }

    fn conferir<G: SceneGame>(&mut self, w: &World<G>) {
        let agora = || (w.defs.iter()).filter_map(|(id, d)| Some((id, d, area(d)?)));
        if agora()
            .map(|x| (x.0, x.1))
            .eq(self.itens.iter().map(|(id, p)| (id, &p.def)))
        {
            return;
        }
        let mut antes = std::mem::take(&mut self.itens);
        for (id, d, area) in agora() {
            let p = antes
                .remove(id)
                .filter(|p| p.def == *d)
                .unwrap_or_else(|| Passagem {
                    def: d.clone(),
                    area,
                    onde: Onde::Acordada,
                    graos: None,
                });
            self.itens.insert(id.clone(), p);
        }
    }

    fn seguir<G: SceneGame>(&mut self, w: &World<G>) {
        let Some(lod) = w.lod_extension() else {
            return;
        };
        for (id, p) in &mut self.itens {
            let Some(viva) = w.entities.get(id) else {
                (p.onde, p.graos) = (Onde::Acordada, None);
                continue;
            };
            let corpo = viva.corpo;
            let set = || {
                (w.entradas.iter())
                    .find(|e| e.corpos().contains(&corpo))
                    .map(|e| e.conjunto())
                    .or_else(|| lod.guardado(corpo))
            };
            let (onde, set) = if lod.adormecida(id) {
                (Onde::PorConstruir, None)
            } else if !corpo.is_some() {
                (Onde::Acordada, None)
            } else if let Some(s) = set() {
                (Onde::Guardada(assinatura(s)), Some(s))
            } else if no_sim(w, &viva.particulas, corpo) {
                (Onde::Acordada, None)
            } else {
                (Onde::Disco, None)
            };
            if onde == p.onde {
                continue;
            }
            let m = &w.materiais;
            p.graos = match onde {
                Onde::Acordada => None,
                Onde::PorConstruir => {
                    let (gerar, m) = (w.gerador_de_forma(&p.def), m.clone());
                    Some(Tarefa::nova(move || {
                        let set = gerar().and_then(|f| f.corpo).map(|c| c.1);
                        Arc::new(set.map_or_else(Graos::default, |s| Graos::novo(&s, None, &m)))
                    }))
                }
                Onde::Guardada(_) => {
                    set.map(|s| Tarefa::feita(Arc::new(Graos::novo(s, Some(corpo), m))))
                }
                // quem foi da memória para o disco não mudou no caminho
                Onde::Disco if matches!(p.onde, Onde::Guardada(_)) => p.graos.take(),
                Onde::Disco => lod
                    .ler_guardado(corpo, p.def.transform.translation)
                    .map(|s| Tarefa::feita(Arc::new(Graos::novo(&s, Some(corpo), m)))),
            };
            p.onde = onde;
        }
    }
}

/// Alguma partícula da entidade ainda está no `Sim`.
fn no_sim<G: SceneGame>(w: &World<G>, ids: &[u32], corpo: BodyId) -> bool {
    let p = &w.sim.particles;
    ids.iter()
        .any(|&i| p.is_alive(i) && p.body[i as usize] == corpo)
}

impl<G: SceneGame> WorldExtension<G> for PassagensExtension {
    fn name(&self) -> &str {
        NAME
    }

    fn on_build(&mut self, w: &mut World<G>) -> WorldResult<()> {
        self.conferir(w);
        self.seguir(w);
        Ok(())
    }

    fn on_restore(&mut self, w: &mut World<G>) {
        self.conferir(w);
        self.seguir(w);
    }

    fn before_step(&mut self, w: &mut World<G>) {
        if w.sim.step_index.is_multiple_of(CONFERE) {
            self.conferir(w);
        }
        self.seguir(w);
    }

    /// Uma era muda o que está guardado sem passar pelo `Sim`.
    fn on_fast_forward(&mut self, _w: &mut World<G>, _dt_mundo: f64) {
        for p in self.itens.values_mut() {
            (p.onde, p.graos) = (Onde::Acordada, None);
        }
    }
}
