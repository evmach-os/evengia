//! O fardo queima na direção do fogo: a ponta acesa vira cinza e cai antes da outra.

use materials::rules::{Action, Condition};
use materials::{MaterialLibrary, RuleSet, TransitionEngine};
use sim_core::builders::{particle_of, spawn_rigid_block};
use sim_core::sim::Dim;
use sim_core::{
    BodyId, Collider, MaterialId, ParticleDesc, ParticleFlags, Quat, Sim, StaticCollider, Vec3,
    scenes,
};
use std::rc::Rc;

const COLUNAS: usize = 12;
const RAIO: f32 = 0.1;

/// O que houve com cada coluna, em segundos depois de acender a ponta.
#[derive(Clone, Copy, Debug, Default)]
struct Coluna {
    acende: Option<f32>,
    /// Metade dos grãos já é cinza.
    cinza: Option<f32>,
    /// Metade já não faz parte do fardo.
    solta: Option<f32>,
    /// Altura da última coluna nesse momento, m.
    direita_em_pe: Option<f32>,
}

/// Fardo comprido aceso só na ponta esquerda.
struct Fardo {
    sim: Sim,
    motor: TransitionEngine,
    lib: Rc<MaterialLibrary>,
    feno: MaterialId,
    ids: Vec<usize>,
    /// Coluna em que cada grão nasceu.
    de: Vec<usize>,
    raio: f32,
    m0: f32,
    tempo: f32,
    v: Vec<Coluna>,
    /// Maior altura do que ainda está preso, em alturas do fardo.
    topo_preso: f32,
}

