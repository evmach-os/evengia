//! Corpos grandes entram no `Sim` em fatias: inertes até a última, inteiros depois dela.

mod comum;

use comum::cena;
use glam::Vec3;
use sim_core::{BodyId, Motor, ParticleFlags};
use world::{EntityKind, Scene, SceneEntity, SceneOp, SnapshotHeader, Value, World, WorldOptions};

const TETO: usize = 400;

/// Rocha de alguns milhares de partículas.
fn rocha() -> SceneEntity {
    SceneEntity::new(
        "rocha",
        EntityKind::Sdf {
            forma: Value::map_from([
                ("tipo", Value::from("caixa")),
                ("meia", Value::Vec3(Vec3::new(1.0, 1.0, 1.0))),
                ("rigido", Value::from(true)),
                ("raio_particula", Value::from(0.06)),
            ]),
            material: "pedra".into(),
        },
    )
    .at(Vec3::new(0.0, 1.0, 0.0))
}

fn mundo(teto: usize, extra: Option<SceneEntity>) -> World {
    let mut c: Scene = cena();
    c.entidades.retain(|e| e.id != "monte");
    c.entidades.extend(extra);
    let mut o = WorldOptions::default();
    o.lod.teto_entrada = teto as u32;
    let mut w = World::from_scene(c, o).expect("mundo");
    w.sim.definir_motor(Motor::Cpu);
    w
}

fn por(w: &mut World) {
    w.apply_scene_op(&SceneOp::AdicionarEntidade {
        entidade: rocha(),
        indice: None,
    })
    .expect("operação");
}

fn inertes(w: &World) -> usize {
    let p = &w.sim.particles;
    p.alive()
        .filter(|&i| p.flags[i as usize].contains(ParticleFlags::NO_COLLIDE))
        .count()
}

#[test]
fn respeita_o_teto_e_acorda_inteira() {
    let mut inteira = mundo(0, None);
    por(&mut inteira);
    let total = inteira.entity("rocha").expect("rocha").particulas.len();
    let ligacoes = inteira.sim.constraints.count();
    assert!(total > 3 * TETO && ligacoes > 0);

    let mut w = mundo(TETO, None);
    por(&mut w);
    assert_eq!(w.sim.particles.alive_count(), 0, "nada entra fora do passo");
    let mut passos = 0;
    let mut antes = 0;
    while w.entradas_pendentes() > 0 {
        w.step();
        passos += 1;
        let agora = w.sim.particles.alive_count();
        assert!(agora - antes <= TETO, "passo {passos}: {antes} → {agora}");
        antes = agora;
        if w.entradas_pendentes() > 0 {
            assert_eq!(inertes(&w), agora);
            assert_eq!(w.sim.constraints.count(), 0, "ligações só no fim");
            assert!(w.entity("rocha").expect("rocha").particulas.is_empty());
        }
    }
    assert_eq!(passos, total.div_ceil(TETO));
    assert_eq!(inertes(&w), 0);
    assert_eq!(w.entity("rocha").expect("rocha").particulas.len(), total);
    assert_eq!(w.sim.constraints.count(), ligacoes);
    assert!(
        w.sim.colliders.len() <= 1,
        "sem colisor provisório sobrando"
    );
}

#[test]
fn snapshot_no_meio_da_entrada_continua_igual() {
    let mut w = mundo(TETO, None);
    por(&mut w);
    w.step();
    w.step();
    assert!(w.entradas_pendentes() > 0);
    let s = w.snapshot("meio").expect("snapshot");
    let mut outro = mundo(TETO, None);
    outro.restore(&s).expect("restaurar");
    for _ in 0..30 {
        assert_eq!(outro.state_hash(), w.state_hash());
        outro.step();
        w.step();
    }
    assert_eq!(w.entradas_pendentes(), 0);
}

#[test]
fn quem_esta_em_cima_nao_cai() {
    // um jogador em cima de onde a rocha entra: colisores provisórios desde o primeiro passo
    let mut jogador = SceneEntity::new(
        "heroi",
        EntityKind::Marcador {
            tipo: "spawn".into(),
            props: Default::default(),
        },
    )
    .at(Vec3::new(0.0, 2.6, 0.0));
    jogador.tags.push("jogador".into());
    let mut w = mundo(TETO, Some(jogador));
    por(&mut w);
    let topo = |w: &World| {
        w.sim
            .raycast_ignoring(Vec3::new(0.3, 5.0, 0.3), -Vec3::Y, 10.0, BodyId::NONE)
            .map_or(0.0, |h| h.point.y)
    };
    let mut passos = 0;
    while w.entradas_pendentes() > 0 {
        w.step();
        passos += 1;
        assert!(topo(&w) > 1.7, "passo {passos}: topo em {}", topo(&w));
    }
    assert!(passos > 2);
    assert!(topo(&w) > 1.7);
}

#[test]
fn remover_e_mover_no_meio() {
    let mut w = mundo(TETO, None);
    por(&mut w);
    w.step();
    let mut t = w.entity("rocha").expect("rocha").transform;
    t.translation.x = 4.0;
    w.move_entity("rocha", t).expect("mover");
    assert_eq!(w.entradas_pendentes(), 0, "mover termina a entrada");
    let dela = w.entity("rocha").expect("rocha").particulas.len();
    assert_eq!(w.sim.particles.alive_count(), dela, "nenhuma sobra inerte");
    assert!(w.entity_position("rocha").expect("posição").x > 3.5);
    let tirar = SceneOp::RemoverEntidade { id: "rocha".into() };
    w.apply_scene_op(&tirar).expect("remover");
    por(&mut w);
    w.step();
    assert!(w.entradas_pendentes() > 0);
    w.apply_scene_op(&tirar).expect("remover");
    assert_eq!(w.entradas_pendentes(), 0);
    assert_eq!(w.sim.particles.alive_count(), 0);
}

#[test]
fn salvo_de_outra_versao_avisa_e_nao_e_apagado() {
    let p = comum::Pasta::nova("salvo-antigo");
    let w = mundo(TETO, None);
    let mut s = w.snapshot("jogo").expect("snapshot");
    s.cabecalho.versao_sim = 1;
    let arquivo = p.caminho().join("jogo.evsnap");
    std::fs::write(&arquivo, s.to_bytes().expect("bytes")).expect("gravar");
    let antigo = std::fs::read(&arquivo).expect("ler");
    let erro = world::Snapshot::load(&arquivo).expect_err("incompatível");
    assert!(erro.to_string().contains("incompatível"), "{erro}");
    assert_eq!(std::fs::read(&arquivo).expect("ler"), antigo);
    let (v, c): (u32, SnapshotHeader) = world::Snapshot::load_header(&arquivo).expect("cabeçalho");
    assert!(world::Snapshot::incompatibilidade(v, &c).is_some());
    // salvar com o mesmo nome guarda o antigo ao lado
    w.snapshot("jogo")
        .expect("snapshot")
        .save(&arquivo)
        .expect("salvar");
    assert!(world::Snapshot::load(&arquivo).is_ok());
    let guardado = p.caminho().join("jogo.evsnap.sim1-0.antigo");
    assert_eq!(std::fs::read(guardado).expect("guardado"), antigo);
}
