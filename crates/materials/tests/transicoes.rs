//! O que muda de comportamento sai do sólido: fardo queimado vira um monte raso de cinza, gelo que derrete
//! escorre, e o que endurece gruda.

use materials::{MaterialLibrary, TransitionEngine};
use sim_core::builders::{particle_of, spawn_lattice, spawn_rigid_block};
use sim_core::sim::Dim;
use sim_core::{BodyId, Collider, ParticleDesc, Phase, Sim, StaticCollider, Vec3, scenes};

struct Cena {
    sim: Sim,
    lib: MaterialLibrary,
    regras: TransitionEngine,
}

fn cena() -> Cena {
    let lib = MaterialLibrary::builtin();
    let mut sim = scenes::empty(Dim::D3, 3).sim;
    sim.materials = lib.registry().table();
    sim.config.substeps = 8;
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: lib.registry().id("pedra"),
    });
    let regras = TransitionEngine::from_library(&lib);
    Cena { sim, lib, regras }
}

impl Cena {
    fn passo(&mut self) {
        self.sim.step();
        self.regras
            .apply(&mut self.sim, self.lib.registry(), 1.0 / 60.0);
    }

    fn de(&self, nome: &str) -> Vec<usize> {
        let m = self.lib.registry().id(nome);
        let p = &self.sim.particles;
        p.alive()
            .map(|i| i as usize)
            .filter(|&i| p.material[i] == m)
            .collect()
    }

    fn massa(&self, ids: &[usize]) -> f64 {
        let p = &self.sim.particles;
        ids.iter().map(|&i| 1.0 / p.inv_mass[i] as f64).sum()
    }
}

#[test]
fn fardo_queimado_vira_monte_raso_e_a_viga_cai() {
    let mut c = cena();
    let r = 0.1;
    let feno = c.lib.registry().id("grama");
    let t = ParticleDesc {
        temperature: 450.0,
        moisture: 0.0,
        ..particle_of(&c.sim, feno, BodyId(1))
    };
    let n = [5, 4, 5];
    let fardo = spawn_rigid_block(&mut c.sim, Vec3::splat(r), n, r, t, 1.0, None);
    let altura = n[1] as f32 * 2.0 * r;
    let antes: Vec<usize> = fardo.particles.iter().map(|&i| i as usize).collect();
    let m0 = c.massa(&antes);
    let pedra = particle_of(&c.sim, c.lib.registry().id("pedra"), BodyId(2));
    let topo = Vec3::new(0.0, altura + r, 0.5);
    let viga = spawn_rigid_block(&mut c.sim, topo, [6, 1, 1], r, pedra, 1.0, None);
    let y_viga = |c: &Cena| {
        let p = &c.sim.particles;
        viga.particles
            .iter()
            .map(|&i| p.pos[i as usize].y)
            .fold(0.0, f32::max)
    };
    let mut passos = 0;
    while !c.de("grama").is_empty() {
        c.passo();
        passos += 1;
        assert!(passos < 6000, "sobrou capim: {}", c.de("grama").len());
    }
    for _ in 0..300 {
        c.passo();
    }
    let cinza = c.de("cinza");
    let p = &c.sim.particles;
    let raio = cinza.iter().map(|&i| p.radius[i]).fold(0.0, f32::max);
    let alto = cinza
        .iter()
        .map(|&i| p.pos[i].y + p.radius[i])
        .fold(0.0, f32::max);
    let m1 = c.massa(&cinza);
    println!(
        "queimou em {passos} passos; {} cinzas de raio até {raio:.3}, monte de {alto:.3} m (fardo {altura:.2}), massa {:.1}%, viga a {:.2} m",
        cinza.len(),
        100.0 * m1 / m0,
        y_viga(&c)
    );
    assert_eq!(cinza.len(), antes.len());
    assert!(alto < 0.15 * altura, "monte de {alto:.3} m");
    assert!(
        (0.02..0.08).contains(&(m1 / m0)),
        "cinza: {:.1}% da massa",
        100.0 * m1 / m0
    );
    // nenhuma cinza no ar: encosta no chão, na viga ou em outra partícula
    for &i in &cinza {
        let apoiada = p.pos[i].y < 1.2 * p.radius[i]
            || p.alive().map(|j| j as usize).any(|j| {
                j != i
                    && p.pos[j].y < p.pos[i].y
                    && (p.pos[j] - p.pos[i]).length() < 1.2 * (p.radius[i] + p.radius[j])
            });
        assert!(apoiada, "cinza no ar em {:?}", p.pos[i]);
    }
    assert!(y_viga(&c) < 0.35, "a viga não caiu: {:.2} m", y_viga(&c));
    // conta fechada: o que não é cinza saiu em gás e fumaça
    let t = &c.regras.total;
    let saiu = t.gas_to_air_kg + t.emitted_kg;
    assert!(
        (m0 - m1 - saiu).abs() < 0.02 * m0,
        "massa: {m0:.3} kg = {m1:.3} de cinza + {saiu:.3} no ar"
    );
}

