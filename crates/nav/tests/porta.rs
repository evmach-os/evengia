//! O corpo passa em toda porta em que cabe, e não tenta a em que não cabe.

use glam::{Quat, Vec3};
use materials::MaterialRegistry;
use nav::{AgentProfile, NavConfig, NavWorld, TabelaCustos};
use sim_core::{Aabb, Collider, ParticleDesc, ParticleFlags, Sim, SimConfig, StaticCollider};

const ESPESSURA: f32 = 0.3;

/// Parede com um vão de `vao` m, girada e deslocada em relação à grade, que corta um corredor fechado.
struct Porta {
    vao: f32,
    giro: Quat,
    meio: Vec3,
}

impl Porta {
    fn nova(vao: f32, graus: f32, desvio: f32) -> Self {
        Self {
            vao,
            giro: Quat::from_rotation_y(graus.to_radians()),
            meio: Vec3::new(desvio, 0.0, 0.37 * desvio),
        }
    }

    fn mundo(&self, p: Vec3) -> Vec3 {
        self.meio + self.giro * p
    }

    /// Batentes e lados do corredor: (centro, meias), no espaço da porta.
    fn caixas(&self) -> [(Vec3, Vec3); 6] {
        let meia = 0.5 * (5.0 - 0.5 * self.vao);
        let x = 0.5 * self.vao + meia;
        let h = 1.5;
        [
            (Vec3::new(-x, h, 0.0), Vec3::new(meia, h, 0.5 * ESPESSURA)),
            (Vec3::new(x, h, 0.0), Vec3::new(meia, h, 0.5 * ESPESSURA)),
            (Vec3::new(-5.2, h, 0.0), Vec3::new(0.2, h, 6.0)),
            (Vec3::new(5.2, h, 0.0), Vec3::new(0.2, h, 6.0)),
            (Vec3::new(0.0, h, -6.0), Vec3::new(5.4, h, 0.2)),
            (Vec3::new(0.0, h, 6.0), Vec3::new(5.4, h, 0.2)),
        ]
    }

