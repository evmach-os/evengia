//! Captura no passo, término fora dele, voltar no tempo e replay.

mod comum;

use comum::{bloco, cena, mundo};
use glam::Vec3;
use world::{
    InputEvent, Replay, ReplayPlayer, ReplayRecorder, RewindBuffer, SceneOp, Snapshot, Value,
};

#[test]
fn captura_terminada_depois_vale_o_instante_da_captura() {
    let mut w = mundo(cena());
    for _ in 0..10 {
        w.step();
    }
    let hash = w.state_hash();
    let c = w.capturar("x");
    let direto = w
        .snapshot("x")
        .expect("snapshot")
        .to_bytes()
        .expect("bytes");
    for _ in 0..10 {
        w.step();
    }
    let s = std::thread::spawn(move || c.finalizar())
        .join()
        .expect("thread")
        .expect("finalizar");
    assert_eq!(s.cabecalho.hash_estado, hash);
    assert_eq!(s.to_bytes().expect("bytes"), direto);
    w.restore(&s).expect("restaurar");
    assert_eq!(w.state_hash(), hash);
}

#[test]
fn voltar_no_tempo_repete_o_mesmo_estado() {
    let mut w = mundo(cena());
    let mut rb = RewindBuffer::new(8, 10);
    rb.capture(&w).expect("captura");
    let mut hashes = vec![w.state_hash()];
    for passo in 0..60u64 {
        if passo == 25 {
            let e = InputEvent::Variavel {
                nome: "x".into(),
                valor: Some(Value::Int(4)),
            };
            w.apply_input(&e).expect("entrada");
            rb.record_input(passo, e);
        }
        w.step();
        rb.after_step(&w).expect("anel");
        hashes.push(w.state_hash());
    }
    let p = rb.rewind(&mut w, 23).expect("voltar");
    assert_eq!(p, 37);
    assert_eq!(w.state_hash(), hashes[37]);
}

#[test]
fn snapshot_nomeado_fica_pronto_sem_travar_o_passo() {
    let mut w = mundo(cena());
    w.request_snapshot("ponto");
    w.step();
    let hash = w
        .named_snapshot("ponto")
        .expect("ponto")
        .cabecalho
        .hash_estado;
    for _ in 0..12 {
        w.step();
    }
    w.request_restore("ponto");
    w.step();
    let s = w.snapshot("agora").expect("snapshot");
    let volta = Snapshot::from_bytes(&s.to_bytes().expect("bytes")).expect("ler");
    assert_eq!(volta.cabecalho.hash_estado, s.cabecalho.hash_estado);
    assert_eq!(
        w.named_snapshot("ponto")
            .expect("ponto")
            .cabecalho
            .hash_estado,
        hash
    );
}

#[test]
fn replay_reproduz_com_edicoes_no_meio() {
    let mut w = mundo(cena());
    let mut rec = ReplayRecorder::start(&w, true, 5).expect("gravar");
    for passo in 0..50 {
        let entradas = match passo {
            12 => vec![InputEvent::scene_op(&SceneOp::AdicionarEntidade {
                entidade: bloco("extra", "pedra", 0.6).at(Vec3::new(0.2, 3.0, 0.0)),
                indice: None,
            })],
            30 => vec![InputEvent::step_dt(25.0)],
            _ => Vec::new(),
        };
        rec.step(&mut w, &entradas).expect("passo");
    }
    let replay = rec.finish(&w);
    let mut outro = mundo(cena());
    let mut p = ReplayPlayer::new(replay);
    p.prepare(&mut outro).expect("preparar");
    while !p.finished(&outro) {
        assert_eq!(p.step(&mut outro).expect("passo"), None);
    }
    assert_eq!(outro.state_hash(), w.state_hash());
}

