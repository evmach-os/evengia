//! Acúmulo no tempo da cena já com MSAA (ver `temporal.wgsl`): o que é mais fino que um pixel para
//! de cintilar quando a câmera anda.

use bytemuck::{Pod, Zeroable};
use glam::{DMat4, Mat4};

/// Peso do quadro anterior.
const PESO: f32 = 0.88;

/// Quadros até o que havia antes pesar menos de 1% na imagem.
pub(crate) const ASSENTA: u32 = 36;

/// Uniform do passe (`Temporal` em `temporal.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct TemporalUniform {
    volta: [[f32; 4]; 4],
    p: [f32; 4],
}

/// Estado do acúmulo entre quadros.
pub(crate) struct Temporal {
    pub buf: wgpu::Buffer,
    /// Câmera e tamanho do quadro anterior.
    antes: Option<(Mat4, (u32, u32))>,
    lado: usize,
}

impl Temporal {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        Self {
            buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("render: temporal"),
                size: size_of::<TemporalUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            antes: None,
            lado: 0,
        }
    }

    /// Prepara o quadro e devolve qual das duas histórias recebe a imagem. `None` = sem acúmulo.
    pub(crate) fn preparar(
        &mut self,
        queue: &wgpu::Queue,
        ligado: bool,
        view_proj: Mat4,
        tamanho: (u32, u32),
        exposicao: f32,
    ) -> Option<usize> {
        if !ligado {
            self.antes = None;
            return None;
        }
        let antes = self.antes.filter(|a| a.1 == tamanho);
        let u = TemporalUniform {
            volta: volta(antes.map_or(view_proj, |a| a.0), view_proj).to_cols_array_2d(),
            p: [
                if antes.is_some() { PESO } else { 0.0 },
                exposicao.max(1e-4),
                0.0,
                0.0,
            ],
        };
        queue.write_buffer(&self.buf, 0, bytemuck::bytes_of(&u));
        self.antes = Some((view_proj, tamanho));
        self.lado = 1 - self.lado;
        Some(self.lado)
    }
}

/// Do recorte de agora para o de antes, em precisão dupla: longe da origem a simples tremeria.
fn volta(antes: Mat4, agora: Mat4) -> Mat4 {
    let d = |m: Mat4| -> DMat4 { m.as_dmat4() };
    (d(antes) * d(agora).inverse()).as_mat4()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Vec3, Vec4};

    #[test]
    fn ponto_parado_volta_ao_lugar_dele() {
        let proj = glam::camera::rh::proj::directx::perspective(1.0, 1.6, 0.05, 2000.0);
        let olho = |x: f32| {
            glam::camera::rh::view::look_at_mat4(
                Vec3::new(500.0 + x, 3.0, -800.0),
                Vec3::new(500.0, 1.0, -780.0),
                Vec3::Y,
            )
        };
        let (a, b) = (proj * olho(0.0), proj * olho(0.1));
        let p = Vec4::new(503.0, 0.5, -770.0, 1.0);
        let (ha, hb) = (a * p, b * p);
        let r = volta(a, b) * (hb / hb.w);
        assert!((r / r.w - ha / ha.w).truncate().truncate().length() < 1e-3);
        // câmera parada: a mesma matriz dá exatamente o mesmo ponto
        let i = volta(a, a) * (ha / ha.w);
        assert!((i / i.w - ha / ha.w).length() < 1e-5);
    }
}
