//! Cena de teste compartilhada pelos exemplos: terreno com um lago, monte de areia, pedras,
//! bloco de gelo, toras queimadas com brasas, fumaça, vapor e névoa, e as sobreposições de
//! depuração (temperatura, umidade, tensão, vento, nível de detalhe).

use glam::{Vec2, Vec3};
use render::debug::srgb_to_linear;
use render::{
    AutoTerrain, CameraPose, ColorMap, ConstraintLine, Dim, Environment, LodRegion, MaterialState,
    ParticleKind, Projection, RenderParticle, RenderScene, ScalarOverlay, TerrainColoring,
    TerrainMesh, VisualMaterial, WindVector,
};
use sim_core::{Aabb, Heightfield};
use std::path::PathBuf;
use std::sync::Arc;

/// Pasta dos prints: `target/a-render/prints` na raiz do repositório.
pub fn pasta_prints() -> PathBuf {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("a-render")
        .join("prints");
    let _ = std::fs::create_dir_all(&raiz);
    raiz
}

/// Gerador pseudoaleatório simples e determinístico (só para montar a cena).
pub struct Sorteio(u64);

impl Sorteio {
    /// Novo gerador.
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    /// Próximo valor em 0..1.
    pub fn f(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Valor em `a..b`.
    pub fn entre(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
}

fn hash2(x: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (z as u32).wrapping_mul(0xd816_3841);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

fn ruido(x: f32, z: f32) -> f32 {
    let (ix, iz) = (x.floor() as i32, z.floor() as i32);
    let (fx, fz) = (x - x.floor(), z - z.floor());
    let (ux, uz) = (fx * fx * (3.0 - 2.0 * fx), fz * fz * (3.0 - 2.0 * fz));
    let a = hash2(ix, iz);
    let b = hash2(ix + 1, iz);
    let c = hash2(ix, iz + 1);
    let d = hash2(ix + 1, iz + 1);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uz
}

/// Centro e raio do lago.
pub const LAGO: (Vec2, f32) = (Vec2::new(5.0, -4.0), 7.5);

/// Altura do terreno.
pub fn altura(x: f32, z: f32) -> f32 {
    let mut h = 0.6 + 1.2 * (x * 0.07).sin() * (z * 0.06).cos();
    h += (ruido(x * 0.12, z * 0.12) - 0.5) * 2.4 + (ruido(x * 0.5, z * 0.5) - 0.5) * 0.35;
    // montanhas ao fundo (norte = -Z)
    let fundo = ((-z - 18.0) / 14.0).clamp(0.0, 1.0);
    h += fundo * fundo * (9.0 + 6.0 * ruido(x * 0.06, z * 0.06));
    // bacia do lago
    let d = Vec2::new(x, z).distance(LAGO.0) / LAGO.1;
    h -= 2.4 * (-d * d * 1.6).exp();
    h
}

/// Heightfield e malha do terreno (80 m × 80 m, células de 0,5 m).
pub fn terreno() -> (Heightfield, Arc<TerrainMesh>) {
    let n = 161u32;
    let cell = 0.5;
    let origin = Vec3::new(-40.0, 0.0, -40.0);
    let mut heights = Vec::with_capacity((n * n) as usize);
    for iz in 0..n {
        for ix in 0..n {
            heights.push(altura(
                origin.x + ix as f32 * cell,
                origin.z + iz as f32 * cell,
            ));
        }
    }
    let hf = Heightfield {
        origin,
        cell,
        nx: n,
        nz: n,
        heights,
    };
    let lin = |c: [f32; 3]| {
        [
            srgb_to_linear(c[0]),
            srgb_to_linear(c[1]),
            srgb_to_linear(c[2]),
            1.0,
        ]
    };
    let auto = AutoTerrain {
        water_level: 0.0,
        beach_height: 0.5,
        snow_level: 14.0,
        rock_slope: 0.3,
        bed: lin([0.36, 0.31, 0.24]),
        sand: lin([0.78, 0.69, 0.52]),
        grass: lin([0.36, 0.47, 0.22]),
        rock: lin([0.45, 0.42, 0.40]),
        snow: lin([0.93, 0.95, 0.97]),
    };
    let mesh = TerrainMesh::from_heightfield(&hf, &TerrainColoring::Automatica(auto));
    (hf, Arc::new(mesh))
}

fn srgb(c: [f32; 3]) -> [f32; 4] {
    [
        srgb_to_linear(c[0]),
        srgb_to_linear(c[1]),
        srgb_to_linear(c[2]),
        1.0,
    ]
}

/// Valores físicos de cada partícula, usados nas sobreposições de depuração.
struct Fisica {
    temperatura: Vec<f32>,
    umidade: Vec<f32>,
    tensao: Vec<f32>,
}

fn push(
    cena: &mut RenderScene,
    f: &mut Fisica,
    p: RenderParticle,
    temperatura: f32,
    umidade: f32,
    tensao: f32,
) {
    cena.particles.push(p);
    f.temperatura.push(temperatura);
    f.umidade.push(umidade);
    f.tensao.push(tensao);
}

/// Cena de teste completa (3D).
pub fn cena_teste() -> (RenderScene, Heightfield) {
    let (hf, terreno) = terreno();
    let mut cena = RenderScene::new(Dim::D3);
    cena.terrain = Some(terreno);
    let mut f = Fisica {
        temperatura: Vec::new(),
        umidade: Vec::new(),
        tensao: Vec::new(),
    };
    let mut rng = Sorteio::new(7);

    // --- lago: partículas de água em grade até o nível 0 ---
    let r_agua = 0.1;
    let passo = 2.0 * r_agua;
    let (c, raio) = LAGO;
    let mut x = c.x - raio * 1.3;
    while x < c.x + raio * 1.3 {
        let mut z = c.y - raio * 1.3;
        while z < c.y + raio * 1.3 {
            let fundo = hf.height_at(x, z);
            // camadas alinhadas ao nível da água: superfície plana
            let mut y = -0.05 - r_agua;
            while y > fundo + r_agua * 0.5 {
                let p = RenderParticle::new(
                    Vec3::new(x, y, z),
                    r_agua,
                    srgb([0.25, 0.45, 0.6]),
                    ParticleKind::Liquido,
                );
                push(&mut cena, &mut f, p, 14.0 + y * 2.0, 1.0, 0.0);
                y -= passo;
            }
            z += passo;
        }
        x += passo;
    }

    // --- monte de areia (granular), parte molhada perto do lago ---
    let r_areia = 0.05;
    let centro = Vec2::new(-6.0, 3.0);
    let (raio_monte, alto) = (4.6, 2.3);
    let passo = 2.0 * r_areia;
    let mut x = centro.x - raio_monte;
    while x < centro.x + raio_monte {
        let mut z = centro.y - raio_monte;
        while z < centro.y + raio_monte {
            let d = Vec2::new(x, z).distance(centro) / raio_monte;
            if d < 1.0 {
                let chao = hf.height_at(x, z);
                let topo =
                    chao + alto * (1.0 - d).powf(1.3) * (0.85 + 0.3 * ruido(x * 0.8, z * 0.8));
                let mut y = chao + r_areia;
                // só a casca externa (o miolo não aparece)
                let casca = (topo - 0.6).max(chao + r_areia);
                if casca > y {
                    y = casca;
                }
                while y < topo {
                    let jit = Vec3::new(rng.entre(-0.01, 0.01), 0.0, rng.entre(-0.01, 0.01));
                    let mut p = RenderParticle::new(
                        Vec3::new(x, y, z) + jit,
                        r_areia,
                        srgb([0.80, 0.66, 0.44]),
                        ParticleKind::Granular,
                    );
                    p.material.roughness = 0.9;
                    // lado do lago molhado
                    let molhado = ((x - centro.x) / raio_monte * 1.4 - 0.2).clamp(0.0, 1.0)
                        * ((y - chao) < 0.9) as u8 as f32;
                    p.state.wet = molhado;
                    let tensao = ((topo - y) / alto).clamp(0.0, 1.0) * 0.6;
                    push(&mut cena, &mut f, p, 22.0, 0.05 + 0.9 * molhado, tensao);
                    y += passo;
                }
            }
            z += passo;
        }
        x += passo;
    }

    // --- pedras: blocos sólidos espalhados ---
    let mut restricoes = Vec::new();
    for k in 0..14 {
        let pc = Vec2::new(rng.entre(-16.0, 14.0), rng.entre(-14.0, 12.0));
        if pc.distance(LAGO.0) < LAGO.1 + 1.0 || pc.distance(centro) < raio_monte + 1.0 {
            continue;
        }
        let raio_pedra = rng.entre(0.5, 1.2);
        let r = 0.08;
        let chao = hf.height_at(pc.x, pc.y);
        let tom = rng.entre(0.5, 0.66);
        let cor = srgb([tom, tom * 0.97, tom * 0.93]);
        let base = cena.particles.len();
        let mut pontos = Vec::new();
        let passo = 1.5 * r;
        let n = (raio_pedra / passo).ceil() as i32;
        for ix in -n..=n {
            for iy in -n..=n {
                for iz in -n..=n {
                    let o = Vec3::new(ix as f32, iy as f32 * 0.8, iz as f32) * passo;
                    let forma = o.length() / raio_pedra
                        + (ruido(o.x * 3.0 + k as f32 * 10.0, o.z * 3.0 + o.y * 2.0) - 0.5) * 0.35;
                    if forma < 1.0 && forma > 0.72 {
                        pontos.push(o);
                    }
                }
            }
        }
        for o in &pontos {
            let jit = Vec3::new(
                rng.entre(-1.0, 1.0),
                rng.entre(-1.0, 1.0),
                rng.entre(-1.0, 1.0),
            ) * r
                * 0.25;
            let pos = Vec3::new(pc.x, chao + raio_pedra * 0.55, pc.y) + *o + jit;
            let mut p =
                RenderParticle::new(pos, r * rng.entre(0.9, 1.2), cor, ParticleKind::Solido);
            p.material.roughness = 0.75;
            let tensao = ((raio_pedra * 0.55 - o.y) / (raio_pedra * 1.2)).clamp(0.0, 1.0);
            push(&mut cena, &mut f, p, 18.0, 0.1, tensao);
        }
        // restrições entre vizinhos (para a visualização de tensão)
        for i in 0..pontos.len() {
            for j in i + 1..pontos.len() {
                let d = pontos[i].distance(pontos[j]);
                if d < passo * 1.05 {
                    let a = cena.particles[base + i].position;
                    let b = cena.particles[base + j].position;
                    let comp = ((raio_pedra * 0.55 - (pontos[i].y + pontos[j].y) * 0.5)
                        / (raio_pedra * 1.2))
                        .clamp(0.0, 1.0);
                    restricoes.push(ConstraintLine {
                        a,
                        b,
                        tension: comp * 0.08 + rng.entre(0.0, 0.015),
                    });
                }
            }
        }
    }

    // --- bloco de gelo (congelado) ---
    let gelo = Vec3::new(-1.0, hf.height_at(-1.0, 6.5), 6.5);
    let r = 0.06;
    for ix in 0..14 {
        for iy in 0..12 {
            for iz in 0..14 {
                let borda = ix == 0 || iy == 0 || iz == 0 || ix == 13 || iy == 11 || iz == 13;
                if !borda {
                    continue;
                }
                let pos = gelo + Vec3::new(ix as f32, iy as f32 + 0.5, iz as f32) * 2.0 * r;
                let mut p =
                    RenderParticle::new(pos, r, srgb([0.6, 0.75, 0.85]), ParticleKind::Solido);
                p.state.frozen = 1.0;
                p.material.roughness = 0.2;
                push(&mut cena, &mut f, p, -6.0, 0.3, 0.05);
            }
        }
    }

    // --- fogueira: toras queimadas com brasas ---
    let fogo = Vec3::new(-11.0, hf.height_at(-11.0, -4.0), -4.0);
    for (k, ang) in [0.0f32, 1.1, 2.2, 3.3].iter().enumerate() {
        let dir = Vec3::new(ang.cos(), 0.0, ang.sin());
        for s in 0..30 {
            for a in 0..10 {
                let t = a as f32 / 10.0 * std::f32::consts::TAU;
                let raio_t = 0.16;
                let lado = dir.cross(Vec3::Y);
                let off = lado * t.cos() * raio_t
                    + Vec3::Y * (t.sin() * raio_t + raio_t + k as f32 * 0.05);
                let pos = fogo + dir * (s as f32 * 0.05 - 0.2) + off;
                let queimado = (1.0 - s as f32 / 30.0).clamp(0.0, 1.0);
                let mut p =
                    RenderParticle::new(pos, 0.035, srgb([0.45, 0.3, 0.18]), ParticleKind::Solido);
                p.state.burnt = queimado;
                if queimado > 0.75 && rng.f() < 0.35 {
                    // brasa
                    p.color = [1.0, 0.32, 0.05, 1.0];
                    p.material.emission = rng.entre(3.0, 9.0);
                    p.state.burnt = 0.0;
                }
                push(&mut cena, &mut f, p, 150.0 + 650.0 * queimado, 0.0, 0.1);
            }
        }
    }

    // --- fumaça subindo da fogueira ---
    for i in 0..2500 {
        let t = i as f32 / 2500.0;
        let altura_f = t * 16.0;
        let espalha = 0.25 + altura_f * 0.3;
        let deriva = Vec3::new(altura_f * altura_f * 0.05, 0.0, altura_f * 0.15);
        let pos =
            fogo + Vec3::new(
                rng.entre(-1.0, 1.0) * espalha,
                0.4 + altura_f,
                rng.entre(-1.0, 1.0) * espalha,
            ) + deriva;
        let quente = (1.0 - t * 4.0).clamp(0.0, 1.0);
        let cinza = 0.28 + 0.35 * t;
        let mut p = RenderParticle::new(
            pos,
            0.25 + 0.5 * t,
            srgb([cinza, cinza, cinza * 1.02]),
            ParticleKind::Gas,
        );
        p.material = VisualMaterial {
            roughness: 1.0,
            emission: 0.0,
            opacity: 0.22 * (1.0 - t * 0.8),
            state_tinted: false,
        };
        if quente > 0.7 && rng.f() < 0.35 {
            p.color = [1.0, 0.45, 0.1, 1.0];
            p.material.emission = 2.5 * quente;
            p.material.opacity = 0.35;
        }
        push(&mut cena, &mut f, p, 30.0 + 500.0 * quente, 0.3, 0.0);
    }

    // --- vapor sobre o lago e névoa baixa ---
    for _ in 0..300 {
        let ang = rng.entre(0.0, std::f32::consts::TAU);
        let rr = rng.f().sqrt() * LAGO.1 * 0.7;
        let pos = Vec3::new(
            c.x + ang.cos() * rr,
            rng.entre(0.05, 0.9),
            c.y + ang.sin() * rr,
        );
        let mut p = RenderParticle::new(
            pos,
            rng.entre(0.3, 0.7),
            srgb([0.92, 0.94, 0.96]),
            ParticleKind::Gas,
        );
        p.material.opacity = 0.035;
        push(&mut cena, &mut f, p, 16.0, 1.0, 0.0);
    }
    for _ in 0..250 {
        let pos = Vec3::new(rng.entre(-30.0, 25.0), 0.0, rng.entre(-25.0, -8.0));
        let y = hf.height_at(pos.x, pos.z) + rng.entre(0.3, 1.5);
        let mut p = RenderParticle::new(
            Vec3::new(pos.x, y, pos.z),
            rng.entre(1.2, 2.2),
            srgb([0.85, 0.88, 0.92]),
            ParticleKind::Gas,
        );
        p.material.opacity = 0.08;
        push(&mut cena, &mut f, p, 12.0, 0.95, 0.0);
    }

    // --- corpo mole (gelatina) desenhado pela superfície reconstruída das suas partículas ---
    {
        let centro_corpo = Vec3::new(2.5, hf.height_at(2.5, 5.5), 5.5);
        let mut pts = Vec::new();
        let r = 0.06;
        for ix in -9i32..=9 {
            for iy in 0..=14i32 {
                for iz in -9i32..=9 {
                    let o = Vec3::new(ix as f32, iy as f32, iz as f32) * 2.0 * r;
                    // gota achatada apoiada no chão
                    let q = Vec3::new(o.x / 1.05, (o.y - 0.55) / 0.6, o.z / 1.05);
                    if q.length() < 1.0 && o.y >= 0.0 {
                        pts.push(centro_corpo + o + Vec3::Y * r);
                    }
                }
            }
        }
        let raios = vec![r; pts.len()];
        let params = render::SurfaceParams {
            cell_size: r * 0.8,
            kernel_radius: r * 3.5,
            iso: 0.5,
            max_grid_points: 4_000_000,
        };
        let estilo = render::SurfaceStyle::Opaco {
            color: srgb([0.85, 0.2, 0.35]),
            material: VisualMaterial {
                roughness: 0.25,
                emission: 0.0,
                opacity: 1.0,
                state_tinted: false,
            },
            state: MaterialState::default(),
        };
        let (malha, _) = render::reconstruct_surface(&pts, &raios, &params, estilo);
        cena.surfaces.push(std::sync::Arc::new(malha));
    }

    // --- cascalho e terra espalhados pelo chão perto da câmera ---
    let mut n_cascalho = 0;
    while n_cascalho < 45_000 {
        let x = rng.entre(-14.0, 14.0);
        let z = rng.entre(-2.0, 16.0);
        if Vec2::new(x, z).distance(LAGO.0) < LAGO.1 * 0.85 {
            continue;
        }
        let r = rng.entre(0.03, 0.05);
        let y = hf.height_at(x, z) + r * 0.7;
        let tom = rng.entre(0.35, 0.6);
        let terra = rng.f() < 0.5;
        let cor = if terra {
            srgb([tom * 0.75, tom * 0.55, tom * 0.38])
        } else {
            srgb([tom, tom * 0.96, tom * 0.9])
        };
        let mut p = RenderParticle::new(Vec3::new(x, y, z), r, cor, ParticleKind::Granular);
        let perto_lago = Vec2::new(x, z).distance(LAGO.0) < LAGO.1 + 1.5;
        if perto_lago {
            p.state.wet = 1.0;
        }
        push(
            &mut cena,
            &mut f,
            p,
            19.0,
            if perto_lago { 0.9 } else { 0.1 },
            0.02,
        );
        n_cascalho += 1;
    }

    // --- um destaque de seleção (editor) numa pedra ---
    if let Some(p) = cena
        .particles
        .iter_mut()
        .find(|p| p.kind == ParticleKind::Solido && p.state == MaterialState::default())
    {
        p.highlight = render::Highlight::Selecionado;
    }

    // --- sobreposições de depuração ---
    cena.overlays.temperature = Some(ScalarOverlay::new(
        f.temperatura,
        (-10.0, 90.0),
        ColorMap::Turbo,
    ));
    cena.overlays.moisture = Some(ScalarOverlay::new(f.umidade, (0.0, 1.0), ColorMap::Azul));
    cena.overlays.stress = Some(ScalarOverlay::new(f.tensao, (0.0, 0.6), ColorMap::Turbo));
    cena.overlays.constraints = restricoes;
    cena.overlays.tension_range = (0.0, 0.08);
    for ix in -8..=8 {
        for iz in -8..=6 {
            let x = ix as f32 * 3.0;
            let z = iz as f32 * 3.0;
            let y = hf.height_at(x, z) + 1.5;
            // vento de oeste com redemoinho em volta do lago
            let rel = Vec2::new(x, z) - LAGO.0;
            let giro = Vec2::new(-rel.y, rel.x) * (0.6 * (-rel.length() / 8.0).exp());
            let v = Vec3::new(
                5.0 + giro.x * 2.0,
                0.3 * (x * 0.3).sin(),
                1.0 + giro.y * 2.0,
            );
            cena.overlays.wind.push(WindVector {
                origin: Vec3::new(x, y, z),
                velocity: v,
            });
        }
    }
    cena.overlays.wind_scale = 0.3;
    cena.overlays.wind_range = (0.0, 9.0);
    for ix in -2..2 {
        for iz in -2..2 {
            let min = Vec3::new(ix as f32 * 10.0, -3.0, iz as f32 * 10.0);
            let max = min + Vec3::new(10.0, 8.0, 10.0);
            let centro_r = (min + max) * 0.5;
            let d = Vec2::new(centro_r.x, centro_r.z).distance(Vec2::new(-2.0, 0.0));
            let level = (d / 9.0).floor().min(3.0) as u8;
            cena.overlays.lod_regions.push(LodRegion {
                bounds: Aabb::new(min, max),
                level,
            });
        }
    }
    cena.overlays.lod_max_level = 3;
    (cena, hf)
}

/// Câmera padrão dos prints: olha o lago e o monte de areia de cima de um morro.
pub fn camera_padrao() -> CameraPose {
    CameraPose::look_at(
        Vec3::new(9.5, 4.2, 12.5),
        Vec3::new(-3.0, 0.2, -1.5),
        Vec3::Y,
        Projection::Perspectiva {
            fov: 55f32.to_radians(),
            near: 0.1,
            far: 600.0,
        },
    )
}

/// Ambiente ao meio-dia.
pub fn meio_dia() -> Environment {
    Environment {
        time_of_day: 12.5,
        cloud_cover: 0.35,
        fog: 0.12,
        ..Environment::default()
    }
}

/// Ambiente no entardecer.
pub fn entardecer() -> Environment {
    Environment {
        time_of_day: 17.05,
        cloud_cover: 0.3,
        fog: 0.18,
        ..Environment::default()
    }
}

/// Ambiente à noite (lua quase cheia).
pub fn noite() -> Environment {
    Environment {
        time_of_day: 22.5,
        day_of_year: 185.0,
        cloud_cover: 0.25,
        fog: 0.1,
        ..Environment::default()
    }
}

/// Ambiente com chuva.
pub fn chuva() -> Environment {
    Environment {
        time_of_day: 14.0,
        cloud_cover: 0.92,
        rain: 0.85,
        fog: 0.35,
        time_s: 3.7,
        ..Environment::default()
    }
}
