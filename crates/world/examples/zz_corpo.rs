use std::time::Instant;
use world::{Project, World};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let modelo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let pasta = std::env::temp_dir().join("evengia-zz-corpo");
    let _ = std::fs::remove_dir_all(&pasta);
    let p = Project::create_from_template(&pasta, "x", &modelo)?;
    for cena in ["criatura_lama", "mundo_completo"] {
        let mut w: World =
            World::from_project_scene(&p.raiz, &format!("cenas/{cena}.scene.ron"), vec![])?;
        w.step_n(10);
        let b = w.bodies_extension().ok_or("x")?;
        let id = b.entities()[0].clone();
        let r = b.body(&id).ok_or("x")?.clone();
        let inst = &r.instancia;
        let n = 20;
        let t = Instant::now();
        let mut kin = bodies::BodyKinematics::compute(inst, &w.sim);
        for _ in 1..n {
            kin = bodies::BodyKinematics::compute(inst, &w.sim);
        }
        let a = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let contatos: usize = inst.bones.iter().map(|b| b.contact.len()).sum();
        let t = Instant::now();
        let mut c = 0;
        for _ in 0..n {
            for b in &inst.bones {
                for &i in &b.contact {
                    if bodies::kinematics::particle_touching(inst, &w.sim, i) {
                        c += 1;
                    }
                }
            }
        }
        let tc = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let mut s = r.sensores.clone();
        let t = Instant::now();
        for _ in 0..n {
            s.update(inst, &w.sim, &kin, 1.0 / 60.0);
        }
        let su = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        let mut cand = 0usize;
        for b in &inst.bones {
            for &i in &b.contact {
                w.sim
                    .grid
                    .for_each_near(w.sim.particles.pos[i as usize], |_| cand += 1);
            }
        }
        println!(
            "{cena}: kin {a:.2} ms (contato {tc:.2} ms, {contatos} partículas de contato, {} tocando, {cand} candidatas na grade, célula {:.3}), sensores {su:.2} ms, colisores {}, eventos {}",
            c / n,
            w.sim.grid.cell,
            w.sim.colliders.len(),
            w.sim.events.len()
        );
    }
    std::fs::remove_dir_all(&pasta)?;
    Ok(())
}
