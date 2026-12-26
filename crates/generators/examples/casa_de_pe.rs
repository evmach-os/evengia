//! Uma casa fica de pé, dorme e quebra quando deve?
//!
//! ```text
//! cargo run --release -p generators --example casa_de_pe -- [--material madeira] [--andares 2]
//!     [--subpassos 12] [--segundos 10] [--gente] [--marreta] [--carro] [--fogo 240]
//! ```
//!
//! Assenta a casa sozinha no plano e mostra quando ela dorme, o que se soltou, o custo do passo acordada
//! e o quanto cada grupo rígido pesa sobre o que o segura. Depois, se pedido: duas pessoas andando no
//! piso de cima, uma marretada na parede, um carro contra ela, ou fogo no piso.

use generators::construcao::{ConstrucaoSpec, Montagem, ajustar_massas};
use generators::{ParticleAsset, SpawnOptions, SpawnedAsset};
use glam::{Quat, Vec3};
use materials::{MaterialLibrary, TransitionEngine};
use sim_core::{
    BodyId, ColisorMovel, Collider, DistanceKind, Sim, SimConfig, SimEvent, StaticCollider,
    Transform,
};
use std::time::Instant;

fn opcao(nome: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == nome)
        .and_then(|i| a.get(i + 1).cloned())
}

fn tem(nome: &str) -> bool {
    std::env::args().any(|a| a == nome)
}

struct Casa {
    sim: Sim,
    lib: MaterialLibrary,
    motor: TransitionEngine,
    asset: ParticleAsset,
    spawn: SpawnedAsset,
    rompidas: usize,
}