impl Fardo {
    fn novo(
        lib: impl Into<Rc<MaterialLibrary>>,
        regras: RuleSet,
        feno: &str,
        raio: f32,
        dt: f32,
    ) -> Self {
        let lib = lib.into();
        let mut sim = scenes::empty(Dim::D3, 3).sim;
        sim.materials = lib.registry().table();
        sim.config.dt = dt;
        sim.config.substeps = (dt * 480.0).round() as u32;
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: lib.registry().id("pedra"),
        });
        let feno = lib.registry().id(feno);
        let t = ParticleDesc {
            moisture: 0.02,
            ..particle_of(&sim, feno, BodyId(1))
        };
        let n = [COLUNAS as u32, 4, 3];
        let fardo = spawn_rigid_block(&mut sim, Vec3::splat(raio), n, raio, t, 1.0, None);
        let ids: Vec<usize> = fardo.particles.iter().map(|&i| i as usize).collect();
        let coluna = |x: f32| (((x - raio) / (2.0 * raio)).round() as usize).min(COLUNAS - 1);
        let de: Vec<usize> = (ids.iter())
            .map(|&i| coluna(sim.particles.pos[i].x))
            .collect();
        for (&i, _) in ids.iter().zip(&de).filter(|(_, d)| **d == 0) {
            sim.particles.temperature[i] = 450.0;
        }
        Self {
            m0: 1.0 / sim.particles.inv_mass[ids[0]],
            motor: TransitionEngine::new(regras),
            v: vec![Coluna::default(); COLUNAS],
            tempo: 0.0,
            topo_preso: 0.0,
            sim,
            lib,
            feno,
            ids,
            de,
            raio,
        }
    }

    fn da_engine() -> Self {
        let lib = MaterialLibrary::builtin();
        let r = lib.rules().clone();
        Self::novo(lib, r, "grama", RAIO, 1.0 / 60.0)
    }

    fn topo(&self, c: usize) -> f32 {
        let p = &self.sim.particles;
        (self.ids.iter().zip(&self.de))
            .filter(|(i, d)| **d == c && p.is_alive(**i as u32))
            .map(|(&i, _)| p.pos[i].y + p.radius[i])
            .fold(0.0, f32::max)
    }

    /// Fração da massa do nascimento que a coluna ainda tem.
    fn massa(&self, c: usize) -> f32 {
        let p = &self.sim.particles;
        (self.ids.iter().zip(&self.de))
            .filter(|(_, d)| **d == c)
            .map(|(&i, _)| 1.0 / p.inv_mass[i])
            .sum::<f32>()
            / (12.0 * self.m0)
    }

    fn acesas(&self) -> usize {
        let p = &self.sim.particles;
        (self.ids.iter())
            .filter(|&&i| p.flags[i].contains(ParticleFlags::BURNING))
            .count()
    }

    fn passo(&mut self) {
        let dt = self.sim.config.dt;
        self.sim.step();
        self.motor.apply(&mut self.sim, self.lib.registry(), dt);
        self.tempo += dt;
        let p = &self.sim.particles;
        let mut conta = [[0; 3]; COLUNAS];
        let mut alto = 0f32;
        for (&i, &c) in self.ids.iter().zip(&self.de) {
            let preso = p.body[i].is_some();
            conta[c][0] += u32::from(p.flags[i].contains(ParticleFlags::BURNING));
            conta[c][1] += u32::from(!preso);
            conta[c][2] += u32::from(p.material[i] != self.feno);
            if preso {
                alto = alto.max(p.pos[i].y + p.radius[i]);
            }
        }
        self.topo_preso = self.topo_preso.max(alto / (8.0 * self.raio));
        for (c, k) in conta.iter().enumerate() {
            let novo = |x: Option<f32>, k: u32| x.or((k * 2 >= 12).then_some(self.tempo));
            let mut x = self.v[c];
            x.acende = novo(x.acende, k[0]);
            x.cinza = novo(x.cinza, k[2]);
            if x.solta.is_none() && k[1] * 2 >= 12 {
                x.solta = Some(self.tempo);
                x.direita_em_pe = Some(self.topo(COLUNAS - 1));
            }
            self.v[c] = x;
        }
    }

    fn rodar(&mut self, segundos: f32) {
        let passos = (segundos / self.sim.config.dt).round() as u32;
        (0..passos).for_each(|_| self.passo());
    }

    fn mostrar(&self) {
        let presas = (self.sim.constraints.shape.iter())
            .map(|g| g.particles.len())
            .max()
            .unwrap_or(0);
        let linha = |f: &dyn Fn(usize) -> f32| {
            let l: Vec<String> = (0..COLUNAS).map(|c| format!("{:.2}", f(c))).collect();
            l.join(" ")
        };
        println!(
            "t;{:.0};presas {presas};topo {};massa {}",
            self.tempo,
            linha(&|c| self.topo(c)),
            linha(&|c| self.massa(c))
        );
    }
}

fn queimar(
    lib: &Rc<MaterialLibrary>,
    regras: RuleSet,
    feno: &str,
    segundos: u32,
    mostra: bool,
) -> Fardo {
    let mut f = Fardo::novo(lib.clone(), regras, feno, RAIO, 1.0 / 60.0);
    for _ in 0..segundos / 2 {
        f.rodar(2.0);
        if mostra {
            f.mostrar();
        }
    }
    f
}

/// Regras com o ritmo de queima, a fumaça e a soltura trocados (`None` = como estão).
fn trocar(
    mut r: RuleSet,
    feno: &str,
    ritmo: Option<f32>,
    fumaca: bool,
    solta: Option<f32>,
) -> RuleSet {
    let do_feno = |x: &materials::RuleDef| x.materials.iter().any(|m| m == feno);
    for x in r.rules.iter_mut().filter(|x| do_feno(x)) {
        for a in &mut x.then {
            if let Action::Burn { rate, smoke, .. } = a {
                *rate = ritmo.unwrap_or(*rate);
                if !fumaca {
                    *smoke = None;
                }
            }
        }
    }
    if let Some(s) = solta {
        r.rules.retain(|x| x.name != "capim_solta");
        let mut x = r.rules[0].clone();
        x.name = "capim_solta".into();
        x.materials = vec![feno.into()];
        x.when = vec![Condition::Burning(true), Condition::FuelShareBelow(s)];
        x.then = vec![Action::Release];
        x.hold_s = 0.0;
        r.rules.push(x);
    }
    r
}

