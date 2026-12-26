//! `tarefa_estado` e `tarefa_cancelar`.

use std::time::Duration;

use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tarefas::{EstadoTarefa, FaseTarefa};
use crate::tool::{Content, ToolDef, ToolError, ToolGroup, ToolOutput};

/// Resposta de uma ferramenta que deixou uma tarefa rodando.
pub(super) fn iniciada(id: &str, texto: &str) -> ToolOutput {
    ToolOutput::texto_e_json(
        format!(
            "{texto} (tarefa `{id}`). Acompanhe com `tarefa_estado` {{\"tarefa\": \"{id}\", \"esperar_s\": 60}}."
        ),
        json!({ "tarefa": id, "estado": "fila" }),
    )
}

/// Campos que o resultado de uma geração traz para o primeiro nível de `tarefa_estado`.
const DO_RESULTADO: &[&str] = &[
    "arquivo",
    "previa",
    "custo_usd",
    "modelo",
    "online",
    "licenca",
    "restricao",
];

/// Situação estruturada, sempre com os mesmos campos (`null` = não se aplica ou não informado).
fn estruturado(e: &EstadoTarefa, resultado: Option<&Value>) -> Value {
    let estado = match e.fase {
        FaseTarefa::Rodando | FaseTarefa::Cancelando => "rodando",
        FaseTarefa::Concluida => "pronta",
        FaseTarefa::Falhou => "erro",
        FaseTarefa::Cancelada => "cancelada",
    };
    let mut v = json!({
        "tarefa": e.id, "tipo": e.tipo, "titulo": e.titulo, "estado": estado,
        "etapa": e.mensagem, "fracao": e.progresso, "segundos": e.segundos,
        "erro": (e.fase == FaseTarefa::Falhou).then_some(&e.mensagem),
        "resultado": resultado,
    });
    for campo in DO_RESULTADO {
        v[*campo] = resultado
            .and_then(|r| r.get(campo))
            .cloned()
            .unwrap_or(Value::Null);
    }
    v
}

fn linha(e: &EstadoTarefa) -> String {
    format!(
        "{} · {} · {:?} · {:.0}% · {:.0} s{}",
        e.id,
        e.titulo,
        e.fase,
        e.progresso * 100.0,
        e.segundos,
        if e.mensagem.is_empty() {
            String::new()
        } else {
            format!(" · {}", e.mensagem)
        }
    )
}

fn inexistente(id: &str) -> ToolError {
    ToolError::new(format!(
        "não há tarefa `{id}` neste servidor; `tarefa_estado` sem `tarefa` lista todas"
    ))
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "tarefa_estado",
            ToolGroup::Leitura,
            "Estado de uma tarefa",
            "Situação de uma tarefa longa e, quando termina, o resultado (texto, dados e imagens). Com `esperar_s`, espera ela terminar por até esse tempo. Sem `tarefa`, lista todas.",
            objeto(
                json!({
                    "tarefa": { "type": "string" },
                    "esperar_s": { "type": "number", "minimum": 0, "maximum": 300 }
                }),
                &[],
                false,
            ),
            |_c, a, ctx| async move {
                let Some(id) = texto_opcional(&a, "tarefa") else {
                    let l = ctx.tarefas().listar();
                    let t = if l.is_empty() {
                        "Nenhuma tarefa.".to_string()
                    } else {
                        l.iter().map(linha).collect::<Vec<_>>().join("\n")
                    };
                    return Ok(ToolOutput::texto_e_json(t, json!({ "tarefas": l.iter().map(|e| estruturado(e, None)).collect::<Vec<_>>() })));
                };
                let limite = Duration::from_secs_f64(numero_ou(&a, "esperar_s", 0.0).clamp(0.0, 300.0));
                let e = ctx.tarefas().esperar(id, limite).await.ok_or_else(|| inexistente(id))?;
                let mut saida = ToolOutput::texto(linha(&e));
                let mut resultado = None;
                if e.fase == FaseTarefa::Concluida
                    && let Some(r) = ctx.tarefas().resultado(id)
                {
                    saida.conteudo.extend(r.conteudo);
                    resultado = r.estruturado;
                }
                saida.estruturado = Some(estruturado(&e, resultado.as_ref()));
                Ok(saida)
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "tarefa_cancelar",
            ToolGroup::Leitura,
            "Cancelar uma tarefa",
            "Pede o cancelamento de uma tarefa longa (também no serviço que a executa).",
            objeto(json!({ "tarefa": { "type": "string" } }), &["tarefa"], false),
            |_c, a, ctx| async move {
                let id = texto(&a, "tarefa")?;
                let e = ctx.tarefas().cancelar(id).ok_or_else(|| inexistente(id))?;
                Ok(ToolOutput {
                    conteudo: vec![Content::texto(linha(&e))],
                    estruturado: Some(estruturado(&e, None)),
                })
            },
        )
        .idempotente(),
    ]
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn campos_fixos_e_resultado_no_primeiro_nivel() {
        let mut e = EstadoTarefa {
            id: "t1".into(),
            tipo: "asset_imagem".into(),
            titulo: "Imagem".into(),
            fase: FaseTarefa::Concluida,
            progresso: 1.0,
            mensagem: "concluída".into(),
            segundos: 2.0,
        };
        let r = json!({ "arquivo": "assets/a.png", "custo_usd": 0.0 });
        let v = estruturado(&e, Some(&r));
        assert_eq!(v["estado"], "pronta");
        assert_eq!(v["arquivo"], "assets/a.png");
        assert!(v["licenca"].is_null() && v["erro"].is_null());
        e.fase = FaseTarefa::Falhou;
        e.mensagem = "não deu".into();
        let v = estruturado(&e, None);
        assert_eq!(
            (&v["estado"], &v["erro"]),
            (&json!("erro"), &json!("não deu"))
        );
    }
}
