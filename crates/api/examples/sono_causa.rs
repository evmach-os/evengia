//! Por que as partículas de uma cena não dormem: contagem por motivo de quem está acordado e de
//! quem acordou.
//!
//! ```text
//! cargo run --release -p api --example sono_causa -- exemplos/mundo-aberto [--assentar 10]
//!     [--segundos 5] [--longe 15] [--cpu]
//! ```
//!
//! Tudo é medido por fora do solver, com as mesmas contas de `sim_core::sono`: velocidade, calor e
//! fase no fim de cada passo, vizinhas em contato e colisores que mudaram.

mod comum;

use api::{EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use glam::Vec3;
use sim_core::collider::{Collider, StaticCollider};
use sim_core::{Aabb, ParticleFlags as F, Phase, Sim};
use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::path::Path;

type R<T> = Result<T, Box<dyn Error>>;
type Conta = BTreeMap<String, u64>;
type Celulas = HashMap<[i32; 3], Vec<u32>>;

fn numero(nome: &str, padrao: f32) -> f32 {
    comum::opcao(nome)
        .and_then(|v| v.parse().ok())
        .unwrap_or(padrao)
}

fn livre(s: &Sim, i: u32) -> bool {
    let f = s.particles.flags[i as usize];
    s.particles.is_alive(i)
        && s.particles.inv_mass[i as usize] > 0.0
        && !f.contains(F::FIXED)
        && !f.contains(F::KINEMATIC)
}

fn dentro(c: &Aabb, x: Vec3, r: f32) -> bool {
    x.cmpge(c.min - Vec3::splat(r)).all() && x.cmple(c.max + Vec3::splat(r)).all()
}

fn celula(x: Vec3, lado: f32) -> [i32; 3] {
    (x / lado).floor().as_ivec3().to_array()
}

fn celulas(s: &Sim, lado: f32) -> Celulas {
    let mut m = Celulas::new();
    for i in 0..s.particles.len() as u32 {
        if s.particles.is_alive(i) {
            m.entry(celula(s.particles.pos[i as usize], lado))
                .or_default()
                .push(i);
        }
    }
    m
}

/// Alguma vizinha em contato (com `folga`) satisfaz `f`.
fn vizinha(s: &Sim, g: &Celulas, lado: f32, i: u32, folga: f32, f: impl Fn(u32) -> bool) -> bool {
    let p = &s.particles;
    let (x, r) = (p.pos[i as usize], p.radius[i as usize]);
    let c = celula(x, lado);
    (-1..=1).any(|a| {
        (-1..=1).any(|b| {
            (-1..=1).any(|d| {
                g.get(&[c[0] + a, c[1] + b, c[2] + d]).is_some_and(|v| {
                    v.iter().any(|&j| {
                        j != i
                            && (p.pos[j as usize] - x).length() < folga * (r + p.radius[j as usize])
                            && f(j)
                    })
                })
            })
        })
    })
}

fn forma(c: &StaticCollider) -> &'static str {
    match c.shape {
        Collider::Plane { .. } => "plano",
        Collider::Box { .. } => "caixa",
        Collider::Sphere { .. } => "esfera",
        Collider::Capsule { .. } => "cápsula",
        Collider::Heightfield(_) => "terreno",
    }
}

/// Caixas dos colisores estáticos que mudaram (num terreno, só as linhas mudadas).
fn colisores_mudados(a: &[StaticCollider], b: &[StaticCollider], conta: &mut Conta) -> Vec<Aabb> {
    if a == b {
        return Vec::new();
    }
    *conta.entry("passos em que mudaram".into()).or_default() += 1;
    let mut v = Vec::new();
    let mut so_em = |x: &[StaticCollider], y: &[StaticCollider], o_que: &str| {
        for (k, c) in x.iter().enumerate() {
            if y.get(k) == Some(c) || y.contains(c) {
                continue;
            }
            let mut caixa = c.shape.aabb();
            if let (Collider::Heightfield(f), Some(Collider::Heightfield(g))) =
                (&c.shape, y.get(k).map(|c| &c.shape))
                && f.heights.len() == g.heights.len()
            {
                let nx = f.nx.max(1) as usize;
                let dif: Vec<usize> = f
                    .heights
                    .chunks(nx)
                    .zip(g.heights.chunks(nx))
                    .enumerate()
                    .filter(|(_, (l, m))| l != m)
                    .map(|(k, _)| k)
                    .collect();
                if let (Some(i), Some(j)) = (dif.first(), dif.last()) {
                    caixa.min.z = f.origin.z + (*i as f32 - 1.0) * f.cell;
                    caixa.max.z = f.origin.z + (*j as f32 + 1.0) * f.cell;
                }
            }
            *conta.entry(format!("{} {o_que}", forma(c))).or_default() += 1;
            v.push(caixa);
        }
    };
    so_em(a, b, "saiu ou mudou");
    so_em(b, a, "entrou ou mudou");
    v
}