#[test]
fn bloco_de_gelo_que_derrete_escorre() {
    let mut c = cena();
    let r = 0.05;
    let gelo = c.lib.registry().id("gelo");
    let t = ParticleDesc {
        temperature: 20.0,
        ..particle_of(&c.sim, gelo, BodyId(1))
    };
    c.sim.config.ambient_temperature = 40.0;
    spawn_rigid_block(&mut c.sim, Vec3::splat(r), [5, 5, 5], r, t, 1.0, None);
    let quentes = c.de("gelo");
    let mut passos = 0;
    while !c.de("gelo").is_empty() {
        // calor de fora, para não esperar o derretimento natural
        for &i in &quentes {
            c.sim.particles.temperature[i] += 1.0;
        }
        c.passo();
        passos += 1;
        assert!(passos < 3000, "não derreteu");
    }
    for _ in 0..180 {
        c.passo();
    }
    let p = &c.sim.particles;
    let agua = c.de("agua");
    let alto = agua.iter().map(|&i| p.pos[i].y + r).fold(0.0, f32::max);
    println!(
        "derreteu em {passos} passos; {} águas, topo {alto:.3} m",
        agua.len()
    );
    assert!(c.sim.constraints.shape.is_empty(), "o grupo rígido ficou");
    assert!(alto < 0.2, "a água guardou a forma do bloco: {alto:.3} m");
}

#[test]
fn metade_do_grupo_vira_po_e_os_pedacos_caem_separados() {
    let mut c = cena();
    let r = 0.05;
    let pedra = particle_of(&c.sim, c.lib.registry().id("pedra"), BodyId(1));
    let b = spawn_rigid_block(
        &mut c.sim,
        Vec3::new(0.0, 1.0, 0.0),
        [9, 1, 1],
        r,
        pedra,
        1.0,
        None,
    );
    let meio = b.particles[4];
    c.sim.soltar_particulas(&[meio]);
    let g = &c.sim.constraints.shape;
    assert_eq!(g.len(), 2, "dois pedaços");
    assert!(g.iter().all(|g| g.particles.len() == 4));
    assert!(!c.sim.particles.body[meio as usize].is_some());
    c.sim.step();
    assert!(c.sim.particles.pos.iter().all(|p| p.is_finite()));
}

#[test]
fn agua_que_congela_vira_uma_peca() {
    let mut c = cena();
    let r = 0.05;
    let agua = c.lib.registry().id("agua");
    let t = ParticleDesc {
        temperature: -5.0,
        moisture: 1.0,
        ..particle_of(&c.sim, agua, BodyId::NONE)
    };
    c.sim.config.ambient_temperature = -20.0;
    // fôrma: sem paredes a água se espalha antes de congelar
    for normal in [Vec3::X, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Z] {
        c.sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal,
                offset: normal.min_element() * 0.4,
            },
            material: c.lib.registry().id("pedra"),
        });
    }
    let ids = spawn_lattice(&mut c.sim, Vec3::splat(r), [4, 2, 4], r, t, 0.0);
    let mut passos = 0;
    while !c.de("agua").is_empty() {
        for &i in &ids {
            c.sim.particles.temperature[i as usize] -= 1.0;
        }
        c.passo();
        passos += 1;
        assert!(passos < 3000, "não congelou");
    }
    assert!(
        c.de("gelo")
            .iter()
            .all(|&i| c.sim.particles.phase[i] == Phase::Solid)
    );
    let n = c.sim.constraints.distance.len();
    println!("congelou em {passos} passos com {n} ligações");
    assert!(n > ids.len() / 2, "o gelo ficou solto: {n} ligações");
}

/// Quem acende pelo calor de outra chama, com o combustível com que nasce numa cena (a massa toda, com a
/// água), acaba de queimar: folha e capim em segundos, madeira, tecido e corda em minutos. Seco ou úmido, a
/// massa que sai vai para o ar.
#[test]
fn aceso_pelo_calor_acaba_de_queimar() {
    let nomes = [
        "folha", "grama", "tecido", "corda", "madeira", "carvalho", "pinho", "casca",
    ];
    for umidade in [0.0, 0.05, 0.14] {
        let mut c = cena();
        let mut ids = Vec::new();
        for (k, n) in nomes.iter().enumerate() {
            let mut d = particle_of(&c.sim, c.lib.registry().id(n), BodyId(k as u32 + 1));
            d.radius = 0.03;
            d.pos = Vec3::new(k as f32 * 8.0, 0.03, 0.0);
            d.temperature = 600.0;
            d.moisture = umidade;
            let i = c.sim.spawn_particle(d) as usize;
            c.sim.particles.fuel[i] = 1.0 / c.sim.particles.inv_mass[i];
            ids.push(i);
        }
        let m0 = c.massa(&ids);
        let mut fim = vec![None; ids.len()];
        for passo in 1..=420 * 60 {
            c.passo();
            for (k, &i) in ids.iter().enumerate() {
                if fim[k].is_none() && c.sim.particles.material[i] != c.lib.registry().id(nomes[k])
                {
                    fim[k] = Some(passo as f32 / 60.0);
                }
            }
        }
        for (k, n) in nomes.iter().enumerate() {
            let limite = if k < 2 { 30.0 } else { 400.0 };
            println!("{n}, umidade {umidade}: acabou em {:?} s", fim[k]);
            assert!(
                fim[k].is_some_and(|t| t < limite),
                "{n}, umidade {umidade}: {:?}",
                fim[k]
            );
        }
        let t = &c.regras.total;
        let saiu = t.gas_to_air_kg + t.emitted_kg + t.evaporated_kg;
        let resta = c.massa(&ids);
        println!("massa: {m0:.4} kg = {resta:.4} + {saiu:.4} no ar");
        assert!((m0 - resta - saiu).abs() < 0.02 * m0);
    }
}
