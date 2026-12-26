//! Teto, reservas e fiscal, com o livro de gastos de verdade: cada pedido pago tem uma reserva e um
//! acerto, e só um lugar reserva.

mod comum;

use comum::*;
use estudio::*;
use motor::simulado::{MotorSimulado, Passo};
use motor::{
    Acerto, CodigoMotor, Contexto, Custo, ErroMotor, Estimativa, Fiscal, Funcao, Motor, Origem,
    PedidoAsset, PedidoFala, Uso,
};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn sem_teto_modelo_pago_nao_roda() {
    let b = Bancada::com_modelo(
        "teto",
        vec![Passo::texto("oi")],
        eco(),
        modelo_online(Some((5.0, 25.0))),
    );
    let mut a = b.agente();
    assert!(matches!(
        a.turno("oi", vec![], None).await,
        FimTurno::Parado(_)
    ));
    assert!(b.avisos().contains("teto"), "{}", b.avisos());
    assert_eq!(b.motor.restantes(), 1, "nada chegou ao modelo");

    b.teto(5.0, None);
    assert_eq!(a.turno("oi", vec![], None).await, FimTurno::Concluido);
    let g = b.gastos.gasto().unwrap();
    // 100 de entrada e 20 de saída.
    assert!((g.usd - 0.001).abs() < 1e-9, "custo real: {}", g.usd);
    assert_eq!((g.reservado_usd, g.tokens), (0.0, 120));
}

#[tokio::test]
async fn sem_preco_exige_limite_de_tokens_e_para_nele() {
    let passos = (0..10)
        .map(|i| {
            let mut p = Passo::chamadas(&[("arquivo_escrever", json!({ "n": i }))]);
            if let Passo::Resposta(r) = &mut p {
                r.uso = Uso {
                    entrada: 3000,
                    reusados: 0,
                    saida: 1000,
                };
            }
            p
        })
        .collect();
    let mut b = Bancada::com_modelo("tokens", passos, eco(), modelo_online(None));
    b.config.max_tokens = 1000;
    let mut a = b.agente();
    assert!(matches!(
        a.turno("oi", vec![], None).await,
        FimTurno::Parado(_)
    ));
    assert_eq!(b.motor.restantes(), 10, "sem limite, nada chegou ao modelo");

    // Cada volta gasta 4.000 e reserva perto de 3.000: depois da terceira sobram 2.000.
    b.teto(0.0, Some(14_000));
    assert!(matches!(
        a.turno("oi", vec![], None).await,
        FimTurno::Parado(_)
    ));
    assert_eq!(b.motor.restantes(), 7);
    let g = b.gastos.gasto().unwrap();
    assert_eq!((g.tokens, g.reservado_tokens), (12_000, 0));
}

#[tokio::test]
async fn cada_tentativa_paga_tem_uma_reserva_e_um_acerto() {
    // Só a saída custa: a reserva de 8.192 tokens vale US$ 0,8192.
    let b = Bancada::com_modelo(
        "tentativas",
        vec![Passo::Queda, Passo::texto("ok")],
        eco(),
        modelo_online(Some((0.0, 100.0))),
    );
    b.teto(2.0, None);
    let mut a = b.agente();
    assert_eq!(a.turno("oi", vec![], None).await, FimTurno::Concluido);
    // A resposta perdida pode ter sido cobrada: conta o reservado, uma vez.
    let g = b.gastos.gasto().unwrap();
    assert!((g.usd - 0.8212).abs() < 1e-9, "{}", g.usd);
    assert!(b.gastos.pendentes().unwrap().is_empty());
}

#[tokio::test]
async fn pedido_recusado_antes_do_modelo_devolve_a_reserva() {
    let recusa = ErroMotor::Motor {
        codigo: CodigoMotor::PedidoInvalido,
        mensagem: "não".into(),
    };
    let b = Bancada::com_modelo(
        "recusado",
        vec![Passo::Erro(recusa)],
        eco(),
        modelo_online(Some((1.0, 1.0))),
    );
    b.teto(1.0, None);
    b.agente().turno("oi", vec![], None).await;
    let g = b.gastos.gasto().unwrap();
    assert_eq!((g.usd, g.reservado_usd, g.tokens), (0.0, 0.0, 0));
}