fn media(v: &[Coluna], f: impl Fn(&Coluna) -> Option<f32>) -> f32 {
    v.iter().map(|x| f(x).unwrap_or(f32::NAN)).sum::<f32>() / v.len() as f32
}

fn valor(x: Option<f32>) -> f32 {
    x.expect("a coluna acende, solta e vira cinza")
}

/// A ponta acesa cai e vira cinza antes de a outra pegar fogo, o atraso da cinza acompanha o do acender, e
/// o que ainda está preso não sobe.
#[test]
fn fardo_queima_na_direcao_do_fogo() {
    let mut f = Fardo::da_engine();
    f.rodar(60.0);
    let (e, d) = (f.v[0], f.v[COLUNAS - 1]);
    println!(
        "esquerda {e:?}; direita {d:?}; topo preso {:.2}",
        f.topo_preso
    );
    assert!(
        valor(e.solta) + 5.0 < valor(d.acende),
        "a esquerda só cai quando tudo já arde"
    );
    assert!(valor(e.direita_em_pe) > 0.7, "a direita caiu junto");
    let acender = valor(d.acende) - valor(e.acende);
    let virar = valor(d.cinza) - valor(e.cinza);
    assert!(
        (virar / acender - 1.0).abs() < 0.35,
        "acender {acender} s, cinza {virar} s"
    );
    assert!(
        f.topo_preso < 1.1,
        "o resto do fardo subiu a {:.2} da altura",
        f.topo_preso
    );
}

/// O grão solta com a mesma fração queimada, e por isso no mesmo tempo depois de aceso, em qualquer tamanho
/// de grão e de passo.
#[test]
fn solta_na_mesma_queima_em_todo_passo_e_grao() {
    for raio in [0.05, 0.1, 0.2] {
        for dt in [1.0 / 60.0, 1.0 / 30.0, 0.1] {
            let lib = MaterialLibrary::builtin();
            let regras = lib.rules().clone();
            let mut f = Fardo::novo(lib, regras, "grama", raio, dt);
            let mut massas = Vec::new();
            let mut raios = Vec::new();
            let mut antes = vec![true; f.ids.len()];
            while f.tempo < 14.0 {
                f.passo();
                let p = &f.sim.particles;
                for (k, &i) in f.ids.iter().enumerate().filter(|(k, _)| f.de[*k] == 0) {
                    if antes[k] && !p.body[i].is_some() {
                        antes[k] = false;
                        massas.push(1.0 / (p.inv_mass[i] * f.m0));
                        raios.push(p.radius[i] / raio);
                    }
                }
            }
            let faixa =
                |v: &[f32]| (v.iter()).fold((f32::MAX, 0f32), |a, &x| (a.0.min(x), a.1.max(x)));
            let (m, r) = (faixa(&massas), faixa(&raios));
            let (ligado, solto) = (valor(f.v[0].acende), valor(f.v[0].solta));
            println!(
                "solta;raio {raio};passo {:.0} ms;{} grãos;massa {:.3}..{:.3};raio {:.3}..{:.3};{:.1} s depois de aceso",
                dt * 1000.0,
                massas.len(),
                m.0,
                m.1,
                r.0,
                r.1,
                solto - ligado
            );
            assert_eq!(massas.len(), 12, "a ponta não soltou inteira");
            assert!(m.0 > 0.26 && m.1 < 0.31, "soltou com {m:?} da massa");
            assert!((9.0..11.5).contains(&(solto - ligado)));
        }
    }
}

