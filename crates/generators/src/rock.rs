//! Rochas procedurais: elipsoide cortado por planos aleatórios (facetas) e deformado por ruído
//! com cristas, convertido em asset rígido (grupo de shape matching) com ligações quebráveis
//! para fratura.

use crate::asset::ParticleAsset;
use crate::error::GenError;
use crate::fill::{BondKind, BondOptions, MaterialFill, Neighborhood, ShapeGroupOptions};
use crate::noise::{FractalKind, NoiseBasis, NoiseParams};
use crate::sdf::{SdfFillOptions, SdfNode, sdf_to_asset};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;

/// Parâmetros da rocha (RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RockParams {
    /// Versão do formato.
    pub versao: u32,
    /// Seed.
    pub seed: u64,
    /// Dimensões totais aproximadas (x, y, z), m.
    pub tamanho: Vec3,
    /// Rugosidade 0..1 (amplitude do ruído relativa ao menor semieixo).
    pub rugosidade: f32,
    /// Quantidade de facetas (cortes planos).
    pub facetas: u32,
    /// Espaçamento das partículas, m.
    pub espacamento: f32,
    /// Material.
    pub material: String,
    /// Rigidez das ligações e do grupo, 0..1.
    pub rigidez: f32,
    /// Deformação relativa de quebra das ligações (fratura).
    pub deformacao_quebra: f32,
    /// Modo 2D.
    pub plano_z: Option<f32>,
}

impl Default for RockParams {
    fn default() -> Self {
        Self {
            versao: crate::GENERATOR_FORMAT_VERSION,
            seed: 1,
            tamanho: Vec3::new(1.2, 0.8, 1.0),
            rugosidade: 0.35,
            facetas: 6,
            espacamento: 0.08,
            material: "pedra".into(),
            rigidez: 1.0,
            deformacao_quebra: 0.02,
            plano_z: None,
        }
    }
}

/// Forma SDF da rocha (determinística pelo seed).
pub fn rock_sdf(p: &RockParams) -> SdfNode {
    let radii = (p.tamanho * 0.5).abs().max(Vec3::splat(1e-3));
    let mut rng = DetRng::new(p.seed ^ 0x0C0C_A11E_D00D_F00D);
    let mut parts = vec![SdfNode::Elipsoide { raios: radii }];
    for _ in 0..p.facetas {
        // normal uniforme na esfera
        let z = rng.range_f32(-1.0, 1.0);
        let a = rng.range_f32(0.0, std::f32::consts::TAU);
        let r = (1.0 - z * z).max(0.0).sqrt();
        let n = Vec3::new(r * a.cos(), z, r * a.sin());
        // função suporte do elipsoide na direção n
        let support = (radii * n).length();
        let d = support * rng.range_f32(0.72, 0.92);
        parts.push(SdfNode::Plano {
            normal: n,
            deslocamento: d,
        });
    }
    let amp = p.rugosidade.clamp(0.0, 1.0) * radii.min_element() * 0.3;
    SdfNode::Ruido {
        amplitude: amp,
        ruido: NoiseParams {
            base: NoiseBasis::Simplex,
            fractal: FractalKind::Cristas,
            oitavas: 4,
            frequencia: 1.6 / radii.min_element(),
            lacunaridade: 2.1,
            ganho: 0.5,
            distorcao: 0.0,
        },
        seed: p.seed,
        filho: Box::new(SdfNode::Intersecao(parts)),
    }
}

/// Gera a rocha: asset rígido (grupo de shape matching com fratura) e ligações quebráveis.
pub fn generate_rock(p: &RockParams) -> Result<ParticleAsset, GenError> {
    crate::spec::migrate_version(p.versao)?;
    let bonds = BondOptions {
        tipo: BondKind::Quebravel,
        rigidez: p.rigidez,
        deformacao_quebra: p.deformacao_quebra,
        vizinhanca: Neighborhood::Arestas,
        grupo_rigido: Some(ShapeGroupOptions {
            rigidez: p.rigidez,
            fratura: true,
        }),
    };
    let opts = SdfFillOptions {
        nome: format!("rocha_{}", p.seed),
        ligacao: bonds,
        plano_z: p.plano_z,
        ..SdfFillOptions::default()
    };
    sdf_to_asset(
        &rock_sdf(p),
        p.espacamento,
        &MaterialFill::Unico(p.material.clone()),
        &opts,
    )
}
