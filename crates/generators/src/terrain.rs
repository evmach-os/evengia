//! Terreno procedural: mapa de alturas por ruído (fBm + cristas + distorção de domínio) e
//! camadas de solo sobre a rocha, com espessura dependente de altitude e inclinação.
//!
//! O terreno distante é só um colisor estático ([`Terrain::collider`]); na região ativa as
//! camadas granulares (terra, areia, neve) viram partículas ([`Terrain::soil_particles`]) que
//! podem escorregar, molhar e virar lama, apoiadas no colisor rebaixado até a rocha
//! ([`Terrain::collider_with_active_region`]).
//!
//! Modo 2D: `perfil_2d = true` gera um perfil 1D (heightfield com `nz = 1`) no plano
//! `z = plano_z`, que funciona com `Dim::D2`.

use crate::asset::{AssetParticle, ParticleAsset};
use crate::error::GenError;
use crate::noise::{Noise, NoiseBasis, Octaves};
use glam::{Vec2, Vec3};
use materials::MaterialRegistry;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Collider, Heightfield, Phase, StaticCollider};
use std::collections::BTreeMap;

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if e1 <= e0 {
        return if x >= e1 { 1.0 } else { 0.0 };
    }
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Camada de solo sobre a rocha (de cima para baixo na lista de [`TerrainParams::camadas`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoilLayerSpec {
    /// Material.
    pub material: String,
    /// Espessura em condição ideal, m.
    pub espessura: f32,
    /// Altitude mínima (y do mundo) onde a camada existe, m.
    pub altitude_min: f32,
    /// Altitude máxima, m.
    pub altitude_max: f32,
    /// Largura da transição de altitude, m.
    pub transicao: f32,
    /// Inclinação acima da qual a camada some, graus.
    pub inclinacao_max: f32,
    /// Variação relativa por ruído, 0..1.
    pub variacao: f32,
    /// Vira partícula granular na região ativa.
    pub granular: bool,
}

impl Default for SoilLayerSpec {
    fn default() -> Self {
        Self {
            material: "terra".into(),
            espessura: 1.0,
            altitude_min: -1.0e6,
            altitude_max: 1.0e6,
            transicao: 2.0,
            inclinacao_max: 35.0,
            variacao: 0.3,
            granular: true,
        }
    }
}

/// Leito escavado no relevo: o caminho de um rio ou, com um ponto só, a bacia de um lago. Só abaixa o chão,
/// nunca o levanta. A água entra por cima, com o gerador `agua`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LeitoSpec {
    /// Linha do meio no mundo. O `y` é a altura do fundo ali: subir o `y` num ponto faz um vau.
    pub pontos: Vec<Vec3>,
    /// Largura do fundo plano em cada ponto, m (a última vale para os que faltarem).
    pub larguras: Vec<f32>,
    /// Largura de cada margem, do fundo ao chão de fora, m.
    pub margem: f32,
}

impl LeitoSpec {
    /// Retângulo em (x, z) fora do qual o leito não muda nada: quem escava muitas amostras pula o leito por ele.
    pub fn caixa(&self) -> (Vec2, Vec2) {
        let maior = self.larguras.iter().copied().fold(0.0, f32::max);
        let maior = if self.larguras.is_empty() { 1.0 } else { maior };
        let borda = Vec2::splat(maior * 0.5 + self.margem.max(1e-3));
        let (mut min, mut max) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for p in &self.pontos {
            let q = Vec2::new(p.x, p.z);
            min = min.min(q - borda);
            max = max.max(q + borda);
        }
        (min, max)
    }

    /// Altura do chão em (x, z) depois de escavar; `antes` é a altura que havia (no mundo).
    pub fn escavar(&self, x: f32, z: f32, antes: f32) -> f32 {
        let q = Vec2::new(x, z);
        let largura = |i: usize| {
            self.larguras
                .get(i)
                .or(self.larguras.last())
                .copied()
                .unwrap_or(1.0)
        };
        let margem = self.margem.max(1e-3);
        let mut y = antes;
        for i in 0..self.pontos.len() {
            // o último ponto fecha o trecho anterior; sozinho, é um círculo
            if i + 1 == self.pontos.len() && i > 0 {
                break;
            }
            let j = (i + 1).min(self.pontos.len() - 1);
            let (a, b) = (self.pontos[i], self.pontos[j]);
            let (pa, pb) = (Vec2::new(a.x, a.z), Vec2::new(b.x, b.z));
            let borda = Vec2::splat(largura(i).max(largura(j)) * 0.5 + margem);
            if q.cmplt(pa.min(pb) - borda).any() || q.cmpgt(pa.max(pb) + borda).any() {
                continue;
            }
            let ab = pb - pa;
            let u = ((q - pa).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let meia = (largura(i) + (largura(j) - largura(i)) * u) * 0.5;
            let t = (((q - pa - ab * u).length() - meia) / margem).max(0.0);
            if t < 1.0 {
                let fundo = a.y + (b.y - a.y) * u;
                y = y.min(fundo + (antes - fundo).max(0.0) * smoothstep(0.0, 1.0, t));
            }
        }
        y
    }
}

/// Parâmetros do terreno (RON).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainParams {
    /// Versão do formato.
    pub versao: u32,
    /// Extensão em X e Z, m.
    pub tamanho: Vec2,
    /// Lado da célula do mapa de alturas, m.
    pub resolucao: f32,
    /// Canto mínimo (x, z) e altura de referência (y), m.
    pub origem: Vec3,
    /// Seed do ruído.
    pub seed: u64,
    /// Oitavas do fBm.
    pub oitavas: u32,
    /// Frequência da oitava base, ciclos por metro.
    pub frequencia: f32,
    /// Multiplicador de frequência por oitava.
    pub lacunaridade: f32,
    /// Multiplicador de amplitude por oitava.
    pub ganho: f32,
    /// Desnível máximo, m.
    pub escala_altura: f32,
    /// Mistura de ruído com cristas (montanhas), 0..1.
    pub cristas: f32,
    /// Distorção de domínio, m.
    pub distorcao: f32,
    /// Gera perfil 1D para o modo 2D.
    pub perfil_2d: bool,
    /// Plano do perfil 2D.
    pub plano_z: f32,
    /// Material da rocha (embasamento).
    pub rocha: String,
    /// Camadas de solo, de cima para baixo.
    pub camadas: Vec<SoilLayerSpec>,
    /// Leitos de rio e bacias de lago escavados no relevo.
    pub leitos: Vec<LeitoSpec>,
}

impl Default for TerrainParams {
    fn default() -> Self {
        Self {
            versao: crate::GENERATOR_FORMAT_VERSION,
            tamanho: Vec2::new(256.0, 256.0),
            resolucao: 1.0,
            origem: Vec3::new(-128.0, 0.0, -128.0),
            seed: 1,
            oitavas: 6,
            frequencia: 1.0 / 96.0,
            lacunaridade: 2.0,
            ganho: 0.5,
            escala_altura: 40.0,
            cristas: 0.35,
            distorcao: 12.0,
            perfil_2d: false,
            plano_z: 0.0,
            rocha: "pedra".into(),
            leitos: Vec::new(),
            camadas: vec![
                SoilLayerSpec {
                    material: "neve".into(),
                    espessura: 0.6,
                    altitude_min: 26.0,
                    transicao: 3.0,
                    inclinacao_max: 40.0,
                    variacao: 0.4,
                    ..SoilLayerSpec::default()
                },
                SoilLayerSpec {
                    material: "areia".into(),
                    espessura: 1.2,
                    altitude_max: 11.0,
                    transicao: 2.0,
                    inclinacao_max: 20.0,
                    ..SoilLayerSpec::default()
                },
                SoilLayerSpec {
                    material: "terra".into(),
                    espessura: 1.5,
                    altitude_max: 34.0,
                    transicao: 4.0,
                    inclinacao_max: 38.0,
                    variacao: 0.35,
                    ..SoilLayerSpec::default()
                },
            ],
        }
    }
}

/// Camada de solo gerada: espessura por amostra do mapa de alturas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoilLayer {
    /// Material.
    pub material: String,
    /// Vira partícula granular na região ativa.
    pub granular: bool,
    /// Espessura por amostra (mesmo layout de `Heightfield::heights`), m.
    pub thickness: Vec<f32>,
}

