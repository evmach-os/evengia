//! Corpos articulados: a pele vai uma vez para a GPU e cada quadro leva só uma pose por osso.

use super::{Ctx, Oficina, Saida, chave_texto, fnv};
use crate::scene::{
    Finish, Juntas, MaterialState, Pose, VisualMaterial, VisualMesh, VisualMeshKind, VisualVertex,
};
use bodies::{SkinFinish, SkinOptions};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use world::quadro::CorpoQuadro;

#[derive(Default)]
struct Pele {
    chave: u64,
    malha: Option<Arc<VisualMesh>>,
}

#[derive(Default)]
pub(super) struct Corpos {
    peles: BTreeMap<String, Pele>,
    oficina: Oficina<Option<Arc<VisualMesh>>>,
}

fn acabamento(f: SkinFinish) -> (Finish, f32) {
    match f {
        SkinFinish::Pele => (Finish::Pele, 0.5),
        SkinFinish::Cabelo => (Finish::Cabelo, 0.45),
        SkinFinish::Roupa => (Finish::Tecido, 0.92),
        SkinFinish::Calcado => (Finish::Couro, 0.42),
        SkinFinish::Olho => (Finish::Liso, 0.12),
        SkinFinish::Pelagem => (Finish::Pelagem, 0.85),
    }
}

/// Pele no espaço do corpo, com a escala do nascimento e os pesos dos ossos.
fn montar(c: &CorpoQuadro) -> Option<Arc<VisualMesh>> {
    let m = bodies::skin_for_def(&c.def, &SkinOptions::default());
    if m.positions.is_empty() {
        return None;
    }
    let escala = c.instancia.spawn.scale;
    let ossos = c.instancia.bones.len();
    let vertices = (0..m.positions.len())
        .map(|k| {
            let (fin, roughness) = acabamento(m.finishes[k]);
            let [r, g, b] = m.colors[k];
            VisualVertex::new(
                m.positions[k] * escala,
                m.normals[k],
                m.positions[k],
                [r, g, b, 1.0],
                fin,
                &VisualMaterial {
                    roughness,
                    ..VisualMaterial::default()
                },
                &MaterialState::default(),
            )
        })
        .collect();
    let juntas = m
        .weights
        .iter()
        .map(|w| {
            let mut pesos = w.weights;
            let mut quais = w.bones;
            for k in 0..4 {
                if quais[k] as usize >= ossos {
                    (quais[k], pesos[k]) = (0, 0.0);
                }
            }
            Juntas::novas(quais, pesos)
        })
        .collect();
    Some(Arc::new(VisualMesh::nova(
        VisualMeshKind::Corpo,
        vertices,
        juntas,
        m.triangles.into_flattened(),
    )))
}

impl Corpos {
    /// (faltam, prontas).
    pub(super) fn pendentes(&self) -> (usize, usize) {
        (self.oficina.em_andamento(), self.oficina.feitas())
    }

    fn guardar(&mut self, esperar: bool) {
        for (k, sig, m) in self.oficina.colher(esperar) {
            if let Some(p) = self
                .peles
                .iter_mut()
                .find(|(id, _)| chave_texto(id) == k)
                .map(|(_, p)| p)
            {
                p.chave = sig;
                p.malha = m;
            }
        }
    }

    pub(super) fn extrair(&mut self, c: &Ctx<'_>, s: &mut Saida<'_>) {
        self.guardar(false);
        let mut vivos = BTreeSet::new();
        for e in &c.q.entidades.lista {
            let Some(a) = &e.articulado else {
                continue;
            };
            if c.vestidos.contains(&e.id) {
                continue;
            }
            vivos.insert(e.id.clone());
            let inst = &a.instancia;
            let mut chave = 0x5e1e_0000_0000_0001u64;
            fnv(&mut chave, u64::from(inst.id.0));
            fnv(&mut chave, inst.particles.len() as u64);
            fnv(&mut chave, inst.bones.len() as u64);
            let p = self.peles.entry(e.id.clone()).or_default();
            if p.chave != chave {
                let copia = a.clone();
                self.oficina
                    .pedir(chave_texto(&e.id), chave, move || montar(&copia));
            }
        }
        self.peles.retain(|k, _| vivos.contains(k));
        if c.esperar {
            self.guardar(true);
        }
        for e in &c.q.entidades.lista {
            let Some(a) = &e.articulado else {
                continue;
            };
            let inst = &a.instancia;
            if c.vestidos.contains(&e.id) {
                for &i in &inst.particles {
                    s.cobrir(c, i);
                }
                continue;
            }
            let Some(malha) = self.peles.get(&e.id).and_then(|p| p.malha.clone()) else {
                continue;
            };
            if inst.bones.is_empty() || !inst.particles.iter().all(|&i| c.viva(i)) {
                continue;
            }
            let destaque = inst.particles.first().map_or(0.0, |&i| c.destaque(i));
            let ini = s.cena.poses.len();
            for (f, b) in inst.bone_frames_with(|i| c.pos(i)).iter().zip(&inst.bones) {
                let mut p = Pose::rigida(f.rotation, f.centroid - f.rotation * b.rest_centroid);
                p.params[3] = destaque;
                s.cena.poses.push(p);
            }
            // a pele passa um pouco das partículas (cabelo, roupa)
            let limites = c.caixa(&inst.particles, 0.2);
            s.stats.bodies += 1;
            s.stats.skin_vertices += malha.vertices().len();
            s.objeto(malha, ini, 1, limites, destaque > 0.5);
            for &i in &inst.particles {
                s.cobrir(c, i);
            }
        }
    }
}
