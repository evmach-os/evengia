//! Estruturas copiadas para a GPU (layout idêntico ao dos shaders WGSL).

use crate::agua::VerticeAgua;
use crate::scene::Juntas;
use bytemuck::{Pod, Zeroable};

/// Uniforms do quadro (`Frame` em `common.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct FrameUniform {
    pub view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub inv_proj: [[f32; 4]; 4],
    pub inv_view: [[f32; 4]; 4],
    /// Cascatas da sombra do sol.
    pub cascatas: [[[f32; 4]; 4]; 4],
    /// Distância onde cada cascata termina, m.
    pub cascata_fim: [f32; 4],
    /// Desvio na normal de cada cascata, m.
    pub cascata_normal: [f32; 4],
    /// Desvio de profundidade de cada cascata.
    pub cascata_bias: [f32; 4],
    /// Cascatas em uso, luzes visíveis, começo e fim da grade de luzes, m.
    pub grade: [f32; 4],
    /// Luz ambiente uniforme da cena.
    pub ambiente: [f32; 4],
    /// Posições do solver: ligado, fração entre os passos.
    pub posicoes: [f32; 4],
    pub camera_pos: [f32; 4],
    pub sun_dir: [f32; 4],
    pub sun_radiance: [f32; 4],
    pub moon_dir: [f32; 4],
    pub moon_radiance: [f32; 4],
    pub light_dir: [f32; 4],
    pub light_radiance: [f32; 4],
    pub sky_zenith: [f32; 4],
    pub sky_horizon: [f32; 4],
    pub ground: [f32; 4],
    pub fog: [f32; 4],
    pub flags: [f32; 4],
    pub viewport: [f32; 4],
    pub shadow: [f32; 4],
    pub quality: [f32; 4],
    pub wind: [f32; 4],
    /// Quanto o vento já levou as ondas e a chuva.
    pub deriva: [f32; 4],
    /// Tempo de animação que dá a volta sem corte, s; cor do horizonte que se vê.
    pub ciclo: [f32; 4],
}

/// Instância de partícula (opaca ou gás).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ParticleInstance {
    pub pos_radius: [f32; 4],
    /// Cor linear RGBA em unorm16.
    pub color: [u16; 4],
    /// Rugosidade, emissão/16, opacidade, destaque·127 (unorm8).
    pub material: [u8; 4],
    /// Molhado, queimado, congelado (0..255) e tipo | depuração << 4.
    pub state: [u8; 4],
}

/// Vértice de malha opaca (terreno, superfícies opacas e malhas visuais): o mesmo layout de
/// [`crate::scene::VisualVertex`] (posição, normal, coordenada local, cor, rugosidade/emissão/
/// molhado/tipo, queimado/congelado; tipo 0 superfície, 1 terreno, ≥ 2 acabamentos).
pub(crate) type MeshVertex = crate::scene::VisualVertex;

/// Vértice de modelo com textura.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct ModeloVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// `w` = sinal da bitangente; 0 = sem tangente (o shader deriva).
    pub tangente: [f32; 4],
    /// Canais de UV 0 e 1.
    pub uv01: [f32; 4],
    /// Canais de UV 2 e 3.
    pub uv23: [f32; 4],
    pub cor: [u16; 4],
    pub juntas: Juntas,
    /// Célula da superfície, só nos vértices próprios de uma instância marcada.
    pub celula: u32,
}

/// Material de modelo (`Material` em `modelo.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct MaterialUniform {
    pub cor: [f32; 4],
    /// Emissão; `w` = limiar do recorte.
    pub emissivo: [f32; 4],
    /// Metálico, rugosidade, força da normal, força da oclusão.
    pub params: [f32; 4],
    /// Tem mapa de normais; modo (0 opaco, 1 recorte, 2 mistura); canal da emissão; sem luz.
    pub sinais: [f32; 4],
    /// Canal de UV da cor, do metálico, da normal e da oclusão.
    pub canais: [f32; 4],
    /// Sem imagem de cor nem de normal: aceita a textura procedural.
    pub extra: [f32; 4],
}

/// Sprite.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct SpriteInstance {
    /// Centro; `w` = destaque.
    pub centro: [f32; 4],
    /// Meia largura; `w` = voltado para a câmera.
    pub direita: [f32; 4],
    pub cima: [f32; 4],
    pub uv: [f32; 4],
    pub cor: [f32; 4],
}

/// Pontos do rastro de um emissor.
pub(crate) const RASTRO: usize = 16;

