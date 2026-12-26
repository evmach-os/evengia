//! Exemplo: fogo na vegetação com o `sim-core` e as regras padrão, sem mundo nem cena.
//!
//! 1. `capim`: tapete de capim seco (grama, partículas de 5 cm numa camada, como o gerador
//!    `bloco`) aceso numa linha no meio; mede a velocidade da frente a favor e contra o vento, sem
//!    vento, e a área queimada por minuto.
//! 2. `morro`: o mesmo tapete numa encosta de 20°, sem vento: morro acima × morro abaixo.
//! 3. `molhado`: capim com umidade 0,5 (depois de chuva) com vento.
//! 4. `arvore`: árvore simplificada (tronco de casca, copa de folhas vivas com umidade 0,6) em cima
//!    de capim seco com vento; mede quando e quantas folhas e quanto do tronco pegam fogo, para a
//!    copa a 2 m e a 3,5 m e para um capim ralo (faixa estreita) embaixo.
//!
//! O combustível das partículas é a massa inteira (como o `world` cria), e o capim começa seco.
//!
//! `cargo run -p materials --example fogo_vegetacao --release [-- capim|morro|molhado|arvore]`

use materials::{MaterialLibrary, TransitionEngine};
use sim_core::{
    Collider, ParticleDesc, ParticleFlags, Sim, SimConfig, SimEvent, StaticCollider, Vec3,
};
use std::collections::BTreeSet;

/// Lado da célula do tapete de capim (raio 5 cm), m.
const PASSO_CAPIM: f32 = 0.1;

struct Cena {
    sim: Sim,
    motor: TransitionEngine,
    lib: MaterialLibrary,
    /// Partículas que pegaram fogo (índice).
    acesas: BTreeSet<u32>,
    /// Instante da primeira ignição de cada partícula.
    t_acesa: Vec<f64>,
}

impl Cena {
    fn nova(vento: Vec3, inclinacao_graus: f32) -> Self {
        let lib = MaterialLibrary::builtin();
        let mut sim = Sim::new(SimConfig {
            dt: 1.0 / 60.0,
            substeps: 4,
            ambient_temperature: 30.0,
            ambient_humidity: 0.3,
            wind: vento,
            ..SimConfig::default()
        });
        lib.sync_table(&mut sim);
        let a = inclinacao_graus.to_radians();
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::new(-a.sin(), a.cos(), 0.0),
                offset: 0.0,
            },
            material: lib.registry().id("terra"),
        });
        let motor = TransitionEngine::from_library(&lib);
        Self {
            sim,
            motor,
            lib,
            acesas: BTreeSet::new(),
            t_acesa: Vec::new(),
        }
    }

    /// Partícula com combustível = massa (como o `world`).
    fn particula(&mut self, d: ParticleDesc) -> u32 {
        let i = self.sim.spawn_particle(d);
        let k = i as usize;
        let mat = *self.sim.materials.get(d.material);
        if mat.ignition_point.is_finite() {
            let w = self.sim.particles.inv_mass[k];
            self.sim.particles.fuel[k] = if w > 0.0 {
                1.0 / w
            } else {
                mat.density * 4.0 / 3.0 * std::f32::consts::PI * d.radius.powi(3)
            };
        }
        if self.t_acesa.len() <= k {
            self.t_acesa.resize(k + 1, f64::NAN);
        }
        i
    }

    /// Tapete de capim de `comprimento` (ao longo da encosta, +x) × `largura` (z) a partir de
    /// `inicio` (m ao longo da encosta), numa encosta de `inclinacao_graus`.
    fn capim(
        &mut self,
        inicio: f32,
        comprimento: f32,
        largura: f32,
        inclinacao_graus: f32,
        umidade: f32,
    ) -> Vec<(u32, f32)> {
        let grama = self.lib.registry().id("grama");
        let a = inclinacao_graus.to_radians();
        let ao_longo = Vec3::new(a.cos(), a.sin(), 0.0);
        let normal = Vec3::new(-a.sin(), a.cos(), 0.0);
        let r = PASSO_CAPIM * 0.5;
        let nx = (comprimento / PASSO_CAPIM).round() as i32;
        let nz = (largura / PASSO_CAPIM).round() as i32;
        let mut v = Vec::new();
        for ix in 0..nx {
            for iz in 0..nz {
                let u = inicio + (ix as f32 + 0.5) * PASSO_CAPIM;
                let z = (iz as f32 + 0.5) * PASSO_CAPIM - largura * 0.5;
                let i = self.particula(ParticleDesc {
                    pos: ao_longo * u + Vec3::Z * z + normal * r,
                    radius: r,
                    material: grama,
                    temperature: 30.0,
                    moisture: umidade,
                    ..ParticleDesc::default()
                });
                v.push((i, u));
            }
        }
        v
    }

    fn passo(&mut self) {
        let dt = self.sim.config.dt;
        self.sim.step();
        self.motor.apply(&mut self.sim, self.lib.registry(), dt);
        let t = self.sim.time;
        for e in &self.sim.events {
            if let SimEvent::Ignition { particle, .. } = e
                && self.acesas.insert(*particle)
                && let Some(s) = self.t_acesa.get_mut(*particle as usize)
                && s.is_nan()
            {
                *s = t;
            }
        }
    }

    fn rodar(&mut self, s: f64) {
        let fim = self.sim.time + s;
        while self.sim.time < fim {
            self.passo();
        }
    }

    /// Esquenta a 900 °C as partículas dentro da esfera.
    fn acender(&mut self, centro: Vec3, raio: f32) {
        let p = &mut self.sim.particles;
        for i in p.alive().collect::<Vec<_>>() {
            let k = i as usize;
            if p.pos[k].distance(centro) <= raio {
                p.temperature[k] = p.temperature[k].max(900.0);
            }
        }
    }

    fn queimando(&self, ids: &[u32]) -> usize {
        ids.iter()
            .filter(|&&i| {
                self.sim.particles.is_alive(i)
                    && self.sim.particles.flags[i as usize].contains(ParticleFlags::BURNING)
            })
            .count()
    }
}

