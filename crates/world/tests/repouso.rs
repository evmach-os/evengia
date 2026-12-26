//! Planta que ninguém toca repousa fora do solver, acorda inteira ao toque e balança só no desenho.

use glam::Vec3;
use sim_core::{Dim, Motor, ParticleFlags};
use std::collections::BTreeMap;
use world::ext::repouso::RepousoExtension;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

const DT: f32 = 1.0 / 60.0;

fn mundo(vento: f32) -> World {
    mundo_com(vento, 2)
}

fn mundo_com(vento: f32, folhas_por_ponta: i64) -> World {
    let mapa = |v: &[(&str, Value)]| {
        Value::Map(
            v.iter()
                .map(|(k, x)| (k.to_string(), x.clone()))
                .collect::<BTreeMap<_, _>>(),
        )
    };
    let ger = |id: &str, tipo: &str, p: Value| {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params: p,
            },
        )
    };
    let mut c: Scene = Scene::new("repouso", Dim::D3);
    c.sim.dt = DT;
    c.sim.substeps = 4;
    c.ambiente.vento.direcao = Vec3::X;
    c.ambiente.vento.velocidade = vento;
    c.ambiente.vento.rajada = 0.0;
    c.entidades = vec![
        ger("chao", "plano", mapa(&[("material", "terra".into())])),
        ger(
            "arvore",
            "arvore",
            mapa(&[
                ("especie", "Carvalho".into()),
                ("idade_anos", Value::Float(5.0)),
                ("seed", Value::Int(21)),
                ("folhas", Value::Bool(true)),
                ("folhas_por_ponta", Value::Int(folhas_por_ponta)),
                ("umidade", Value::Float(0.6)),
            ]),
        ),
    ];
    let mut w = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn livres_e_dormindo(w: &World) -> (usize, usize) {
    let p = &w.sim.particles;
    let ids: Vec<u32> = w.entities["arvore"]
        .particulas
        .iter()
        .copied()
        .filter(|&i| p.is_alive(i) && p.inv_mass[i as usize] > 0.0)
        .collect();
    let d = ids
        .iter()
        .filter(|&&i| p.flags[i as usize].contains(ParticleFlags::SLEEPING))
        .count();
    (ids.len(), d)
}

fn peso(w: &World) -> f32 {
    w.extension::<RepousoExtension>()
        .and_then(|r| r.balanco("arvore", w.sim.time))
        .map_or(-1.0, |b| b.peso)
}

fn rodar(w: &mut World, s: f32) {
    for _ in 0..(s / DT) as u32 {
        w.step();
    }
}

#[test]
fn ao_vento_repousa_e_ao_toque_acorda_na_mesma_pose() {
    let mut w = mundo(3.0);
    rodar(&mut w, 8.0);
    let (n, d) = livres_e_dormindo(&w);
    assert!(n > 200);
    assert_eq!(n, d, "a árvore inteira repousa com vento de 3 m/s");
    let r = w.extension::<RepousoExtension>().expect("repouso");
    let como: Vec<_> = r.situacao().collect();
    assert_eq!(peso(&w), 1.0, "{como:?}");
    // uma pancada num galho
    let antes = w.sim.particles.pos.clone();
    let ids = w.entities["arvore"].particulas.clone();
    let alvo = *ids
        .iter()
        .max_by(|a, b| antes[**a as usize].y.total_cmp(&antes[**b as usize].y))
        .expect("partícula");
    w.sim.wake(alvo);
    w.sim.particles.vel[alvo as usize] = Vec3::new(4.0, 0.0, 0.0);
    w.step();
    assert_eq!(livres_e_dormindo(&w).1, 0, "acorda inteira no mesmo passo");
    let salto = ids
        .iter()
        .filter(|&&i| i != alvo)
        .map(|&i| w.sim.particles.pos[i as usize].distance(antes[i as usize]))
        .fold(0.0f32, f32::max);
    assert!(salto < 0.05, "ninguém salta ao acordar ({salto} m)");
    // o balanço desenhado some aos poucos, por cima da pose viva
    assert!(peso(&w) > 0.8, "{}", peso(&w));
    rodar(&mut w, 0.4);
    assert_eq!(peso(&w), 0.0);
    rodar(&mut w, 12.0);
    let (n, d) = livres_e_dormindo(&w);
    assert_eq!(n, d, "volta a repousar");
}

#[test]
fn vento_forte_e_fogo_tiram_do_repouso() {
    let mut w = mundo(1.0);
    rodar(&mut w, 8.0);
    let (n, d) = livres_e_dormindo(&w);
    assert_eq!(n, d);
    // fogo a meio metro, sem encostar
    let p = w.entities["arvore"].transform.translation + Vec3::new(1.0, 0.3, 0.0);
    let madeira = w.materiais.id("madeira");
    let i = w.sim.spawn_particle(sim_core::ParticleDesc {
        pos: p,
        radius: 0.05,
        material: madeira,
        temperature: 700.0,
        fuel: 0.5,
        flags: ParticleFlags::BURNING,
        ..Default::default()
    });
    rodar(&mut w, 0.3);
    assert!(w.sim.particles.is_alive(i));
    assert_eq!(livres_e_dormindo(&w).1, 0, "o fogo perto acorda");
    let mut w = mundo(14.0);
    rodar(&mut w, 8.0);
    assert!(livres_e_dormindo(&w).1 < n / 2, "ventania se simula");
}

