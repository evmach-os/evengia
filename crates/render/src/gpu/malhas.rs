//! Malhas na GPU: buffers por malha, guardados pela revisão, e as listas de desenho de cada passe.

use super::types::MeshVertex;
use super::visao::{Fatia, Tronco, distancia, fatiar};
use crate::agua::MalhaAgua;
use crate::scene::{Juntas, ObjetoCena, VisualMesh, VisualMeshKind};
use glam::Vec3;
use sim_core::Aabb;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

/// Quadros sem uso até uma malha sair da GPU.
const ESQUECER: u64 = 240;

pub(crate) fn buffer(
    device: &wgpu::Device,
    label: &str,
    dados: &[u8],
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    wgpu::util::DeviceExt::create_buffer_init(
        device,
        &wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: dados,
            usage,
        },
    )
}

/// Malha com vértices, ligações e índices.
pub(crate) struct MalhaGpu {
    vertices: wgpu::Buffer,
    juntas: wgpu::Buffer,
    indices: wgpu::Buffer,
    pub quantos: u32,
    /// Copa de arbusto: a sombra usa um quarto dos ramos.
    rala: bool,
    uso: u64,
}

impl MalhaGpu {
    pub(crate) fn nova(
        device: &wgpu::Device,
        vertices: &[MeshVertex],
        juntas: &[Juntas],
        indices: &[u32],
    ) -> Self {
        let uma;
        let juntas = if juntas.len() == vertices.len() {
            juntas
        } else {
            uma = vec![Juntas::default(); vertices.len()];
            &uma[..]
        };
        Self {
            vertices: buffer(
                device,
                "render: malha (vértices)",
                bytemuck::cast_slice(vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            juntas: buffer(
                device,
                "render: malha (juntas)",
                bytemuck::cast_slice(juntas),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                device,
                "render: malha (índices)",
                bytemuck::cast_slice(indices),
                wgpu::BufferUsages::INDEX,
            ),
            quantos: indices.len() as u32,
            rala: false,
            uso: 0,
        }
    }

    pub(crate) fn ligar(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_vertex_buffer(1, self.juntas.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
    }
}

/// Um desenho: malha e a faixa das instâncias no buffer de bases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Chamada {
    pub revisao: u64,
    /// Índices desenhados, do começo (0 = todos).
    pub indices: u32,
    pub instancias: Range<u32>,
    pub parte: Parte,
}

/// Com que pipeline a malha é desenhada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Parte {
    Comum,
    Tronco,
    Copa,
}

impl Parte {
    pub(crate) fn de(m: &VisualMesh) -> Self {
        match m.kind() {
            VisualMeshKind::Tronco => Self::Tronco,
            VisualMeshKind::Copa => Self::Copa,
            _ => Self::Comum,
        }
    }
}

/// Junta as instâncias dos objetos aceitos por `aceita`, uma chamada por malha. `desvio` = onde
/// começam as poses da cena no buffer.
pub(crate) fn juntar(
    objetos: &[ObjetoCena],
    desvio: u32,
    aceita: impl Fn(&ObjetoCena) -> bool,
    bases: &mut Vec<u32>,
    ordem: &mut Vec<(u64, u32, u32)>,
) -> Vec<Chamada> {
    ordem.clear();
    ordem.extend(
        objetos
            .iter()
            .enumerate()
            .filter(|(_, o)| o.instancias > 0 && !o.malha.indices().is_empty() && aceita(o))
            .map(|(i, o)| (o.malha.revisao(), o.indices, i as u32)),
    );
    ordem.sort_unstable();
    let mut out: Vec<Chamada> = Vec::new();
    for &(revisao, indices, i) in ordem.iter() {
        let o = &objetos[i as usize];
        let passo = (o.poses.end - o.poses.start) / o.instancias;
        let ini = bases.len() as u32;
        bases.extend((0..o.instancias).map(|k| desvio + o.poses.start + k * passo));
        let fim = bases.len() as u32;
        match out.last_mut() {
            Some(c) if (c.revisao, c.indices) == (revisao, indices) => c.instancias.end = fim,
            _ => out.push(Chamada {
                revisao,
                indices,
                instancias: ini..fim,
                parte: Parte::de(&o.malha),
            }),
        }
    }
    out
}

/// O objeto aparece: dentro do tronco e da distância de desenho.
pub(crate) fn visivel(b: &Aabb, tronco: &Tronco, olho: Vec3, alcance: f32) -> bool {
    distancia(olho, b) <= alcance && tronco.ve(b)
}

/// Malhas guardadas na GPU.
#[derive(Default)]
pub(crate) struct CacheMalhas {
    malhas: BTreeMap<u64, MalhaGpu>,
    quadro: u64,
    /// Enviadas neste quadro.
    pub enviadas: usize,
}

impl CacheMalhas {
    /// Começa um quadro; esquece as que ninguém usa há muito.
    pub(crate) fn comecar(&mut self) {
        self.quadro += 1;
        self.enviadas = 0;
        if self.quadro.is_multiple_of(64) {
            let q = self.quadro;
            self.malhas.retain(|_, m| m.uso + ESQUECER > q);
        }
    }

