//! Preparação na CPU de cada quadro: instâncias de partículas, linhas de depuração e uniforms.

use super::sombras::{CASCATAS, VistaSombra};
use super::types::{FrameUniform, LineInstance, MeshVertex, ParticleInstance, unorm8, unorm16};
use super::visao::Tronco;
use crate::agua::Gota;
use crate::debug::{ColorMap, DebugView, ScalarOverlay};
use crate::pose::CameraPose;
use crate::scene::{
    Dim, ParticleKind, RenderParticle, RenderScene, SurfaceMesh, SurfaceStyle, VisualMesh,
    VisualMeshKind,
};
use crate::sky::SkyState;
use crate::terrain::TerrainMesh;
use glam::{Mat4, Vec3, Vec4};
use rayon::prelude::*;
use sim_core::Aabb;

/// Onde uma partícula aparece no quadro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Cat {
    #[default]
    Ignorar,
    /// Opaca, só na imagem (longe demais para sombra).
    Vista,
    /// Opaca, na imagem e nas sombras.
    VistaSombra,
    /// Opaca fora da vista: só projeta sombra.
    Sombra,
    Gas,
    Liquida,
}

/// Quem aparece: descarte por visão e distância.
pub(crate) struct Alcance {
    pub tronco: Tronco,
    pub olho: Vec3,
    pub desenho: f32,
    pub sombra: f32,
}

/// Partículas do quadro por categoria. Os vetores são reaproveitados: em regime nada é alocado.
#[derive(Default)]
pub(crate) struct PackedParticles {
    classes: Vec<(Cat, ParticleInstance)>,
    /// Opacas na ordem só vista, vista e sombra, só sombra.
    pub opaque: Vec<ParticleInstance>,
    /// Posição e raio na CPU de cada opaca.
    pub origem: Vec<Vec4>,
    so_vista: usize,
    com_sombra: usize,
    pub gas: Vec<ParticleInstance>,
    pub gotas: Vec<Gota>,
    /// Instâncias da máscara do contorno.
    pub contorno: Vec<ParticleInstance>,
    pub cobertas: usize,
    pub bounds: Option<Aabb>,
}

impl PackedParticles {
    /// Faixa das opacas que aparecem na imagem.
    pub(crate) fn vistas(&self) -> std::ops::Range<u32> {
        0..(self.so_vista + self.com_sombra) as u32
    }

    /// Faixa das opacas que projetam sombra.
    pub(crate) fn sombras(&self) -> std::ops::Range<u32> {
        self.so_vista as u32..self.opaque.len() as u32
    }
}

fn instance(p: &RenderParticle, color: [f32; 4], debug: bool) -> ParticleInstance {
    let m = &p.material;
    let emission = if debug { 0.0 } else { m.emission / 16.0 };
    ParticleInstance {
        pos_radius: [p.position.x, p.position.y, p.position.z, p.radius],
        color: [
            unorm16(color[0]),
            unorm16(color[1]),
            unorm16(color[2]),
            unorm16(color[3]),
        ],
        material: [
            unorm8(m.roughness),
            unorm8(emission),
            unorm8(m.opacity),
            p.highlight.code() * 127,
        ],
        state: [
            unorm8(p.state.wet),
            unorm8(p.state.burnt),
            unorm8(p.state.frozen),
            p.kind.code()
                | if debug { 1 << 4 } else { 0 }
                | if m.state_tinted { 1 << 5 } else { 0 },
        ],
    }
}

/// Escalar de depuração da visualização ativa.
pub(crate) fn heatmap_overlay(scene: &RenderScene, view: DebugView) -> Option<&ScalarOverlay> {
    match view {
        DebugView::Temperatura => scene.overlays.temperature.as_ref(),
        DebugView::Umidade => scene.overlays.moisture.as_ref(),
        DebugView::Tensao => scene.overlays.stress.as_ref(),
        _ => None,
    }
}

