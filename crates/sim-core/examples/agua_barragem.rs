//! Rompimento de barragem (dam break): mede se a água escoa como líquido.
//!
//! Coluna de água de largura `a` e altura `2a` encostada na parede da esquerda de um canal; no
//! instante 0 ela desaba. A frente da onda é comparada com o experimento de Martin & Moyce
//! (1952), em unidades adimensionais `Z = frente / a` e `T = t·√(2g/a)`: Z = 2 em T ≈ 1,4,
//! Z = 3 em T ≈ 2,2 e Z = 4 em T ≈ 2,9. Água "de geleia" (viscosa, coesa ou compressível
//! demais) fica muito atrás dessa curva, quica e não solta gotas no choque com a parede da
//! direita.
//!
//! Uso: `cargo run -p sim-core --release --example agua_barragem -- [raio] [subpassos]
//! [iteracoes]` (padrão 0,125 m como o espaçamento das águas das cenas, 8 subpassos, 1
//! iteração, como as cenas).

use glam::Vec3;
use sim_core::builders::{particle_of, spawn_lattice};
use sim_core::collider::{Collider, StaticCollider};
use sim_core::particle::{BodyId, ParticleDesc, ParticleFlags};
use sim_core::scenes;
use sim_core::sim::Dim;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r: f32 = args.first().and_then(|s| s.parse().ok()).unwrap_or(0.125);
    let sub: u32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(8);
    let it: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1);

    // canal: a = 20 partículas de largura, comprimento 5a, profundidade 6 partículas
    let n_a = 12u32;
    let a = n_a as f32 * 2.0 * r;
    let comp = 5.0 * a;
    let fundo = 6.0 * 2.0 * r;
    let mut s = scenes::empty(Dim::D3, 5);
    if std::env::var("SEM_ATRITO").is_ok() {
        let g = s.mats.ground;
        s.sim.materials.params[g.index()].friction = 0.0;
    }
    s.sim.config.substeps = sub;
    s.sim.config.iterations = it;
    let planos = [
        (Vec3::Y, 0.0),
        (Vec3::X, 0.0),
        (Vec3::NEG_X, -comp),
        (Vec3::Z, 0.0),
        (Vec3::NEG_Z, -fundo),
    ];
    for (n, o) in planos {
        s.sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: n,
                offset: o,
            },
            material: s.mats.ground,
        });
    }
    let t = particle_of(&s.sim, s.mats.water, BodyId::NONE);
    let t = ParticleDesc { moisture: 1.0, ..t };
    let ids = spawn_lattice(
        &mut s.sim,
        Vec3::new(r, r, r),
        [n_a, 2 * n_a, 6],
        r,
        t,
        0.02,
    );
    let sim = &mut s.sim;
    println!(
        "dam break: raio {r} m, a = {a:.2} m, {} partículas, {sub} subpassos × {it} iterações",
        ids.len()
    );
    let g = 9.81f32;
    let escala_t = (2.0 * g / a).sqrt();
    let marcos = [(2.0f32, 1.4f32), (3.0, 2.2), (4.0, 2.9)];
    let mut atingiu = [None::<f32>; 3];
    let dt = sim.config.dt;
    let mut max_comp = 0.0f32;
    let t0 = std::time::Instant::now();
    let passos = (4.0 / dt) as u32;
    for k in 1..=passos {
        sim.step();
        let tt = k as f32 * dt;
        let p = &sim.particles;
        let mut frente = 0.0f32;
        for &i in &ids {
            let i = i as usize;
            if p.flags[i].contains(ParticleFlags::DEAD) {
                continue;
            }
            if p.pos[i].y < 0.5 * a {
                frente = frente.max(p.pos[i].x + r);
            }
        }
        let z = frente / a;
        for (m, (zm, _)) in marcos.iter().enumerate() {
            if atingiu[m].is_none() && z >= *zm {
                atingiu[m] = Some(tt * escala_t);
            }
        }
        if k % 6 == 0 {
            // compressão: vizinhos a menos de 1,6 r (num líquido incompressível ≈ 0)
            let c = sobrepostas(sim, &ids, r);
            max_comp = max_comp.max(c);
        }
        if k % 15 == 0 {
            println!(
                "t {:.2} s  T {:.2}  Z {:.2}  gotas soltas {:>4}  v média {:.2} m/s",
                tt,
                tt * escala_t,
                z,
                soltas(sim, &ids, r),
                media_v(sim, &ids)
            );
        }
    }
    println!("--- frente contra Martin & Moyce (T em que Z foi atingido; menor = mais rápido)");
    for (m, (zm, tm)) in marcos.iter().enumerate() {
        match atingiu[m] {
            Some(tt) => println!("Z = {zm}: T {tt:.2} (experimento {tm:.1})"),
            None => println!("Z = {zm}: não atingido (experimento T {tm:.1})"),
        }
    }
    println!(
        "fração máxima de pares sobrepostos (< 1,6 r): {:.3}; {:.1} s de parede",
        max_comp,
        t0.elapsed().as_secs_f64()
    );
}

fn media_v(sim: &sim_core::Sim, ids: &[u32]) -> f32 {
    let p = &sim.particles;
    ids.iter().map(|&i| p.vel[i as usize].length()).sum::<f32>() / ids.len().max(1) as f32
}

/// Partículas sem vizinha a menos de 3 r (gotas e respingos soltos).
fn soltas(sim: &sim_core::Sim, ids: &[u32], r: f32) -> usize {
    let p = &sim.particles;
    let lim = (3.0 * r) * (3.0 * r);
    ids.iter()
        .filter(|&&i| {
            let x = p.pos[i as usize];
            !ids.iter()
                .any(|&j| j != i && p.pos[j as usize].distance_squared(x) < lim)
        })
        .count()
}

/// Fração de partículas com alguma vizinha a menos de 1,6 r (compressão).
fn sobrepostas(sim: &sim_core::Sim, ids: &[u32], r: f32) -> f32 {
    let p = &sim.particles;
    let lim = (1.6 * r) * (1.6 * r);
    let n = ids
        .iter()
        .filter(|&&i| {
            let x = p.pos[i as usize];
            ids.iter()
                .any(|&j| j != i && p.pos[j as usize].distance_squared(x) < lim)
        })
        .count();
    n as f32 / ids.len().max(1) as f32
}
