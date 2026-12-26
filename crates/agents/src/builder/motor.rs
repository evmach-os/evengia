//! Backend do motor-llm (o mesmo dos cérebros do ModBridge): monta o prompt com
//! o catálogo de operações permitidas, os prefabs e materiais do projeto e o estado da cena;
//! pede a resposta estruturada (`perguntar_json`, esquema em [`super::catalogo`]); valida cada
//! operação contra o compositor (JSON de `SceneOp`/`GameOp`, ensaio numa cópia da cena,
//! análise do jogo com vitória e derrota alcançáveis) e, se algo falhar, pergunta de novo
//! mostrando os erros (reparo), até o número de tentativas.

use super::catalogo::{self, RespostaConstrucao};
use super::validacao::ensaiar;
use super::{ContextoProjeto, ErroBuilder, MudancaProposta, Rascunho};
use crate::llm::{MotorLlmBloqueante, OpcoesPergunta};
use std::fmt::Write as _;

/// Instruções de sistema do construtor.
pub(crate) const SISTEMA: &str = "Você é o construtor de fases da Evengia, um cérebro do ModBridge que monta \
rascunhos de fase usando SOMENTE as operações do compositor da engine. Cada operação é um JSON de \
`world::SceneOp` (as de regras de jogo vão em {\"Jogo\": <GameOp>}). Coordenadas em metros, Y para \
cima. A fase precisa de: chão, um jogador (marcador com a etiqueta 'jogador' + DefinirJogador + \
Movimento), objetivos com condições na linguagem de condições da engine (inside, has, quantity, \
distance, var, objective, objectives_done, time, deaths), pelo menos UMA condição de vitória e UMA \
de derrota alcançáveis. Não invente operações, prefabs ou materiais fora das listas.";

fn prompt(pedido: &str, ctx: &ContextoProjeto) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "Pedido do autor: \"{pedido}\"\n");
    let c = &ctx.cena;
    let _ = writeln!(
        s,
        "Cena atual: '{}' ({}), limites {}.",
        c.nome,
        match c.dim {
            sim_core::Dim::D2 => "2D, plano XY",
            sim_core::Dim::D3 => "3D",
        },
        c.sim
            .bounds
            .map(|b| format!(
                "x {:.0}..{:.0}, y {:.0}..{:.0}, z {:.0}..{:.0}",
                b.min.x, b.max.x, b.min.y, b.max.y, b.min.z, b.max.z
            ))
            .unwrap_or_else(|| "sem limites".into())
    );
    let ids: Vec<String> = c.entity_ids().into_iter().collect();
    if !ids.is_empty() {
        let _ = writeln!(s, "Ids já usados (não repita): {}", ids.join(", "));
    }
    if !c.game.objetivos.is_empty() {
        let _ = writeln!(
            s,
            "Objetivos já existentes: {}",
            c.game
                .objetivos
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let _ = writeln!(s, "\nPrefabs do projeto:");
    for p in &ctx.prefabs {
        let params: Vec<String> = p
            .params
            .iter()
            .map(|x| {
                let mut t = format!("{} ({}, padrão {})", x.nome, x.tipo, x.padrao);
                if !x.opcoes.is_empty() {
                    let _ = write!(
                        t,
                        " opções {}",
                        x.opcoes
                            .iter()
                            .map(|o| o.to_string())
                            .collect::<Vec<_>>()
                            .join("|")
                    );
                }
                t
            })
            .collect();
        let _ = writeln!(
            s,
            "- {} — {} [{}]",
            p.caminho,
            p.descricao,
            params.join("; ")
        );
    }
    if !ctx.materiais.is_empty() {
        let _ = writeln!(s, "\nMateriais: {}", ctx.materiais.join(", "));
    }
    let _ = writeln!(
        s,
        "\nOperações permitidas (catálogo do compositor, com exemplos):\n{}",
        catalogo::texto_catalogo()
    );
    let _ = writeln!(
        s,
        "Responda com {{\"resumo\": \"...\", \"operacoes\": [{{\"descricao\": \"...\", \"categoria\": \"...\", \"op\": <SceneOp>}}, ...]}} em ordem de aplicação."
    );
    s
}

/// Lê a resposta: operações válidas e a lista de erros (índice: mensagem).
fn ler(r: &RespostaConstrucao) -> (Vec<MudancaProposta>, Vec<String>) {
    let mut ops = Vec::new();
    let mut erros = Vec::new();
    for (i, it) in r.operacoes.iter().enumerate() {
        match catalogo::ler_operacao(&it.op) {
            Ok(op) => ops.push(MudancaProposta {
                op,
                descricao: it.descricao.clone(),
                categoria: it.categoria.clone().unwrap_or_else(|| "geral".into()),
                aceita: None,
            }),
            Err(e) => erros.push(format!("operação {} ('{}'): {e}", i + 1, it.descricao)),
        }
    }
    (ops, erros)
}

/// Constrói pelo motor-llm, com reparo (ver o módulo).
pub(crate) fn construir(
    pedido: &str,
    ctx: &ContextoProjeto,
    motor: &MotorLlmBloqueante,
    opcoes: &OpcoesPergunta,
    tentativas: u32,
) -> Result<Rascunho, ErroBuilder> {
    let esquema = catalogo::esquema_resposta();
    let base = prompt(pedido, ctx);
    let mut pedido_atual = base.clone();
    let mut ultimo_erro = Vec::new();
    for tentativa in 1..=tentativas.max(1) {
        let resposta: RespostaConstrucao = motor
            .perguntar_json(SISTEMA, &pedido_atual, &esquema, opcoes)
            .map_err(|e| ErroBuilder::Motor(e.to_string()))?;
        let (ops, mut erros) = ler(&resposta);
        // O ensaio roda mesmo com operações ilegíveis: o reparo recebe todos os erros de uma vez.
        let ensaio = ensaiar(ctx, &ops);
        erros.extend(ensaio.erros.iter().cloned());
        if erros.is_empty() {
            let mut avisos = Vec::new();
            if tentativa > 1 {
                avisos.push(format!(
                    "o motor acertou na tentativa {tentativa} (reparo depois de {} erro(s))",
                    ultimo_erro.len()
                ));
            }
            return Ok(Rascunho {
                pedido: pedido.to_string(),
                backend: "motor-llm".into(),
                resumo: resposta
                    .resumo
                    .unwrap_or_else(|| format!("{} operações do motor-llm", ops.len())),
                operacoes: ops,
                avisos,
            });
        }
        tracing::info!(
            "construção: tentativa {tentativa} do motor-llm recusada ({} erro(s)); pedindo reparo",
            erros.len()
        );
        let mut reparo = base.clone();
        let _ = writeln!(
            reparo,
            "\nSua resposta anterior foi recusada pela validação do compositor. Corrija e responda de novo o JSON completo. Erros:"
        );
        for e in erros.iter().take(30) {
            let _ = writeln!(reparo, "- {e}");
        }
        pedido_atual = reparo;
        ultimo_erro = erros;
    }
    Err(ErroBuilder::RespostaInvalida(ultimo_erro))
}