fn estimativa(online: bool, custo: Custo) -> Estimativa {
    Estimativa {
        origem: Origem {
            modelo: "m".into(),
            online: Some(online),
            ..Default::default()
        },
        custo,
        ..Default::default()
    }
}

fn fala() -> PedidoAsset {
    PedidoAsset::Fala(PedidoFala {
        texto: "oi".into(),
        ..Default::default()
    })
}

#[tokio::test]
async fn geracao_paga_conta_uma_vez_so_e_sem_reserva_nao_passa() {
    let b = Bancada::nova("geracao", vec![], eco());
    let simulado = MotorSimulado::novo([]).com_estimativa(estimativa(true, Custo::Dolares(0.4)));
    let m = Motor::com_transporte(Arc::new(simulado.clone()));
    m.definir_fiscal(Some(fiscal_do_projeto(b.gastos.clone())));
    b.teto(1.0, None);
    let mut ctx = Contexto::default();
    let r = m.gerar(fala(), &ctx).await;
    assert!(matches!(r, Err(ErroMotor::AceiteNecessario(_))), "{r:?}");
    assert!(simulado.gerados().is_empty(), "sem reserva, nada roda");

    // Como as ferramentas `asset_*`: quem gera reserva, e o fiscal só confere.
    let reserva = b.gastos.reservar(0.4, "fala").unwrap();
    ctx.aceite.custo_max = 0.4;
    let g = m.gerar(fala(), &ctx).await.unwrap();
    let no_meio = b.gastos.gasto().unwrap();
    assert_eq!((no_meio.usd, no_meio.reservado_usd), (0.0, 0.4));
    reserva.concluir_com(g.custo.dolares(), None).unwrap();
    let fim = b.gastos.gasto().unwrap();
    assert_eq!((fim.usd, fim.reservado_usd), (0.4, 0.0));
}

#[tokio::test]
async fn preco_desconhecido_sem_pessoa_e_recusado() {
    let b = Bancada::nova("semprecoasset", vec![], eco());
    b.teto(100.0, Some(1_000_000));
    let f = fiscal_do_projeto(b.gastos.clone());
    let mut ctx = Contexto::default();
    ctx.aceite.custo_max = 100.0;
    let e = estimativa(true, Custo::Desconhecido);
    let r = f.reservar(Funcao::Modelo3d, &e, &ctx).await;
    assert!(matches!(r, Err(ErroMotor::AceiteNecessario(_))));
}

#[tokio::test]
async fn uma_geracao_por_vez_na_placa_e_online_nao_espera() {
    let b = Bancada::nova("placa", vec![], eco());
    let f: Arc<dyn Fiscal> = fiscal_do_projeto(b.gastos.clone());
    let (local, online) = (
        estimativa(false, Custo::Dolares(0.0)),
        estimativa(true, Custo::Dolares(0.0)),
    );
    let ctx = Contexto::default();
    let musica = f.reservar(Funcao::Musica, &local, &ctx).await.unwrap();
    f.reservar(Funcao::Imagem, &online, &ctx).await.unwrap();
    f.reservar(Funcao::Voz, &local, &ctx).await.unwrap();

    let (f2, e2, ctx2) = (f.clone(), local.clone(), ctx.clone());
    let espera = tokio::spawn(async move { f2.reservar(Funcao::Modelo3d, &e2, &ctx2).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!espera.is_finished(), "o 3D espera a música");
    f.acertar(musica, Acerto::Falhou);
    espera.await.unwrap().unwrap();

    // A placa está com o 3D: cancelar tira da espera.
    ctx.cancelar.cancelar();
    let r = f.reservar(Funcao::Imagem, &local, &ctx).await;
    assert_eq!(r, Err(ErroMotor::Cancelado));
}
