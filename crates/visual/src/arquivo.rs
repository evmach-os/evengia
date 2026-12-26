//! Formato em disco de `*.visual.ron`.

use crate::{CanaisUv, Lados, MaterialVisual, ModoAlfa};
use glam::{Vec3, Vec4};
use serde::{Deserialize, Serialize};

/// Versão de `*.visual.ron`.
pub const VERSAO_VISUAL: u32 = 1;

/// Campos de [`ArquivoVisual`] que guardam caminhos de textura.
pub const CAMPOS_TEXTURA: [&str; 5] = [
    "tex_cor",
    "tex_metal_rug",
    "tex_normal",
    "tex_oclusao",
    "tex_emissivo",
];

/// `*.visual.ron`: [`MaterialVisual`] com as texturas por caminho relativo ao projeto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ArquivoVisual {
    /// Versão do formato.
    pub version: u32,
    /// Nome.
    pub nome: String,
    /// Cor base linear com alfa.
    pub cor_base: Vec4,
    /// Metálico, 0..1.
    pub metalico: f32,
    /// Rugosidade, 0..1.
    pub rugosidade: f32,
    /// Emissão linear.
    pub emissivo: Vec3,
    /// Força do mapa de normais.
    pub forca_normal: f32,
    /// Força da oclusão.
    pub forca_oclusao: f32,
    /// Textura de cor base (sRGB).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tex_cor: Option<String>,
    /// Textura de metálico (B) e rugosidade (G).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tex_metal_rug: Option<String>,
    /// Mapa de normais.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tex_normal: Option<String>,
    /// Oclusão (R).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tex_oclusao: Option<String>,
    /// Emissão (sRGB).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tex_emissivo: Option<String>,
    /// Transparência.
    pub alfa: ModoAlfa,
    /// Limiar do recorte.
    pub limiar_alfa: f32,
    /// Desenha os dois lados.
    pub dois_lados: Lados,
    /// Mostra a cor base sem iluminação.
    pub sem_luz: bool,
    /// Amostragem sem suavização (pixel art).
    pub pixelada: bool,
}

impl Default for ArquivoVisual {
    fn default() -> Self {
        Self::do_material(&MaterialVisual::default(), |_| None)
    }
}

impl ArquivoVisual {
    /// Monta o arquivo a partir de um material; `caminho` traduz o índice da textura em caminho.
    pub fn do_material(m: &MaterialVisual, caminho: impl Fn(u32) -> Option<String>) -> Self {
        Self {
            version: VERSAO_VISUAL,
            nome: m.nome.clone(),
            cor_base: m.cor_base,
            metalico: m.metalico,
            rugosidade: m.rugosidade,
            emissivo: m.emissivo,
            forca_normal: m.forca_normal,
            forca_oclusao: m.forca_oclusao,
            tex_cor: m.tex_cor.and_then(&caminho),
            tex_metal_rug: m.tex_metal_rug.and_then(&caminho),
            tex_normal: m.tex_normal.and_then(&caminho),
            tex_oclusao: m.tex_oclusao.and_then(&caminho),
            tex_emissivo: m.tex_emissivo.and_then(&caminho),
            alfa: m.alfa,
            limiar_alfa: m.limiar_alfa,
            dois_lados: m.dois_lados,
            sem_luz: m.sem_luz,
            pixelada: false,
        }
    }

    /// Material com as texturas resolvidas por `indice(caminho, srgb)`.
    pub fn para_material<E>(
        &self,
        mut indice: impl FnMut(&str, bool) -> Result<u32, E>,
    ) -> Result<MaterialVisual, E> {
        let mut tex = |c: &Option<String>, srgb: bool| match c {
            Some(c) => indice(c, srgb).map(Some),
            None => Ok(None),
        };
        Ok(MaterialVisual {
            nome: self.nome.clone(),
            cor_base: self.cor_base,
            metalico: self.metalico,
            rugosidade: self.rugosidade,
            emissivo: self.emissivo,
            forca_normal: self.forca_normal,
            forca_oclusao: self.forca_oclusao,
            tex_cor: tex(&self.tex_cor, true)?,
            tex_metal_rug: tex(&self.tex_metal_rug, false)?,
            tex_normal: tex(&self.tex_normal, false)?,
            tex_oclusao: tex(&self.tex_oclusao, false)?,
            tex_emissivo: tex(&self.tex_emissivo, true)?,
            alfa: self.alfa,
            limiar_alfa: self.limiar_alfa,
            dois_lados: self.dois_lados,
            sem_luz: self.sem_luz,
            canais_uv: CanaisUv::default(),
        })
    }

    /// Caminhos das texturas usadas.
    pub fn texturas(&self) -> impl Iterator<Item = &str> {
        [
            &self.tex_cor,
            &self.tex_metal_rug,
            &self.tex_normal,
            &self.tex_oclusao,
            &self.tex_emissivo,
        ]
        .into_iter()
        .filter_map(|t| t.as_deref())
    }
}
