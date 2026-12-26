//! Pontes de peças reais ligadas por ligantes (`generators::construcao`).
//!
//! 1. Ponte de madeira inteira (encontros de pedra, cavaletes, longarinas aparafusadas, pranchas
//!    pregadas, corrimão): fica de pé e aguenta uma carga de 600 kg largada no meio do vão.
//! 2. Ponte de madeira quebrada: já vem com o vão no meio (trecho central e pranchas faltando,
//!    destroços no chão) e o que sobrou fica de pé.
//! 3. Ponte de pedra em arco (aduelas com argamassa, guarda-corpo): fica de pé e aguenta a carga.
//!
//! `cargo run -p generators --example construcao_ponte --release [-- madeira|quebrada|pedra]`

use generators::construcao::{ConstrucaoSpec, Montagem, TipoPeca, ajustar_massas};
use generators::{ParticleAsset, SpawnOptions, SpawnedAsset};
use glam::Vec3;
use materials::{MaterialLibrary, TransitionEngine};
use sim_core::{
    BodyId, Collider, DistanceKind, ParticleDesc, ParticleFlags, Sim, SimConfig, SimEvent,
    StaticCollider, Transform,
};
use std::time::Instant;

struct Cena {
    sim: Sim,
    lib: MaterialLibrary,
    motor: TransitionEngine,
    asset: ParticleAsset,
    spawn: SpawnedAsset,
    quebras: usize,
    ms: f64,
    passos: u64,
}

impl Cena {
    fn nova(spec: &ConstrucaoSpec) -> Self {
        let lib = MaterialLibrary::builtin();
        let reg = lib.registry().clone();
        let mut sim = Sim::new(SimConfig::default());
        sim.materials = reg.table();
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: reg.id("terra"),
        });
        let (asset, st) = spec.montar(Some(&reg)).expect("ponte válida");
        let opts = SpawnOptions {
            self_collide: true,
            ..SpawnOptions::default()
        };
        let spawn = asset.spawn_with(&mut sim, &reg, &Transform::IDENTITY, BodyId(1), &opts);
        ajustar_massas(&asset, &spawn, &mut sim, false, 1.0);
        println!(
            "  {} peças em {} corpos, {} partículas ({} presas), {} ligações de ligante em {} \
             juntas, {} sobreposições",
            st.total_pecas,
            st.corpos,
            st.particulas,
            st.fixas,
            st.total_ligacoes,
            st.juntas,
            st.sobreposicoes
        );
        println!("    peças: {:?}", st.pecas);
        println!("    ligações: {:?}", st.ligacoes);
        let motor = TransitionEngine::from_library(&lib);
        Self {
            sim,
            lib,
            motor,
            asset,
            spawn,
            quebras: 0,
            ms: 0.0,
            passos: 0,
        }
    }

    fn passo(&mut self) {
        let t = Instant::now();
        self.sim.step();
        let dt = self.sim.config.dt;
        self.motor.apply(&mut self.sim, self.lib.registry(), dt);
        self.ms += t.elapsed().as_secs_f64() * 1000.0;
        self.passos += 1;
        self.quebras += self
            .sim
            .events
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    SimEvent::Break {
                        kind: DistanceKind::Ligante(_),
                        ..
                    }
                )
            })
            .count();
    }

    /// Altura média das partículas do tabuleiro (pranchas; no arco, aduelas e guarda-corpo) a
    /// menos de 0,5 m do meio.
    fn meio_do_vao(&self) -> Option<f32> {
        let p = &self.sim.particles;
        let mut soma = 0.0;
        let mut n = 0;
        for v in &self.asset.pecas {
            if v.fixa || !matches!(v.tipo, TipoPeca::Prancha | TipoPeca::BlocoPedra) {
                continue;
            }
            for &k in &v.particulas {
                let i = self.spawn.particles[k as usize] as usize;
                if p.is_alive(i as u32) && p.pos[i].x.abs() < 0.5 && p.pos[i].y > 1.0 {
                    soma += p.pos[i].y;
                    n += 1;
                }
            }
        }
        (n > 0).then(|| soma / n as f32)
    }

    /// Peças (fora as fixas) que desceram mais de 10 cm.
    fn caidas(&self) -> usize {
        let p = &self.sim.particles;
        self.asset
            .pecas
            .iter()
            .filter(|v| !v.fixa && !v.particulas.is_empty())
            .filter(|v| {
                let k = v.particulas[0] as usize;
                let i = self.spawn.particles[k] as usize;
                p.pos[i].y < self.asset.particles[k].pos.y - 0.10
            })
            .count()
    }

    fn rodar(&mut self, segundos: u32, rotulo: &str) {
        println!("    {rotulo}:");
        for s in 1..=segundos {
            for _ in 0..60 {
                self.passo();
            }
            let meio = self
                .meio_do_vao()
                .map(|y| format!("{y:.3} m"))
                .unwrap_or_else(|| "vão aberto".into());
            println!(
                "      t = {s:2} s: meio do vão {meio}, peças que desceram > 10 cm: {}, ligações \
                 rompidas: {}, {:.1} ms/passo",
                self.caidas(),
                self.quebras,
                self.ms / self.passos.max(1) as f64
            );
        }
    }

    /// Larga um bloco de `kg` kg (60 × 40 × 60 cm de granito) logo acima do meio do vão.
    fn carga(&mut self, kg: f32, y: f32) {
        let reg = self.lib.registry().clone();
        let r = 0.05;
        let mut parts = Vec::new();
        for k in 0..6 {
            for j in 0..4 {
                for i in 0..6 {
                    let p = Vec3::new(i as f32 - 2.5, j as f32 + 0.5, k as f32 - 2.5) * 2.0 * r
                        + Vec3::new(0.0, y + 0.01, 0.0);
                    parts.push(self.sim.spawn_particle(ParticleDesc {
                        pos: p,
                        radius: r,
                        material: reg.id("granito"),
                        temperature: 20.0,
                        body: BodyId(2),
                        flags: ParticleFlags::NO_SELF_COLLIDE,
                        ..ParticleDesc::default()
                    }));
                }
            }
        }
        let m = kg / parts.len() as f32;
        for &i in &parts {
            self.sim.particles.inv_mass[i as usize] = 1.0 / m;
        }
        self.sim.add_shape_group(&parts, 1.0, false);
    }
}