/// Estatísticas do terreno.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerrainStats {
    /// Altura mínima, m.
    pub min: f32,
    /// Altura máxima, m.
    pub max: f32,
    /// Altura média, m.
    pub mean: f32,
    /// Desvio padrão da altura, m.
    pub std_dev: f32,
    /// Inclinação média, graus.
    pub mean_slope_deg: f32,
    /// Fração da área por material de superfície.
    pub surface_fraction: BTreeMap<String, f32>,
    /// Por camada: (material, fração da área coberta, espessura média onde existe, m).
    pub layers: Vec<(String, f32, f32)>,
}

/// Terreno gerado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Terrain {
    /// Mapa de alturas da superfície (topo do solo).
    pub heightfield: Heightfield,
    /// Camadas de solo, de cima para baixo.
    pub layers: Vec<SoilLayer>,
    /// Material da rocha abaixo das camadas.
    pub bedrock: String,
    /// Perfil 2D (`nz = 1`).
    pub profile_2d: bool,
    /// Plano do perfil 2D.
    pub plane_z: f32,
}

impl Terrain {
    /// Gera o terreno.
    pub fn generate(params: &TerrainParams) -> Result<Terrain, GenError> {
        crate::spec::migrate_version(params.versao)?;
        let res = params.resolucao;
        if !(res.is_finite() && res > 0.0) {
            return Err(GenError::InvalidParam(format!(
                "resolução {res} deve ser positiva"
            )));
        }
        if !(params.tamanho.x > 0.0 && (params.perfil_2d || params.tamanho.y > 0.0)) {
            return Err(GenError::InvalidParam("tamanho deve ser positivo".into()));
        }
        let nx = (params.tamanho.x / res).round() as u64 + 1;
        let nz = if params.perfil_2d {
            1
        } else {
            (params.tamanho.y / res).round() as u64 + 1
        };
        if nx * nz > 64_000_000 {
            return Err(GenError::TooLarge {
                cells: nx * nz,
                limit: 64_000_000,
            });
        }
        let (nx, nz) = (nx as usize, nz as usize);
        let origin_z = if params.perfil_2d {
            params.plano_z
        } else {
            params.origem.z
        };
        let noise = Noise::new(params.seed);
        let octs = Octaves {
            octaves: params.oitavas.max(1),
            lacunarity: params.lacunaridade,
            gain: params.ganho,
        };
        let warp_octs = Octaves { octaves: 3, ..octs };
        let cristas = params.cristas.clamp(0.0, 1.0);
        let heights: Vec<f32> = (0..nz)
            .into_par_iter()
            .flat_map_iter(|iz| {
                let noise = &noise;
                (0..nx).map(move |ix| {
                    let x = params.origem.x + ix as f32 * res;
                    let z = origin_z + iz as f32 * res;
                    let mut p = Vec2::new(x, z) * params.frequencia;
                    if params.distorcao != 0.0 {
                        p = noise.warp2(
                            NoiseBasis::Perlin,
                            p,
                            params.distorcao * params.frequencia,
                            &warp_octs,
                        );
                    }
                    let f = noise.fbm2(NoiseBasis::Perlin, p, &octs) * 0.5 + 0.5;
                    let r = noise.ridged2(NoiseBasis::Simplex, p * 0.75, &octs);
                    let y = (f + (r - f) * cristas) * params.escala_altura;
                    if params.leitos.is_empty() {
                        return y;
                    }
                    params
                        .leitos
                        .iter()
                        .fold(y + params.origem.y, |y, l| l.escavar(x, z, y))
                        - params.origem.y
                })
            })
            .collect();
        let heightfield = Heightfield {
            origin: Vec3::new(params.origem.x, params.origem.y, origin_z),
            cell: res,
            nx: nx as u32,
            nz: nz as u32,
            heights,
        };

        let slope = slope_grid(&heightfield);
        let layers = params
            .camadas
            .iter()
            .enumerate()
            .map(|(li, spec)| {
                let lnoise = Noise::new(params.seed.wrapping_add(1 + li as u64 * 7919));
                let thickness: Vec<f32> = (0..nx * nz)
                    .into_par_iter()
                    .map(|k| {
                        let ix = k % nx;
                        let iz = k / nx;
                        let y = heightfield.heights[k] + heightfield.origin.y;
                        let t = spec.transicao.max(1e-3);
                        let alt = smoothstep(spec.altitude_min - t, spec.altitude_min, y)
                            * (1.0 - smoothstep(spec.altitude_max, spec.altitude_max + t, y));
                        let sl = 1.0
                            - smoothstep(spec.inclinacao_max - 8.0, spec.inclinacao_max, slope[k]);
                        let x = params.origem.x + ix as f32 * res;
                        let z = origin_z + iz as f32 * res;
                        let n = lnoise.fbm2(
                            NoiseBasis::Perlin,
                            Vec2::new(x, z) * params.frequencia * 4.0,
                            &Octaves::default(),
                        );
                        let var = (1.0 + spec.variacao * n).max(0.0);
                        (spec.espessura * alt * sl * var).max(0.0)
                    })
                    .collect();
                SoilLayer {
                    material: spec.material.clone(),
                    granular: spec.granular,
                    thickness,
                }
            })
            .collect();
        Ok(Terrain {
            heightfield,
            layers,
            bedrock: params.rocha.clone(),
            profile_2d: params.perfil_2d,
            plane_z: params.plano_z,
        })
    }