/// Soltar não cria nem some com massa ou calor, o que caiu queima até a cinza, e o fogo atravessa no mesmo
/// ritmo.
#[test]
fn soltar_nao_muda_a_conta_nem_o_ritmo() {
    let roda = |com: bool| {
        let lib = MaterialLibrary::builtin();
        let mut r = lib.rules().clone();
        if !com {
            r.rules.retain(|x| x.name != "capim_solta");
        }
        let mut f = Fardo::novo(lib, r, "grama", RAIO, 1.0 / 60.0);
        f.rodar(80.0);
        f
    };
    let mut lados = Vec::new();
    for com in [false, true] {
        let f = roda(com);
        let p = &f.sim.particles;
        assert!(
            f.ids.iter().all(|&i| p.material[i] != f.feno),
            "sobrou feno"
        );
        assert_eq!(f.acesas(), 0);
        let t = &f.motor.total;
        let nasceu = f64::from(f.m0) * f.ids.len() as f64;
        let cinza: f64 = f.ids.iter().map(|&i| 1.0 / f64::from(p.inv_mass[i])).sum();
        // a umidade do feno também sai
        let conta = cinza + t.gas_to_air_kg + t.emitted_kg;
        println!(
            "soltura {com}: {nasceu:.1} kg = {conta:.1}; calor {:.1} MJ; atravessa em {:.1} s",
            t.heat_released_j / 1e6,
            valor(f.v[COLUNAS - 1].acende)
        );
        assert!(
            (conta / nasceu - 1.0).abs() < 0.01,
            "{nasceu} kg viraram {conta}"
        );
        lados.push((t.heat_released_j, valor(f.v[COLUNAS - 1].acende)));
    }
    let (a, b) = (lados[0], lados[1]);
    assert!((b.0 / a.0 - 1.0).abs() < 0.01, "calor {a:?} e {b:?}");
    assert!(
        (0.75..1.35).contains(&(b.1 / a.1)),
        "travessia {a:?} e {b:?}"
    );
}

/// Um balde de água apaga o monte que caiu, como apaga a mesma ponta ainda presa.
#[test]
fn agua_apaga_o_monte_solto() {
    let mut ardem = Vec::new();
    for solta in [false, true] {
        let lib = MaterialLibrary::builtin();
        let mut r = lib.rules().clone();
        if !solta {
            r.rules.retain(|x| x.name != "capim_solta");
        }
        let mut f = Fardo::novo(lib, r, "grama", RAIO, 1.0 / 60.0);
        f.rodar(14.0);
        let p = &f.sim.particles;
        // as três colunas da ponta: já queimaram a menos de um terço da massa
        let ponta: Vec<usize> = (f.ids.iter().zip(&f.de))
            .filter(|&(&i, &c)| c < 3 && p.flags[i].contains(ParticleFlags::BURNING))
            .map(|(&i, _)| i)
            .collect();
        let soltos = (ponta.iter()).filter(|&&i| !p.body[i].is_some()).count();
        // tina em volta, para a água cobrir a ponta em vez de escorrer
        let pedra = f.lib.registry().id("pedra");
        for (centro, meia) in [
            (Vec3::new(-0.4, 0.5, 0.3), Vec3::new(0.05, 0.5, 0.7)),
            (Vec3::new(0.4, 0.5, -0.4), Vec3::new(0.8, 0.5, 0.05)),
            (Vec3::new(0.4, 0.5, 1.0), Vec3::new(0.8, 0.5, 0.05)),
        ] {
            f.sim.colliders.push(StaticCollider {
                shape: Collider::Box {
                    center: centro,
                    half: meia,
                    rotation: Quat::IDENTITY,
                },
                material: pedra,
            });
        }
        let agua = particle_of(&f.sim, f.lib.registry().id("agua"), BodyId::NONE);
        for k in 0..9 * 11 * 8 {
            let x = Vec3::new((k % 9) as f32, (k / 99) as f32, (k / 9 % 11) as f32) * 0.1;
            f.sim.spawn_particle(ParticleDesc {
                pos: x + Vec3::new(-0.25, 1.0, -0.2),
                radius: 0.05,
                mass: 0.0,
                ..agua
            });
        }
        let mut linha = Vec::new();
        for _ in 0..6 {
            f.rodar(1.0);
            let p = &f.sim.particles;
            let n = (ponta.iter())
                .filter(|&&i| p.flags[i].contains(ParticleFlags::BURNING))
                .count();
            linha.push(n);
        }
        println!(
            "agua;soltura {solta};{} ardendo, {soltos} soltos;por segundo {linha:?}",
            ponta.len()
        );
        ardem.push((ponta.len(), linha[5]));
    }
    let [(n0, a), (n1, b)] = ardem[..] else {
        unreachable!()
    };
    assert!(n0 >= 12 && n1 >= 12, "{ardem:?}");
    assert!(
        b * n0 <= a * n1 + n0 * n1 / 10,
        "o monte solto apaga menos: {ardem:?}"
    );
    // sem esfriar, os grãos apagavam e reacendiam no passo seguinte
    assert!(a * 4 <= n0 && b * 4 <= n1, "reacendeu: {ardem:?}");
}

