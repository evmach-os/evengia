//! Níveis de detalhe com trabalho em tarefas: mesmo mundo com threads diferentes, e snapshot no
//! meio de leituras e gerações.

mod comum;

use comum::{Pasta, bloco, mundo};
use glam::Vec3;
use sim_core::{Aabb, Dim, Motor};
use world::{Scene, World, WorldOptions};

/// Blocos espalhados num corredor de 200 m, com regiões pequenas: o foco que anda provoca subidas,
/// descidas, disco e construção.
fn corredor() -> Scene {
    let mut c = comum::cena();
    c.nome = "corredor".into();
    c.dim = Dim::D3;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-10.0, -1.0, -10.0),
        Vec3::new(210.0, 12.0, 10.0),
    ));
    for k in 0..12 {
        c.entidades
            .push(bloco(&format!("b{k:02}"), "terra", 0.8).at(Vec3::new(
                16.0 * k as f32,
                1.0,
                0.0,
            )));
    }
    c
}

fn opcoes(pasta: Option<&Pasta>) -> WorldOptions {
    let mut o = WorldOptions::default();
    o.lod.pasta_regioes = pasta.map(|p| p.caminho().to_path_buf());
    o.lod.decidir_a_cada = 3;
    o.lod.politica.active_radius = 12.0;
    o.lod.politica.reduced_radius = 30.0;
    o.lod.politica.load_radius = 45.0;
    o.lod.politica.unload_radius = 60.0;
    o
}

fn montar(pasta: Option<&Pasta>) -> World {
    let mut w = World::from_scene(corredor(), opcoes(pasta)).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

/// O foco vai até o fim do corredor e volta.
fn andar(w: &mut World, passos: std::ops::Range<u64>) -> Vec<u64> {
    passos
        .map(|p| {
            let x = if p < 100 { 2 * p } else { 400 - 2 * p.min(200) } as f32;
            w.lod_set_focus("teste", Vec3::new(x, 1.0, 0.0));
            w.step();
            w.state_hash()
        })
        .collect()
}

#[test]
fn numero_de_threads_e_disco_nao_mudam_o_mundo() {
    let correr = |threads: usize, pasta: Option<&Pasta>| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool")
            .install(|| andar(&mut montar(pasta), 0..200))
    };
    let pasta = Pasta::nova("niveis");
    let um = correr(1, None);
    assert_eq!(um, correr(6, None));
    assert_eq!(um, correr(3, Some(&pasta)));
}

#[test]
fn tarefas_lentas_nao_mudam_o_mundo() {
    let rapido = andar(&mut montar(None), 0..120);
    // as threads de tarefas ocupadas: quem precisa do resultado calcula ou espera
    let ocupadas: Vec<_> = (0..40)
        .map(|_| world::Tarefa::nova(|| std::thread::sleep(std::time::Duration::from_millis(50))))
        .collect();
    let lento = andar(&mut montar(None), 0..120);
    assert_eq!(rapido, lento);
    drop(ocupadas);
}

#[test]
fn snapshot_no_meio_de_tarefas_continua_igual() {
    let mut w = montar(None);
    andar(&mut w, 0..70);
    for corte in 70..90 {
        let s = w.snapshot("corte").expect("snapshot");
        let mut outro = montar(None);
        outro.restore(&s).expect("restaurar");
        assert_eq!(outro.state_hash(), w.state_hash(), "passo {corte}");
        let a = andar(&mut outro, corte..corte + 12);
        let b = andar(&mut w, corte..corte + 1);
        assert_eq!(a[0], b[0], "passo {corte}");
    }
}

#[test]
fn camera_parada_ou_andando_nao_acorda_quem_dorme() {
    let assentar = || {
        let mut w = mundo(comum::cena());
        w.lod_set_focus("camera", Vec3::new(0.0, 2.0, 0.0));
        let mut curva = Vec::new();
        for k in 0..900 {
            w.step();
            if k % 100 == 99 {
                curva.push(w.sim.total_dormindo());
            }
        }
        println!(
            "dormindo a cada 100 passos, de {}: {curva:?}",
            w.sim.particles.alive_count()
        );
        w
    };
    // um gêmeo com a câmera parada: grão ainda se ajeitando acorda sozinho nos dois
    let (mut w, mut gemeo) = (assentar(), assentar());
    assert!(w.sim.total_dormindo() > 0, "o monte assentou e dorme");
    for k in 0..30 {
        // foco dentro da mesma região: nenhum nível troca
        w.lod_set_focus("camera", Vec3::new(0.05 * k as f32, 2.0, 0.0));
        w.step();
        gemeo.step();
        assert_eq!(w.sim.total_dormindo(), gemeo.sim.total_dormindo());
        assert_eq!(w.sim.particles.pos, gemeo.sim.particles.pos);
    }
    let dormindo = w.sim.total_dormindo();
    // mexer numa entidade acorda
    let mut t = w.entity("monte").expect("monte").transform;
    t.translation.y += 0.5;
    w.move_entity("monte", t).expect("mover");
    w.step();
    assert!(w.sim.total_dormindo() < dormindo);
}