    fn bilinear(&self, grid: &[f32], x: f32, z: f32) -> f32 {
        let h = &self.heightfield;
        let fx = (x - h.origin.x) / h.cell;
        let fz = (z - h.origin.z) / h.cell;
        let ix = fx.floor();
        let iz = fz.floor();
        let tx = fx - ix;
        let tz = fz - iz;
        let at = |i: i64, k: i64| {
            let i = i.clamp(0, h.nx as i64 - 1) as usize;
            let k = k.clamp(0, h.nz as i64 - 1) as usize;
            grid[k * h.nx as usize + i]
        };
        let (ix, iz) = (ix as i64, iz as i64);
        let a = at(ix, iz) + (at(ix + 1, iz) - at(ix, iz)) * tx;
        let b = at(ix, iz + 1) + (at(ix + 1, iz + 1) - at(ix, iz + 1)) * tx;
        a + (b - a) * tz
    }

    /// Altura da superfície no ponto (x, z) do mundo.
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        self.heightfield.height_at(x, z)
    }

    /// Normal da superfície.
    pub fn normal_at(&self, x: f32, z: f32) -> Vec3 {
        self.heightfield.normal_at(x, z)
    }

    /// Inclinação da superfície, graus.
    pub fn slope_deg_at(&self, x: f32, z: f32) -> f32 {
        self.normal_at(x, z).y.clamp(-1.0, 1.0).acos().to_degrees()
    }

    /// Espessura da camada `layer` no ponto (x, z), m.
    pub fn layer_thickness(&self, layer: usize, x: f32, z: f32) -> f32 {
        self.layers
            .get(layer)
            .map(|l| self.bilinear(&l.thickness, x, z).max(0.0))
            .unwrap_or(0.0)
    }

    /// Material na profundidade `depth` (m abaixo da superfície) no ponto (x, z).
    /// Camadas com menos de 1 mm são ignoradas.
    pub fn material_at(&self, x: f32, z: f32, depth: f32) -> &str {
        let mut top = 0.0;
        for (i, l) in self.layers.iter().enumerate() {
            let t = self.layer_thickness(i, x, z);
            if t > 1e-3 && depth < top + t {
                return &l.material;
            }
            top += t;
        }
        &self.bedrock
    }

    /// Material da superfície no ponto (x, z).
    pub fn surface_material(&self, x: f32, z: f32) -> &str {
        self.material_at(x, z, 0.0)
    }

    /// Profundidade total das camadas granulares contínuas a partir da superfície, m.
    pub fn granular_depth(&self, x: f32, z: f32) -> f32 {
        let mut d = 0.0;
        for (i, l) in self.layers.iter().enumerate() {
            if !l.granular {
                break;
            }
            d += self.layer_thickness(i, x, z);
        }
        d
    }

    fn granular_depth_sample(&self, k: usize) -> f32 {
        let mut d = 0.0;
        for l in &self.layers {
            if !l.granular {
                break;
            }
            d += l.thickness[k].max(0.0);
        }
        d
    }

    /// Colisor estático da superfície inteira; o material é o de superfície mais comum.
    pub fn collider(&self, registry: &MaterialRegistry) -> StaticCollider {
        StaticCollider {
            shape: Collider::Heightfield(self.heightfield.clone()),
            material: registry.id(self.dominant_surface()),
        }
    }

    /// Material de superfície mais comum (a rocha, se não houver camadas).
    fn dominant_surface(&self) -> &str {
        let stats = self.stats();
        let dominant = stats
            .surface_fraction
            .iter()
            .fold(None::<(&String, f32)>, |acc, (m, f)| match acc {
                Some((_, best)) if best >= *f => acc,
                _ => Some((m, *f)),
            })
            .map(|(m, _)| m.to_string())
            .unwrap_or_else(|| self.bedrock.clone());
        // devolve uma fatia do próprio terreno (nome da camada ou da rocha)
        self.layers
            .iter()
            .map(|l| l.material.as_str())
            .chain(std::iter::once(self.bedrock.as_str()))
            .find(|m| *m == dominant)
            .unwrap_or(&self.bedrock)
    }

    /// Mapa de alturas com o solo granular removido dentro de `region` (em x, z): é a rocha
    /// onde as partículas de [`Terrain::soil_particles`] se apoiam. A espessura removida é
    /// arredondada para múltiplos de `spacing`, como nas partículas.
    pub fn active_heightfield(&self, region: &Aabb, spacing: f32) -> Heightfield {
        let mut hf = self.heightfield.clone();
        let s = spacing.max(1e-4);
        let nx = hf.nx as usize;
        for k in 0..hf.heights.len() {
            let x = hf.origin.x + (k % nx) as f32 * hf.cell;
            let z = hf.origin.z + (k / nx) as f32 * hf.cell;
            let inside_z = self.profile_2d || (z >= region.min.z && z <= region.max.z);
            if x >= region.min.x && x <= region.max.x && inside_z {
                let n = (self.granular_depth_sample(k) / s).round();
                hf.heights[k] -= n * s;
            }
        }
        hf
    }

    /// Colisor da rocha com o solo removido na região ativa. O material é o de superfície mais
    /// comum (como em [`Terrain::collider`]), não o da rocha: fora da região ativa o mapa de
    /// alturas é o chão que se vê, e com o material da rocha o terreno inteiro aparecia cinza e
    /// só o retângulo de partículas tinha cor de terra.
    pub fn collider_with_active_region(
        &self,
        region: &Aabb,
        spacing: f32,
        registry: &MaterialRegistry,
    ) -> StaticCollider {
        StaticCollider {
            shape: Collider::Heightfield(self.active_heightfield(region, spacing)),
            material: registry.id(self.dominant_surface()),
        }
    }

    /// Partículas granulares da superfície dentro de `region` (camadas granulares contínuas a
    /// partir do topo), em colunas alinhadas a múltiplos de `spacing`. No perfil 2D só a fatia
    /// `z = plano_z`. Cada coluna começa na rocha de [`Terrain::active_heightfield`] (mesma
    /// região e espaçamento) — no ponto mais alto dela sob a pegada da partícula, para que
    /// nenhuma nasça enterrada na rampa da borda da região ou numa encosta (o solver as
    /// expulsaria a metros por segundo no primeiro quadro) — e sobe até a superfície
    /// (arredondada para partículas inteiras). Cada partícula tem raio `spacing / 2` e o
    /// material da camada na sua profundidade.
    pub fn soil_particles(&self, region: &Aabb, spacing: f32) -> ParticleAsset {
        self.soil_columns(region, spacing, 0.0)
    }

    /// Como [`Terrain::soil_particles`], enchendo também a rampa em volta da região (uma célula do
    /// mapa de alturas, onde a rocha rebaixada volta à altura cheia). Sem isto a rampa fica vazia e o
    /// solo aparece como uma placa saltada, com um rego em volta. Na rampa a coluna nunca passa do
    /// terreno: o topo fica rente ou um pouco abaixo.
    pub fn soil_particles_to_edge(&self, region: &Aabb, spacing: f32) -> ParticleAsset {
        self.soil_columns(region, spacing, self.heightfield.cell)
    }

    fn soil_columns(&self, region: &Aabb, spacing: f32, borda: f32) -> ParticleAsset {
        let mut asset = ParticleAsset::new("solo");
        if !(spacing.is_finite() && spacing > 0.0) {
            return asset;
        }
        let s = spacing;
        let rock = self.active_heightfield(region, s);
        // colunas meio espaçamento para dentro da borda: a rocha volta à altura cheia em rampa
        // a partir do último vértice rebaixado, e uma coluna em cima dele nasceria metade na
        // rampa
        let m = s * 0.5 - borda;
        let i0 = ((region.min.x + m) / s).ceil() as i64;
        let i1 = ((region.max.x - m) / s).floor() as i64;
        let (k0, k1) = if self.profile_2d {
            (0, 0)
        } else {
            (
                ((region.min.z + m) / s).ceil() as i64,
                ((region.max.z - m) / s).floor() as i64,
            )
        };
        for kz in k0..=k1 {
            let z = if self.profile_2d {
                self.plane_z
            } else {
                kz as f32 * s
            };
            for ix in i0..=i1 {
                let x = ix as f32 * s;
                let top = self.height_at(x, z);
                let base = if borda > 0.0 {
                    rock_touching(&rock, x, z, s * 0.5, self.profile_2d)
                } else {
                    rock_under(&rock, x, z, s * 0.5, self.profile_2d)
                };
                let dentro = x >= region.min.x
                    && x <= region.max.x
                    && (self.profile_2d || (z >= region.min.z && z <= region.max.z));
                let cabem = (top - base) / s;
                let n = if dentro { cabem.round() } else { cabem.floor() };
                let n = n.max(0.0) as i64;
                for k in 0..n {
                    let y = base + (k as f32 + 0.5) * s;
                    if y < region.min.y || y > region.max.y {
                        continue;
                    }
                    let depth = top - y;
                    let m = self.material_at(x, z, depth).to_string();
                    let mi = asset.material_index(&m);
                    asset.particles.push(AssetParticle {
                        pos: Vec3::new(x, y, z),
                        radius: s * 0.5,
                        material: mi,
                        phase: Phase::Solid,
                        depth,
                    });
                }
            }
        }
        asset
    }

    /// Estatísticas de altura, inclinação e cobertura das camadas.
    pub fn stats(&self) -> TerrainStats {
        let h = &self.heightfield;
        let n = h.heights.len().max(1);
        let (mut min, mut max, mut sum) = (f32::INFINITY, f32::NEG_INFINITY, 0.0f64);
        for &v in &h.heights {
            let y = v + h.origin.y;
            min = min.min(y);
            max = max.max(y);
            sum += y as f64;
        }
        let mean = (sum / n as f64) as f32;
        let var = h
            .heights
            .iter()
            .map(|&v| {
                let d = (v + h.origin.y - mean) as f64;
                d * d
            })
            .sum::<f64>()
            / n as f64;
        let slope = slope_grid(h);
        let mean_slope = (slope.iter().map(|&s| s as f64).sum::<f64>() / n as f64) as f32;
        let mut surface: BTreeMap<String, f32> = BTreeMap::new();
        for k in 0..h.heights.len() {
            let mut name = self.bedrock.as_str();
            for l in &self.layers {
                if l.thickness[k] > 1e-3 {
                    name = &l.material;
                    break;
                }
            }
            *surface.entry(name.to_string()).or_insert(0.0) += 1.0 / n as f32;
        }
        let layers = self
            .layers
            .iter()
            .map(|l| {
                let present: Vec<f32> = l.thickness.iter().copied().filter(|&t| t > 1e-3).collect();
                let cover = present.len() as f32 / n as f32;
                let mean_t = if present.is_empty() {
                    0.0
                } else {
                    present.iter().sum::<f32>() / present.len() as f32
                };
                (l.material.clone(), cover, mean_t)
            })
            .collect();
        TerrainStats {
            min,
            max,
            mean,
            std_dev: var.sqrt() as f32,
            mean_slope_deg: mean_slope,
            surface_fraction: surface,
            layers,
        }
    }
}

