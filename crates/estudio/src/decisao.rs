//! Uma decisão pequena do modelo, em JSON com o esquema imposto. É a base do modo guiado: um modelo pequeno
//! erra ao conduzir ferramentas sozinho, mas preenche bem um formulário curto.

use crate::agente::{FimTurno, Partes};
use crate::registro::Registro;
use motor::{
    Cancelamento, Contexto, ErroMotor, Mensagem, OpcoesConversa, PedidoPergunta, RespostaConversa,
};
use serde_json::{Value, json};

/// Vezes que se tenta de novo quando a ligação com o motor cai (1, 2, 4 e 8 s).
const RECONEXOES: u32 = 4;

/// Por que não veio uma decisão.
pub(crate) enum Falha {
    /// Dinheiro, cancelamento ou motor fora: insistir não adianta.
    Parar(FimTurno),
    /// Resposta que não serve, com o motivo para o modelo corrigir.
    Ruim(String),
}

/// Pergunta ao modelo; com `esquema`, a resposta é presa a ele.
pub(crate) async fn perguntar(
    p: &Partes,
    cancelar: &Cancelamento,
    sistema: &str,
    prompt: &str,
    esquema: Option<Value>,
    max_tokens: u32,
) -> Result<RespostaConversa, Falha> {
    let mensagem = Mensagem::usuario(prompt);
    enviar(p, cancelar, sistema, mensagem, esquema, max_tokens).await
}

/// Como [`perguntar`], com a mensagem pronta: pode levar imagens.
pub(crate) async fn enviar(
    p: &Partes,
    cancelar: &Cancelamento,
    sistema: &str,
    mensagem: Mensagem,
    esquema: Option<Value>,
    max_tokens: u32,
) -> Result<RespostaConversa, Falha> {
    let pedido = PedidoPergunta {
        sistema: sistema.into(),
        mensagens: vec![mensagem],
        opcoes: OpcoesConversa {
            max_tokens,
            // Escolha e formulário pedem firmeza; texto livre, um pouco de variedade.
            temperatura: Some(if esquema.is_some() { 0.2 } else { 0.7 }),
            pensar: Some(false),
            ..Default::default()
        },
        esquema,
        ..Default::default()
    };
    let mut espera = std::time::Duration::from_secs(1);
    for vez in 0..=RECONEXOES {
        let ctx = Contexto::com_cancelamento(cancelar.clone());
        let e = match p.motor.perguntar(pedido.clone(), &ctx, &|_| {}).await {
            Ok(r) => return Ok(r),
            Err(e) => e,
        };
        match e {
            ErroMotor::Cancelado => return Err(Falha::Parar(FimTurno::Cancelado)),
            // A ligação caiu: volta sozinha, e perguntar de novo não repete nada no projeto.
            ErroMotor::MotorIndisponivel(m) if vez < RECONEXOES => {
                tracing::info!("motor caiu ({m}); tentando de novo em {espera:?}");
                tokio::select! {
                    _ = tokio::time::sleep(espera) => {}
                    _ = cancelar.esperar() => return Err(Falha::Parar(FimTurno::Cancelado)),
                }
                espera *= 2;
            }
            ErroMotor::ForaDoOrcamento(_)
            | ErroMotor::MotorIndisponivel(_)
            | ErroMotor::RecursoAusente { .. } => {
                return Err(Falha::Parar(FimTurno::Parado(e.to_string())));
            }
            e => return Err(Falha::Ruim(e.to_string())),
        }
    }
    Err(Falha::Ruim("sem resposta do modelo".into()))
}

/// Uma decisão conferida contra o esquema, anotada no registro.
pub(crate) async fn decidir(
    p: &Partes,
    registro: &Registro,
    cancelar: &Cancelamento,
    nome: &str,
    (sistema, prompt): (&str, &str),
    esquema: &Value,
    max_tokens: u32,
) -> Result<(Value, motor::Uso), Falha> {
    let r = perguntar(
        p,
        cancelar,
        sistema,
        prompt,
        Some(esquema.clone()),
        max_tokens,
    )
    .await?;
    let lido = motor::extrair_json(&r.texto)
        .ok_or_else(|| "a resposta não tem JSON".to_string())
        .and_then(|v| motor::validar_esquema(&v, esquema, "resposta").map(|()| v));
    registro.evento(
        "decisao",
        json!({ "nome": nome, "resposta": r.texto, "uso": r.uso, "erro": lido.as_ref().err() }),
    );
    lido.map(|v| (v, r.uso)).map_err(Falha::Ruim)
}