#[test]
fn save_no_meio_do_repouso_continua_igual() {
    let mut w = mundo(3.0);
    rodar(&mut w, 8.0);
    let s = w.snapshot("meio").expect("snapshot");
    let mut b = mundo(3.0);
    b.restore(&s).expect("restaurar");
    b.sim.definir_motor(Motor::Cpu);
    assert_eq!(peso(&w), peso(&b));
    rodar(&mut w, 1.0);
    rodar(&mut b, 1.0);
    assert_eq!(w.state_hash(), b.state_hash());
    assert_eq!(livres_e_dormindo(&w), livres_e_dormindo(&b));
}

/// Solta do resto as partículas de `quais` e as põe no chão.
fn derrubar(w: &mut World, quais: &[u32]) {
    for d in &mut w.sim.constraints.distance {
        d.broken |= quais.contains(&d.a) || quais.contains(&d.b);
    }
    for g in &mut w.sim.constraints.shape {
        if g.particles.iter().any(|i| quais.contains(i)) {
            g.stiffness = 0.0;
        }
    }
    for &i in quais {
        w.sim.wake(i);
        w.sim.particles.pos[i as usize].y = 0.05;
        w.sim.particles.prev[i as usize].y = 0.05;
    }
}

#[test]
fn sem_metade_das_folhas_ainda_balanca_e_derrubada_nao() {
    let mut w = mundo_com(1.0, 16);
    rodar(&mut w, 1.0);
    let folha = w.materiais.id("folha");
    let ids = w.entities["arvore"].particulas.clone();
    let p = &w.sim.particles;
    let livre = |i: &u32| p.is_alive(*i) && p.inv_mass[*i as usize] > 0.0;
    let (folhas, madeira): (Vec<u32>, Vec<u32>) =
        (ids.iter().copied().filter(livre)).partition(|&i| p.material[i as usize] == folha);
    assert!(folhas.len() > 50 && madeira.len() > 50);
    let metade: Vec<u32> = folhas.iter().copied().step_by(2).collect();
    derrubar(&mut w, &metade);
    rodar(&mut w, 10.0);
    assert_eq!(peso(&w), 1.0, "sem metade das folhas");
    derrubar(&mut w, &madeira);
    rodar(&mut w, 8.0);
    assert_eq!(peso(&w), 0.0, "no chão");
}

/// A árvore de cenário tem a forma da `arvore`, sem partículas: só o tronco parado.
#[test]
fn arvore_de_cenario_so_tem_o_tronco() {
    use world::quadro::{ForaDoSim, Publicador, RitmoQuadro};
    let mut c: Scene = Scene::new("cenario", Dim::D3);
    let arvore = |id: &str, x: f32, colisor: bool| {
        let params = [
            ("especie", "Carvalho".into()),
            ("idade_anos", Value::Float(8.0)),
            ("colisor", Value::Bool(colisor)),
        ];
        let mut e = SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: "arvore_cenario".into(),
                params: Value::Map(
                    (params.into_iter())
                        .map(|(k, v)| (k.to_string(), v))
                        .collect(),
                ),
            },
        );
        e.transform.translation = Vec3::new(x, 0.0, 0.0);
        e
    };
    c.entidades = vec![arvore("com", 0.0, true), arvore("sem", 20.0, false)];
    let mut w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w.step_n(3);
    let conferir = |w: &World| {
        assert_eq!(w.sim.particles.len(), 0);
        assert_eq!(w.sim.colliders.len(), 1);
        let bate = |de: Vec3| w.sim.raycast(de, Vec3::X, 8.0).is_some();
        // o tronco segura câmera e bala; galho e copa, não
        assert!(bate(Vec3::new(-4.0, 1.0, 0.0)));
        assert!(!bate(Vec3::new(-4.0, 1.0, 1.0)));
        assert!(!bate(Vec3::new(-4.0, 4.5, 0.6)));
        assert!(!bate(Vec3::new(16.0, 1.0, 0.0)), "colisor desligado");
        let mut p = Publicador::default();
        p.publicar(w, RitmoQuadro::default(), None);
        let q = p.vitrine().par().atual;
        for id in ["com", "sem"] {
            assert_eq!(q.fora.get(id), Some(&ForaDoSim::Cenario), "{id}");
        }
    };
    conferir(&w);
    let bytes = (w.snapshot("cenario").and_then(|s| s.to_bytes())).expect("save");
    let s = world::Snapshot::from_bytes(&bytes).expect("save");
    conferir(&World::from_snapshot(&s, WorldOptions::default()).expect("reabrir"));
}
