//! Comparação GPU × CPU: roda a mesma cena no solver de referência (CPU) e no porte GPU e
//! imprime o erro de posição após N passos, além do centro de massa e da energia.
//!
//! Uso: `cargo run -p sim-core --release --features gpu --example gpu_vs_cpu -- [passos]`
//!
//! Tolerância (documentada também em `crates/sim-core/ORCAMENTO.md`): as duas implementações
//! fazem as mesmas contas na mesma ordem, mas a GPU arredonda funções transcendentais (`exp`,
//! `sqrt`, `acos`, `sin`) e pode fundir multiplicação+soma (FMA). A diferença nasce em ~1e-7 m
//! e cresce conforme o caos da cena:
//! - cenas suaves (corda, corpo mole, músculo, calor, gás quente): erro máximo < 0,2 mm após
//!   60 passos;
//! - tremulação de tecido e impactos entre blocos: ~1–5 cm;
//! - cenas caóticas (pilhas, granular, líquidos, cena mista): o erro por partícula cresce até a
//!   escala do raio — compare então as grandezas agregadas (centro de massa < 6 cm; a energia
//!   cinética instantânea pode diferir bastante quando poucas partículas leves dominam).
//!
//! Também verifica o determinismo da própria GPU (duas execuções com resultado idêntico).

use sim_core::gpu::{GpuError, GpuSolver};
use sim_core::scenes::{self, Scene};
use sim_core::{Dim, Sim, Vec3};

struct Cmp {
    max_err: f32,
    mean_err: f32,
    com_err: f32,
    ke_cpu: f64,
    ke_gpu: f64,
    t_err: f32,
}

fn com(sim: &Sim) -> Vec3 {
    let p = &sim.particles;
    let mut m = 0.0f32;
    let mut c = Vec3::ZERO;
    for i in p.alive() {
        let k = i as usize;
        let w = p.inv_mass[k];
        let mm = if w > 0.0 { 1.0 / w } else { 0.0 };
        m += mm;
        c += p.pos[k] * mm;
    }
    if m > 0.0 { c / m } else { c }
}

fn compare(a: &Sim, b: &Sim) -> Cmp {
    let mut max_err = 0.0f32;
    let mut sum = 0.0f64;
    let mut n = 0u32;
    let mut t_err = 0.0f32;
    for i in a.particles.alive() {
        if !b.particles.is_alive(i) {
            continue;
        }
        let k = i as usize;
        let e = (a.particles.pos[k] - b.particles.pos[k]).length();
        max_err = max_err.max(e);
        sum += e as f64;
        n += 1;
        t_err = t_err.max((a.particles.temperature[k] - b.particles.temperature[k]).abs());
    }
    Cmp {
        max_err,
        mean_err: (sum / n.max(1) as f64) as f32,
        com_err: (com(a) - com(b)).length(),
        ke_cpu: a.metrics().kinetic_energy,
        ke_gpu: b.metrics().kinetic_energy,
        t_err,
    }
}

fn run(gpu: &mut GpuSolver, nome: &str, s: Scene, passos: u32) -> Result<(), GpuError> {
    let mut cpu = s.sim.clone();
    let mut g1 = s.sim.clone();
    let mut g2 = s.sim.clone();
    cpu.step_n(passos);
    gpu.step_sim(&mut g1, passos)?;
    gpu.step_sim(&mut g2, passos)?;
    let c = compare(&cpu, &g1);
    let det = compare(&g1, &g2).max_err == 0.0 && g1.state_hash() == g2.state_hash();
    println!(
        "{nome:<26} n={:5} erro_máx={:9.2e} m erro_médio={:9.2e} m Δcentro={:9.2e} m Ec cpu/gpu={:10.4}/{:10.4} J ΔT_máx={:8.2e} °C GPU determinística={}",
        cpu.particles.alive_count(),
        c.max_err,
        c.mean_err,
        c.com_err,
        c.ke_cpu,
        c.ke_gpu,
        c.t_err,
        if det { "sim" } else { "NÃO" }
    );
    let m = g1.metrics();
    if m.non_finite {
        println!("  !! a GPU produziu valores não finitos");
    }
    Ok(())
}

fn main() {
    let passos: u32 = std::env::args()
        .skip(1)
        .find_map(|a| a.parse().ok())
        .unwrap_or(60);
    let mut gpu = match GpuSolver::new() {
        Ok(g) => g,
        Err(e) => {
            println!("GPU indisponível: {e}");
            return;
        }
    };
    println!("adaptador: {}", gpu.adapter_name());
    println!("{passos} passos de 1/60 s em cada cena");
    let cenas: Vec<(&str, Scene)> = vec![
        ("corda 2D", scenes::rope(Dim::D2)),
        ("corda 3D", scenes::rope(Dim::D3)),
        ("bandeira 3D", scenes::flag(Dim::D3)),
        ("corpo mole 3D", scenes::soft_body(Dim::D3)),
        ("músculo 3D", scenes::muscle(Dim::D3)),
        ("calor 3D", scenes::heat_diffusion(Dim::D3)),
        ("gás quente 3D", scenes::hot_gas(Dim::D3)),
        ("rígido/fratura 3D", scenes::rigid_fracture(Dim::D3)),
        ("pilha 3D", scenes::pile(Dim::D3, 8)),
        (
            "granular molhado 2D",
            scenes::granular_column(Dim::D2, true),
        ),
        ("líquido 3D", scenes::liquid_box(Dim::D3, 10)),
        ("misto 3D", scenes::mixed(Dim::D3)),
        ("colisores 3D", scenes::colliders(Dim::D3)),
        ("colisores 2D", scenes::colliders(Dim::D2)),
    ];
    for (nome, mut s) in cenas {
        if nome.starts_with("músculo") {
            s.sim.constraints.muscle[0].activation = 1.0;
        }
        if let Err(e) = run(&mut gpu, nome, s, passos) {
            println!("{nome}: erro na GPU: {e}");
        }
    }
}