/// Inclinação por amostra (graus), por diferenças centrais.
fn slope_grid(h: &Heightfield) -> Vec<f32> {
    let nx = h.nx as usize;
    let nz = h.nz as usize;
    let at = |i: i64, k: i64| {
        let i = i.clamp(0, nx as i64 - 1) as usize;
        let k = k.clamp(0, nz as i64 - 1) as usize;
        h.heights[k * nx + i]
    };
    (0..nx * nz)
        .map(|k| {
            let (i, z) = ((k % nx) as i64, (k / nx) as i64);
            let dx = (at(i + 1, z) - at(i - 1, z)) / (2.0 * h.cell);
            let dz = if nz > 1 {
                (at(i, z + 1) - at(i, z - 1)) / (2.0 * h.cell)
            } else {
                0.0
            };
            (dx * dx + dz * dz).sqrt().atan().to_degrees()
        })
        .collect()
}

/// Altura mais alta da rocha sob a pegada de uma partícula de raio `r` em `(x, z)` (centro e oito
/// pontos em volta; no perfil 2D só ao longo de x).
fn rock_under(rock: &Heightfield, x: f32, z: f32, r: f32, d2: bool) -> f32 {
    let mut h = rock.height_at(x, z);
    let d = r * 0.95;
    let diag = d * std::f32::consts::FRAC_1_SQRT_2;
    let pontos: &[(f32, f32)] = if d2 {
        &[(-1.0, 0.0), (1.0, 0.0)]
    } else {
        &[
            (-1.0, 0.0),
            (1.0, 0.0),
            (0.0, -1.0),
            (0.0, 1.0),
            (-1.0, -1.0),
            (-1.0, 1.0),
            (1.0, -1.0),
            (1.0, 1.0),
        ]
    };
    for &(a, b) in pontos {
        let (ox, oz) = if a != 0.0 && b != 0.0 {
            (a * diag, b * diag)
        } else {
            (a * d, b * d)
        };
        // a rocha é uma superfície contínua: a partícula de raio r encosta nela onde a altura
        // somada à distância vertical da esfera naquele ponto é maior
        let queda = r - (r * r - (ox * ox + oz * oz)).max(0.0).sqrt();
        h = h.max(rock.height_at(x + ox, z + oz) - queda);
    }
    h
}