/// Cor do volume e absorção de uma partícula de líquido.
fn gota(id: u32, p: &RenderParticle) -> Gota {
    let (tinta, densidade) = if p.kind == ParticleKind::LiquidoDenso {
        ([p.color[0], p.color[1], p.color[2], 45.0], 1.0)
    } else {
        // cor e absorção do material de cada partícula; onde dois líquidos se tocam os vértices
        // misturam. Acima de 1, a densidade leva a emissão (lava)
        let cor = Vec3::new(p.color[0], p.color[1], p.color[2]);
        let (c, absorcao) = crate::scene::volume_do_liquido(cor, p.material.opacity);
        let turvo = crate::scene::turbidez(p.material.opacity);
        let denso = if p.material.emission > 0.0 {
            1.0 + p.material.emission
        } else {
            turvo
        };
        ([c[0], c[1], c[2], absorcao], denso)
    };
    Gota {
        id,
        pos: p.position,
        raio: p.radius,
        tinta,
        densidade,
        fio: fio_da_gota(p.velocidade, p.radius),
        espuma: (((p.velocidade.length() - 1.6) / 4.0).clamp(0.0, 1.0) * 4.0).round() * 0.25,
    }
}

/// Metade do fio de uma gota que corre: o que ela anda em 1/40 s, até dois raios e meio. Devagar,
/// continua redonda e a superfície fica parada.
fn fio_da_gota(v: Vec3, raio: f32) -> Vec3 {
    let rapidez = v.length();
    let meio = ((rapidez - 1.2) * 0.0125).clamp(0.0, 2.5 * raio);
    v.normalize_or_zero() * meio
}