    pub(crate) fn garantir(&mut self, device: &wgpu::Device, m: &VisualMesh) {
        let q = self.quadro;
        let enviadas = &mut self.enviadas;
        self.malhas
            .entry(m.revisao())
            .or_insert_with(|| {
                *enviadas += 1;
                let mut g = MalhaGpu::nova(device, m.vertices(), m.juntas(), m.indices());
                g.rala = Parte::de(m) == Parte::Copa
                    && (m.vertices().first()).is_some_and(|v| {
                        v.params[3] > super::arvores::CAMADA_ARBUSTOS as f32 - 0.5
                    });
                g
            })
            .uso = q;
    }

    pub(crate) fn desenhar(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bases: &wgpu::Buffer,
        chamadas: &[Chamada],
        parte: Parte,
        fracao: f32,
    ) {
        if !chamadas.iter().any(|c| c.parte == parte) {
            return;
        }
        pass.set_vertex_buffer(2, bases.slice(..));
        for c in chamadas.iter().filter(|c| c.parte == parte) {
            if let Some(m) = self.malhas.get(&c.revisao) {
                m.ligar(pass);
                // os cartões vêm na ordem em que saem: um pedaço do começo é a copa inteira, mais rala
                // na mata, só o começo da copa é pedido, e a sombra usa metade dos ramos de uma árvore solta
                let (todos, fracao) = match c.indices {
                    0 if m.rala && fracao < 1.0 => (m.quantos, fracao * 0.5),
                    0 => (m.quantos, fracao),
                    n if fracao < 1.0 => (n.min(m.quantos), fracao * 0.5),
                    n => (n.min(m.quantos), fracao),
                };
                let n = (todos as f32 * fracao).ceil() as u32;
                pass.draw_indexed(0..n.next_multiple_of(3).min(todos), 0, c.instancias.clone());
            }
        }
    }
}

/// Terreno na GPU, em fatias descartáveis.
pub(crate) struct TerrenoGpu {
    pub revisao: u64,
    malha: MalhaGpu,
    fatias: Vec<Fatia>,
    pub limites: Aabb,
}

impl TerrenoGpu {
    pub(crate) fn novo(device: &wgpu::Device, t: &crate::terrain::TerrainMesh) -> Self {
        let v = super::prepare::terrain_vertices(t);
        let (indices, fatias) = fatiar(&v, &t.indices);
        Self {
            revisao: t.revision,
            malha: MalhaGpu::nova(device, &v, &[], &indices),
            fatias,
            limites: t.bounds(),
        }
    }

    /// Faixas de índices visíveis (vizinhas juntas).
    pub(crate) fn visiveis(&self, tronco: &Tronco) -> Vec<Range<u32>> {
        let mut out: Vec<Range<u32>> = Vec::new();
        for f in &self.fatias {
            if !tronco.ve(&f.limites) {
                continue;
            }
            match out.last_mut() {
                Some(r) if r.end == f.indices.start => r.end = f.indices.end,
                _ => out.push(f.indices.clone()),
            }
        }
        out
    }