/// Como [`rock_under`], olhando a pegada inteira, e não só a beira dela: numa rampa, quem encosta é o
/// meio do caminho entre o centro e a beira, e sem ele a esfera nasce alguns centímetros dentro da rocha.
fn rock_touching(rock: &Heightfield, x: f32, z: f32, r: f32, d2: bool) -> f32 {
    let mut h = rock.height_at(x, z);
    let direcoes = if d2 { 2 } else { 16 };
    for anel in 1..=9 {
        let d = r * anel as f32 * 0.1;
        let queda = r - (r * r - d * d).sqrt();
        for k in 0..direcoes {
            let (sen, cos) = (k as f32 * std::f32::consts::TAU / direcoes as f32).sin_cos();
            h = h.max(rock.height_at(x + d * cos, z + d * sen) - queda);
        }
    }
    h
}

#[cfg(test)]
mod testes {
    use super::*;

    fn plano(leitos: Vec<LeitoSpec>) -> Terrain {
        Terrain::generate(&TerrainParams {
            tamanho: Vec2::splat(20.0),
            resolucao: 0.5,
            origem: Vec3::new(-10.0, 3.0, -10.0),
            escala_altura: 0.0,
            leitos,
            ..TerrainParams::default()
        })
        .expect("terreno")
    }