#[test]
fn entrada_gravada_depois_do_ultimo_passo_entra_no_hash_final() {
    for passos in [0u64, 12] {
        let mut w = mundo(cena());
        let mut rec = ReplayRecorder::start(&w, true, 5).expect("gravar");
        for _ in 0..passos {
            w.step();
            rec.after_step(&w);
        }
        let e = InputEvent::Variavel {
            nome: "x".into(),
            valor: Some(Value::Int(7)),
        };
        w.apply_input(&e).expect("entrada");
        rec.record(w.sim.step_index, e);
        let hash = w.state_hash();
        let r = ReplayPlayer::new(rec.finish(&w))
            .play(&mut mundo(cena()))
            .expect("tocar");
        assert!(r.ok(), "{passos} passos: {:?}", r.divergencia);
        assert_eq!(r.hash_final, hash);
    }
}

/// Replay gravado na GPU e aberto onde ela não está ligada: roda na CPU e diz isso, bata ou não o resultado.
#[test]
fn replay_da_gpu_sem_gpu_avisa_que_rodou_na_cpu() {
    for com_snapshot in [false, true] {
        let mut w = mundo(cena());
        w.sim.definir_motor(sim_core::Motor::Cpu);
        let mut g = ReplayRecorder::start(&w, com_snapshot, 10).expect("gravar");
        for _ in 0..30 {
            w.step();
            g.after_step(&w);
        }
        let mut r = g.finish(&w);

        let na_cpu = ReplayPlayer::new(r.clone())
            .play(&mut mundo(cena()))
            .expect("reproduzir");
        assert!(na_cpu.ok() && na_cpu.outro_motor.is_none(), "{na_cpu:?}");
        if com_snapshot {
            // o motor vem do snapshot
            continue;
        }

        r.dados.motor = sim_core::Motor::Gpu;
        let igual = ReplayPlayer::new(r.clone())
            .play(&mut mundo(cena()))
            .expect("reproduzir");
        assert_eq!(igual.passos, 30);
        assert!(igual.resumo().contains("gravado na GPU"), "{igual:?}");

        r.cabecalho.hash_final ^= 1;
        r.dados.verificacoes.clear();
        let outro = ReplayPlayer::new(r)
            .play(&mut mundo(cena()))
            .expect("reproduzir");
        assert!(!outro.ok());
        let t = outro.resumo();
        assert!(
            t.contains("divergiu") && t.contains("gravado na GPU"),
            "{t}"
        );
    }
}

/// Replay de outra revisão da física toca, avisa e, se divergir, diz o motivo. O de antes de ela existir também.
#[test]
fn replay_de_outra_fisica_toca_e_avisa() {
    let mut w = mundo(cena());
    w.sim.definir_motor(sim_core::Motor::Cpu);
    let mut g = ReplayRecorder::start(&w, false, 10).expect("gravar");
    for _ in 0..20 {
        w.step();
        g.after_step(&w);
    }
    let r = g.finish(&w);
    let tocar = |r: Replay| {
        ReplayPlayer::new(r)
            .play(&mut mundo(cena()))
            .expect("reproduzir")
    };
    let lido = Replay::from_bytes(&r.to_bytes().expect("gravar")).expect("ler");
    assert_eq!(lido, r);
    assert_eq!(tocar(lido).outra_fisica, None);

    // o cabeçalho de antes acaba no campo anterior
    let mut b = r.to_bytes().expect("gravar");
    let n = u32::from_le_bytes([b[8], b[9], b[10], b[11]]);
    b.remove(11 + n as usize);
    b[8..12].copy_from_slice(&(n - 1).to_le_bytes());
    let antigo = Replay::from_bytes(&b).expect("ler o antigo");
    assert_eq!(antigo.cabecalho.revisao_fisica, 0);
    assert_eq!(antigo.dados, r.dados);
    let t = tocar(antigo);
    assert!(t.ok() && t.resumo().contains("desconhecida"), "{t:?}");

    let mut outra = r;
    outra.cabecalho.revisao_fisica += 1;
    outra.cabecalho.hash_final ^= 1;
    outra.dados.verificacoes.clear();
    let t = tocar(outra).resumo();
    assert!(
        t.contains("divergiu") && t.contains("outra revisão da física"),
        "{t}"
    );
}