/// Separa as partículas e monta as instâncias. `hide_covered` esconde as desenhadas por malhas
/// visuais ([`RenderScene::covered`]). `solver` = a posição sai do buffer do solver.
pub(crate) fn pack_particles(
    out: &mut PackedParticles,
    scene: &RenderScene,
    view: DebugView,
    reconstruct: bool,
    hide_covered: bool,
    solver: bool,
    alcance: &Alcance,
) {
    let heat = view.is_heatmap();
    let overlay = heatmap_overlay(scene, view);
    let covered = &scene.covered;
    let plano = scene.dim == Dim::D2;
    let coberta = |i: usize| hide_covered && covered.get(i).copied().unwrap_or(false);
    scene
        .particles
        .par_iter()
        .enumerate()
        .with_min_len(1024)
        .map(|(i, p)| {
            let nada = (Cat::Ignorar, ParticleInstance::default());
            if !(p.position.is_finite() && p.radius.is_finite() && p.radius > 0.0) || coberta(i) {
                return nada;
            }
            if p.kind.e_liquido() && reconstruct && !heat {
                return (Cat::Liquida, nada.1);
            }
            // o sprite de gás é maior que a partícula
            let coluna = p.kind == ParticleKind::Coluna;
            let gas = coluna || p.kind == ParticleKind::Gas;
            let raio = if coluna {
                (p.radius * ESCALA_GAS).hypot(p.velocidade.y)
            } else if gas {
                p.radius * ESCALA_GAS
            } else {
                p.radius
            };
            let vista = alcance.tronco.ve_esfera(p.position, raio);
            let d = p.position.distance(alcance.olho) - raio;
            let cat = if gas {
                if !vista {
                    return nada;
                }
                Cat::Gas
            } else {
                // grande demais para sumir com a distância (rocha, nuvem de blocos)
                let longe = !plano && d > alcance.desenho.max(p.radius * 1000.0);
                match (vista && !longe, !plano && d <= alcance.sombra) {
                    (true, true) => Cat::VistaSombra,
                    (true, false) => Cat::Vista,
                    (false, true) => Cat::Sombra,
                    (false, false) => return nada,
                }
            };
            let color = if heat {
                match overlay.and_then(|o| o.values.get(i).map(|v| (o, *v))) {
                    Some((o, v)) => {
                        let c = o.colormap.map(v, o.range);
                        [c[0], c[1], c[2], 1.0]
                    }
                    None => [0.3, 0.3, 0.3, 1.0],
                }
            } else {
                p.color
            };
            let mut inst = instance(p, color, heat);
            if coluna {
                // vezes a meia largura desenhada, em 1/64: a cor da coluna não usa a transparência
                let vezes = p.velocidade.y / (p.radius * ESCALA_GAS).max(1e-3);
                inst.color[3] = unorm16(vezes / 64.0);
            }
            // posição lida direto do solver: a instância só leva o índice
            if !gas
                && solver
                && let Some(&k) = scene.indices_sim.get(i).filter(|k| **k != u32::MAX)
            {
                inst.pos_radius = [f32::from_bits(k), 0.0, 0.0, p.radius];
                inst.state[3] |= DO_SOLVER;
            }
            (cat, inst)
        })
        .collect_into_vec(&mut out.classes);

    out.opaque.clear();
    out.origem.clear();
    out.gas.clear();
    out.gotas.clear();
    out.contorno.clear();
    let mut caixa = Aabb::EMPTY;
    for alvo in [Cat::Vista, Cat::VistaSombra, Cat::Sombra] {
        let antes = out.opaque.len();
        for ((cat, inst), p) in out.classes.iter().zip(&scene.particles) {
            if *cat == alvo {
                out.opaque.push(*inst);
                out.origem.push(p.position.extend(p.radius));
                let (p, r) = (p.position, Vec3::splat(p.radius));
                caixa.grow(p - r);
                caixa.grow(p + r);
            }
        }
        let n = out.opaque.len() - antes;
        match alvo {
            Cat::Vista => out.so_vista = n,
            Cat::VistaSombra => out.com_sombra = n,
            _ => {}
        }
    }
    for (i, ((cat, inst), p)) in out.classes.iter().zip(&scene.particles).enumerate() {
        match cat {
            Cat::Gas => out.gas.push(*inst),
            Cat::Liquida => {
                // as que não são do `Sim` principal vêm depois, numeradas à parte
                let fora = (1 << 31) | i.saturating_sub(scene.indices_sim.len()) as u32;
                let id = scene
                    .indices_sim
                    .get(i)
                    .map_or(fora, |k| k & !crate::scene::SEM_INTERPOLAR);
                out.gotas.push(gota(id, p));
            }
            _ => {}
        }
    }
    out.cobertas = if hide_covered {
        covered.iter().filter(|c| **c).count()
    } else {
        0
    };
    if !heat {
        if hide_covered {
            out.contorno.extend(
                scene
                    .contornadas
                    .iter()
                    .filter_map(|&i| scene.particles.get(i as usize))
                    .map(|p| instance(p, p.color, false)),
            );
        } else {
            out.contorno.extend(
                scene
                    .particles
                    .iter()
                    .filter(|p| p.highlight != crate::scene::Highlight::Nenhum)
                    .map(|p| instance(p, p.color, false)),
            );
        }
        out.contorno
            .retain(|p| p.material[3] > 0 && p.pos_radius.iter().all(|x| x.is_finite()));
    }
    out.bounds = (caixa.min.x <= caixa.max.x).then_some(caixa);
}

fn rgba8(c: [f32; 4]) -> [u8; 4] {
    // a camada de depuração guarda cor linear
    [unorm8(c[0]), unorm8(c[1]), unorm8(c[2]), unorm8(c[3])]
}

fn line(a: Vec3, b: Vec3, color: [f32; 4], width: f32) -> LineInstance {
    LineInstance {
        a: a.to_array(),
        width,
        b: b.to_array(),
        color: rgba8(color),
    }
}

fn rgb1(c: [f32; 3]) -> [f32; 4] {
    [c[0], c[1], c[2], 1.0]
}

