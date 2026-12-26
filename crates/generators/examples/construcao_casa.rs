//! Casas de peças reais ligadas por ligantes (`generators::construcao`).
//!
//! 1. Casa de tijolo (tijolos em fiadas desencontradas com argamassa, vergas, telhado de telhas
//!    sobre ripas e tesouras) num chão: partículas, peças e ligações; altura do topo a cada
//!    segundo por 10 s (tem de ficar de pé) e custo por passo. Depois, um bloco de granito de
//!    300 kg a 8 m/s contra a parede da frente: as juntas de argamassa rompem e a parede cai.
//! 2. Casa de madeira (estrutura pregada, tábuas, piso, telhado de tábuas): 10 s de pé.
//! 3. Fogo numa casinha de madeira colada: a cola amolece e solta com o calor, a madeira queima e
//!    a estrutura cede (`LIGANTE=prego` para pregos, que soltam ~25 s depois de a madeira em
//!    volta pegar fogo).
//! 4. (`pedra`) Casa de pedra: blocos aparelhados com argamassa e chaminé, 10 s de pé; com
//!    `MATERIAL=pedra` o impacto é contra ela (paredes de 20 cm: juntas rompem, nada cai).
//!
//! `cargo run -p generators --example construcao_casa --release [-- tijolo|madeira|pedra|impacto|
//! fogo|parede|barraca|tenda|cerca|lenha|chamine|piso|telhado|parede_madeira|parede_alvenaria|
//! fundacao]` (sem argumento: tijolo com impacto, madeira parada e o fogo). `PERFIL=1` mostra o
//! custo por fase, `VELOCIDADE=8` a velocidade do bloco.

use generators::construcao::{ConstrucaoSpec, Montagem, TipoPeca, ajustar_massas};
use generators::{ParticleAsset, SpawnOptions, SpawnedAsset};
use glam::Vec3;
use materials::{MaterialLibrary, TransitionEngine};
use sim_core::{
    BodyId, Collider, DistanceKind, ParticleDesc, ParticleFlags, Sim, SimConfig, SimEvent,
    StaticCollider, StepPhase, Transform,
};
use std::collections::BTreeMap;
use std::time::Instant;

/// Cena: simulação com chão, motor de transições (fogo, ligantes) e a construção.
struct Cena {
    sim: Sim,
    lib: MaterialLibrary,
    motor: TransitionEngine,
    asset: ParticleAsset,
    spawn: SpawnedAsset,
    quebras_ligante: usize,
    ms_total: f64,
    passos: u64,
    fases: BTreeMap<String, f64>,
    /// Ligações rompidas por ligante (nome).
    por_ligante: BTreeMap<String, usize>,
}

impl Cena {
    fn nova(spec: &ConstrucaoSpec) -> Self {
        Self::nova_com(spec, SimConfig::default())
    }

