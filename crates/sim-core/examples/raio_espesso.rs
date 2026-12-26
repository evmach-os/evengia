//! Raio com espessura contra um chão de partículas (`Sim::raycast`): monta um chão de esferas
//! encostadas (raio 0,1 m, espaçamento 0,2 m, 3 camadas) e lança raios verticais numa grade fina
//! de pontos sobre ele. Um raio fino passa pelas frestas (a diagonal entre quatro centros fica a
//! r·√2 deles); com a espessura nenhum atravessa. Também mostra que o acerto de frente continua
//! no topo da esfera e que a varredura sem grade dá o mesmo resultado que a grade.
//!
//! `cargo run -p sim-core --example raio_espesso --release`

use glam::Vec3;
use sim_core::{ParticleDesc, Sim, SimConfig};

/// Raio fino de referência (o teste antigo): esfera de verdade.
fn raio_fino(sim: &Sim, o: Vec3, d: Vec3) -> Option<f32> {
    let p = &sim.particles;
    let mut melhor: Option<f32> = None;
    for i in p.alive() {
        let (c, r) = (p.pos[i as usize], p.radius[i as usize]);
        let oc = o - c;
        let b = oc.dot(d);
        let cc = oc.length_squared() - r * r;
        let disc = b * b - cc;
        if (cc > 0.0 && b > 0.0) || disc < 0.0 {
            continue;
        }
        let t = (-b - disc.sqrt()).max(0.0);
        melhor = Some(melhor.map_or(t, |m: f32| m.min(t)));
    }
    melhor
}

fn main() {
    let mut sim = Sim::new(SimConfig::default());
    let r = 0.1f32;
    for iy in 0..3 {
        for ix in -10..10 {
            for iz in -10..10 {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(
                        (ix as f32 + 0.5) * 2.0 * r,
                        r + iy as f32 * 2.0 * r,
                        (iz as f32 + 0.5) * 2.0 * r,
                    ),
                    radius: r,
                    ..ParticleDesc::default()
                });
            }
        }
    }
    let topo = r + 2.0 * 2.0 * r + r; // topo da camada de cima: 0,6 m
    let (mut fino_passou, mut grosso_passou, mut total) = (0, 0, 0);
    let (mut min_y, mut max_y) = (f32::MAX, f32::MIN);
    let n = 40;
    for a in 0..n {
        for b in 0..n {
            // pontos numa célula de 2r × 2r no meio do chão
            let x = (a as f32 + 0.5) / n as f32 * 2.0 * r;
            let z = (b as f32 + 0.5) / n as f32 * 2.0 * r;
            let o = Vec3::new(x, 3.0, z);
            total += 1;
            let fino = raio_fino(&sim, o, Vec3::NEG_Y);
            if fino.is_none_or(|t| 3.0 - t < topo - 4.0 * r) {
                fino_passou += 1;
            }
            match sim.raycast(o, Vec3::NEG_Y, 10.0) {
                Some(h) => {
                    min_y = min_y.min(h.point.y);
                    max_y = max_y.max(h.point.y);
                    if h.point.y < topo - 4.0 * r {
                        grosso_passou += 1;
                    }
                }
                None => grosso_passou += 1,
            }
        }
    }
    println!(
        "{total} raios verticais sobre o chão (topo em y = {topo:.2}): raio fino passou da camada de cima em {fino_passou}, raio com espessura em {grosso_passou}"
    );
    println!("altura dos acertos com espessura: {min_y:.3} .. {max_y:.3} m");
    // acerto de frente: no topo da esfera de cima
    let c = Vec3::new(r, topo - r, r);
    let h = sim.raycast(c + Vec3::Y * 2.0, Vec3::NEG_Y, 10.0);
    println!(
        "raio pelo centro de uma esfera: acertou y = {:.4} (topo da esfera {:.4})",
        h.map_or(f32::NAN, |h| h.point.y),
        topo
    );
    // com grade (depois de um passo) e sem grade dão o mesmo resultado
    let sem_grade: Vec<_> = (0..20)
        .map(|k| sim.raycast(Vec3::new(k as f32 * 0.013, 3.0, 0.05), Vec3::NEG_Y, 10.0))
        .collect();
    sim.refresh_grid();
    let com_grade: Vec<_> = (0..20)
        .map(|k| sim.raycast(Vec3::new(k as f32 * 0.013, 3.0, 0.05), Vec3::NEG_Y, 10.0))
        .collect();
    println!(
        "grade e varredura linear iguais: {}",
        sem_grade == com_grade
    );
    let ok = grosso_passou == 0 && fino_passou > 0 && sem_grade == com_grade;
    println!("confere: {ok}");
    if !ok {
        std::process::exit(1);
    }
}