/// Linhas da camada de depuração (sempre as linhas livres; o resto conforme a visualização).
pub(crate) fn build_lines(
    scene: &RenderScene,
    view: DebugView,
    camera: &CameraPose,
) -> Vec<LineInstance> {
    let ov = &scene.overlays;
    let mut out: Vec<LineInstance> = ov
        .lines
        .iter()
        .filter(|l| l.a.is_finite() && l.b.is_finite())
        .map(|l| line(l.a, l.b, l.color, l.width_px))
        .collect();
    match view {
        DebugView::Tensao => {
            out.extend(
                ov.constraints
                    .iter()
                    .filter(|c| c.a.is_finite() && c.b.is_finite())
                    .map(|c| {
                        line(
                            c.a,
                            c.b,
                            rgb1(ov.tension_colormap.map(c.tension, ov.tension_range)),
                            2.0,
                        )
                    }),
            );
        }
        DebugView::Vento => {
            for w in &ov.wind {
                if !(w.origin.is_finite() && w.velocity.is_finite()) {
                    continue;
                }
                let speed = w.velocity.length();
                if speed < 1e-4 {
                    continue;
                }
                let cor = rgb1(ov.wind_colormap.map(speed, ov.wind_range));
                let tip = w.origin + w.velocity * ov.wind_scale;
                out.push(line(w.origin, tip, cor, 2.0));
                // ponta da seta virada para a câmera
                let d = (tip - w.origin).normalize();
                let to_cam = (camera.position - tip).normalize_or(Vec3::Y);
                let side = d.cross(to_cam).normalize_or(Vec3::X);
                let len = (tip - w.origin).length() * 0.3;
                out.push(line(tip, tip - d * len + side * len * 0.5, cor, 2.0));
                out.push(line(tip, tip - d * len - side * len * 0.5, cor, 2.0));
            }
        }
        DebugView::Lod => {
            let max = ov.lod_max_level.max(1) as f32;
            for r in &ov.lod_regions {
                // nível 0 (detalhe máximo) em vermelho, níveis grossos em azul
                let t = 1.0 - (r.level as f32 / max).clamp(0.0, 1.0);
                let cor = rgb1(ColorMap::Turbo.sample_linear(0.1 + 0.85 * t));
                let (a, b) = (r.bounds.min, r.bounds.max);
                if !(a.is_finite() && b.is_finite()) {
                    continue;
                }
                let c = [
                    Vec3::new(a.x, a.y, a.z),
                    Vec3::new(b.x, a.y, a.z),
                    Vec3::new(b.x, b.y, a.z),
                    Vec3::new(a.x, b.y, a.z),
                    Vec3::new(a.x, a.y, b.z),
                    Vec3::new(b.x, a.y, b.z),
                    Vec3::new(b.x, b.y, b.z),
                    Vec3::new(a.x, b.y, b.z),
                ];
                for (i, j) in [
                    (0, 1),
                    (1, 2),
                    (2, 3),
                    (3, 0),
                    (4, 5),
                    (5, 6),
                    (6, 7),
                    (7, 4),
                    (0, 4),
                    (1, 5),
                    (2, 6),
                    (3, 7),
                ] {
                    out.push(line(c[i], c[j], cor, 2.5));
                }
            }
        }
        _ => {}
    }
    out
}

/// Vértices de terreno para a GPU.
pub(crate) fn terrain_vertices(t: &TerrainMesh) -> Vec<MeshVertex> {
    t.vertices
        .par_iter()
        .map(|v| MeshVertex {
            position: v.position,
            normal: v.normal,
            local: v.position,
            color: v.color,
            params: [v.roughness, 0.0, 0.0, 1.0],
            state: [v.cobertura, v.fertil],
        })
        .collect()
}

/// Malha opaca de uma superfície pronta.
pub(crate) fn superficie_opaca(mesh: &SurfaceMesh) -> Option<VisualMesh> {
    let SurfaceStyle::Opaco {
        color,
        material,
        state,
    } = mesh.style
    else {
        return None;
    };
    let v = mesh
        .vertices
        .iter()
        .map(|v| MeshVertex {
            position: v.position,
            normal: v.normal,
            local: v.position,
            color,
            params: [material.roughness, material.emission, state.wet, 0.0],
            state: [state.burnt, state.frozen],
        })
        .collect();
    Some(VisualMesh::nova(
        VisualMeshKind::Reconstruida,
        v,
        Vec::new(),
        indices_de(mesh),
    ))
}