/// Instante em que a frente passou a distância `d` do ponto de ignição (no sentido `sinal`).
fn passagem(capim: &[(u32, f32)], t_acesa: &[f64], u0: f32, sinal: f32, d: f32) -> Option<f64> {
    capim
        .iter()
        .filter(|(_, u)| ((u - u0) * sinal - d).abs() < PASSO_CAPIM * 0.51)
        .filter_map(|(i, _)| {
            let t = t_acesa.get(*i as usize).copied().unwrap_or(f64::NAN);
            (!t.is_nan()).then_some(t)
        })
        .reduce(f64::min)
}

/// Velocidade média da frente entre 0,5 m e `d_max` (m/s), no sentido `sinal`.
fn velocidade(capim: &[(u32, f32)], t_acesa: &[f64], u0: f32, sinal: f32, d_max: f32) -> String {
    let t1 = passagem(capim, t_acesa, u0, sinal, 0.5);
    let mut d2 = d_max;
    let mut t2 = None;
    while d2 > 0.6 {
        t2 = passagem(capim, t_acesa, u0, sinal, d2);
        if t2.is_some() {
            break;
        }
        d2 -= PASSO_CAPIM;
    }
    match (t1, t2) {
        (Some(a), Some(b)) if b > a => format!(
            "{:.1} cm/s ({:.1} m em {:.0} s)",
            100.0 * (d2 - 0.5) as f64 / (b - a),
            d2 - 0.5,
            b - a
        ),
        (Some(_), _) => "parou antes de 0,6 m".to_string(),
        _ => "não chegou a 0,5 m".to_string(),
    }
}