impl Casa {
    fn nova(spec: &ConstrucaoSpec, subpassos: u32) -> Self {
        let lib = MaterialLibrary::builtin();
        let reg = lib.registry().clone();
        let mut sim = Sim::new(SimConfig {
            substeps: subpassos,
            iterations: 1,
            max_velocity: 60.0,
            ..SimConfig::default()
        });
        sim.materials = reg.table();
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: reg.id("terra"),
        });
        let (asset, st) = spec.montar(Some(&reg)).expect("construção válida");
        let opts = SpawnOptions {
            self_collide: true,
            ..SpawnOptions::default()
        };
        let spawn = asset.spawn_with(&mut sim, &reg, &Transform::IDENTITY, BodyId(1), &opts);
        ajustar_massas(&asset, &spawn, &mut sim, false, 1.0);
        println!(
            "{} de {} andar(es): {} partículas ({} presas), {} peças em {} corpos, {} sobreposições",
            spec.material,
            spec.andares,
            st.particulas,
            st.fixas,
            st.total_pecas,
            st.corpos,
            st.sobreposicoes
        );
        let motor = TransitionEngine::from_library(&lib);
        Self {
            sim,
            lib,
            motor,
            asset,
            spawn,
            rompidas: 0,
        }
    }

    /// Quanto cada grupo rígido pesa sobre as ligações e os apoios que o seguram.
    fn exigencia(&self) {
        let (p, c) = (&self.sim.particles, &self.sim.constraints);
        let mut grupo = vec![u32::MAX; p.len()];
        let mut massa = vec![0.0f64; c.shape.len()];
        for (g, x) in c.shape.iter().enumerate() {
            for &i in &x.particles {
                grupo[i as usize] = g as u32;
                massa[g] += 1.0 / f64::from(p.inv_mass[i as usize]);
            }
        }
        let mut lig = vec![(0u32, 0.0f64); c.shape.len()];
        for d in &c.distance {
            let (a, b) = (grupo[d.a as usize], grupo[d.b as usize]);
            for (g, i) in [(a, d.a), (b, d.b)] {
                if a != b && g != u32::MAX {
                    let l = &mut lig[g as usize];
                    l.0 += 1;
                    l.1 += 1.0 / f64::from(p.inv_mass[i as usize]);
                }
            }
        }
        let lado = 0.12;
        let cel = |x: Vec3| (x / lado).floor().as_ivec3().to_array();
        let mut m = std::collections::BTreeMap::<[i32; 3], Vec<u32>>::new();
        for i in p.alive() {
            m.entry(cel(p.pos[i as usize])).or_default().push(i);
        }
        let mut apoio = vec![(0u32, 0.0f64); c.shape.len()];
        for i in p.alive() {
            let k = i as usize;
            let g = grupo[k];
            if g == u32::MAX {
                continue;
            }
            let q = cel(p.pos[k]);
            let toca = (0..27).any(|n| {
                let v = [q[0] + n % 3 - 1, q[1] + n / 3 % 3 - 1, q[2] + n / 9 - 1];
                m.get(&v).is_some_and(|l| {
                    l.iter().any(|&j| {
                        let d = p.pos[k] - p.pos[j as usize];
                        grupo[j as usize] != g
                            && d.y > 0.5 * d.length()
                            && d.length() < 1.05 * (p.radius[k] + p.radius[j as usize])
                    })
                })
            });
            if toca {
                apoio[g as usize].0 += 1;
                apoio[g as usize].1 += 1.0 / f64::from(p.inv_mass[k]);
            }
        }
        let mut v: Vec<usize> = (0..c.shape.len()).collect();
        v.sort_by(|a, b| massa[*b].total_cmp(&massa[*a]));
        for g in v.into_iter().take(5) {
            println!(
                "  grupo de {} ({:.0} kg): {} ligações para fora ({:.1} kg), {} partículas apoiadas ({:.1} kg); \
                 massa/ligadas {:.0}, massa/(ligadas + apoiadas) {:.0}",
                c.shape[g].particles.len(),
                massa[g],
                lig[g].0,
                lig[g].1,
                apoio[g].0,
                apoio[g].1,
                massa[g] / lig[g].1.max(1e-9),
                massa[g] / (lig[g].1 + apoio[g].1).max(1e-9)
            );
        }
    }

    fn passo(&mut self, fogo: bool) {
        self.sim.step();
        for e in &self.sim.events {
            if let SimEvent::Break {
                kind: DistanceKind::Ligante(_),
                ..
            } = e
            {
                self.rompidas += 1;
            }
        }
        if fogo {
            let dt = self.sim.config.dt;
            self.motor.apply(&mut self.sim, self.lib.registry(), dt);
        }
    }

    fn livres(&self) -> usize {
        let p = &self.sim.particles;
        p.alive().filter(|&i| p.inv_mass[i as usize] > 0.0).count()
    }

    /// Peças que saíram mais de 10 cm do lugar.
    fn fora_do_lugar(&self) -> usize {
        let p = &self.sim.particles;
        self.asset
            .pecas
            .iter()
            .filter(|v| !v.fixa && !v.particulas.is_empty())
            .filter(|v| {
                let k = v.particulas[0] as usize;
                let i = self.spawn.particles[k];
                !p.is_alive(i) || p.pos[i as usize].distance(self.asset.particles[k].pos) > 0.10
            })
            .count()
    }

    fn mostrar(&self, rotulo: &str) {
        println!(
            "  {rotulo}: dormindo {} de {}, {} ligações rompidas, {} peças fora do lugar",
            self.sim.total_dormindo(),
            self.livres(),
            self.rompidas,
            self.fora_do_lugar()
        );
    }

    fn movel(&mut self, chave: u64, shape: Collider, centro: Vec3, v: Vec3) {
        let material = self.lib.registry().id("ferro");
        self.sim.moveis.push(ColisorMovel {
            chave,
            shape,
            material,
            centro,
            velocidade: v,
            angular: Vec3::ZERO,
            pe: false,
            campo: None,
        });
    }

    fn altura_do_piso(&self) -> f32 {
        let p = &self.sim.particles;
        p.alive()
            .map(|i| i as usize)
            .filter(|&k| {
                let x = p.pos[k];
                x.x.abs() < 0.3 && x.z.abs() < 0.3 && (2.0..3.6).contains(&x.y)
            })
            .map(|k| p.pos[k].y + p.radius[k])
            .fold(0.0, f32::max)
    }
}

