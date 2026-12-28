//! Medidas do fogo: tempo do passo e até onde os sólidos sobem, com e sem fumaça. Rode com `--ignored`.

use glam::{Quat, Vec3};
use materials::rules::Action;
use sim_core::{Dim, Motor, ParticleFlags, Phase};
use std::path::{Path, PathBuf};
use std::time::Instant;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

fn ger(id: &str, tipo: &str, params: Value, p: Vec3) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: tipo.into(),
            params,
        },
    )
    .at(p)
}

fn bloco(id: &str, mat: &str, tamanho: Vec3, raio: f64, rigido: bool, p: Vec3) -> SceneEntity {
    let v = Value::map_from([
        ("material", Value::from(mat)),
        ("tamanho", Value::from_serialize(&tamanho).expect("tamanho")),
        ("raio", Value::Float(raio)),
        ("rigido", Value::Bool(rigido)),
        ("umidade", Value::Float(0.05)),
    ]);
    ger(id, "bloco", v, p)
}

fn arvore(id: &str, especie: &str, p: Vec3) -> SceneEntity {
    let v = Value::map_from([
        ("especie", Value::from(especie)),
        ("idade_anos", Value::Float(8.0)),
        ("seed", Value::Int(21)),
        ("espacamento", Value::Float(0.1)),
        ("folhas_por_ponta", Value::Int(1)),
        ("umidade", Value::Float(0.1)),
    ]);
    ger(id, "arvore", v, p)
}

/// Cenas, com o tempo de fogo e a parte de baixo ou da ponta que começa quente.
fn cenas() -> Vec<(&'static str, Vec<SceneEntity>, u32, fn(Vec3) -> bool)> {
    let capim = Vec3::new(15.0, 0.1, 2.4);
    let fardo = Vec3::new(2.41, 0.81, 0.61);
    let grande = Vec3::new(2.01, 1.21, 1.21);
    let parede = Vec3::new(2.0, 1.6, 0.1);
    let mut lenha = Vec::new();
    for k in 0..6 {
        let lado = if k % 2 == 0 { -0.25 } else { 0.25 };
        let (ao_longo, camada) = ((k / 2) % 2 == 0, (k / 2) as f32);
        let p = if ao_longo {
            Vec3::new(0.0, 0.1 + camada * 0.2, lado)
        } else {
            Vec3::new(lado, 0.1 + camada * 0.2, 0.0)
        };
        let mut e = bloco(
            &format!("tora{k}"),
            "madeira",
            Vec3::new(1.0, 0.2, 0.2),
            0.05,
            true,
            p,
        );
        if !ao_longo {
            e.transform.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        }
        lenha.push(e);
    }
    let mata = (0..9)
        .map(|k| {
            let p = Vec3::new((k % 3) as f32 * 3.0, 0.0, (k / 3) as f32 * 3.0);
            arvore(
                &format!("a{k}"),
                ["Carvalho", "Pinheiro", "Betula"][k % 3],
                p,
            )
        })
        .collect();
    vec![
        (
            "capim do vale",
            vec![bloco("c", "grama", capim, 0.05, false, Vec3::Y * 0.05)],
            60,
            |x| x.x < -7.25,
        ),
        (
            "fardo de 12 colunas",
            vec![bloco("f", "grama", fardo, 0.1, true, Vec3::Y * 0.41)],
            60,
            |x| x.x < -1.0,
        ),
        (
            "fardo grande",
            vec![bloco("f", "grama", grande, 0.1, true, Vec3::Y * 0.61)],
            60,
            |x| x.x < -0.8,
        ),
        (
            "parede de madeira",
            vec![bloco("p", "madeira", parede, 0.05, true, Vec3::Y * 0.8)],
            120,
            |x| x.y < 0.3,
        ),
        ("fogueira", lenha, 120, |x| x.y < 0.2),
        (
            "copa de carvalho",
            vec![arvore("a", "Carvalho", Vec3::ZERO)],
            40,
            |x| x.y > 1.0,
        ),
        (
            "copa de pinheiro",
            vec![arvore("a", "Pinheiro", Vec3::ZERO)],
            40,
            |x| x.y > 1.0,
        ),
        ("nove árvores", mata, 20, |x| x.y > 1.0),
    ]
}

/// Pasta de projeto em que a queima não solta fumaça.
fn sem_fumaca() -> PathBuf {
    let raiz = std::env::temp_dir().join(format!("evengia-sem-fumaca-{}", std::process::id()));
    std::fs::create_dir_all(raiz.join("regras")).expect("pasta");
    let mut r = materials::MaterialLibrary::builtin().rules().clone();
    r.rules.retain_mut(|x| {
        let mut queima = false;
        for a in &mut x.then {
            if let Action::Burn { smoke, .. } = a {
                *smoke = None;
                queima = true;
            }
        }
        queima
    });
    let texto =
        ron::ser::to_string_pretty(&r, ron::ser::PrettyConfig::default().struct_names(true))
            .expect("ron");
    std::fs::write(raiz.join("regras/sem.rules.ron"), texto).expect("regras");
    raiz
}