fn faixa(nome: &str, vento: f32, inclinacao: f32, umidade: f32, duracao: f64) {
    let mut c = Cena::nova(Vec3::new(vento, 0.0, 0.0), inclinacao);
    let (inicio, comprimento, largura) = (-4.0, 8.0, 1.2);
    let capim = c.capim(inicio, comprimento, largura, inclinacao, umidade);
    let ids: Vec<u32> = capim.iter().map(|x| x.0).collect();
    c.rodar(1.0);
    let a = inclinacao.to_radians();
    let u0 = 0.0;
    c.acender(Vec3::new(a.cos() * u0, a.sin() * u0, 0.0), 0.2);
    let t0 = c.sim.time;
    let mut serie = Vec::new();
    let mut pico = 0;
    while c.sim.time - t0 < duracao {
        c.rodar(1.0);
        let q = c.queimando(&ids);
        pico = pico.max(q);
        if ((c.sim.time - t0).round() as i64) % 10 == 0 {
            serie.push(format!(
                "{:.0}s: {} acesas, {} queimando",
                c.sim.time - t0,
                ids.iter().filter(|i| c.acesas.contains(i)).count(),
                q
            ));
        }
    }
    let acesas = ids.iter().filter(|i| c.acesas.contains(i)).count();
    let area = acesas as f64 * (PASSO_CAPIM * PASSO_CAPIM) as f64;
    let tempos: Vec<f64> = ids
        .iter()
        .map(|&i| c.t_acesa[i as usize])
        .filter(|t| !t.is_nan())
        .collect();
    let dur = tempos.iter().copied().fold(0.0f64, f64::max) - t0;
    println!("  {nome}:");
    println!(
        "    a favor (+x): {}; contra (−x): {}",
        velocidade(&capim, &c.t_acesa, u0, 1.0, 3.9),
        velocidade(&capim, &c.t_acesa, u0, -1.0, 3.9)
    );
    println!(
        "    {acesas}/{} partículas acesas ({area:.1} m², {:.1} m²/min enquanto avançava por {dur:.0} s), pico de {pico} queimando; cinza {}",
        ids.len(),
        if dur > 0.0 { area * 60.0 / dur } else { 0.0 },
        ids.iter()
            .filter(|&&i| c.sim.particles.material[i as usize] == c.lib.registry().id("cinza"))
            .count()
    );
    println!("    {}", serie.join(" | "));
    let t = &c.motor.total;
    println!(
        "    calor liberado {:.1} MJ, das chamas a distância para a vegetação {:.1} MJ, para o ar {:.1} MJ",
        t.heat_released_j / 1e6,
        t.flame_heat_j / 1e6,
        t.heat_to_air_j / 1e6
    );
}

fn capim() {
    println!("== 1. capim seco, ignição numa linha no meio de um tapete de 8 × 1,2 m ==");
    faixa("vento de 3 m/s para +x", 3.0, 0.0, 0.0, 60.0);
    faixa("sem vento", 0.0, 0.0, 0.0, 60.0);
}

fn morro() {
    println!("== 2. encosta de 20° (+x morro acima), sem vento ==");
    faixa("encosta 20°", 0.0, 20.0, 0.0, 60.0);
}

fn molhado() {
    println!("== 3. capim molhado (umidade 0,5) com vento de 3 m/s ==");
    faixa("capim molhado", 3.0, 0.0, 0.5, 60.0);
}