fn main() {
    let numero = |n: &str, d: u32| opcao(n).and_then(|v| v.parse().ok()).unwrap_or(d);
    let spec = ConstrucaoSpec {
        montagem: Montagem::Casa,
        material: opcao("--material").unwrap_or_else(|| "madeira".into()),
        andares: numero("--andares", 1),
        comprimento: 4.4,
        largura: 4.0,
        altura: 2.6,
        seed: 5,
        ..ConstrucaoSpec::default()
    };
    let subpassos = numero("--subpassos", 8);
    let mut c = Casa::nova(&spec, subpassos);
    c.exigencia();
    let x = generators::construcao::exigencia(&c.sim, BodyId(1));
    println!(
        "  exigência {x:.0} 1/m: a regra pede {} subpassos",
        generators::construcao::subpassos(x, 9.81, 1.0 / 60.0)
    );
    let passos = numero("--segundos", 10) * 60;
    let (mut dormiu, mut ms, mut acordada) = (None, 0.0, 0u32);
    for k in 0..passos {
        let t = Instant::now();
        c.passo(false);
        if dormiu.is_none() {
            ms += t.elapsed().as_secs_f64() * 1000.0;
            acordada += 1;
            if c.sim.total_dormindo() as usize == c.livres() {
                dormiu = Some(k as f32 / 60.0);
            }
        }
        if k % 120 == 119 {
            c.mostrar(&format!("{:>2} s", (k + 1) / 60));
        }
    }
    println!(
        "  => {subpassos} subpassos: {}, {:.1} ms por passo acordada, {} rompidas, {} fora do lugar",
        dormiu.map_or("não dormiu".into(), |t: f32| format!(
            "dormiu aos {t:.1} s"
        )),
        ms / f64::from(acordada.max(1)),
        c.rompidas,
        c.fora_do_lugar()
    );
    if tem("--gente") {
        let y = if spec.andares > 1 {
            c.altura_do_piso()
        } else {
            0.55
        };
        println!("  duas pessoas andando no piso, a {y:.2} m:");
        for k in 0..600 {
            let t = k as f32 / 60.0;
            for (n, fase) in [(0u64, 0.0f32), (1, 1.7)] {
                // vai e volta a 1,5 m/s, com os pés no piso
                let w = 1.5;
                let x = Vec3::new(
                    (w * t + fase).sin(),
                    y + 0.875,
                    if n == 0 { -0.6 } else { 0.6 },
                );
                let v = Vec3::new(w * (w * t + fase).cos(), 0.0, 0.0);
                c.movel(
                    100 + n,
                    Collider::Capsule {
                        a: x - Vec3::Y * 0.575,
                        b: x + Vec3::Y * 0.575,
                        radius: 0.3,
                    },
                    x,
                    v,
                );
            }
            c.passo(false);
            c.sim.moveis.clear();
        }
        c.mostrar("depois de 10 s");
    }
    if tem("--marreta") {
        let y = if spec.andares > 1 { 3.8 } else { 1.4 };
        println!("  marreta de 20 cm a 9 m/s na parede da frente, a {y:.1} m:");
        for k in 0..120 {
            let z = -3.0 + 9.0 * (k as f32 / 60.0);
            if z < -1.4 {
                let x = Vec3::new(1.2, y, z);
                c.movel(
                    200,
                    Collider::Sphere {
                        center: x,
                        radius: 0.1,
                    },
                    x,
                    Vec3::Z * 9.0,
                );
            }
            c.passo(false);
            c.sim.moveis.clear();
        }
        c.mostrar("depois");
    }
    if tem("--carro") {
        println!("  carro de 1,8 × 1,4 × 4 m a 14 m/s (50 km/h) contra a parede da frente:");
        for k in 0..240 {
            let z = -6.0 + 14.0 * (k as f32 / 60.0);
            if z < -1.0 {
                let x = Vec3::new(-0.9, 0.9, z);
                c.movel(
                    300,
                    Collider::Box {
                        center: x,
                        half: Vec3::new(0.9, 0.7, 2.0),
                        rotation: Quat::IDENTITY,
                    },
                    x,
                    Vec3::Z * 14.0,
                );
            }
            c.passo(false);
            c.sim.moveis.clear();
        }
        c.mostrar("depois");
    }
    if tem("--fogo") {
        println!("  fogo no canto do térreo:");
        for k in 0..numero("--fogo", 60) * 60 {
            if k < 60 * 60 {
                let p = &mut c.sim.particles;
                for i in p.alive().collect::<Vec<_>>() {
                    let q = i as usize;
                    let x = p.pos[q];
                    if x.x > 1.4 && x.z > 1.2 && x.y < 2.0 && p.fuel[q] > 0.0 {
                        p.temperature[q] = 900.0;
                    }
                }
            }
            c.passo(true);
            // a fumaça só custa
            let fumaca = c.lib.registry().id("fumaca");
            let p = &c.sim.particles;
            let gas: Vec<u32> = p
                .alive()
                .filter(|&i| p.material[i as usize] == fumaca)
                .collect();
            c.sim.despawn_particles(&gas);
            if k % 1800 == 1799 {
                c.mostrar(&format!("{:>2} s", (k + 1) / 60));
            }
        }
    }
}