    #[test]
    fn borda_cheia_so_acrescenta_na_rampa_e_nunca_passa_do_terreno() {
        let t = Terrain::generate(&TerrainParams {
            tamanho: Vec2::splat(20.0),
            resolucao: 1.0,
            origem: Vec3::new(-10.0, 3.0, -10.0),
            escala_altura: 0.0,
            camadas: vec![SoilLayerSpec {
                material: "terra".into(),
                espessura: 0.5,
                variacao: 0.0,
                granular: true,
                ..SoilLayerSpec::default()
            }],
            ..TerrainParams::default()
        })
        .expect("terreno");
        let r = Aabb::new(Vec3::new(-3.0, 0.0, -3.0), Vec3::new(3.0, 6.0, 3.0));
        let s = 0.125;
        let (sem, com) = (
            t.soil_particles(&r, s).particles,
            t.soil_particles_to_edge(&r, s).particles,
        );
        let fora = |p: &AssetParticle| p.pos.x.abs() > 3.0 || p.pos.z.abs() > 3.0;
        assert!(!sem.iter().any(fora));
        // dentro da região nada muda, além da coluna que caía na borda
        assert!(sem.iter().all(|p| com.iter().any(|q| q.pos == p.pos)));
        let rampa: Vec<_> = com.iter().filter(|p| fora(p)).collect();
        assert!(rampa.len() > 500, "{} na rampa", rampa.len());
        let topo = t.height_at(0.0, 0.0);
        assert!(rampa.iter().all(|p| p.pos.y + p.radius <= topo + 1e-3));
        // ninguém nasce dentro da rampa: o solver o expulsaria a metros por segundo
        let rocha = Collider::Heightfield(t.active_heightfield(&r, s));
        let pior = (com
            .iter()
            .map(|p| p.radius - rocha.signed_distance(p.pos).0))
        .fold(0.0, f32::max);
        assert!(pior < 0.003, "{pior} m dentro da rampa");
    }