/// Lote de partículas de um emissor (`Emissor` em `emissor.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct EmissorUniform {
    /// Posições passadas do emissor; `w` = há quanto tempo, s (crescente).
    pub rastro: [[f32; 4]; RASTRO],
    pub rotacao: [f32; 4],
    /// Vida mínima e máxima, velocidade mínima e máxima.
    pub vida_vel: [f32; 4],
    /// Cosseno do cone, raio, gravidade (m/s²), arrasto (1/s).
    pub forma: [f32; 4],
    /// Tamanho inicial e final, aditivo, tem textura.
    pub tamanho: [f32; 4],
    pub cor_inicio: [f32; 4],
    pub cor_fim: [f32; 4],
    /// Idade da mais nova, intervalo entre nascimentos (0 = rajada), idade mínima, partículas de cada
    /// rajada quando o lote junta várias seguidas, uma por ponto do rastro (0 = não junta).
    pub tempo: [f32; 4],
    /// Semente da mais nova, pontos do rastro, quantidade, dispensa ordem.
    pub conta: [u32; 4],
    /// Esticada (s), em anel, some no piso, forma: [`crate::hibridos::EstiloGota`].
    pub estilo: [f32; 4],
}

/// Ícone do editor.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct IconeInstance {
    pub pos_lado: [f32; 4],
    pub cor: [f32; 4],
    /// Forma, destaque.
    pub forma: [f32; 4],
}

/// Segmento de linha da camada de depuração.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct LineInstance {
    pub a: [f32; 3],
    pub width: f32,
    pub b: [f32; 3],
    pub color: [u8; 4],
}

/// Uniforms da composição final (`Post` em `composite.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct PostUniform {
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 4],
    /// Visão noturna, 0..1.
    pub d: [f32; 4],
}

/// Uniforms do bloom (`Bloom` em `bloom.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct BloomUniform {
    pub params: [f32; 4],
}

pub(crate) fn unorm16(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

pub(crate) fn unorm8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

impl ParticleInstance {
    pub(crate) const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Unorm16x4,
        2 => Unorm8x4,
        3 => Uint8x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRS,
        }
    }
}

impl MeshVertex {
    pub(crate) const ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        5 => Float32x3,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x2
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}

/// Marca em superfície (`KIn` em `marcas.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct MarcaInstancia {
    /// Do mundo para a caixa, linhas.
    pub volta: [[f32; 4]; 3],
    /// Da caixa para o mundo, linhas.
    pub ida: [[f32; 4]; 3],
    /// Cor linear e tipo.
    pub cor: [f32; 4],
    /// Força, idade, semente, seco.
    pub p: [f32; 4],
}

impl MarcaInstancia {
    const ATTRS: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
        6 => Float32x4,
        7 => Float32x4
    ];

    pub(crate) fn nova(m: &crate::marcas::MarcaCena) -> Self {
        let linhas = |m: glam::Mat4| {
            let t = m.transpose();
            [t.x_axis, t.y_axis, t.z_axis].map(|x| x.to_array())
        };
        Self {
            volta: linhas(m.m.inverse()),
            ida: linhas(m.m),
            cor: m.cor.extend(m.tipo.code()).to_array(),
            p: [m.forca, m.idade, m.semente, m.seco],
        }
    }

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRS,
        }
    }
}

impl VerticeAgua {
    pub(crate) const ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x4,
        3 => Float32x3,
        4 => Float32x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}

impl LineInstance {
    pub(crate) const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32,
        2 => Float32x3,
        3 => Unorm8x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRS,
        }
    }
}

impl Juntas {
    const ATTRS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
        6 => Uint16x4,
        7 => Unorm8x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}

/// Primeira pose de cada instância (índice no buffer de poses).
pub(crate) fn layout_base() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![8 => Uint32];
    wgpu::VertexBufferLayout {
        array_stride: 4,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

/// Número da partícula do emissor, na ordem de desenho.
pub(crate) fn layout_ordem() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Uint32];
    wgpu::VertexBufferLayout {
        array_stride: 4,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

impl ModeloVertex {
    const ATTRS: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x4,
        3 => Float32x4,
        5 => Float32x4,
        4 => Unorm16x4,
        6 => Uint16x4,
        7 => Unorm8x4,
        9 => Uint32
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}

impl SpriteInstance {
    const ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4,
        3 => Float32x4,
        4 => Float32x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRS,
        }
    }
}

impl IconeInstance {
    const ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
        0 => Float32x4,
        1 => Float32x4,
        2 => Float32x4
    ];

    pub(crate) fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Self>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRS,
        }
    }
}
