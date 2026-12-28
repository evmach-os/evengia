//! A fumaça da queima nasce fora do que arde, sem atravessar parede, teto nem tampa; o vapor nasce onde nascia.

use materials::rules::Condition;
use materials::{Action, MaterialLibrary, RuleDef, RuleSet, TransitionEngine};
use sim_core::builders::{particle_of, spawn_rigid_block};
use sim_core::collider::ColisorMovel;
use sim_core::sim::Dim;
use sim_core::{
    BodyId, Collider, MaterialId, ParticleDesc, ParticleFlags, Quat, Sim, StaticCollider, Vec3,
    scenes,
};

/// O material com fumaça própria sai da regra comum; os outros ficam nela, iguais.
#[test]
fn cada_material_escolhe_a_sua_fumaca() {
    let lib = MaterialLibrary::builtin();
    let fumaca = |nome: &str| {
        let r = (lib.rules().rules.iter())
            .find(|r| {
                r.materials.iter().any(|m| m == nome)
                    && r.then.iter().any(|a| matches!(a, Action::Burn { .. }))
            })
            .unwrap_or_else(|| panic!("{nome} não queima"));
        r.then
            .iter()
            .find_map(|a| match a {
                Action::Burn {
                    smoke,
                    smoke_fraction,
                    ..
                } => Some((smoke.clone(), *smoke_fraction)),
                _ => None,
            })
            .unwrap()
    };
    let comum = Some("fumaca".to_string());
    assert_eq!(fumaca("madeira"), (comum.clone(), 0.6));
    assert_eq!(fumaca("grama"), (comum, 0.3));
    assert_eq!(fumaca("gordura"), (Some("fumaca_preta".into()), 0.6));

    let mut alcool = lib.registry().get(lib.registry().id("tecido")).clone();
    alcool.chama.fumaca = Some(materials::FumacaDef {
        quanta: 0.0,
        material: "fumaca".into(),
    });
    let mut regras = lib.rules().clone();
    regras.fumaca_dos_materiais([&alcool].into_iter());
    let r = regras.get("queima:tecido").expect("regra só dele");
    assert!(
        matches!(&r.then[0], Action::Burn { smoke: None, smoke_fraction, .. } if *smoke_fraction == 0.0)
    );
}

const R: f32 = 0.1;
const DT: f32 = 1.0 / 60.0;

fn caixa(centro: Vec3, meia: Vec3) -> Collider {
    Collider::Box {
        center: centro,
        half: meia,
        rotation: Quat::IDENTITY,
    }
}

/// Fardo de 5 × 4 × 5 grãos, todo aceso, com o canto na origem.
struct Cena {
    sim: Sim,
    motor: TransitionEngine,
    lib: MaterialLibrary,
    pedra: MaterialId,
}

impl Cena {
    fn nova() -> Self {
        let lib = MaterialLibrary::builtin();
        let mut sim = scenes::empty(Dim::D3, 3).sim;
        sim.materials = lib.registry().table();
        sim.config.substeps = 8;
        let pedra = lib.registry().id("pedra");
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: pedra,
        });
        let t = ParticleDesc {
            temperature: 450.0,
            moisture: 0.0,
            ..particle_of(&sim, lib.registry().id("grama"), BodyId(1))
        };
        spawn_rigid_block(&mut sim, Vec3::splat(R), [5, 4, 5], R, t, 1.0, None);
        Self {
            motor: TransitionEngine::from_library(&lib),
            sim,
            lib,
            pedra,
        }
    }

    fn parede(&mut self, shape: Collider) {
        self.sim.colliders.push(StaticCollider {
            shape,
            material: self.pedra,
        });
    }

    /// Roda e chama `ver` com a posição de cada fumaça no passo em que ela nasce.
    fn nascem(&mut self, segundos: f32, mut ver: impl FnMut(Vec3)) -> usize {
        let fumaca = self.lib.registry().id("fumaca");
        let mut quantas = 0;
        for _ in 0..(segundos / DT) as u32 {
            self.sim.step();
            let p = &self.sim.particles;
            let antes: Vec<bool> = (0..p.len())
                .map(|i| p.is_alive(i as u32) && p.material[i] == fumaca)
                .collect();
            self.motor.apply(&mut self.sim, self.lib.registry(), DT);
            let p = &self.sim.particles;
            for i in p.alive().map(|i| i as usize) {
                if p.material[i] == fumaca && !antes.get(i).copied().unwrap_or(false) {
                    quantas += 1;
                    ver(p.pos[i]);
                }
            }
        }
        quantas
    }
}