/// Índices de uma superfície (vazio = vértices em sequência).
pub(crate) fn indices_de(mesh: &SurfaceMesh) -> Vec<u32> {
    if mesh.indices.is_empty() {
        (0..mesh.vertices.len() as u32).collect()
    } else {
        mesh.indices.clone()
    }
}

/// Sinal da instância cuja posição está no buffer do solver.
const DO_SOLVER: u8 = 1 << 6;

/// Tamanho do sprite de gás em raios da partícula.
pub(crate) const ESCALA_GAS: f32 = 2.4;

fn v4(v: Vec3, w: f32) -> [f32; 4] {
    [v.x, v.y, v.z, w]
}

/// Parâmetros do quadro que não vêm da câmera nem do céu.
pub(crate) struct FrameParams {
    pub width: u32,
    pub height: u32,
    pub dim: Dim,
    pub heatmap: bool,
    pub shadows: bool,
    pub shadow_pass: bool,
    pub pcf_radius: u32,
    pub shadow_map_size: u32,
    pub local_shadow_size: u32,
    pub luzes: usize,
    /// As posições do solver valem neste dispositivo.
    pub solver: bool,
    pub gas_octaves: u32,
    pub cloud_octaves: u32,
    pub samples: u32,
    pub gas_soft: bool,
    /// Até onde se desenha, m.
    pub alcance: f32,
}

/// Quanto do disco do sol atravessa as nuvens locais e a fumaça até a câmera. Ele é tão mais claro que o resto que
/// a mistura das bolas não o esconde.
fn passa_pelo_gas(scene: &RenderScene, de: Vec3, sol: Vec3) -> f32 {
    (scene.particles.iter())
        .filter(|p| p.kind == ParticleKind::Gas)
        .map(|p| {
            let v = p.position - de;
            let t = v.dot(sol);
            let q2 = (v - sol * t).length_squared() / (p.radius * p.radius).max(1e-6);
            if t <= 0.0 || q2 >= 1.0 {
                return 1.0;
            }
            1.0 - (p.material.opacity * (1.0 - q2)).clamp(0.0, 1.0)
        })
        .product::<f32>()
        // cada bola tapa mais do disco que do céu: a borda da nuvem o vela, o miolo o esconde
        .powi(4)
}

