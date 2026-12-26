//! Estados salvos pela simulação 2 (A Represa e uma ilha da oficina, gravados pelo programa antes dos
//! líquidos novos) abrem iguais ao que aquele programa lia, continuam rodando e podem ser salvos de novo.

use game::GameRules;
use glam::Mat3;
use sim_core::Phase;
use std::path::{Path, PathBuf};
use world::{Snapshot, World, WorldOptions};

fn dado(nome: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/dados")
        .join(nome)
}

/// Quantos líquidos há e o centro deles.
fn liquidos(w: &World<GameRules>) -> (usize, glam::Vec3) {
    let p = &w.sim.particles;
    let v: Vec<_> = p
        .alive()
        .filter(|&i| p.phase[i as usize] == Phase::Liquid)
        .map(|i| p.pos[i as usize])
        .collect();
    let soma: glam::Vec3 = v.iter().copied().sum();
    (v.len(), soma / v.len().max(1) as f32)
}

/// Hashes da simulação, das variáveis e do clima, calculados pelo programa que tinha a simulação 2
/// (`fff02b0`) ao abrir o mesmo arquivo. O do cabeçalho não serve: junta extensões que só o jogo instala.
type Partes = [u64; 3];

fn confere(arquivo: &Path, esperado: Partes) {
    let nome = arquivo.display();
    let s = Snapshot::load(arquivo).unwrap_or_else(|e| panic!("{nome}: {e}"));
    // o que nasceu na versão 3 entra neutro
    for m in s.dados.materiais.defs() {
        assert_eq!(m.physics.adhesion, 0.0, "{nome}: {}", m.name);
        assert_eq!(m.physics.wettability, 0.7, "{nome}: {}", m.name);
    }
    for i in &s.dados.sim.impulsos {
        assert_eq!((i.rigidez, i.passo), (0.0, 0.0), "{nome}");
        assert_eq!(i.rigidez_giro, Mat3::ZERO, "{nome}");
        assert_eq!(i.amortecimento, Mat3::ZERO, "{nome}");
    }
    let mut w: World<GameRules> =
        World::from_snapshot(&s, WorldOptions::default()).unwrap_or_else(|e| panic!("{nome}: {e}"));
    let lido = [
        s.dados.sim.state_hash(),
        s.dados.vars.state_hash(),
        s.dados.clima.state_hash(),
    ];
    assert_eq!(lido, esperado, "{nome}: {lido:016x?}");
    assert_eq!(w.sim.state_hash(), esperado[0], "{nome}");
    let vivas = w.sim.particles.alive().count();
    let (n, antes) = liquidos(&w);
    let fim = w.sim.time + 5.0;
    while w.sim.time < fim {
        w.step();
    }
    let (m, depois) = liquidos(&w);
    println!(
        "{nome}: '{}', vivas {vivas} -> {}, líquidos {n} -> {m}, centro {antes} -> {depois}",
        s.cabecalho.cena,
        w.sim.particles.alive().count()
    );
    assert_eq!(vivas as u32, s.cabecalho.particulas, "{nome}");
    let p = &w.sim.particles;
    assert!(
        p.alive()
            .all(|i| p.pos[i as usize].is_finite() && p.vel[i as usize].is_finite()),
        "{nome}"
    );
    // salvo de novo, agora na versão atual, volta igual
    let bytes = w.snapshot("de novo").and_then(|s| s.to_bytes());
    let volta = Snapshot::from_bytes(&bytes.expect("bytes")).expect("reabrir");
    assert_eq!(volta.dados.sim.state_hash(), w.sim.state_hash(), "{nome}");
}

#[test]
fn a_represa_da_simulacao_2_abre_igual_e_continua() {
    confere(
        &dado("simulacao2.evsnap"),
        [0x7468926197ce2f90, 0xf96ababbc213c851, 0xdb82ba08a8ce8516],
    );
}

#[test]
fn a_oficina_da_simulacao_2_abre_igual_e_continua() {
    confere(
        &dado("simulacao2_oficina.evsnap"),
        [0x72dbcb27b5c1cdac, 0x0a186f1fa1ce0b9d, 0xad05e4f38c83e34b],
    );
}