/// No aberto, a fumaça não nasce entre os grãos.
#[test]
fn nasce_fora_do_fardo() {
    let mut c = Cena::nova();
    let mut dentro = 0;
    let n = c.nascem(3.0, |x| {
        let folga = Vec3::splat(0.05);
        dentro +=
            u32::from(x.cmpgt(folga).all() && x.cmplt(Vec3::new(1.0, 0.8, 1.0) - folga).all());
    });
    println!("{n} fumaças, {dentro} dentro do fardo");
    assert!(n > 100);
    assert_eq!(dentro, 0);
}

/// Caixa fechada, encostada no fardo: de colisor fixo, de corpo móvel e de peças de partículas.
#[test]
fn caixa_fechada_segura_a_fumaca() {
    let (dentro, fina) = (Vec3::new(1.0, 0.9, 1.0), 0.02);
    let (meio, meia) = (dentro * 0.5, dentro * 0.5);
    let tampas: Vec<Collider> = [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ]
    .iter()
    .map(|&d| {
        let e = d.abs();
        caixa(
            meio + d * (meia + Vec3::splat(fina)),
            e * fina + (Vec3::ONE - e) * (meia + 0.05),
        )
    })
    .collect();
    let confere = |nome: &str, c: &mut Cena| {
        let n = c.nascem(3.0, |x| {
            assert!(
                x.cmpgt(Vec3::splat(-0.02)).all() && x.cmplt(dentro + 0.02).all(),
                "{nome}: nasceu fora, em {x:?}"
            );
        });
        println!("{nome}: {n} fumaças");
        assert!(n > 100);
    };
    let mut c = Cena::nova();
    tampas.iter().for_each(|t| c.parede(t.clone()));
    confere("fixa", &mut c);

    let mut c = Cena::nova();
    for (k, t) in tampas.iter().enumerate() {
        c.sim.moveis.push(ColisorMovel {
            chave: k as u64 + 1,
            shape: t.clone(),
            material: c.pedra,
            centro: meio,
            velocidade: Vec3::ZERO,
            angular: Vec3::ZERO,
            pe: false,
            campo: None,
        });
    }
    confere("de corpos móveis", &mut c);

    let mut c = Cena::nova();
    let t = ParticleDesc {
        flags: ParticleFlags::FIXED,
        ..particle_of(&c.sim, c.pedra, BodyId(2))
    };
    for x in -1..=5 {
        for y in -1..=5 {
            for z in -1..=5 {
                if [x, z].iter().any(|k| *k == -1 || *k == 5) || y == -1 || y == 5 {
                    c.sim.spawn_particle(ParticleDesc {
                        pos: Vec3::new(x as f32, y as f32, z as f32) * 0.2 + R,
                        radius: R,
                        ..t
                    });
                }
            }
        }
    }
    // de partículas, a tampa fica uma camada acima e a caixa vai até a face de dentro dela
    let n = c.nascem(3.0, |x| {
        assert!(
            x.cmpgt(Vec3::splat(-0.1)).all() && x.cmplt(Vec3::new(1.1, 1.1, 1.1)).all(),
            "de partículas: nasceu fora, em {x:?}"
        );
    });
    assert!(n > 100);
}

/// Sob um telhado encostado, a fumaça sai pelos lados, nunca por cima dele.
#[test]
fn telhado_segura_a_fumaca() {
    let mut c = Cena::nova();
    c.parede(caixa(Vec3::new(0.5, 0.84, 0.5), Vec3::new(1.5, 0.02, 1.5)));
    let n = c.nascem(3.0, |x| {
        assert!(x.y < 0.82, "nasceu sobre o telhado, em {x:?}")
    });
    assert!(n > 100);
}

