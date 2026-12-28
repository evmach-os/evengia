//! Mata por área (gerador `mata`): milhares de árvores de cenário numa entidade só.
//!
//! O plantio ([`generators::mata`]) sai da definição e do chão da cena, sempre igual: a cena e o save guardam só
//! a definição. O desenho lê o plantio do quadro publicado. O corpo do tronco existe só em volta de jogadores,
//! personagens, veículos e corpos que se movem, por quadras de [`QUADRA`] metros.

use crate::Diagnostic;
use crate::build::{self, tronco_de_cenario};
use crate::error::WorldResult;
use crate::scene::{EntityKind, Region, SceneEntity, SceneGame};
use crate::world::{World, WorldExtension};
use generators::mata::{self, Arredores, Chao, Formas, Mata, MataParams};
use glam::{Vec2, Vec3};
use sim_core::{Collider, MaterialId, Sim, StaticCollider, Transform};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Lado da quadra em que os troncos entram e saem da simulação, m. Quem se move tem os troncos da quadra
/// dele e das vizinhas: pelo menos esta distância para cada lado.
pub const QUADRA: f32 = 16.0;

/// De quantos em quantos passos se olha quem mudou de quadra.
const CADA: u64 = 6;

type Quadra = (i32, i32);

fn quadra(p: Vec3) -> Quadra {
    ((p.x / QUADRA).floor() as i32, (p.z / QUADRA).floor() as i32)
}

/// Uma mata plantada.
#[derive(Debug)]
pub struct Plantio {
    /// Entidade de onde ela saiu.
    pub id: String,
    /// Árvores e formas.
    pub mata: Mata,
    /// Tronco de cada forma: ponta de cima, da base na origem, e raio.
    troncos: Vec<(Vec3, f32)>,
    quadras: BTreeMap<Quadra, Vec<u32>>,
}

impl Plantio {
    fn novo(id: &str, mata: Mata, colisor: bool) -> Self {
        let troncos = (mata.formas.iter())
            .map(|p| match tronco_de_cenario(p, &Transform::IDENTITY) {
                // quem passa afasta o arbusto
                _ if p.especie.arbusto() => (Vec3::ZERO, 0.0),
                Ok(Collider::Capsule { b, radius, .. }) if colisor => (b, radius),
                _ => (Vec3::ZERO, 0.0),
            })
            .collect();
        let mut quadras: BTreeMap<Quadra, Vec<u32>> = BTreeMap::new();
        for (k, a) in mata.arvores.iter().enumerate() {
            quadras.entry(quadra(a.pe)).or_default().push(k as u32);
        }
        Self {
            id: id.into(),
            mata,
            troncos,
            quadras,
        }
    }

    /// Corpo do tronco de uma árvore (`None` = sem corpo).
    fn tronco(&self, k: u32) -> Option<Collider> {
        let a = &self.mata.arvores[k as usize];
        let (fim, raio) = self.troncos[usize::from(a.forma)];
        (raio > 0.0).then(|| Collider::Capsule {
            a: a.pe,
            b: a.pe + glam::Quat::from_rotation_y(a.giro) * (fim * a.escala),
            radius: raio * a.escala,
        })
    }

    /// O colisor é o tronco de uma árvore desta mata.
    pub fn e_tronco(&self, c: &Collider) -> bool {
        let Collider::Capsule { a, .. } = c else {
            return false;
        };
        (self.quadras.get(&quadra(*a)).into_iter().flatten())
            .any(|&k| self.mata.arvores[k as usize].pe == *a)
    }
}

/// O colisor é um tronco de alguma das matas.
pub fn e_tronco(matas: &[Arc<Plantio>], c: &Collider) -> bool {
    matas.iter().any(|m| m.e_tronco(c))
}

/// Extensão das matas.
#[derive(Debug, Default)]
pub struct MataExtension {
    /// Definição de que cada plantio saiu.
    defs: Vec<SceneEntity>,
    matas: Arc<Vec<Arc<Plantio>>>,
    /// Quadras com os troncos na simulação (`None` = conferir já).
    quadras: Option<BTreeSet<Quadra>>,
}