    #[test]
    fn leito_escava_ate_o_fundo_com_vau_e_so_abaixa() {
        let rio = LeitoSpec {
            pontos: vec![
                Vec3::new(-8.0, 1.0, 0.0),
                Vec3::new(0.0, 2.5, 0.0),
                Vec3::new(8.0, 1.0, 0.0),
            ],
            larguras: vec![2.0],
            margem: 1.0,
        };
        let bacia = LeitoSpec {
            pontos: vec![Vec3::new(0.0, 0.0, 7.0)],
            larguras: vec![2.0],
            margem: 1.0,
        };
        let alto = LeitoSpec {
            pontos: vec![Vec3::new(0.0, 9.0, -7.0)],
            larguras: vec![2.0],
            margem: 1.0,
        };
        let t = plano(vec![rio, bacia, alto]);
        let perto = |x: f32, z: f32, y: f32| {
            let h = t.height_at(x, z);
            assert!((h - y).abs() < 1e-3, "({x}, {z}): {h}, esperado {y}");
        };
        perto(-8.0, 0.0, 1.0);
        perto(0.0, 0.0, 2.5);
        perto(-8.0, 1.0, 1.0);
        perto(-8.0, 1.5, 2.0);
        perto(-8.0, 2.5, 3.0);
        perto(0.0, 7.0, 0.0);
        // fundo acima do chão não levanta nada
        perto(0.0, -7.0, 3.0);
    }

