//! Determinismo: roda a mesma cena (mista: tecido, água, chama, madeira, músculo e corpo
//! fraturável) várias vezes e compara o `state_hash` passo a passo. Também compara 1 thread
//! contra todas as threads do rayon (o paralelismo não pode mudar o resultado) e um snapshot
//! (postcard, como o snapshot do `world`) no meio da execução, retomado em outra simulação.
//!
//! Com `--grande`, usa o corpo sintético (`scenes::creature`) com um trecho de terreno de
//! partículas de 10 cm e chuva de gotas de 6 mm: milhares de partículas (passa pelos caminhos
//! paralelos do solver), raios muito diferentes (grade em níveis) e partículas criadas durante a
//! execução.
//!
//! Uso: `cargo run -p sim-core --release --example determinismo -- [--2d] [--grande] [passos]`

use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::scenes;
use sim_core::{BodyId, Dim, MaterialId, Sim, Vec3};

/// Cena grande: corpo sintético, terreno grosso ao lado e a água da chuva.
fn cena_grande() -> (Sim, MaterialId) {
    let mut s = scenes::creature(Dim::D3);
    let terra = particle_of(&s.sim, s.mats.soil, BodyId::NONE);
    spawn_lattice(
        &mut s.sim,
        Vec3::new(2.7, 0.1, -2.3),
        [40, 1, 24],
        0.1,
        terra,
        0.0,
    );
    (s.sim, s.mats.water)
}

/// Um passo; na cena grande, antes, a onda dos músculos e 4 gotas de chuva (posições fixas por
/// passo).
fn avancar(sim: &mut Sim, agua: Option<MaterialId>) {
    if let Some(agua) = agua {
        let k = sim.step_index as u32;
        scenes::muscle_wave(sim, k as f32 / 60.0);
        let mut gota = particle_of(sim, agua, BodyId::NONE);
        gota.radius = 0.006;
        gota.vel = Vec3::new(0.0, -6.0, 0.0);
        for q in 0..4u32 {
            let h = (k.wrapping_mul(2_654_435_761) ^ q.wrapping_mul(40_503)).wrapping_mul(97);
            let fx = (h & 0xffff) as f32 / 65535.0;
            let fz = (h >> 16) as f32 / 65535.0;
            gota.pos = Vec3::new(-2.4 + 10.0 * fx, 2.5, -2.0 + 4.0 * fz);
            sim.spawn_particle(gota);
        }
    }
    sim.step();
}

fn cena(dim: Dim) -> Sim {
    let mut s = scenes::mixed(dim);
    // acrescenta um bloco de pedra fraturável caindo e uma explosão para cobrir mais fases
    let stone = s.mats.stone;
    let t = sim_core::builders::particle_of(&s.sim, stone, sim_core::BodyId(9));
    sim_core::builders::spawn_rigid_block(
        &mut s.sim,
        Vec3::new(-0.9, 3.0, 0.0),
        [4, 3, 3],
        0.05,
        t,
        1.0,
        Some((1e-7, 0.05)),
    );
    s.sim.force_fields.push(sim_core::ForceField::Blast {
        center: Vec3::new(0.0, 0.2, 0.0),
        radius: 0.6,
        strength: 3.0,
    });
    s.sim
}

fn rodar(mut sim: Sim, passos: u32, agua: Option<MaterialId>) -> Vec<u64> {
    let mut hs = Vec::with_capacity(passos as usize);
    for _ in 0..passos {
        avancar(&mut sim, agua);
        hs.push(sim.state_hash());
    }
    hs
}

fn comparar(nome: &str, a: &[u64], b: &[u64]) -> bool {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        None => {
            println!(
                "{nome}: idênticos em {} passos (hash final {:016x})",
                a.len(),
                a[a.len() - 1]
            );
            true
        }
        Some(k) => {
            println!(
                "{nome}: DIVERGIU no passo {} ({:016x} != {:016x})",
                k + 1,
                a[k],
                b[k]
            );
            false
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dim = if args.iter().any(|a| a == "--2d") {
        Dim::D2
    } else {
        Dim::D3
    };
    let grande = args.iter().any(|a| a == "--grande");
    let passos: u32 = args
        .iter()
        .find_map(|a| a.parse().ok())
        .unwrap_or(if grande { 90 } else { 240 });
    let (base, agua) = if grande {
        let (s, a) = cena_grande();
        (s, Some(a))
    } else {
        (cena(dim), None)
    };
    println!(
        "cena {} com {} passos",
        if grande {
            "grande (corpo + terreno grosso + chuva) 3D"
        } else if dim == Dim::D2 {
            "mista 2D"
        } else {
            "mista 3D"
        },
        passos
    );
    println!(
        "partículas: {}, restrições: {}",
        base.particles.alive_count(),
        base.constraints.count()
    );
    let mut ok = true;

    // 1) duas execuções no pool padrão
    let a = rodar(base.clone(), passos, agua);
    let b = rodar(base.clone(), passos, agua);
    ok &= comparar("execução 1 × execução 2", &a, &b);

    // 2) uma thread × todas as threads
    let um = rayon::ThreadPoolBuilder::new().num_threads(1).build();
    match um {
        Ok(pool) => {
            let c = pool.install(|| rodar(base.clone(), passos, agua));
            ok &= comparar(
                &format!("1 thread × {} threads", rayon::current_num_threads()),
                &a,
                &c,
            );
        }
        Err(e) => println!("não foi possível criar o pool de 1 thread: {e}"),
    }

    // 3) snapshot no meio (postcard, o formato do `world`) e retomada em outra simulação
    let meio = passos / 2;
    let mut s1 = base.clone();
    for _ in 0..meio {
        avancar(&mut s1, agua);
    }
    match postcard::to_allocvec(&s1) {
        Ok(bytes) => match postcard::from_bytes::<Sim>(&bytes) {
            Ok(mut s2) => {
                let mut ra = Vec::new();
                let mut rb = Vec::new();
                for _ in meio..passos {
                    avancar(&mut s1, agua);
                    avancar(&mut s2, agua);
                    ra.push(s1.state_hash());
                    rb.push(s2.state_hash());
                }
                ok &= comparar("contínua × retomada do snapshot", &ra, &rb);
            }
            Err(e) => {
                println!("falha ao ler o snapshot: {e}");
                ok = false;
            }
        },
        Err(e) => {
            println!("falha ao gravar o snapshot: {e}");
            ok = false;
        }
    }

    // 4) seed diferente muda o resultado (sanidade do hash)
    let mut outra = base.clone();
    outra.particles.pos[0].x += 1e-4;
    let d = rodar(outra, passos.min(60), agua);
    let iguais = a[..d.len()] == d[..];
    println!(
        "perturbação de 0,1 mm muda o hash: {}",
        if iguais { "NÃO (erro)" } else { "sim" }
    );
    ok &= !iguais;
    let m = rodar_metricas(base, passos);
    println!("{m}");
    println!(
        "{}",
        if ok {
            "DETERMINISMO OK"
        } else {
            "DETERMINISMO FALHOU"
        }
    );
    if !ok {
        std::process::exit(1);
    }
}

fn rodar_metricas(mut sim: Sim, passos: u32) -> String {
    sim.step_n(passos);
    let m = sim.metrics();
    format!(
        "final: massa={:.3} kg Ec={:.3} J quebras={} eventos={} finito={}",
        m.total_mass, m.kinetic_energy, m.broken, m.events, !m.non_finite
    )
}
