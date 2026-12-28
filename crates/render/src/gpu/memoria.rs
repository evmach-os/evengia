//! A memória do chão (`world::ext::memoria`) na placa, em volta da câmera. Vale com ou sem gramado desenhado: qualquer
//! coisa que cresce no chão pode ler quem passou, por `memoria_em` em `common.wgsl`.

use glam::Vec3;
use world::ext::memoria::{BLOCO, Bloco, CELULAS, DEITADO, Memoria, PISOTEIO};

/// Blocos no lado da janela. O mesmo de `common.wgsl`.
const JANELA: i32 = 32;
/// Antes das células: alcance das folhas desenhadas, distância com todas elas e duas sobras.
const CABECALHO: u64 = 16;
/// Uma palavra por célula: `deitado` em X e Z, `pisoteio` e um byte livre.
const PALAVRA: usize = 4;

pub(crate) struct MemoriaGpu {
    /// A janela dá a volta, e cada bloco tem sempre o mesmo lugar.
    pub buffer: wgpu::Buffer,
    /// Canto e revisão do bloco que está em cada lugar (`None` = tudo zero).
    lugares: Vec<Option<((i32, i32), u64)>>,
    folhas: [f32; 2],
}

/// As camadas que o desenho lê, na ordem dos bytes da palavra.
fn empacotar(m: &Memoria, b: Option<&Bloco>, v: &mut [u8]) {
    v.fill(0);
    let celulas = v.as_chunks_mut::<PALAVRA>().0;
    let bytes = |nome| b?.bytes(m.camada(nome)?);
    if let Some(d) = bytes(DEITADO) {
        for (p, x) in celulas.iter_mut().zip(d.as_chunks::<2>().0) {
            p[..2].copy_from_slice(x);
        }
    }
    if let Some(d) = bytes(PISOTEIO) {
        for (p, x) in celulas.iter_mut().zip(d) {
            p[2] = *x;
        }
    }
}

impl MemoriaGpu {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let lugares = (JANELA * JANELA) as usize;
        Self {
            // o wgpu entrega o buffer zerado
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("render: memória do chão"),
                size: CABECALHO + (lugares * CELULAS * PALAVRA) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            lugares: vec![None; lugares],
            folhas: [0.0; 2],
        }
    }

    /// Manda os blocos que mudaram em volta de `olho`. `folhas` = alcance e distância com todas as folhas, m (zeros =
    /// sem folhas desenhadas).
    pub(crate) fn enviar(&mut self, fila: &wgpu::Queue, m: &Memoria, folhas: [f32; 2], olho: Vec3) {
        if self.folhas != folhas {
            self.folhas = folhas;
            let cabeca = [folhas[0], folhas[1], 0.0, 0.0];
            fila.write_buffer(&self.buffer, 0, bytemuck::bytes_of(&cabeca));
        }
        if m.vazia() && self.lugares.iter().all(Option::is_none) {
            return;
        }
        let mut celulas = [0u8; CELULAS * PALAVRA];
        let meio = |x: f32| (x / BLOCO).floor() as i32;
        let (mx, mz) = (meio(olho.x), meio(olho.z));
        for z in mz - JANELA / 2 + 1..mz + JANELA / 2 {
            for x in mx - JANELA / 2 + 1..mx + JANELA / 2 {
                let k = (x.rem_euclid(JANELA) + z.rem_euclid(JANELA) * JANELA) as usize;
                let bloco = m.blocos().get(&(x, z));
                let quer = bloco.map(|b| ((x, z), b.revisao));
                if self.lugares[k] == quer {
                    continue;
                }
                self.lugares[k] = quer;
                empacotar(m, bloco.map(AsRef::as_ref), &mut celulas);
                let onde = CABECALHO + (k * CELULAS * PALAVRA) as u64;
                fila.write_buffer(&self.buffer, onde, &celulas);
            }
        }
    }
}