    fn nova_com(spec: &ConstrucaoSpec, cfg: SimConfig) -> Self {
        let lib = MaterialLibrary::builtin();
        let reg = lib.registry().clone();
        let mut sim = Sim::new(cfg);
        sim.materials = reg.table();
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: reg.id("terra"),
        });
        let t0 = Instant::now();
        let (asset, st) = spec.montar(Some(&reg)).expect("construção válida");
        let ms_gerar = t0.elapsed().as_secs_f64() * 1000.0;
        let opts = SpawnOptions {
            self_collide: true,
            ..SpawnOptions::default()
        };
        let spawn = asset.spawn_with(&mut sim, &reg, &Transform::IDENTITY, BodyId(1), &opts);
        ajustar_massas(&asset, &spawn, &mut sim, false, 1.0);
        println!(
            "  {} peças em {} corpos, {} partículas ({} presas), {} ligações de ligante em {} \
             juntas, {} contatos entre peças, {} sobreposições, gerada em {:.0} ms",
            st.total_pecas,
            st.corpos,
            st.particulas,
            st.fixas,
            st.total_ligacoes,
            st.juntas,
            st.contatos,
            st.sobreposicoes,
            ms_gerar
        );
        println!("    peças: {:?}", st.pecas);
        println!(
            "    ligações: {:?} (+ {} de fibra dentro das peças de madeira)",
            st.ligacoes, st.ligacoes_fibra
        );
        let motor = TransitionEngine::from_library(&lib);
        Self {
            sim,
            lib,
            motor,
            asset,
            spawn,
            quebras_ligante: 0,
            ms_total: 0.0,
            passos: 0,
            fases: BTreeMap::new(),
            por_ligante: BTreeMap::new(),
        }
    }

    fn passo(&mut self) {
        let t = Instant::now();
        let mut ultimo: Option<(StepPhase, Instant)> = None;
        let fases = &mut self.fases;
        self.sim.step_observed(&mut |f| {
            let agora = Instant::now();
            if let Some((g, t0)) = ultimo {
                *fases.entry(format!("{g:?}")).or_insert(0.0) +=
                    (agora - t0).as_secs_f64() * 1000.0;
            }
            ultimo = Some((f, agora));
        });
        let t_mat = Instant::now();
        let dt = self.sim.config.dt;
        self.motor.apply(&mut self.sim, self.lib.registry(), dt);
        *self.fases.entry("materiais".into()).or_insert(0.0) +=
            t_mat.elapsed().as_secs_f64() * 1000.0;
        self.ms_total += t.elapsed().as_secs_f64() * 1000.0;
        self.passos += 1;
        for e in &self.sim.events {
            if let SimEvent::Break {
                kind: DistanceKind::Ligante(m),
                ..
            } = e
            {
                self.quebras_ligante += 1;
                let nome = self.lib.registry().name(*m).to_string();
                *self.por_ligante.entry(nome).or_insert(0) += 1;
            }
        }
    }

    /// Peças (fora as presas) que desceram mais de 10 cm, por tipo.
    fn caidas(&self) -> BTreeMap<String, usize> {
        let p = &self.sim.particles;
        let mut m = BTreeMap::new();
        for v in &self.asset.pecas {
            if v.fixa || v.particulas.is_empty() {
                continue;
            }
            let k = v.particulas[0] as usize;
            let i = self.spawn.particles[k];
            // partícula que queimou e sumiu pode ter o índice reaproveitado (fumaça): só conta a
            // da construção (corpo 1)
            if p.is_alive(i)
                && p.body[i as usize] == BodyId(1)
                && p.pos[i as usize].y < self.asset.particles[k].pos.y - 0.10
            {
                *m.entry(v.tipo.nome().to_string()).or_insert(0) += 1;
            }
        }
        m
    }

    /// Peças que desceram mais de 10 cm por região da casa (desceram, total): telhado (centro
    /// acima de `y_paredes`), piso (abaixo de 0,7 m), parede da frente (z mínimo), do fundo e
    /// laterais.
    fn caidas_por_regiao(&self, y_paredes: f32) -> BTreeMap<&'static str, (usize, usize)> {
        let p = &self.sim.particles;
        let (zmin, zmax) = self
            .asset
            .pecas
            .iter()
            .filter(|v| !v.fixa && v.centro.y <= y_paredes)
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), v| {
                (a.min(v.centro.z), b.max(v.centro.z))
            });
        let mut m: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
        for v in &self.asset.pecas {
            if v.fixa || v.particulas.is_empty() {
                continue;
            }
            let k = v.particulas[0] as usize;
            let c = v.centro;
            let regiao = if c.y > y_paredes {
                "telhado"
            } else if c.y < 0.7 && matches!(v.tipo, TipoPeca::Tabua | TipoPeca::Viga) && c.y < 0.6 {
                "piso"
            } else if c.z < zmin + 0.3 {
                "frente"
            } else if c.z > zmax - 0.3 {
                "fundo"
            } else {
                "lados"
            };
            let e = m.entry(regiao).or_insert((0, 0));
            e.1 += 1;
            let i = self.spawn.particles[k];
            if p.is_alive(i)
                && p.body[i as usize] == BodyId(1)
                && p.pos[i as usize].y < self.asset.particles[k].pos.y - 0.10
            {
                e.0 += 1;
            }
        }
        m
    }

    /// Maior altura das partículas móveis da construção.
    fn topo(&self) -> f32 {
        let p = &self.sim.particles;
        self.spawn
            .particles
            .iter()
            .filter(|&&i| {
                p.is_alive(i) && p.inv_mass[i as usize] > 0.0 && p.body[i as usize] == BodyId(1)
            })
            .map(|&i| p.pos[i as usize].y)
            .fold(f32::NEG_INFINITY, f32::max)
    }

    fn rodar(&mut self, segundos: u32, rotulo: &str) {
        println!("    {rotulo}: topo {:.3} m", self.topo());
        for s in 1..=segundos {
            for _ in 0..60 {
                self.passo();
            }
            let caidas: usize = self.caidas().values().sum();
            println!(
                "      t = {s:2} s: topo {:.3} m, peças que desceram > 10 cm: {caidas}, ligações \
                 rompidas: {}, {:.1} ms/passo",
                self.topo(),
                self.quebras_ligante,
                self.ms_total / self.passos.max(1) as f64,
            );
        }
        let caidas = self.caidas();
        if !caidas.is_empty() {
            println!("      desceram, por tipo: {caidas:?}");
        }
        if !self.por_ligante.is_empty() {
            println!("      rompidas por ligante: {:?}", self.por_ligante);
        }
        if std::env::var("PERFIL").is_ok() {
            let n = self.passos.max(1) as f64;
            let v: Vec<String> = self
                .fases
                .iter()
                .map(|(k, t)| format!("{k} {:.1}", t / n))
                .collect();
            println!("      ms/passo por fase: {}", v.join(", "));
        }
    }

    /// Lança um bloco rígido de granito de 60 × 60 × 60 cm e 300 kg a `v` m/s em +z (ou −z
    /// com `v` negativo), centrado em `alvo` (nasce 0,9 m antes).
    fn lancar_bloco(&mut self, alvo: Vec3, v: f32) {
        let reg = self.lib.registry().clone();
        let r = 0.05;
        let origem = alvo - Vec3::new(0.0, 0.0, 0.9 * v.signum());
        let mut parts = Vec::new();
        for k in 0..6 {
            for j in 0..6 {
                for i in 0..6 {
                    let p = origem
                        + Vec3::new(i as f32 - 2.5, j as f32 - 2.5, k as f32 - 2.5) * 2.0 * r;
                    parts.push(self.sim.spawn_particle(ParticleDesc {
                        pos: p,
                        vel: Vec3::new(0.0, 0.0, v),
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
        let m = 300.0 / parts.len() as f32;
        for &i in &parts {
            self.sim.particles.inv_mass[i as usize] = 1.0 / m;
        }
        self.sim.add_shape_group(&parts, 1.0, false);
    }
}

fn casa(material: &str) -> ConstrucaoSpec {
    ConstrucaoSpec {
        montagem: Montagem::Casa,
        material: material.into(),
        com_chamine: material == "pedra",
        seed: 7,
        ..ConstrucaoSpec::default()
    }
}

fn tijolo_com_impacto(impacto: bool) {
    let mat = std::env::var("MATERIAL").unwrap_or_else(|_| "tijolo".into());
    println!("\n== Casa de {mat}: parada ==");
    let mut c = Cena::nova(&casa(&mat));
    c.rodar(if impacto { 3 } else { 10 }, "assentando");
    if !impacto {
        return;
    }
    // golpes de um bloco de granito de 300 kg: fraco na parede da frente à esquerda da porta,
    // médio à direita, forte na parede do fundo (vindo de fora)
    let v_extra: Option<f32> = std::env::var("VELOCIDADE")
        .ok()
        .and_then(|v| v.parse().ok());
    let golpes: Vec<(&str, Vec3, f32)> = match v_extra {
        Some(v) => vec![("frente", Vec3::new(0.6, 1.2, -2.0), v)],
        None => vec![
            (
                "frente, à esquerda da porta",
                Vec3::new(-1.3, 1.2, -2.0),
                5.0,
            ),
            ("frente, à direita da porta", Vec3::new(1.3, 1.2, -2.0), 8.0),
            ("fundo", Vec3::new(0.0, 1.3, 2.0), -14.0),
        ],
    };
    for (onde, alvo, v) in golpes {
        println!(
            "  -- bloco de granito de 300 kg a {:.0} m/s contra a parede ({onde}) --",
            v.abs()
        );
        let antes = c.quebras_ligante;
        let caidas_antes = c.caidas_por_regiao(2.75);
        c.lancar_bloco(alvo, v);
        for _ in 0..180 {
            c.passo();
        }
        let r = c.caidas_por_regiao(2.75);
        let txt: Vec<String> = r
            .iter()
            .map(|(k, (a, b))| {
                let a0 = caidas_antes.get(k).map_or(0, |x| x.0);
                format!("{k} {} (de {b})", a.saturating_sub(a0))
            })
            .collect();
        println!(
            "      3 s depois: peças que desceram > 10 cm: {}; ligações de argamassa rompidas: {}; \
             topo {:.2} m",
            txt.join(", "),
            c.quebras_ligante - antes,
            c.topo()
        );
    }
}

fn madeira_parada() {
    println!("\n== Casa de madeira (pregada): 10 s parada ==");
    Cena::nova(&casa("madeira")).rodar(10, "assentando");
}

/// Incêndio: um foco que não apaga (`foco(p)` diz quais pontos de madeira ficam a 900 °C nos
/// primeiros `sustentado_s` segundos: assoalho e móveis queimando, chamas no forro); dali o fogo
/// se espalha sozinho pela madeira seca (combustão do `materials`), os pregos soltam quando a
/// madeira em volta queima, a fibra carboniza e a estrutura cede. Passo de 1/30 s com 16
/// subpassos (o mesmo subpasso do padrão; as transições rodam a cada 1/30 s), sem subpassos
/// adaptativos, e a fumaça é tirada da simulação a cada passo (só custo:
/// os gases rápidos fazem a grade ser refeita a cada subpasso). Para quando o telhado caiu (2/3
/// das peças dele desceram) ou em `max_s`.
fn incendio(spec: &ConstrucaoSpec, foco: impl Fn(Vec3) -> bool, sustentado_s: f32, max_s: u32) {
    let cfg = SimConfig {
        dt: 1.0 / 30.0,
        substeps: 16,
        adaptive_substeps: false,
        ..SimConfig::default()
    };
    let mut c = Cena::nova_com(spec, cfg);
    let y_paredes = c
        .asset
        .pecas
        .iter()
        .filter(|v| matches!(v.tipo, TipoPeca::Caibro | TipoPeca::Telha | TipoPeca::Ripa))
        .map(|v| v.centro.y)
        .fold(f32::INFINITY, f32::min)
        - 0.5;
    let passos_por_s = 30u32;
    for _ in 0..passos_por_s {
        c.passo();
    }
    println!(
        "    1 s assentando: {} ligações rompidas",
        c.quebras_ligante
    );
    let fumaca = c.lib.registry().id("fumaca");
    let mut t = 0u32;
    let t0 = Instant::now();
    let mut passos = 0u32;
    let bloco_s = std::env::var("BLOCO_S")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10u32);
    while t < max_s {
        for _ in 0..passos_por_s * bloco_s {
            if (t as f32) < sustentado_s {
                let p = &mut c.sim.particles;
                for &i in &c.spawn.particles {
                    let k = i as usize;
                    if p.is_alive(i)
                        && p.body[k] == BodyId(1)
                        && foco(p.pos[k])
                        && c.sim
                            .materials
                            .get(p.material[k])
                            .ignition_point
                            .is_finite()
                    {
                        p.temperature[k] = p.temperature[k].max(900.0);
                    }
                }
            }
            c.passo();
            passos += 1;
            let gas: Vec<u32> = c
                .sim
                .particles
                .alive()
                .filter(|&i| c.sim.particles.material[i as usize] == fumaca)
                .collect();
            if !gas.is_empty() {
                c.sim.despawn_particles(&gas);
            }
        }
        t += bloco_s;
        let queimando = c
            .sim
            .particles
            .flags
            .iter()
            .zip(&c.sim.particles.body)
            .filter(|(f, b)| f.contains(ParticleFlags::BURNING) && **b == BodyId(1))
            .count();
        let r = c.caidas_por_regiao(y_paredes);
        let txt: Vec<String> = r.iter().map(|(k, (a, b))| format!("{k} {a}/{b}")).collect();
        let st = *c.motor.ligantes_ultimo();
        println!(
            "      t = {t:3} s: {queimando} pontos de madeira queimando, {} ligações de ligante \
             enfraquecidas; desceram > 10 cm: {}; rompidas {:?}; {:.0} ms/passo",
            st.enfraquecidas,
            txt.join(", "),
            c.por_ligante,
            t0.elapsed().as_secs_f64() * 1000.0 / passos as f64
        );
        if let Some((a, b)) = r.get("telhado")
            && *b > 0
            && *a * 3 >= *b * 2
        {
            println!("    o telhado caiu aos {t} s de fogo");
            break;
        }
    }
}

fn max_s() -> u32 {
    std::env::var("MAX_S")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(240)
}

fn madeira_com_fogo() {
    println!(
        "\n== Casinha de madeira pregada (2,6 × 2,4 m, piso e tabuado): fogueira no meio da sala \
         por 120 s =="
    );
    let spec = ConstrucaoSpec {
        comprimento: 2.6,
        largura: 2.4,
        altura: 2.2,
        ..casa("madeira")
    };
    // foco de 0,7 m de raio no assoalho, no meio da sala (móveis queimando)
    let foco = Vec3::new(0.0, 0.5, 0.0);
    incendio(&spec, move |p| (p - foco).length() < 0.7, 120.0, max_s());
}

fn pedra_com_fogo() {
    println!(
        "\n== Casa de pedra com telhado de madeira e telhas: incêndio interno com chamas no forro \
         por 60 s =="
    );
    // o fogo de dentro da casa lambe o forro: linhas e pendurais das tesouras (acima do
    // frechal, por dentro das paredes)
    incendio(
        &casa("pedra"),
        |p| p.y > 2.95 && p.y < 3.4 && p.z.abs() < 1.8,
        60.0,
        max_s(),
    );
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "tijolo" => tijolo_com_impacto(false),
        "madeira" => madeira_parada(),
        "pedra" => {
            println!("\n== Casa de pedra: 10 s parada ==");
            Cena::nova(&casa("pedra")).rodar(10, "assentando");
        }
        "impacto" => tijolo_com_impacto(true),
        "barraca" | "tenda" | "cerca" | "lenha" | "chamine" | "piso" | "telhado"
        | "parede_madeira" | "parede_alvenaria" | "fundacao" => {
            let spec: ConstrucaoSpec =
                ron::from_str(&format!("(montagem: {})", arg)).expect("montagem conhecida");
            println!("\n== {:?} ==", spec.montagem);
            Cena::nova(&spec).rodar(6, "assentando");
        }
        "parede" => {
            println!("\n== Parede de tijolo de 4,8 m em painéis: impacto de 300 kg a 8 m/s ==");
            let spec = ConstrucaoSpec {
                montagem: Montagem::ParedeAlvenaria,
                material: "tijolo".into(),
                comprimento: 4.8,
                ..ConstrucaoSpec::default()
            };
            let mut c = Cena::nova(&spec);
            c.rodar(2, "assentando");
            c.lancar_bloco(Vec3::new(0.0, 1.2, -0.06), 8.0);
            c.rodar(4, "depois do impacto");
        }
        "fogo" => madeira_com_fogo(),
        "fogo_pedra" => pedra_com_fogo(),
        _ => {
            tijolo_com_impacto(true);
            madeira_parada();
            madeira_com_fogo();
        }
    }
}