    fn sim(&self, de_particulas: bool) -> Sim {
        let mut sim = Sim::new(SimConfig {
            bounds: Some(Aabb::new(
                Vec3::new(-16.0, -2.0, -16.0),
                Vec3::new(16.0, 8.0, 16.0),
            )),
            ..SimConfig::default()
        });
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: Default::default(),
        });
        for (k, (c, h)) in self.caixas().into_iter().enumerate() {
            if de_particulas && k < 2 {
                // a mesma parede em bolinhas de 5 cm de raio
                let r = 0.05;
                let n = (h / r).round().as_ivec3();
                for y in 0..12 {
                    for z in 0..n.z.max(1) {
                        for x in 0..n.x {
                            let q = Vec3::new(x as f32, 0.0, z as f32) * 2.0 * r + Vec3::splat(r);
                            let q = c - h + q + Vec3::Y * (y as f32 * 0.25);
                            sim.spawn_particle(ParticleDesc {
                                pos: self.mundo(q),
                                radius: r,
                                flags: ParticleFlags::FIXED,
                                ..ParticleDesc::default()
                            });
                        }
                    }
                }
                continue;
            }
            sim.colliders.push(StaticCollider {
                shape: Collider::Box {
                    center: self.mundo(c),
                    half: h,
                    rotation: self.giro,
                },
                material: Default::default(),
            });
        }
        sim
    }

    /// Distância horizontal de `p` à parede mais próxima.
    fn folga(&self, p: Vec3) -> f32 {
        let q = self.giro.conjugate() * (p - self.meio);
        self.caixas()
            .iter()
            .map(|(c, h)| {
                let d = ((q - *c).abs() - *h).max(Vec3::ZERO);
                (d.x * d.x + d.z * d.z).sqrt()
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// Menor folga do caminho de um lado ao outro (`None` = sem caminho).
    fn atravessar(&self, raio: f32, de_particulas: bool) -> Option<f32> {
        let sim = self.sim(de_particulas);
        let mut n = NavWorld::for_sim(
            &sim,
            32.0,
            NavConfig::default(),
            &TabelaCustos::default(),
            &MaterialRegistry::new(),
        )
        .expect("navegação");
        n.build_area(
            &sim,
            Aabb::new(Vec3::new(-10.0, -1.0, -10.0), Vec3::new(10.0, 4.0, 10.0)),
        );
        let perfil = AgentProfile {
            raio,
            ..AgentProfile::humano()
        };
        let (de, para) = (Vec3::new(1.5, 0.0, -4.0), Vec3::new(-1.0, 0.0, 4.0));
        let c = n.find_path(self.mundo(de), self.mundo(para), &perfil)?;
        assert_eq!(c.folgas.len(), c.pontos.len());
        let mut menor = f32::INFINITY;
        for w in c.pontos.windows(2) {
            for k in 0..=40 {
                menor = menor.min(self.folga(w[0].lerp(w[1], k as f32 / 40.0)));
            }
        }
        Some(menor)
    }
}

/// Todos os ângulos e deslocamentos em relação à grade de meio metro.
fn todas(vao: f32, passo_graus: usize) -> impl Iterator<Item = (f32, f32, Porta)> {
    (0..=90).step_by(passo_graus).flat_map(move |g| {
        (0..8).map(move |d| {
            let (g, d) = (g as f32, d as f32 * 0.0625);
            (g, d, Porta::nova(vao, g, d))
        })
    })
}

#[test]
fn corpo_de_30_cm_passa_em_porta_de_80() {
    let mut pior = (f32::INFINITY, 0.0, 0.0);
    // e as que têm o meio do vão bem na divisa de duas células
    let na_divisa = [(30.7, 0.161), (33.2, 0.161)].map(|(g, d)| (g, d, Porta::nova(0.8, g, d)));
    for (g, d, p) in todas(0.8, 5).chain(na_divisa) {
        let f = p
            .atravessar(0.3, false)
            .unwrap_or_else(|| panic!("não passou: {g}°, deslocada {d} m"));
        if f < pior.0 {
            pior = (f, g, d);
        }
    }
    println!("menor folga em vão de 0,8 m: {pior:?}");
    assert!(pior.0 > 0.285, "raspa no batente: {pior:?}");
}

#[test]
fn passa_nas_portas_comuns() {
    for vao in [0.9, 1.0, 1.2, 1.4, 1.8] {
        for (g, d, p) in todas(vao, 15) {
            let f = p
                .atravessar(0.3, false)
                .unwrap_or_else(|| panic!("não passou em {vao} m: {g}°, deslocada {d} m"));
            assert!(f > 0.285, "vão {vao}, {g}°, {d} m: folga {f}");
        }
    }
}

#[test]
fn passa_em_parede_de_particulas() {
    for (g, d, p) in todas(0.9, 30) {
        let f = p.atravessar(0.3, true);
        assert!(f.is_some_and(|f| f > 0.27), "{g}°, deslocada {d} m: {f:?}");
    }
}

#[test]
fn corpo_largo_nao_tenta() {
    for (g, d, p) in todas(1.0, 15) {
        assert_eq!(p.atravessar(0.6, false), None, "{g}°, {d} m");
    }
    // e passa onde cabe
    for (g, d, p) in todas(1.5, 15) {
        let f = p.atravessar(0.6, false);
        assert!(f.is_some_and(|f| f > 0.585), "{g}°, {d} m: {f:?}");
    }
}

#[test]
fn parede_fina_nao_e_atravessada() {
    // vão de 10 cm: a parede fica entre os centros de duas células
    for (g, d, p) in todas(0.1, 15) {
        assert_eq!(p.atravessar(0.3, false), None, "{g}°, {d} m");
    }
}

/// Corredor em L de largura 1 m, girado e deslocado: o corpo dobra a esquina sem raspar.
#[test]
fn corredor_em_l_de_um_metro() {
    for graus in [0.0f32, 15.0, 30.0, 45.0, 60.0, 80.0] {
        for k in 0..4 {
            let giro = Quat::from_rotation_y(graus.to_radians());
            let meio = Vec3::new(k as f32 * 0.13, 0.0, k as f32 * 0.09);
            // desce por x = 0 de z = -5 a z = 0 e sai por z = 0 até x = 5
            let caixas = [
                (Vec3::new(-0.6, 1.5, -2.25), Vec3::new(0.1, 1.5, 2.85)),
                (Vec3::new(0.6, 1.5, -2.8), Vec3::new(0.1, 1.5, 2.3)),
                (Vec3::new(2.2, 1.5, 0.6), Vec3::new(2.9, 1.5, 0.1)),
                (Vec3::new(2.8, 1.5, -0.6), Vec3::new(2.3, 1.5, 0.1)),
                (Vec3::new(0.0, 1.5, -5.2), Vec3::new(0.7, 1.5, 0.1)),
                (Vec3::new(5.2, 1.5, 0.0), Vec3::new(0.1, 1.5, 0.7)),
            ];
            let mut sim = Porta::nova(0.8, 0.0, 0.0).sim(false);
            sim.colliders.truncate(1);
            for (c, h) in caixas {
                sim.colliders.push(StaticCollider {
                    shape: Collider::Box {
                        center: meio + giro * c,
                        half: h,
                        rotation: giro,
                    },
                    material: Default::default(),
                });
            }
            let mut n = NavWorld::for_sim(
                &sim,
                32.0,
                NavConfig::default(),
                &TabelaCustos::default(),
                &MaterialRegistry::new(),
            )
            .expect("navegação");
            n.build_area(
                &sim,
                Aabb::new(Vec3::new(-9.0, -1.0, -9.0), Vec3::new(9.0, 4.0, 9.0)),
            );
            let mundo = |x: f32, z: f32| meio + giro * Vec3::new(x, 0.0, z);
            let c = n
                .find_path(mundo(0.0, -4.5), mundo(4.5, 0.0), &AgentProfile::humano())
                .unwrap_or_else(|| panic!("{graus}°, {k}: sem caminho"));
            for w in c.pontos.windows(2) {
                for j in 0..=20 {
                    let q = giro.conjugate() * (w[0].lerp(w[1], j as f32 / 20.0) - meio);
                    let f = caixas
                        .iter()
                        .map(|(c, h)| {
                            let d = ((q - *c).abs() - *h).max(Vec3::ZERO);
                            (d.x * d.x + d.z * d.z).sqrt()
                        })
                        .fold(f32::INFINITY, f32::min);
                    assert!(f > 0.285, "{graus}°, {k}: folga {f} em {q}");
                }
            }
        }
    }
}