/// Monta os uniforms do quadro. `view`/`proj` são os da câmera (ou da luz no passe de sombra).
pub(crate) fn frame_uniform(
    view: Mat4,
    proj: Mat4,
    camera_pos: Vec3,
    ortho_weight: f32,
    cascatas: &[VistaSombra],
    sky: &SkyState,
    scene: &RenderScene,
    p: &FrameParams,
) -> FrameUniform {
    let env = &scene.environment;
    let view_proj = proj * view;
    let fog_env = env.fog.clamp(0.0, 1.0);
    let rain = env.rain.clamp(0.0, 1.0);
    let rain_sky = env.rain_sky.clamp(rain, 1.0);
    let densidade =
        (0.0012 + fog_env * fog_env * 0.09 + rain_sky * 0.012) * scene.post.fog_scale.max(0.0);
    let queda = 0.06 + 0.25 * fog_env;
    let sun_vis = if sky.sun_dir.y > -0.02 {
        (1.0 - env.cloud_cover.clamp(0.0, 1.0) * 0.8).max(0.0)
            * passa_pelo_gas(scene, camera_pos, sky.sun_dir)
    } else {
        0.0
    };
    let moon_vis = ((sky.moon_dir.y + 0.03) / 0.08).clamp(0.0, 1.0);
    let mut cascata = [Mat4::IDENTITY.to_cols_array_2d(); CASCATAS];
    let (mut fim, mut normal, mut bias) = ([0.0; 4], [0.0; 4], [0.0; 4]);
    for (k, c) in cascatas.iter().take(CASCATAS).enumerate() {
        cascata[k] = c.view_proj().to_cols_array_2d();
        fim[k] = c.fim;
        // o filtro lê vizinhos a `pcf_radius` texels: a folga cresce com ele
        normal[k] = c.texel * (1.5 + p.pcf_radius as f32 * 0.75);
        bias[k] = (c.texel + 0.01) / c.alcance;
    }
    let (perto, longe) = super::luzes::faixa();
    FrameUniform {
        view: view.to_cols_array_2d(),
        proj: proj.to_cols_array_2d(),
        view_proj: view_proj.to_cols_array_2d(),
        inv_view_proj: view_proj.inverse().to_cols_array_2d(),
        inv_proj: proj.inverse().to_cols_array_2d(),
        inv_view: view.inverse().to_cols_array_2d(),
        cascatas: cascata,
        cascata_fim: fim,
        cascata_normal: normal,
        cascata_bias: bias,
        posicoes: match &scene.posicoes {
            Some(x) if p.solver => [
                1.0,
                x.alpha.clamp(0.0, 1.5),
                env.deriva.nuvens.x,
                env.deriva.nuvens.y,
            ],
            _ => [0.0, 0.0, env.deriva.nuvens.x, env.deriva.nuvens.y],
        },
        grade: [cascatas.len() as f32, p.luzes as f32, perto, longe],
        ambiente: v4(scene.ambiente, rain_sky),
        camera_pos: v4(camera_pos, env.time_s),
        sun_dir: v4(sky.sun_dir, sun_vis),
        sun_radiance: v4(sky.sun_radiance, p.alcance.min(1.0e9)),
        moon_dir: v4(sky.moon_dir, sky.moon_illumination),
        moon_radiance: v4(sky.moon_radiance, moon_vis),
        light_dir: v4(sky.light_dir, if p.shadows { 1.0 } else { 0.0 }),
        light_radiance: v4(sky.light_radiance, sky.espalhada),
        sky_zenith: v4(sky.zenith, env.cloud_cover.clamp(0.0, 1.0)),
        sky_horizon: v4(sky.horizon, rain),
        ground: v4(sky.ground, sky.stars),
        fog: [densidade, queda, 0.0, fog_env],
        flags: [
            if p.dim == Dim::D2 { 1.0 } else { 0.0 },
            if p.heatmap { 1.0 } else { 0.0 },
            ortho_weight,
            if p.shadow_pass { 1.0 } else { 0.0 },
        ],
        viewport: [
            p.width as f32,
            p.height as f32,
            1.0 / p.width.max(1) as f32,
            1.0 / p.height.max(1) as f32,
        ],
        shadow: [
            1.0 / p.shadow_map_size.max(1) as f32,
            p.pcf_radius as f32,
            1.0 / p.local_shadow_size.max(1) as f32,
            0.0,
        ],
        quality: [
            p.gas_octaves as f32,
            p.cloud_octaves as f32,
            p.samples as f32,
            if p.gas_soft { 1.0 } else { 0.0 },
        ],
        wind: v4(env.wind, ESCALA_GAS),
        deriva: [
            env.deriva.ondas.x,
            env.deriva.ondas.y,
            env.deriva.chuva.x,
            env.deriva.chuva.y,
        ],
        // 7680 s: queda das gotas, pingos e capim dão voltas inteiras
        ciclo: [
            env.time_s.rem_euclid(7680.0),
            sky.horizonte_visto.x,
            sky.horizonte_visto.y,
            sky.horizonte_visto.z,
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pose::Projection;

    fn alcance() -> Alcance {
        let cam = CameraPose::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, Projection::default());
        Alcance {
            tronco: Tronco::de(cam.view_projection(1.5)),
            olho: Vec3::ZERO,
            desenho: 100.0,
            sombra: 30.0,
        }
    }

    fn cena(ps: &[(Vec3, ParticleKind)]) -> RenderScene {
        RenderScene {
            particles: ps
                .iter()
                .map(|(p, k)| RenderParticle::new(*p, 0.05, [1.0; 4], *k))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn separa_vista_e_sombra() {
        use ParticleKind::{Gas, Liquido, LiquidoDenso, Solido};
        let c = cena(&[
            (Vec3::NEG_Z * 5.0, Solido),
            (Vec3::Z * 5.0, Solido),
            (Vec3::NEG_Z * 60.0, Solido),
            (Vec3::NEG_Z * 150.0, Solido),
            (Vec3::Z * 60.0, Solido),
            (Vec3::Z * 5.0, Gas),
            (Vec3::NEG_Z * 5.0, Gas),
            (Vec3::Z * 5.0, Liquido),
            (Vec3::Z * 5.0, LiquidoDenso),
            (Vec3::NAN, Solido),
        ]);
        let mut c = c;
        c.particles[7].material.opacity = 0.55;
        let mut p = PackedParticles::default();
        pack_particles(
            &mut p,
            &c,
            DebugView::Nenhuma,
            true,
            true,
            false,
            &alcance(),
        );
        assert_eq!(p.vistas(), 0..2);
        assert_eq!(p.sombras(), 1..3);
        assert_eq!(p.origem[0].z, -60.0);
        assert_eq!((p.gas.len(), p.gotas.len()), (1, 2));
        assert_eq!((p.gotas[0].densidade, p.gotas[1].densidade), (0.0, 1.0));
    }

    #[test]
    fn posicao_do_solver_so_leva_o_indice() {
        let mut c = cena(&[(Vec3::NEG_Z * 5.0, ParticleKind::Solido); 2]);
        c.indices_sim = vec![41, u32::MAX];
        let mut p = PackedParticles::default();
        pack_particles(
            &mut p,
            &c,
            DebugView::Nenhuma,
            true,
            true,
            false,
            &alcance(),
        );
        assert!(p.opaque.iter().all(|i| i.state[3] & DO_SOLVER == 0));
        pack_particles(&mut p, &c, DebugView::Nenhuma, true, true, true, &alcance());
        assert_eq!(p.opaque[0].pos_radius[0].to_bits(), 41);
        assert_eq!(p.opaque[0].state[3] & DO_SOLVER, DO_SOLVER);
        // a que não é do `Sim` leva a posição
        assert_eq!(p.opaque[1].pos_radius[2], -5.0);
        assert_eq!(p.opaque[1].state[3] & DO_SOLVER, 0);
    }

    #[test]
    fn regime_nao_realoca() {
        let c = cena(&vec![(Vec3::NEG_Z * 5.0, ParticleKind::Solido); 3000]);
        let mut p = PackedParticles::default();
        pack_particles(
            &mut p,
            &c,
            DebugView::Nenhuma,
            true,
            true,
            false,
            &alcance(),
        );
        let antes = (p.classes.as_ptr(), p.opaque.as_ptr());
        pack_particles(
            &mut p,
            &c,
            DebugView::Nenhuma,
            true,
            true,
            false,
            &alcance(),
        );
        assert_eq!(antes, (p.classes.as_ptr(), p.opaque.as_ptr()));
    }

    #[test]
    fn cobertas_somem_mas_o_contorno_fica() {
        let mut c = cena(&[(Vec3::NEG_Z * 5.0, ParticleKind::Solido); 2]);
        c.covered = vec![true, false];
        c.particles[0].highlight = crate::scene::Highlight::Selecionado;
        c.contornadas = vec![0];
        let mut p = PackedParticles::default();
        pack_particles(
            &mut p,
            &c,
            DebugView::Nenhuma,
            true,
            true,
            false,
            &alcance(),
        );
        assert_eq!((p.opaque.len(), p.contorno.len(), p.cobertas), (1, 1, 1));
    }
}