/// Custo do passo com o fardo queimando, com e sem a soltura.
#[test]
#[ignore = "medida, não aceite"]
fn custo_do_fardo_queimando() {
    for com in [false, true, false, true] {
        let lib = MaterialLibrary::builtin();
        let mut r = lib.rules().clone();
        if !com {
            r.rules.retain(|x| x.name != "capim_solta");
        }
        let mut f = Fardo::novo(lib, r, "grama", RAIO, 1.0 / 60.0);
        let mut linha = Vec::new();
        for _ in 0..12 {
            let t = std::time::Instant::now();
            f.rodar(5.0);
            linha.push(format!("{:.3}", t.elapsed().as_secs_f64() * 1000.0 / 300.0));
        }
        println!(
            "custo;soltura {com};ms por passo a cada 5 s;{}",
            linha.join(" ")
        );
    }
}

/// Quando cada coluna acende, solta e vira cinza, por variante. `FARDO_RAIZ` = pasta de um projeto, para medir
/// também o feno dele.
#[test]
#[ignore = "medida, não aceite"]
fn direcao_por_variante() {
    let mut casos = vec![(Rc::new(MaterialLibrary::builtin()), "grama")];
    if let Ok(raiz) = std::env::var("FARDO_RAIZ") {
        let pastas = [format!("{raiz}/materiais"), format!("{raiz}/regras")];
        casos.push((
            Rc::new(MaterialLibrary::load_with_builtin(&pastas)),
            "palha",
        ));
    }
    for (lib, feno) in &casos {
        assert_eq!(lib.registry().name(lib.registry().id(feno)), *feno);
        for (ritmo, fumaca, solta) in [
            (None, true, Some(0.0)),
            (None, false, Some(0.0)),
            (None, true, Some(0.90)),
            (None, true, Some(0.83)),
            (None, true, Some(0.75)),
            (Some(0.5), true, Some(0.83)),
            (Some(1.0), true, Some(0.83)),
        ] {
            let regras = trocar(lib.rules().clone(), feno, ritmo, fumaca, solta);
            println!("fardo;{feno};ritmo {ritmo:?};fumaça {fumaca};solta {solta:?}");
            let f = queimar(lib, regras, feno, 60, ritmo.is_none());
            let (v, topo) = (&f.v, f.topo_preso);
            for (nome, campo) in [
                (
                    "acende",
                    (|c: &Coluna| c.acende) as fn(&Coluna) -> Option<f32>,
                ),
                ("solta", |c| c.solta),
                ("cinza", |c| c.cinza),
            ] {
                let l: Vec<String> = (v.iter())
                    .map(|c| campo(c).map_or("-".into(), |s| format!("{s:.1}")))
                    .collect();
                println!("fardo;{feno};{nome};{}", l.join(" "));
            }
            println!(
                "fardo;{feno};topo preso {topo:.2};direita em pé {:?};chama média {:.1}",
                v[0].direita_em_pe,
                media(v, |c| Some(c.cinza? - c.acende?))
            );
        }
    }
}