/// Vapor solto por uma regra (panela, caldeira) nasce colado na fonte, mesmo dentro de um monte de grãos.
#[test]
fn vapor_nasce_onde_nascia() {
    let lib = MaterialLibrary::builtin();
    let regra = RuleDef {
        name: "ferve".into(),
        materials: vec!["pedra".into()],
        when: vec![Condition::TemperatureAbove(100.0)],
        then: vec![Action::Emit {
            material: "vapor".into(),
            rate: 1.0,
            particle_mass: 0.01,
            radius: 0.05,
            speed: 0.5,
            temperature: Some(120.0),
            take_mass: false,
        }],
        ..lib.rules().rules[0].clone()
    };
    let mut c = Cena::nova();
    // fogo também aceso na cena: a busca da fumaça está ativa
    c.motor = TransitionEngine::new(RuleSet {
        rules: lib.rules().rules.iter().cloned().chain([regra]).collect(),
        ..lib.rules().clone()
    });
    let quente = ParticleDesc {
        temperature: 300.0,
        flags: ParticleFlags::FIXED,
        ..particle_of(&c.sim, c.pedra, BodyId(3))
    };
    let ids = spawn_rigid_block(
        &mut c.sim,
        Vec3::new(1.2, R, R),
        [4, 4, 4],
        R,
        quente,
        1.0,
        None,
    );
    let vapor = lib.registry().id("vapor");
    let mut vistos = 0;
    for _ in 0..60 {
        c.sim.step();
        let n = c.sim.particles.len();
        let vivas: Vec<bool> = (0..n).map(|i| c.sim.particles.is_alive(i as u32)).collect();
        c.motor.apply(&mut c.sim, c.lib.registry(), DT);
        let p = &c.sim.particles;
        for i in p.alive().map(|i| i as usize) {
            if p.material[i] != vapor || vivas.get(i).copied().unwrap_or(false) {
                continue;
            }
            vistos += 1;
            // logo acima da fonte, com o sorteio de meio raio para os lados
            let colado = ids.particles.iter().any(|&f| {
                let d = p.pos[i] - p.pos[f as usize];
                (d.y - (R + 0.05)).abs() < 1e-3 && d.x.abs() <= 0.051 && d.z.abs() <= 0.051
            });
            assert!(colado, "vapor deslocado para {:?}", p.pos[i]);
        }
    }
    println!("{vistos} vapores");
    assert!(vistos > 50);
}

/// Impressão digital de uma cena que só ferve, para comparar com a versão anterior do motor (`FERVER` = arquivo
/// que recebe a soma de cada passo).
#[test]
fn so_ferve_mostra_a_impressao() {
    let mut c = Cena::nova();
    // sem o fardo
    for i in 0..c.sim.particles.len() as u32 {
        c.sim.particles.kill(i);
    }
    c.sim.constraints.shape.clear();
    c.sim.shape_rotations.clear();
    let agua = ParticleDesc {
        temperature: 700.0,
        ..particle_of(&c.sim, c.lib.registry().id("agua"), BodyId::NONE)
    };
    for k in 0..500 {
        let x = Vec3::new((k % 10) as f32, (k / 100) as f32, (k / 10 % 10) as f32) * 0.1;
        c.sim.spawn_particle(ParticleDesc {
            pos: x + Vec3::new(0.05, 0.05, 0.05),
            radius: 0.05,
            temperature: 300.0 + k as f32,
            ..agua
        });
    }
    let vapor = c.lib.registry().id("vapor");
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut pico = 0;
    let mut somas = String::new();
    for _ in 0..180 {
        c.sim.step();
        c.motor.apply(&mut c.sim, c.lib.registry(), DT);
        let p = &c.sim.particles;
        pico = pico.max(
            (p.alive())
                .filter(|&i| p.material[i as usize] == vapor)
                .count(),
        );
        for i in p.alive().map(|i| i as usize) {
            for v in [p.pos[i].x, p.pos[i].y, p.pos[i].z, p.temperature[i]] {
                // 0 e -0 valem o mesmo
                h = (h ^ u64::from((v + 0.0).to_bits())).wrapping_mul(0x0100_0000_01b3);
            }
        }
        somas.push_str(&format!("{h:016x}\n"));
    }
    if let Ok(arquivo) = std::env::var("FERVER") {
        std::fs::write(arquivo, somas).expect("arquivo");
    }
    println!("ferver;{h:016x};até {pico} de vapor");
    assert!(pico > 100);
}
