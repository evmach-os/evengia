//! Tempo de GPU de cada etapa do quadro por *timestamp queries* (quando o dispositivo foi criado
//! com `TIMESTAMP_QUERY` e `TIMESTAMP_QUERY_INSIDE_ENCODERS`). O quadro grava um carimbo no
//! começo e um no fim de cada etapa; o resultado é lido sem esperar, um ou dois quadros depois.
//! Sem os recursos, não mede nada (`None`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// Tempo de GPU por etapa, ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TempoEtapas {
    /// Alturas da água, nos quadros em que a placa as refaz.
    pub agua: f64,
    /// Mapas de sombra do sol e das luzes.
    pub sombras: f64,
    /// Cena opaca e céu.
    pub opaca: f64,
    /// Ar dos fogos próximos.
    pub fogo: f64,
    /// Água, gás, sprites, efeitos e modelos transparentes.
    pub transparente: f64,
    /// Mistura com o quadro anterior (cintilação).
    pub temporal: f64,
    /// Contorno de seleção, linhas e ícones.
    pub camadas: f64,
    /// Bloom.
    pub bloom: f64,
    /// Composição final.
    pub composicao: f64,
}

impl TempoEtapas {
    /// Soma das etapas.
    pub fn total(&self) -> f64 {
        self.agua
            + self.sombras
            + self.opaca
            + self.fogo
            + self.transparente
            + self.temporal
            + self.camadas
            + self.bloom
            + self.composicao
    }

    fn de(t: &[u64; CARIMBOS], periodo_ns: f64) -> Option<Self> {
        if t.windows(2).any(|w| w[1] < w[0]) {
            return None;
        }
        let ms = |k: usize| (t[k + 1] - t[k]) as f64 * periodo_ns / 1.0e6;
        Some(Self {
            agua: ms(0),
            sombras: ms(1),
            opaca: ms(2),
            fogo: ms(3),
            transparente: ms(4),
            temporal: ms(5),
            camadas: ms(6),
            bloom: ms(7),
            composicao: ms(8),
        })
    }
}

/// Um carimbo no começo e um no fim de cada etapa.
const CARIMBOS: usize = 10;
const BYTES: u64 = CARIMBOS as u64 * 8;

/// Estados do buffer de leitura.
const LIVRE: u8 = 0;
/// O quadro gravou a cópia para este buffer.
const GRAVADO: u8 = 1;
const MAPEANDO: u8 = 2;
const PRONTO: u8 = 3;
const FALHOU: u8 = 4;

/// Medidor do tempo de GPU dos quadros.
pub(crate) struct TempoGpu {
    consultas: wgpu::QuerySet,
    resolvido: wgpu::Buffer,
    leitura: wgpu::Buffer,
    estado: Arc<AtomicU8>,
    periodo_ns: f32,
    ultimo: Option<TempoEtapas>,
    novo: bool,
}

impl TempoGpu {
    /// Medidor, se o dispositivo aceita carimbos dentro dos codificadores.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        let precisa =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        if !device.features().contains(precisa) {
            return None;
        }
        let consultas = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("render: tempo de GPU"),
            ty: wgpu::QueryType::Timestamp,
            count: CARIMBOS as u32,
        });
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Self {
            consultas,
            resolvido: buffer(
                "render: tempo de GPU (resolvido)",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            leitura: buffer(
                "render: tempo de GPU (leitura)",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            estado: Arc::new(AtomicU8::new(LIVRE)),
            periodo_ns: queue.get_timestamp_period(),
            ultimo: None,
            novo: false,
        })
    }

    /// Carimbo `k`: 0 no começo do quadro, `k` no fim da etapa `k`.
    pub(crate) fn carimbar(&self, encoder: &mut wgpu::CommandEncoder, k: u32) {
        encoder.write_timestamp(&self.consultas, k);
        if k as usize == CARIMBOS - 1 && self.estado.load(Ordering::Acquire) == LIVRE {
            encoder.resolve_query_set(&self.consultas, 0..CARIMBOS as u32, &self.resolvido, 0);
            encoder.copy_buffer_to_buffer(&self.resolvido, 0, &self.leitura, 0, BYTES);
            self.estado.store(GRAVADO, Ordering::Release);
        }
    }

    /// Depois do `submit`: lê o resultado pronto e pede o mapeamento do novo, sem esperar.
    pub(crate) fn depois_do_envio(&mut self, device: &wgpu::Device) {
        let _ = device.poll(wgpu::PollType::Poll);
        self.novo = false;
        match self.estado.load(Ordering::Acquire) {
            PRONTO => {
                if let Ok(dados) = self.leitura.slice(..).get_mapped_range() {
                    let mut t = [0u64; CARIMBOS];
                    bytemuck::cast_slice_mut::<u64, u8>(&mut t).copy_from_slice(&dados);
                    if let Some(e) = TempoEtapas::de(&t, f64::from(self.periodo_ns)) {
                        self.ultimo = Some(e);
                        self.novo = true;
                    }
                }
                self.leitura.unmap();
                self.estado.store(LIVRE, Ordering::Release);
            }
            GRAVADO => {
                self.estado.store(MAPEANDO, Ordering::Release);
                let e = self.estado.clone();
                self.leitura
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |r| {
                        e.store(if r.is_ok() { PRONTO } else { FALHOU }, Ordering::Release);
                    });
            }
            FALHOU => self.estado.store(LIVRE, Ordering::Release),
            _ => {}
        }
    }

    /// Etapas do último quadro medido.
    pub(crate) fn ultimo(&self) -> Option<TempoEtapas> {
        self.ultimo
    }

    /// Medida que chegou neste quadro (cada uma sai uma vez).
    pub(crate) fn recem_chegado(&self) -> Option<TempoEtapas> {
        self.ultimo.filter(|_| self.novo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etapas_pelos_carimbos() {
        let t = [
            0, 500_000, 1_500_000, 3_500_000, 3_600_000, 3_600_000, 4_000_000, 4_500_000,
            6_500_000, 7_500_000,
        ];
        let e = TempoEtapas::de(&t, 1.0).expect("crescentes");
        assert_eq!(e.agua, 0.5);
        assert_eq!((e.sombras, e.opaca, e.transparente), (1.0, 2.0, 0.0));
        assert!((e.fogo - 0.1).abs() < 1e-9);
        assert_eq!((e.temporal, e.camadas), (0.4, 0.5));
        assert_eq!((e.bloom, e.composicao), (2.0, 1.0));
        assert!((e.total() - 7.5).abs() < 1e-9);
        assert!(TempoEtapas::de(&[5, 4, 6, 7, 8, 9, 10, 11, 12, 13], 1.0).is_none());
    }
}