    /// Desenha com a pose neutra (`bases[0]`).
    pub(crate) fn desenhar(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        bases: &wgpu::Buffer,
        faixas: &[Range<u32>],
    ) {
        if faixas.is_empty() {
            return;
        }
        self.malha.ligar(pass);
        pass.set_vertex_buffer(2, bases.slice(..));
        for f in faixas {
            pass.draw_indexed(f.clone(), 0, 0..1);
        }
    }
}

struct AguaGpu {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    quantos: u32,
    uso: u64,
}

impl AguaGpu {
    fn nova(device: &wgpu::Device, m: &MalhaAgua) -> Self {
        Self {
            vertices: buffer(
                device,
                "render: água (vértices)",
                bytemuck::cast_slice(&m.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                device,
                "render: água (índices)",
                bytemuck::cast_slice(&m.indices),
                wgpu::BufferUsages::INDEX,
            ),
            quantos: m.indices.len() as u32,
            uso: 0,
        }
    }
}

/// Blocos de água na GPU.
#[derive(Default)]
pub(crate) struct CacheAgua {
    blocos: BTreeMap<u64, AguaGpu>,
    /// Enviados pela tarefa que os montou.
    chegada: Arc<Mutex<Vec<(u64, AguaGpu)>>>,
    /// Sem uso: a tarefa os libera, fora da thread do quadro.
    saida: Arc<Mutex<Vec<AguaGpu>>>,
    quadro: u64,
}

impl CacheAgua {
    /// Envio para a tarefa da água chamar por bloco.
    pub(crate) fn envio(&self, device: &Arc<wgpu::Device>) -> crate::agua::AoMontar<MalhaAgua> {
        let (d, fila, saida) = (device.clone(), self.chegada.clone(), self.saida.clone());
        Arc::new(move |m| {
            let velhos = std::mem::take(&mut *saida.lock().unwrap_or_else(PoisonError::into_inner));
            drop(velhos);
            let g = AguaGpu::nova(&d, m);
            fila.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((m.revisao, g));
        })
    }

    pub(crate) fn comecar(&mut self) {
        self.quadro += 1;
        // os blocos trocam depressa: saem logo que somem
        let q = self.quadro;
        let mut saida = self.saida.lock().unwrap_or_else(PoisonError::into_inner);
        saida.extend(
            self.blocos
                .extract_if(.., |_, b| b.uso + 120 <= q)
                .map(|(_, b)| b),
        );
        drop(saida);
        let mut chegada = self.chegada.lock().unwrap_or_else(PoisonError::into_inner);
        for (r, mut g) in chegada.drain(..) {
            g.uso = q;
            self.blocos.insert(r, g);
        }
    }

    pub(crate) fn garantir(&mut self, device: &wgpu::Device, m: &Arc<MalhaAgua>) {
        let q = self.quadro;
        self.blocos
            .entry(m.revisao)
            .or_insert_with(|| AguaGpu::nova(device, m))
            .uso = q;
    }

    pub(crate) fn desenhar(&self, pass: &mut wgpu::RenderPass<'_>, revisao: u64) {
        if let Some(b) = self.blocos.get(&revisao) {
            pass.set_vertex_buffer(0, b.vertices.slice(..));
            pass.set_index_buffer(b.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..b.quantos, 0, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Pose, RenderScene, VisualVertex};
    use glam::Mat4;

    fn malha() -> Arc<VisualMesh> {
        let v = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(|position| VisualVertex {
            position,
            ..Default::default()
        });
        Arc::new(VisualMesh::nova(
            VisualMeshKind::Peca,
            v.to_vec(),
            Vec::new(),
            vec![0, 1, 2],
        ))
    }

    fn em(c: &mut RenderScene, m: &Arc<VisualMesh>, p: Vec3) {
        let b = Aabb::new(p - Vec3::ONE, p + Vec3::ONE);
        c.push_objeto(m.clone(), &[Pose::nova(Mat4::from_translation(p))], b);
    }

    #[test]
    fn descarta_e_junta_a_mesma_malha() {
        let (a, b) = (malha(), malha());
        let mut c = RenderScene::default();
        em(&mut c, &a, Vec3::new(0.0, 0.0, -10.0));
        em(&mut c, &b, Vec3::new(1.0, 0.0, -10.0));
        em(&mut c, &a, Vec3::new(2.0, 0.0, -12.0));
        em(&mut c, &a, Vec3::new(0.0, 0.0, 30.0));
        em(&mut c, &a, Vec3::new(0.0, 0.0, -90.0));
        let cam = crate::CameraPose::look_at(
            Vec3::ZERO,
            Vec3::NEG_Z,
            Vec3::Y,
            crate::Projection::default(),
        );
        let t = Tronco::de(cam.view_projection(1.5));
        let (mut bases, mut ordem) = (vec![0], Vec::new());
        let ch = juntar(
            &c.objetos,
            1,
            |o| visivel(&o.limites, &t, Vec3::ZERO, 50.0),
            &mut bases,
            &mut ordem,
        );
        assert_eq!(ch.len(), 2);
        assert_eq!(
            ch[0],
            Chamada {
                revisao: a.revisao(),
                indices: 0,
                instancias: 1..3,
                parte: Parte::Comum,
            }
        );
        assert_eq!(bases, vec![0, 1, 3, 2]);
    }
}