fn medir(
    nome: &str,
    lista: &[SceneEntity],
    segundos: u32,
    quente: fn(Vec3) -> bool,
    raiz: Option<&Path>,
) {
    let mut c: Scene = Scene::new("fogo", Dim::D3);
    c.sim.dt = 1.0 / 60.0;
    c.sim.substeps = 4;
    let terra = Value::map_from([("material", "terra")]);
    c.entidades = vec![ger("chao", "plano", terra, Vec3::ZERO)];
    c.entidades.extend(lista.iter().cloned());
    let o = WorldOptions {
        raiz: raiz.map(Path::to_path_buf),
        ..WorldOptions::default()
    };
    let mut w: World = World::from_scene(c, o).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    for _ in 0..30 {
        w.step();
    }
    let topo = |w: &World| {
        let p = &w.sim.particles;
        p.alive()
            .map(|i| i as usize)
            .filter(|&i| p.phase[i] == Phase::Solid)
            .map(|i| p.pos[i].y + p.radius[i])
            .fold(0f32, f32::max)
    };
    let antes = topo(&w);
    let folha = w.materiais.id("folha");
    let todas = nome.ends_with("inteira");
    let so_folha = nome.starts_with("copa") || nome.starts_with("nove");
    let ids: Vec<u32> = w.sim.particles.alive().collect();
    for i in ids {
        let k = i as usize;
        let p = &w.sim.particles;
        // na copa acende a metade das folhas (a de cima da altura dada), uma sim e uma não
        if quente(p.pos[k]) && (!so_folha || (p.material[k] == folha && (i % 2 == 0 || todas))) {
            w.sim.wake(i);
            w.sim.particles.temperature[k] = 900.0;
        }
    }
    let (mut alto, mut pico, mut tempos) = (0f32, 0, Vec::new());
    for _ in 0..segundos / 5 {
        let t = Instant::now();
        for _ in 0..300 {
            w.step();
            alto = alto.max(topo(&w));
        }
        let p = &w.sim.particles;
        let ardem = (p.alive())
            .filter(|&i| p.flags[i as usize].contains(ParticleFlags::BURNING))
            .count();
        pico = pico.max(ardem);
        tempos.push(format!("{:.2}", t.elapsed().as_secs_f64() * 1000.0 / 300.0));
    }
    println!(
        "fogo;{nome};fumaça {};topo {antes:.2} -> {alto:.2} m;pico {pico} ardendo;ms por passo a cada 5 s;{}",
        !raiz.is_some_and(|r| r.join("regras").exists()),
        tempos.join(" ")
    );
}

/// Pasta de projeto em que a folha recebe o calor da chama pela esfera da partícula e a chama é baixa.
fn folha_pela_esfera() -> PathBuf {
    let raiz = std::env::temp_dir().join(format!("evengia-folha-esfera-{}", std::process::id()));
    std::fs::create_dir_all(raiz.join("materiais")).expect("pasta");
    let lib = materials::MaterialLibrary::builtin();
    let mut d = lib.registry().get(lib.id("folha")).clone();
    d.queima = materials::QueimaDef::default();
    let texto = materials::material_to_ron(&d).expect("ron");
    std::fs::write(raiz.join("materiais/folha.material.ron"), texto).expect("material");
    raiz
}

#[test]
#[ignore = "medida, não aceite"]
fn custo_da_copa_em_chamas() {
    let raiz = folha_pela_esfera();
    for (nome, lista, _, quente) in cenas() {
        if nome.starts_with("copa") {
            // na inteira ardem as mesmas folhas nos dois lados: a diferença é só a da conta
            let inteira = format!("{nome}, inteira");
            for r in [Some(raiz.as_path()), None, Some(raiz.as_path()), None] {
                println!("folha pela esfera: {}", r.is_some());
                medir(nome, &lista, 40, quente, r);
                medir(&inteira, &lista, 40, |_| true, r);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&raiz);
}

#[test]
#[ignore = "medida, não aceite"]
fn topo_e_custo_com_e_sem_fumaca() {
    let raiz = sem_fumaca();
    for (nome, lista, segundos, quente) in cenas() {
        for r in [None, Some(raiz.as_path()), None] {
            medir(nome, &lista, segundos, quente, r);
        }
    }
    let _ = std::fs::remove_dir_all(&raiz);
}