    #[test]
    fn fora_da_caixa_o_leito_nao_muda_nada() {
        let l = LeitoSpec {
            pontos: vec![
                Vec3::new(-5.0, -1.0, -4.0),
                Vec3::new(1.0, -2.0, 3.0),
                Vec3::new(6.0, -1.0, 2.0),
            ],
            larguras: vec![1.0, 3.0],
            margem: 1.5,
        };
        let (min, max) = l.caixa();
        assert_eq!((min, max), (Vec2::new(-8.0, -7.0), Vec2::new(9.0, 6.0)));
        let mut escavadas = 0;
        for i in 0..200 {
            for k in 0..200 {
                let q = Vec2::new(i as f32 * 0.1 - 10.0, k as f32 * 0.1 - 10.0);
                if l.escavar(q.x, q.y, 1.0) != 1.0 {
                    escavadas += 1;
                    assert!(q.cmpge(min).all() && q.cmple(max).all(), "{q}");
                }
            }
        }
        assert!(escavadas > 1000);
    }

    #[test]
    fn sem_leito_o_terreno_nao_muda() {
        let p = TerrainParams::default();
        let longe = TerrainParams {
            leitos: vec![LeitoSpec {
                pontos: vec![Vec3::new(9000.0, 0.0, 0.0)],
                ..LeitoSpec::default()
            }],
            ..p.clone()
        };
        let (a, b) = (Terrain::generate(&p), Terrain::generate(&longe));
        assert_eq!(a.expect("terreno"), b.expect("terreno"));
    }
}