/// Árvore simplificada: tronco de 12 × 12 cm de casca até `topo_tronco` e copa esférica de folhas
/// vivas (raio 0,6 m) centrada em `y_copa`; capim seco de `lado_x` × `lado_z` em volta, aceso a
/// 1,5 m a oeste do tronco, com vento de 3 m/s para +x.
fn arvore_caso(nome: &str, y_copa: f32, lado_x: f32, lado_z: f32) {
    let mut c = Cena::nova(Vec3::new(3.0, 0.0, 0.0), 0.0);
    let capim = c.capim(-lado_x * 0.5, lado_x, lado_z, 0.0, 0.0);
    let casca = c.lib.registry().id("casca");
    let folha = c.lib.registry().id("folha");
    let fixa = ParticleFlags::FIXED;
    let mut tronco = Vec::new();
    let rt = 0.03;
    let topo_tronco = y_copa - 0.3;
    let mut y = rt + 0.1;
    while y < topo_tronco {
        for (dx, dz) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
            tronco.push(c.particula(ParticleDesc {
                pos: Vec3::new(dx * rt, y, dz * rt),
                radius: rt,
                material: casca,
                temperature: 30.0,
                moisture: 0.6,
                flags: fixa,
                ..ParticleDesc::default()
            }));
        }
        y += 2.0 * rt;
    }
    let mut folhas = Vec::new();
    let rf = 0.012;
    let passo = 0.06;
    let n = (0.6 / passo) as i32;
    let mut sorteio = sim_core::DetRng::new(7);
    for ix in -n..=n {
        for iy in -n..=n {
            for iz in -n..=n {
                let o = Vec3::new(ix as f32, iy as f32, iz as f32) * passo;
                if o.length() > 0.6 || sorteio.next_f32() > 0.3 {
                    continue;
                }
                folhas.push(c.particula(ParticleDesc {
                    pos: Vec3::new(0.0, y_copa, 0.0) + o,
                    radius: rf,
                    material: folha,
                    temperature: 30.0,
                    moisture: 0.6,
                    flags: fixa,
                    ..ParticleDesc::default()
                }));
            }
        }
    }
    let ids_capim: Vec<u32> = capim.iter().map(|x| x.0).collect();
    c.rodar(1.0);
    c.acender(Vec3::new(-1.5, 0.05, 0.0), 0.2);
    let t0 = c.sim.time;
    let mut linhas = Vec::new();
    let mut primeira_folha = None;
    let mut primeiro_tronco = None;
    while c.sim.time - t0 < 90.0 {
        c.rodar(1.0);
        let t = c.sim.time - t0;
        if primeira_folha.is_none() && folhas.iter().any(|i| c.acesas.contains(i)) {
            primeira_folha = Some(t);
        }
        if primeiro_tronco.is_none() && tronco.iter().any(|i| c.acesas.contains(i)) {
            primeiro_tronco = Some(t);
        }
        if (t.round() as i64) % 15 == 0 {
            let vivas: Vec<u32> = folhas
                .iter()
                .copied()
                .filter(|&i| c.sim.particles.material[i as usize] == folha)
                .collect();
            let (tm, um, tmax) = if vivas.is_empty() {
                (0.0, 0.0, 0.0)
            } else {
                let p = &c.sim.particles;
                (
                    vivas
                        .iter()
                        .map(|&i| p.temperature[i as usize])
                        .sum::<f32>()
                        / vivas.len() as f32,
                    vivas.iter().map(|&i| p.moisture[i as usize]).sum::<f32>() / vivas.len() as f32,
                    vivas
                        .iter()
                        .map(|&i| p.temperature[i as usize])
                        .fold(f32::MIN, f32::max),
                )
            };
            linhas.push(format!(
                "{t:.0}s: capim {} acesas/{} queimando; folhas {} acesas ({} queimando, T média {tm:.0} °C, máx {tmax:.0}, umid {um:.2}); tronco {} acesas",
                ids_capim.iter().filter(|i| c.acesas.contains(i)).count(),
                c.queimando(&ids_capim),
                folhas.iter().filter(|i| c.acesas.contains(i)).count(),
                c.queimando(&folhas),
                tronco.iter().filter(|i| c.acesas.contains(i)).count(),
            ));
        }
    }
    let fmt = |o: Option<f64>| o.map_or("nunca".to_string(), |t| format!("{t:.0} s"));
    println!(
        "  {nome}: {} folhas, {} de tronco; primeira folha acesa {}, tronco {}; no fim {} folhas e {} do tronco pegaram fogo",
        folhas.len(),
        tronco.len(),
        fmt(primeira_folha),
        fmt(primeiro_tronco),
        folhas.iter().filter(|i| c.acesas.contains(i)).count(),
        tronco.iter().filter(|i| c.acesas.contains(i)).count()
    );
    for l in linhas {
        println!("    {l}");
    }
}

fn arvore() {
    println!("== 4. árvore viva em cima de capim seco, vento de 3 m/s ==");
    arvore_caso("copa a 2 m, capim 6 × 4 m", 2.0, 6.0, 4.0);
    arvore_caso("copa a 3,5 m, capim 6 × 4 m", 3.5, 6.0, 4.0);
    arvore_caso("copa a 2 m, capim ralo (faixa de 6 × 0,4 m)", 2.0, 6.0, 0.4);
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "capim" => capim(),
        "morro" => morro(),
        "molhado" => molhado(),
        "arvore" => arvore(),
        _ => {
            capim();
            morro();
            molhado();
            arvore();
        }
    }
}