fn e_mata(d: &SceneEntity) -> bool {
    matches!(&d.kind, EntityKind::Gerador { tipo, .. } if tipo == build::MATA)
}

impl MataExtension {
    /// Extensão vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// Matas da cena, na ordem dos ids.
    pub fn matas(&self) -> &Arc<Vec<Arc<Plantio>>> {
        &self.matas
    }

    /// Replanta se alguma definição mudou.
    fn conferir<G: SceneGame>(&mut self, w: &mut World<G>) {
        if w.defs.values().filter(|d| e_mata(d)).eq(self.defs.iter()) {
            return;
        }
        let defs: Vec<SceneEntity> = w.defs.values().filter(|d| e_mata(d)).cloned().collect();
        let mut avisos = Vec::new();
        let matas = (defs.iter())
            .filter_map(|d| plantar(w, d, &mut avisos))
            .collect();
        for m in avisos {
            tracing::warn!("mata {m}");
            w.diagnosticos
                .push(Diagnostic::aviso("mundo", (0, 0), "mata", m));
        }
        // os troncos das que saíram ou mudaram
        let velhas = std::mem::replace(&mut self.matas, Arc::new(matas));
        w.sim.colliders.retain(|c| !e_tronco(&velhas, &c.shape));
        self.defs = defs;
        self.quadras = None;
    }

    /// Põe na simulação os troncos perto de quem se move e tira os outros.
    fn troncos<G: SceneGame>(&mut self, w: &mut World<G>) {
        if self.matas.iter().all(|m| m.mata.arvores.is_empty()) {
            return;
        }
        let quer: BTreeSet<Quadra> = (w.quem_se_move().into_iter())
            .map(quadra)
            .flat_map(|(x, z)| {
                (-1..=1).flat_map(move |dz| (-1..=1).map(move |dx| (x + dx, z + dz)))
            })
            .collect();
        if self.quadras.as_ref() == Some(&quer) {
            return;
        }
        let casca: MaterialId = w.materiais.id("casca");
        let querem: Vec<Collider> = (self.matas.iter())
            .flat_map(|m| {
                quer.iter()
                    .filter_map(|q| m.quadras.get(q))
                    .flatten()
                    .map(move |&k| (m, k))
            })
            .filter_map(|(m, k)| m.tronco(k))
            .collect();
        // os que ficam guardam o lugar na lista: quem compara colisores um a um vê só o que mudou
        w.sim
            .colliders
            .retain(|c| !e_tronco(&self.matas, &c.shape) || querem.contains(&c.shape));
        let ja = w.sim.colliders.len();
        for shape in querem {
            if !w.sim.colliders[..ja].iter().any(|c| c.shape == shape) {
                w.sim.colliders.push(StaticCollider {
                    shape,
                    material: casca,
                });
            }
        }
        self.quadras = Some(quer);
    }
}

/// Altura e inclinação do terreno da cena num ponto.
fn chao_em(mapas: &[&Collider], x: f32, z: f32) -> Option<Chao> {
    let mut melhor: Option<Chao> = None;
    for c in mapas {
        let (altura, normal) = match c {
            Collider::Heightfield(h) if h.nz > 1 && h.covers(x, z) => {
                (h.height_at(x, z), h.normal_at(x, z))
            }
            Collider::Plane { normal, offset } => {
                ((offset - normal.x * x - normal.z * z) / normal.y, *normal)
            }
            _ => continue,
        };
        if altura.is_finite() && melhor.is_none_or(|m| m.altura < altura) {
            melhor = Some(Chao {
                altura,
                inclinacao: normal.y.clamp(-1.0, 1.0).acos().to_degrees(),
            });
        }
    }
    melhor
}

fn terrenos(sim: &Sim) -> Vec<&Collider> {
    (sim.colliders.iter().map(|c| &c.shape))
        .filter(|c| match c {
            Collider::Heightfield(_) => true,
            Collider::Plane { normal, .. } => normal.y > 0.5,
            _ => false,
        })
        .collect()
}

