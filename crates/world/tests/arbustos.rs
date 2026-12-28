//! O arbusto de partículas: cede a quem passa e volta, aguenta ventania, perde só o caule cortado, queima,
//! molha e dorme.

use generators::{TreeParams, TreeSpecies, generate_tree};
use glam::{Vec2, Vec3};
use sim_core::{Aabb, Dim, Motor, ParticleFlags};
use world::ext::rigidos::comando_velocidade;
use world::{EntityKind, Scene, SceneEntity, SourceDef, Value, World, WorldOptions};

const DT: f32 = 1.0 / 60.0;

/// Junta o que falhou em cada espécie, para uma não esconder as outras.
#[derive(Default)]
struct Falhas(Vec<String>);

impl Falhas {
    fn exigir(&mut self, certo: bool, o_que: String) {
        if !certo {
            self.0.push(o_que);
        }
    }
}

impl Drop for Falhas {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert!(self.0.is_empty(), "{}", self.0.join("; "));
        }
    }
}

/// Uma espécie de cada tamanho. `EVENGIA_ARBUSTOS` troca por outras, com vírgulas: as dez levam muitos minutos.
fn especies() -> Vec<TreeSpecies> {
    let Ok(quais) = std::env::var("EVENGIA_ARBUSTOS") else {
        return vec![
            TreeSpecies::Samambaia,
            TreeSpecies::Azaleia,
            TreeSpecies::Aveleira,
        ];
    };
    (quais.split(','))
        .map(|n| ron::from_str(n).expect("espécie"))
        .collect()
}

fn params(especie: TreeSpecies) -> TreeParams {
    TreeParams {
        especie,
        seed: 12,
        ..TreeParams::default()
    }
}

/// Cena com o arbusto na origem (nenhum = só o chão).
fn cena(especie: Option<TreeSpecies>, umidade: f64, vento: f32) -> Scene {
    let ger = |id: &str, tipo: &str, params: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    };
    let mut c: Scene = Scene::new("arbusto", Dim::D3);
    c.sim.dt = DT;
    c.sim.substeps = 4;
    c.ambiente.vento.direcao = Vec3::X;
    c.ambiente.vento.velocidade = vento;
    c.ambiente.vento.rajada = 0.0;
    c.entidades = vec![ger(
        "chao",
        "plano",
        Value::map_from([("material", "terra")]),
    )];
    if let Some(e) = especie {
        let mut v = Value::from_serialize(&params(e)).expect("parâmetros");
        if let Value::Map(m) = &mut v {
            m.insert("umidade".into(), Value::Float(umidade));
        }
        c.entidades.push(ger("arbusto", "arvore", v));
    }
    c
}