struct Antes {
    flags: Vec<F>,
    ilha: Vec<Option<u32>>,
    material: Vec<sim_core::MaterialId>,
    fase: Vec<Phase>,
    colisores: Vec<StaticCollider>,
    vivas: Vec<bool>,
}

impl Antes {
    fn de(s: &Sim) -> Self {
        let n = s.particles.len() as u32;
        Self {
            flags: s.particles.flags.clone(),
            ilha: (0..n).map(|i| s.ilha(i)).collect(),
            material: s.particles.material.clone(),
            fase: s.particles.phase.clone(),
            colisores: s.colliders.clone(),
            vivas: (0..n).map(|i| s.particles.is_alive(i)).collect(),
        }
    }
}

fn mostrar(titulo: &str, c: &Conta, por: f64) {
    println!("  {titulo}");
    let mut v: Vec<_> = c.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (n, k) in v.into_iter().take(24) {
        println!("    {:>10.1}  {n}", *k as f64 / por);
    }
}

fn main() -> R<()> {
    let projeto = std::env::args()
        .skip(1)
        .find(|a| Path::new(a).is_dir())
        .unwrap_or_else(|| "exemplos/mundo-aberto".into());
    let (assentar, segundos, longe) = (
        numero("--assentar", 10.0),
        numero("--segundos", 5.0),
        numero("--longe", 15.0),
    );
    let mut c = EngineConfig::new(Path::new(&projeto), EngineMode::Runtime);
    c.cena = comum::opcao("--cena");
    c.scripts = ScriptHostMode::Off;
    c.tocando = Some(false);
    c.recarga_a_quente = Some(false);
    let h = EngineHandle::open(c)?;
    h.with_mut(|e| {
        if comum::tem("--cpu") {
            e.definir_motor(sim_core::Motor::Cpu);
        }
        let dt = e.dt() as f32;
        let a_cada = (2.0 / dt).max(1.0) as u32;
        for k in 0..(assentar / dt) as u32 {
            if k % a_cada == 0 {
                let s = &e.world().sim;
                let livres = (0..s.particles.len() as u32)
                    .filter(|&i| livre(s, i))
                    .count();
                println!(
                    "  {:>4.0} s: dormindo {} de {livres} livres, {} subpassos, {} ligações",
                    k as f32 * dt,
                    s.total_dormindo(),
                    s.metrics().substeps,
                    s.constraints.distance.iter().filter(|d| !d.broken).count()
                );
            }
            e.step_once();
        }
        let passos = (segundos / dt).max(1.0) as u32;
        let cfg = e.world().sim.config.clone();
        let espera = (cfg.tempo_sono / cfg.dt).ceil() as u32;
        let n0 = e.world().sim.particles.len();
        let (mut quieta, mut pico) = (vec![0u32; n0], vec![0.0f32; n0]);
        let (mut acordou, mut mudancas, mut vezes) =
            (Conta::new(), Conta::new(), vec![0u32; n0]);
        let (mut nasceram, mut sairam, mut dormiram) = (0u64, 0u64, 0u64);
        for _ in 0..passos {
            let a = Antes::de(&e.world().sim);
            let moveis: Vec<Aabb> = e
                .world()
                .sim
                .moveis
                .iter()
                .map(|m| m.shape.aabb())
                .collect();
            e.step_once();
            let s = &e.world().sim;
            let p = &s.particles;
            let n = p.len();
            quieta.resize(n, 0);
            pico.resize(n, 0.0);
            vezes.resize(n, 0);
            let mudou = colisores_mudados(&a.colisores, &s.colliders, &mut mudancas);
            let depois: Vec<Aabb> = s.moveis.iter().map(|m| m.shape.aabb()).collect();
            let mut correndo: Vec<Aabb> = moveis
                .iter()
                .filter(|c| !depois.contains(c))
                .chain(depois.iter().filter(|c| !moveis.contains(c)))
                .copied()
                .collect();
            correndo.extend(
                s.moveis
                    .iter()
                    .filter(|m| m.velocidade.length_squared() + m.angular.length_squared() > 1e-6)
                    .map(|m| m.shape.aabb()),
            );
            let lado = 3.0 * p.radius.iter().copied().fold(1e-3, f32::max);
            let mut grade = None;
            let mut ilhas: Vec<(u32, Option<u32>, String)> = Vec::new();
            for i in 0..n as u32 {
                let k = i as usize;
                let (antes, agora) = (a.vivas.get(k) == Some(&true), p.is_alive(i));
                nasceram += u64::from(!antes && agora);
                sairam += u64::from(antes && !agora);
                let v = p.vel[k].length();
                let calor = (p.temperature[k] - cfg.ambient_temperature).abs();
                let calma = v < cfg.limiar_sono
                    && calor < sim_core::sono::CALOR_SEM_SONO
                    && p.phase[k] != Phase::Gas
                    && !p.flags[k].contains(F::BURNING);
                quieta[k] = if calma { quieta[k] + 1 } else { 0 };
                pico[k] = v.max(pico[k] * 0.98);
                if !antes || !agora || !livre(s, i) {
                    continue;
                }
                let dormia = a.flags[k].contains(F::SLEEPING);
                if !dormia && s.dormindo(i) {
                    dormiram += 1;
                }
                if !dormia || s.dormindo(i) {
                    continue;
                }
                vezes[k] += 1;
                let (x, r) = (p.pos[k], p.radius[k]);
                let g = grade.get_or_insert_with(|| celulas(s, lado));
                let motivo = if a.material[k] != p.material[k] || a.fase[k] != p.phase[k] {
                    "mudou de material ou de fase"
                } else if p.flags[k].contains(F::BURNING) {
                    "pegou fogo"
                } else if a.flags[k].contains(F::FLUIDA) != p.flags[k].contains(F::FLUIDA) {
                    "umidade mudou se escoa"
                } else if mudou.iter().any(|c| dentro(c, x, 1.5 * r)) {
                    "colisor estático mudou"
                } else if correndo.iter().any(|c| dentro(c, x, 1.5 * r)) {
                    "colisor móvel"
                } else if vizinha(s, g, lado, i, 1.3, |j| {
                    a.vivas.get(j as usize) != Some(&true)
                }) {
                    "nasceu partícula encostada (LOD, chuva, obra)"
                } else if vizinha(s, g, lado, i, 1.3, |j| {
                    !a.flags[j as usize].contains(F::SLEEPING)
                        && p.vel[j as usize].length() > cfg.limiar_sono
                }) {
                    "contato com quem se mexe"
                } else {
                    "sem causa por perto (região, apoio, edição)"
                };
                ilhas.push((i, a.ilha[k], motivo.into()));
            }
            // quem acordou só porque a ilha acordou herda o motivo dela
            let mut da_ilha: BTreeMap<u32, String> = BTreeMap::new();
            for (_, g, m) in &ilhas {
                if let Some(g) = g
                    && !m.starts_with("sem causa")
                {
                    da_ilha.entry(*g).or_insert_with(|| m.clone());
                }
            }
            for (_, g, m) in ilhas {
                let m = match g.and_then(|g| da_ilha.get(&g)) {
                    Some(x) if m.starts_with("sem causa") => format!("junto com a ilha: {x}"),
                    _ => m,
                };
                *acordou.entry(m).or_default() += 1;
            }
        }
        let w = e.world();
        let s = &w.sim;
        let p = &s.particles;
        let focos = world::ext::lod::focus_points(w, &BTreeMap::new());
        let dono: HashMap<_, _> = w
            .entities
            .values()
            .filter(|e| e.corpo.is_some())
            .map(|e| (e.corpo, e.id.as_str()))
            .collect();
        let lado = 3.0 * p.radius.iter().copied().fold(1e-3, f32::max);
        let grade = celulas(s, lado);
        let mut ligada = vec![false; p.len()];
        let mut ligar = |ids: &[u32]| {
            for &k in ids {
                if let Some(l) = ligada.get_mut(k as usize) {
                    *l = true;
                }
            }
        };
        let c = &s.constraints;
        for d in c.distance.iter().filter(|d| !d.broken) {
            ligar(&[d.a, d.b]);
        }
        for g in &c.shape {
            ligar(&g.particles);
        }
        for m in &c.muscle {
            ligar(&[m.a, m.b]);
        }
        let (mut motivos, mut materiais, mut corpos) = (Conta::new(), Conta::new(), Conta::new());
        let (mut fixas, mut livres, mut dormindo) = (0u32, 0u32, 0u32);
        let (mut livres_longe, mut dormindo_longe) = (0u32, 0u32);
        for i in 0..p.len() as u32 {
            let k = i as usize;
            if !p.is_alive(i) {
                continue;
            }
            if !livre(s, i) {
                fixas += 1;
                continue;
            }
            let afastada = focos.iter().all(|f| (*f - p.pos[k]).length() > longe);
            livres += 1;
            livres_longe += u32::from(afastada);
            if s.dormindo(i) {
                dormindo += 1;
                dormindo_longe += u32::from(afastada);
                continue;
            }
            let tipo = match (p.phase[k], ligada[k], p.escoa(i)) {
                (Phase::Gas, ..) => "gás",
                (_, true, _) => "ligada",
                (_, _, true) => "líquida",
                _ => "grão",
            };
            let v = p.vel[k].length();
            let motivo = if p.phase[k] == Phase::Gas {
                "gás não dorme"
            } else if p.flags[k].contains(F::BURNING) {
                "queima"
            } else if (p.temperature[k] - cfg.ambient_temperature).abs()
                >= sim_core::sono::CALOR_SEM_SONO
            {
                "longe da temperatura do ar"
            } else if v >= 10.0 * cfg.limiar_sono {
                "corre (10 limiares ou mais)"
            } else if v >= cfg.limiar_sono {
                "treme (1 a 10 limiares)"
            } else if quieta[k] < espera && pico[k] >= cfg.limiar_sono {
                "treme de vez em quando"
            } else if quieta[k] < espera {
                "acabou de nascer ou acordar"
            } else if vizinha(s, &grade, lado, i, 1.05, |j| {
                livre(s, j) && !s.dormindo(j) && quieta[j as usize] < espera
            }) {
                "quieta, encostada em quem não está"
            } else {
                "quieta, ilha presa por alguém"
            };
            *motivos.entry(format!("{tipo}: {motivo}")).or_default() += 1;
            let m = p.material[k];
            *materiais
                .entry(format!("{} ({tipo})", w.materiais.name(m)))
                .or_default() += 1;
            let nome = dono.get(&p.body[k]).copied().unwrap_or("(sem entidade)");
            *corpos.entry(nome.into()).or_default() += 1;
        }
        // quem impõe os subpassos: a maior velocidade em raios por segundo
        let mut rapidas: Vec<(f32, u32)> = (0..p.len() as u32)
            .filter(|&i| p.is_alive(i) && !s.dormindo(i))
            .map(|i| {
                (
                    p.vel[i as usize].length() / p.radius[i as usize].max(1e-6),
                    i,
                )
            })
            .collect();
        rapidas.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        println!("  mais rápidas (raios/s):");
        for (q, i) in rapidas.into_iter().take(12) {
            let k = i as usize;
            println!(
                "    {q:>8.0}  {:.2} m/s, raio {:.3}, {}, {}, em {:.1}",
                p.vel[k].length(),
                p.radius[k],
                w.materiais.name(p.material[k]),
                dono.get(&p.body[k]).copied().unwrap_or("(sem entidade)"),
                p.pos[k]
            );
        }
        let pct = |a: u32, b: u32| 100.0 * f64::from(a) / f64::from(b.max(1));
        println!(
            "{projeto}: {} vivas = {fixas} fixas + {livres} livres; dormindo {dormindo} ({:.0}% das livres); \
             a mais de {longe} m do foco {dormindo_longe} de {livres_longe} ({:.0}%); colisores {} móveis {}",
            p.alive_count(),
            pct(dormindo, livres),
            pct(dormindo_longe, livres_longe),
            s.colliders.len(),
            s.moveis.len()
        );
        println!(
            "  em {passos} passos: nasceram {nasceram}, saíram {sairam}, adormeceram {dormiram}; \
             acordaram mais de 3 vezes: {}",
            vezes.iter().filter(|v| **v > 3).count()
        );
        if let Some(r) = w.extension::<world::ext::repouso::RepousoExtension>() {
            println!("  repouso:");
            for (id, repousa, motivo) in r.situacao() {
                println!("    {id}: {}", if repousa { "repousa" } else { motivo });
            }
        }
        mostrar("acordadas agora, por motivo:", &motivos, 1.0);
        mostrar("acordadas agora, por entidade:", &corpos, 1.0);
        mostrar("acordadas agora, por material:", &materiais, 1.0);
        mostrar("quem acordou, por passo:", &acordou, f64::from(passos));
        mostrar("colisores estáticos (total):", &mudancas, 1.0);
    });
    Ok(())
}