/// Acrescenta a forma de uma entidade vista de cima, com `folga` metros em volta.
fn contornar(f: &mut Formas, d: &SceneEntity, folga: f32, alcance: f32) {
    let t = d.transform;
    let plano = |p: Vec3| {
        let q = t.apply(p);
        Vec2::new(q.x, q.z)
    };
    let pe = plano(Vec3::ZERO);
    match &d.kind {
        EntityKind::PinturaMaterial { regiao, .. } => match regiao {
            Region::Poligono { pontos, .. } => {
                let c: Vec<Vec2> = (pontos.iter())
                    .map(|p| plano(Vec3::new(p.x, 0.0, p.y)))
                    .collect();
                f.area(&c, folga, alcance);
            }
            _ => f.linha(&[pe], |_| folga, alcance),
        },
        EntityKind::Gerador { tipo, params } if tipo == "agua" => {
            let lista = |k: &str| -> Vec<Vec2> {
                (params.get(k).and_then(crate::Value::as_list))
                    .map(|l| {
                        l.iter()
                            .filter_map(crate::Value::as_vec3)
                            .map(plano)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            match params.get_str("tipo", "lago") {
                "lago" => f.area(&lista("contorno"), folga, alcance),
                "rio" => {
                    let larguras: Vec<f32> =
                        (params.get("larguras").and_then(crate::Value::as_list))
                            .map(|l| l.iter().filter_map(crate::Value::as_f32).collect())
                            .unwrap_or_default();
                    let meia = |k: usize| {
                        let l = larguras.get(k).or(larguras.last()).copied();
                        l.unwrap_or(2.0) * 0.5 + folga
                    };
                    f.linha(&lista("pontos"), meia, alcance);
                }
                _ => f.linha(&[pe], |_| folga, alcance),
            }
        }
        _ => f.linha(&[pe], |_| folga, alcance),
    }
}

/// Planta a mata de uma definição. Os avisos vão para `avisos`.
fn plantar<G: SceneGame>(
    w: &World<G>,
    d: &SceneEntity,
    avisos: &mut Vec<String>,
) -> Option<Arc<Plantio>> {
    let EntityKind::Gerador { params, .. } = &d.kind else {
        return None;
    };
    let p: MataParams = match params.deserialize_into() {
        Ok(p) => p,
        Err(e) => {
            avisos.push(format!("'{}': {e}", d.id));
            return None;
        }
    };
    let mut v = Arredores::default();
    for e in &p.evitar {
        let antes = v.evita.quantas();
        for x in w.defs.values().filter(|x| x.tags.contains(&e.tag)) {
            contornar(&mut v.evita, x, e.folga, 0.0);
        }
        if v.evita.quantas() == antes {
            avisos.push(format!(
                "'{}': nenhuma entidade com a etiqueta '{}' para contornar",
                d.id, e.tag
            ));
        }
    }
    for x in w.defs.values() {
        if matches!(&x.kind, EntityKind::Gerador { tipo, .. } if tipo == "agua") {
            contornar(&mut v.agua, x, 0.0, Arredores::ALCANCE_DA_AGUA);
        }
    }
    let mapas = terrenos(&w.sim);
    let chao = |x, z| chao_em(&mapas, x, z);
    match mata::plantar(&p, d.transform.translation, chao, &v) {
        Ok(m) => {
            tracing::info!(
                "mata '{}': {} árvores em {} formas",
                d.id,
                m.arvores.len(),
                m.formas.len()
            );
            Some(Arc::new(Plantio::novo(&d.id, m, p.colisor)))
        }
        Err(e) => {
            avisos.push(format!("'{}': {e}", d.id));
            None
        }
    }
}

impl<G: SceneGame> WorldExtension<G> for MataExtension {
    fn name(&self) -> &str {
        "mata"
    }

    fn on_build(&mut self, w: &mut World<G>) -> WorldResult<()> {
        self.conferir(w);
        self.troncos(w);
        Ok(())
    }

    fn on_restore(&mut self, w: &mut World<G>) {
        self.conferir(w);
        self.quadras = None;
        self.troncos(w);
    }

    fn before_step(&mut self, w: &mut World<G>) {
        if w.sim.step_index.is_multiple_of(CADA) {
            self.conferir(w);
            self.troncos(w);
        }
    }
}