fn abrir(c: Scene) -> World {
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn rodar(w: &mut World, s: f32) {
    for _ in 0..(s / DT) as u32 {
        w.step();
    }
}

fn ids(w: &World) -> Vec<usize> {
    let v = &w.entities["arbusto"].particulas;
    v.iter().map(|&i| i as usize).collect()
}

fn onde(w: &World) -> Vec<Vec3> {
    ids(w).iter().map(|&i| w.sim.particles.pos[i]).collect()
}

/// Parte das partículas a mais de `longe` m de onde estavam; a que sumiu conta.
fn fora(w: &World, antes: &[Vec3], longe: f32) -> f32 {
    let p = &w.sim.particles;
    let n = (ids(w).iter().zip(antes))
        .filter(|(i, x)| !p.is_alive(**i as u32) || p.pos[**i].distance(**x) > longe)
        .count();
    n as f32 / antes.len() as f32
}

#[test]
fn quem_passa_por_dentro_dobra_e_ele_volta() {
    let mut falhas = Falhas::default();
    for e in especies() {
        let mut c = cena(Some(e), 0.6, 0.0);
        let mut gente = SceneEntity::new(
            "gente",
            EntityKind::Modelo(Box::new(world::scene::ModeloDef {
                caminho: "forma:caixa".into(),
                personagem: Some(world::scene::PersonagemDef::default()),
                ..Default::default()
            })),
        );
        gente.transform.translation = Vec3::new(-3.0, 0.0, 0.1);
        c.entidades.push(gente);
        let mut w = abrir(c);
        rodar(&mut w, 6.0);
        let antes = onde(&w);
        let mut maior = 0.0f32;
        for _ in 0..(8.0 / DT) as u32 {
            w.apply_input(&comando_velocidade("gente", Vec3::X * 1.5))
                .expect("andar");
            w.step();
            for (a, b) in onde(&w).iter().zip(&antes) {
                maior = maior.max(a.distance(*b));
            }
        }
        let x = w.entities["gente"].transform.translation.x;
        w.apply_input(&comando_velocidade("gente", Vec3::ZERO))
            .expect("andar");
        rodar(&mut w, 5.0);
        let f = fora(&w, &antes, 0.08);
        println!("RESUMO;passar;{e:?};gente em x {x:.2};cedeu {maior:.2} m;fora do lugar {f:.3}");
        falhas.exigir(x > 1.5, format!("{e:?} segurou quem passa em x = {x}"));
        falhas.exigir(maior > 0.1, format!("{e:?} não cedeu: {maior}"));
        falhas.exigir(f < 0.1, format!("{e:?} não voltou: {f}"));
    }
}

#[test]
fn ventania_de_trinta_segundos_nao_arranca_nada() {
    let mut falhas = Falhas::default();
    for e in especies() {
        let mut w = abrir(cena(Some(e), 0.6, 14.0));
        let antes = onde(&w);
        rodar(&mut w, 30.0);
        let f = fora(&w, &antes, 0.4);
        println!(
            "RESUMO;ventania;{e:?};{} partículas;longe {f:.4}",
            antes.len()
        );
        falhas.exigir(f == 0.0, format!("{e:?} perdeu {f}"));
    }
}

#[test]
fn caule_cortado_cai_e_os_outros_ficam() {
    for e in especies() {
        let mut w = abrir(cena(Some(e), 0.6, 0.0));
        rodar(&mut w, 1.0);
        let antes = onde(&w);
        let t = generate_tree(&params(e)).expect("arbusto");
        assert_eq!(t.asset.particles.len(), antes.len());
        // o caule de cada partícula: o do trecho mais perto
        let caule: Vec<u32> = (t.asset.particles.iter())
            .map(|p| {
                let d = |s: &generators::TreeSegment| {
                    let ab = s.b - s.a;
                    let k = (p.pos - s.a).dot(ab) / ab.length_squared().max(1e-9);
                    p.pos.distance(s.a + ab * k.clamp(0.0, 1.0))
                };
                (t.skeleton.segments.iter())
                    .min_by(|a, b| d(a).total_cmp(&d(b)))
                    .expect("trecho")
                    .limb
            })
            .collect();
        // o caule que chega mais longe do meio
        let alvo = (0..antes.len())
            .max_by(|&a, &b| {
                let r = |i: usize| Vec2::new(antes[i].x, antes[i].z).length();
                r(a).total_cmp(&r(b))
            })
            .map(|i| caule[i])
            .expect("caule");
        let corte = 0.12 * t.skeleton.target_height;
        let de: std::collections::BTreeMap<u32, usize> = (ids(&w).iter().enumerate())
            .map(|(k, &i)| (i as u32, k))
            .collect();
        let solto = |i: u32| {
            de.get(&i)
                .is_some_and(|&k| caule[k] == alvo && antes[k].y > corte)
        };
        let ks: Vec<usize> = (w.sim.constraints.distance.iter().enumerate())
            .filter(|(_, d)| solto(d.a) != solto(d.b))
            .map(|(k, _)| k)
            .collect();
        assert!(w.sim.break_distances(&ks) > 0);
        rodar(&mut w, 4.0);
        let agora = onde(&w);
        let parte = |cortado: bool, longe: f32| {
            let v: Vec<usize> = (0..antes.len())
                .filter(|&k| (caule[k] == alvo && antes[k].y > corte) == cortado)
                .collect();
            let n = (v.iter())
                .filter(|&&k| agora[k].distance(antes[k]) > longe)
                .count();
            (n as f32 / v.len() as f32, v.len())
        };
        let ((caiu, n), (saiu, m)) = (parte(true, 0.06), parte(false, 0.1));
        println!(
            "RESUMO;corte;{e:?};do caule {n} caíram {caiu:.2};dos outros {m} saíram {saiu:.3}"
        );
        assert!(caiu > 0.7, "{e:?}: o caule cortado não caiu ({caiu})");
        assert!(saiu < 0.05, "{e:?}: os outros caíram ({saiu})");
    }
}

/// O fogo pega e alastra. Que ele se apaga sozinho, quem confere é `o_fogo_da_copa_acaba`.
#[test]
fn copa_seca_pega_fogo_e_alastra() {
    fogo(&[TreeSpecies::Samambaia], 10, false);
}

/// `EVENGIA_ARBUSTOS=Hibisco cargo test -p world --test arbustos o_fogo_da_copa -- --ignored --nocapture`
#[test]
#[ignore = "passa de dois minutos por espécie: cada passo com a copa em chamas leva dezenas de ms; comando acima"]
fn o_fogo_da_copa_acaba() {
    fogo(&especies(), 120, true);
}

/// Acende o meio da copa seca e espera até `limite_s`, ou até apagar.
fn fogo(quais: &[TreeSpecies], limite_s: u32, apaga: bool) {
    for &e in quais {
        let mut w = abrir(cena(Some(e), 0.1, 0.0));
        rodar(&mut w, 0.5);
        let folha = w.materiais.id("folha");
        let p = &w.sim.particles;
        let folhas: Vec<usize> = (ids(&w).into_iter())
            .filter(|&i| p.material[i] == folha)
            .collect();
        let meio = folhas.iter().map(|&i| p.pos[i]).sum::<Vec3>() / folhas.len() as f32;
        let mut perto = folhas.clone();
        perto.sort_by(|&a, &b| (p.pos[a].distance(meio)).total_cmp(&p.pos[b].distance(meio)));
        perto.truncate(folhas.len().div_ceil(6));
        let mut ardeu = vec![false; p.pos.len()];
        let mut tempos: Vec<f64> = Vec::new();
        let mut fim = limite_s;
        for passo in 0..limite_s * 60 {
            if passo < 120 {
                for &i in &perto {
                    if w.sim.particles.material[i] == folha {
                        w.sim.wake(i as u32);
                        w.sim.particles.temperature[i] = 900.0;
                    }
                }
            }
            let t = std::time::Instant::now();
            w.step();
            tempos.push(t.elapsed().as_secs_f64() * 1000.0);
            let mut acesas = 0;
            for &i in &folhas {
                let acesa = w.sim.particles.flags[i].contains(ParticleFlags::BURNING);
                ardeu[i] |= acesa;
                acesas += usize::from(acesa && w.sim.particles.is_alive(i as u32));
            }
            // a copa apagou: o que falta do prazo não muda mais nada
            if passo > 240 && acesas == 0 {
                fim = passo / 60;
                break;
            }
        }
        tempos.sort_by(f64::total_cmp);
        let n = folhas.iter().filter(|&&i| ardeu[i]).count() as f32 / folhas.len() as f32;
        let p = &w.sim.particles;
        let ainda = (folhas.iter())
            .filter(|&&i| p.is_alive(i as u32) && p.flags[i].contains(ParticleFlags::BURNING))
            .count();
        println!(
            "RESUMO;fogo;{e:?};{} folhas;arderam {n:.2};acesas aos {fim} s {ainda};passo {:.1} ms, um em cem acima de {:.1} ms",
            folhas.len(),
            tempos[tempos.len() / 2],
            tempos[tempos.len() * 99 / 100]
        );
        assert!(n > 0.6, "{e:?}: só {n} da copa ardeu");
        assert!(
            !apaga || ainda * 20 < folhas.len(),
            "{e:?}: {ainda} folhas ainda acesas"
        );
    }
}

#[test]
fn chuva_molha_a_folha() {
    for e in especies() {
        let mut c = cena(Some(e), 0.1, 0.0);
        c.sim.bounds = Some(Aabb::new(
            Vec3::new(-6.0, -1.0, -6.0),
            Vec3::new(6.0, 14.0, 6.0),
        ));
        c.ambiente.grade_clima.max_agua_viva = 3000;
        c.entidades.push(SceneEntity::new(
            "nuvem",
            EntityKind::Fonte(SourceDef::Nuvem {
                umidade: 1.0,
                altitude: 7.0,
                area: Vec2::splat(4.0),
                taxa: 600.0,
                deriva: false,
            }),
        ));
        let mut w = abrir(c);
        let folha = w.materiais.id("folha");
        let media = |w: &World| {
            let p = &w.sim.particles;
            let v: Vec<f32> = (ids(w).into_iter())
                .filter(|&i| p.material[i] == folha)
                .map(|i| p.moisture[i])
                .collect();
            v.iter().sum::<f32>() / v.len() as f32
        };
        let antes = media(&w);
        rodar(&mut w, 40.0);
        let depois = media(&w);
        println!("RESUMO;chuva;{e:?};{antes:.3} -> {depois:.3}");
        assert!(depois > antes + 0.05, "{e:?} não molhou");
    }
}

/// Dormindo, nenhuma partícula é simulada. O que sobra no passo é a conferência de cada uma, a mesma do carvalho.
#[test]
fn parado_dorme_inteiro() {
    let passo = |w: &mut World| {
        // o menor de vários blocos: a máquina tem outros programas abertos
        (0..12)
            .map(|_| {
                let t = std::time::Instant::now();
                w.step_n(20);
                t.elapsed().as_secs_f64() * 1e6 / 20.0
            })
            .fold(f64::INFINITY, f64::min)
    };
    let mut vazia = abrir(cena(None, 0.0, 3.0));
    rodar(&mut vazia, 1.0);
    let sem = passo(&mut vazia);
    // o carvalho, para comparar
    for e in especies().into_iter().chain([TreeSpecies::Carvalho]) {
        let mut c = cena(Some(e), 0.0, 3.0);
        if e == TreeSpecies::Carvalho
            && let EntityKind::Gerador {
                params: Value::Map(m),
                ..
            } = &mut c.entidades[1].kind
        {
            m.insert("idade_anos".into(), Value::Float(8.0));
        }
        let mut w = abrir(c);
        let t = std::time::Instant::now();
        w.step_n(60);
        let acordado = t.elapsed().as_secs_f64() * 1e6 / 60.0;
        rodar(&mut w, 10.0);
        let p = &w.sim.particles;
        let vivas: Vec<usize> = (ids(&w).into_iter())
            .filter(|&i| p.inv_mass[i] > 0.0)
            .collect();
        let dormem = (vivas.iter())
            .filter(|&&i| p.flags[i].contains(ParticleFlags::SLEEPING))
            .count();
        assert_eq!(dormem, vivas.len(), "{e:?}: nem tudo dorme");
        let dorme = passo(&mut w);
        println!(
            "RESUMO;passo;{e:?};{dormem} partículas;acordado {acordado:.0} us;dormindo {dorme:.0} us;sem ele {sem:.0} us"
        );
    }
}