fn ponte(material: &str, quebrada: bool) -> ConstrucaoSpec {
    ConstrucaoSpec {
        montagem: Montagem::Ponte,
        material: material.into(),
        quebrada,
        comprimento: 8.0,
        largura: 2.0,
        altura: 2.1,
        seed: 3,
        ..ConstrucaoSpec::default()
    }
}

fn com_carga(material: &str) {
    println!("\n== Ponte de {material} inteira ==");
    let mut c = Cena::nova(&ponte(material, false));
    c.rodar(4, "assentando");
    let topo = c.meio_do_vao().unwrap_or(2.1);
    println!("    carga de 600 kg largada no meio do vão (y = {topo:.2} m)");
    let antes = c.quebras;
    c.carga(600.0, topo + 0.1);
    c.rodar(5, "com a carga");
    let depois = c.meio_do_vao().unwrap_or(0.0);
    println!(
        "    flecha com a carga: {:.1} cm; ligações rompidas pela carga: {}",
        (topo - depois) * 100.0,
        c.quebras - antes
    );
}

fn quebrada() {
    println!("\n== Ponte de madeira quebrada ==");
    let mut c = Cena::nova(&ponte("madeira", true));
    c.rodar(6, "assentando");
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "madeira" => com_carga("madeira"),
        "pedra" => com_carga("pedra"),
        "quebrada" => quebrada(),
        _ => {
            com_carga("madeira");
            quebrada();
            com_carga("pedra");
        }
    }
}
