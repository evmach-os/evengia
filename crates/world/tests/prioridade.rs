//! Agenda dos dois relógios e impulso em parcelas.

use glam::Vec3;
use world::prioridade::{Acao, Ciclo, DIVISORES, Parcelas, Resolucao, divisor_valido};

/// Roda `n` passos com o resultado pronto `custo(voo)` passos depois do lançamento. Devolve as ações e
/// as resoluções gravadas.
fn rodar(c: &mut Ciclo, n: u64, custo: impl Fn(u32) -> u64) -> Vec<(Acao, Option<Resolucao>)> {
    let (mut voo, mut lancado) = (0, 0);
    (0..n)
        .map(|passo| {
            let a = c.no_passo(passo, passo >= lancado + custo(voo));
            let r = match a {
                Acao::Lancar { .. } => {
                    lancado = passo;
                    None
                }
                Acao::AplicarELancar { .. } => {
                    lancado = passo;
                    voo += 1;
                    Some(Resolucao::Aplicado)
                }
                Acao::Adiar => Some(Resolucao::Adiado),
                Acao::Seguir => None,
            };
            (a, r)
        })
        .collect()
}

#[test]
fn em_dia_aplica_no_passo_marcado() {
    for d in DIVISORES {
        let mut c = Ciclo::default();
        c.pedir_divisor(d);
        let v = rodar(&mut c, 41, |_| 1);
        for (k, (a, _)) in v.iter().enumerate() {
            let esperado = match k as u32 {
                0 => Acao::Lancar { passos: d },
                k if k % d == 0 => Acao::AplicarELancar { passos: d },
                _ => Acao::Seguir,
            };
            assert_eq!(*a, esperado, "divisor {d}, passo {k}");
        }
    }
    assert_eq!(divisor_valido(5), 8);
    assert_eq!(divisor_valido(100), 8);
}

#[test]
fn atrasado_adia_sobe_o_divisor_e_a_forca_some() {
    let mut c = Ciclo::default();
    c.pedir_divisor(2);
    // nunca fica pronto
    let mut antes = 1.0;
    for passo in 0..20 {
        c.no_passo(passo, false);
        let v = c.validade(passo);
        assert!(v <= antes, "a força retida não volta a crescer");
        assert_eq!(v == 1.0, passo <= 2, "passo {passo}: {v}");
        antes = v;
    }
    assert_eq!(c.validade(20), 0.0);
    // chegou: o próximo voo já sai mais espaçado
    let Acao::AplicarELancar { passos } = c.no_passo(20, true) else {
        panic!("era um passo marcado");
    };
    assert!(passos > 2);
    assert_eq!(c.validade(20), 1.0);
}

#[test]
fn replay_repete_adiamentos_e_antecipacoes() {
    let mut c = Ciclo::default();
    c.pedir_divisor(3);
    // alguns voos demoram mais que o ciclo
    let gravado = rodar(&mut c, 200, |voo| if voo % 3 == 1 { 7 } else { 2 });
    assert!(gravado.iter().any(|(_, r)| *r == Some(Resolucao::Adiado)));
    let mut r = Ciclo::default();
    r.pedir_divisor(3);
    for (passo, (acao, res)) in gravado.iter().enumerate() {
        assert_eq!(r.repetir(passo as u64, *res), *acao, "passo {passo}");
    }
    assert_eq!(r, c);
}

#[test]
fn antecipar_nao_espera() {
    let mut c = Ciclo::default();
    c.pedir_divisor(8);
    c.no_passo(0, false);
    c.antecipar();
    assert_eq!(c.no_passo(1, false), Acao::Seguir);
    assert_eq!(c.no_passo(2, true), Acao::AplicarELancar { passos: 8 });
    assert_eq!(c.no_passo(3, true), Acao::Seguir, "vale uma vez");
}

#[test]
fn parcelas_somam_o_impulso() {
    let mut p = Parcelas::default();
    let (mut i, mut t) = (Vec3::ZERO, Vec3::ZERO);
    let (a, b) = (Vec3::new(3.0, 12.0, -1.0), Vec3::new(0.5, 0.0, 2.0));
    p.receber(a, b, 4);
    for k in 0..12 {
        // o segundo intervalo chega antes de o primeiro acabar
        if k == 2 {
            p.receber(a, b, 4);
        }
        let (x, y) = p.entregar();
        i += x;
        t += y;
    }
    assert!((i - a * 2.0).length() < 1e-4 && (t - b * 2.0).length() < 1e-4);
    assert_eq!(p.entregar(), (Vec3::ZERO, Vec3::ZERO));
}
