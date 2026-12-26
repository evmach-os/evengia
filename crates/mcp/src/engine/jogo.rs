//! Grupo Jogo: regras de jogo da cena (gatilhos, condições, objetivos, roteiros, diálogos,
//! vitória/derrota, itens) por `GameOp` com desfazer e autor Claude, variáveis, eventos e os
//! arquivos de UI (`*.ui.ron`, validados antes de gravar).

use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::Jogo;

pub(super) const TIPOS: &[&str] = &[
    "Gatilho",
    "Spawn",
    "Checkpoint",
    "Objetivo",
    "Vitoria",
    "Derrota",
    "Roteiro",
    "Maquina",
    "Interacao",
    "Dialogo",
    "Regra",
    "Item",
    "RegraMusica",
    "Movimento",
    "AcaoExtra",
    "Som",
    "Arma",
    "Projetil",
    "Combatente",
    "Inimigo",
    "Uso",
    "Receita",
    "Loja",
    "Construcao",
    "Necessidade",
    "Corrida",
    "Sensor",
    "Estado",
    "Coletavel",
    "Troca",
];

/// `GameOp` do JSON, conferida, como operação de cena.
fn op_de(v: Value) -> Result<world::SceneOp, ToolError> {
    super::conferir::jogo(&v, "op")?;
    let op: game::GameOp = crate::campos::ler(&v, "op")?;
    Ok(op.to_scene_op())
}

pub(super) async fn aplicar(c: &Ctx, descricao: &str, op: Value) -> crate::tool::ToolResult {
    let op = op_de(op)?;
    c.aplicar_e_responder(descricao, vec![op]).await
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "jogo_op",
            G,
            "Operação de regras de jogo",
            "Uma operação nas regras de jogo: Adicionar {elemento}, Substituir {elemento}, Remover {tipo, id}, DefinirVariavel, DefinirInventario, DefinirJogador, DefinirMusica, DefinirRespawn, Lote {ops}. Para um elemento só, prefira `jogo_elemento`.",
            objeto(json!({ "op": { "type": "object" } }), &["op"], false),
            |c, a, _ctx| async move {
                aplicar(&c, "Operação de jogo aplicada", a.get("op").cloned().unwrap_or(Value::Null)).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "jogo_gatilho",
            G,
            "Criar gatilho em caixa",
            "Caixa que emite `trigger.enter` e `trigger.exit` e serve de região nas condições. Para efeitos ao entrar ou sair, `jogo_elemento` com tipo Gatilho.",
            objeto(
                json!({
                    "id": { "type": "string" },
                    "centro": esquema_vec3("Centro, m."),
                    "meias": esquema_vec3("Meias dimensões, m."),
                    "etiqueta": { "type": "string", "description": "Só entidades com esta etiqueta contam (ausente = qualquer)." }
                }),
                &["id", "centro", "meias"],
                false,
            ),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let op = json!({ "AddTrigger": {
                    "id": id,
                    "center": vec3_json(vec3_de(a.get("centro").unwrap_or(&Value::Null), "centro")?),
                    "half_extents": vec3_json(vec3_de(a.get("meias").unwrap_or(&Value::Null), "meias")?),
                    "filter_tag": texto_opcional(&a, "etiqueta"),
                }});
                aplicar(&c, &format!("Gatilho '{id}' criado"), op).await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "jogo_regra",
            G,
            "Criar regra (quando → então)",
            "Quando a condição ficar verdadeira, aplica os efeitos. `quando`: linguagem de condições (`guia` `formatos 6`). `entao`: efeitos, como {\"SomarVar\": {\"nome\": \"ouro\", \"delta\": 10}}, {\"Evento\": {\"tipo\": \"porta.aberta\"}} (`formatos 5.2`).",
            objeto(
                json!({
                    "id": { "type": "string" },
                    "quando": { "type": "string" },
                    "entao": { "type": "array", "items": { "type": "object" } },
                    "uma_vez": { "type": "boolean", "description": "Padrão: true." }
                }),
                &["id", "quando"],
                false,
            ),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let quando = texto(&a, "quando")?.to_string();
                // Confere a sintaxe e os tipos da condição antes de gravar.
                if let Err(e) = game::compile(&quando) {
                    return Err(ToolError::new(format!("condição inválida: {e}")));
                }
                let op = json!({ "AddRule": {
                    "id": id,
                    "when": quando,
                    "then": a.get("entao").cloned().unwrap_or(json!([])),
                    "once": booleano(&a, "uma_vez", true),
                }});
                aplicar(&c, &format!("Regra '{id}' criada"), op).await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "jogo_elemento",
            G,
            "Acrescentar ou trocar elemento de jogo",
            "Acrescenta (ou troca, com `substituir`) um elemento das regras de jogo da cena. Os campos de cada `tipo` estão em `guia` `formatos 5.1` (combate: 5.4; sobrevivência: 5.5; corridas: 5.6); os efeitos, em `5.2`. Inimigo, aliado e porta já montados: `jogo_pronto`.",
            objeto(
                json!({
                    "tipo": { "type": "string", "enum": TIPOS },
                    "elemento": { "type": "object" },
                    "substituir": { "type": "boolean" }
                }),
                &["tipo", "elemento"],
                false,
            ),
            |c, a, _ctx| async move {
                let tipo = texto(&a, "tipo")?.to_string();
                let elemento = json!({ tipo.clone(): a.get("elemento").cloned().unwrap_or(json!({})) });
                let id = a.get("elemento").and_then(|e| e.get("id")).and_then(Value::as_str).unwrap_or("?").to_string();
                let op = if booleano(&a, "substituir", false) {
                    json!({ "Substituir": { "elemento": elemento } })
                } else {
                    json!({ "Adicionar": { "elemento": elemento } })
                };
                aplicar(&c, &format!("{tipo} '{id}' gravado"), op).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "jogo_elemento_remover",
            G,
            "Remover elemento de jogo",
            "Remove um elemento da seção de jogo pelo tipo e id.",
            objeto(
                json!({ "tipo": { "type": "string", "enum": TIPOS }, "id": { "type": "string" } }),
                &["tipo", "id"],
                false,
            ),
            |c, a, _ctx| async move {
                let tipo = texto(&a, "tipo")?.to_string();
                let id = texto(&a, "id")?.to_string();
                aplicar(&c, &format!("{tipo} '{id}' removido"), json!({ "Remover": { "tipo": tipo, "id": id } })).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "jogo_variavel",
            G,
            "Definir variável de jogo",
            "Define (ou apaga, sem `valor`) uma variável de jogo: com `inicial` (padrão), o valor inicial gravado na cena (com desfazer); senão, só o valor atual no jogo em andamento.",
            objeto(
                json!({
                    "nome": { "type": "string" },
                    "valor": { "description": "Número, texto, booleano, lista ou {x,y,z}." },
                    "inicial": { "type": "boolean" }
                }),
                &["nome"],
                false,
            ),
            |c, a, _ctx| async move {
                let nome = texto(&a, "nome")?.to_string();
                let valor = match a.get("valor") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(valor_world(v, "valor")?),
                };
                if booleano(&a, "inicial", true) {
                    let op = json!({ "DefinirVariavel": { "nome": nome, "valor": valor.as_ref().map(valor_json) } });
                    aplicar(&c, &format!("Variável inicial '{nome}' definida"), op).await
                } else {
                    let n2 = nome.clone();
                    super::mudancas::tentou();
                    c.mudar(move |e| e.set_var(&n2, valor)).await?;
                    Ok(ToolOutput::texto(format!("Variável '{nome}' definida no mundo vivo.")))
                }
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "jogo_evento",
            G,
            "Disparar evento de jogo",
            "Dispara um evento de jogo no jogo em andamento (`porta_aberta` vira `game.porta_aberta`), que chega aos scripts, às regras e aos gatilhos. Gravado no replay.",
            objeto(
                json!({
                    "tipo": { "type": "string" },
                    "origem": { "type": "string" },
                    "alvo": { "type": "string" },
                    "dados": { "type": "object" }
                }),
                &["tipo"],
                false,
            ),
            |c, a, _ctx| async move {
                let tipo = texto(&a, "tipo")?.to_string();
                let origem = texto_opcional(&a, "origem").unwrap_or("").to_string();
                let alvo = texto_opcional(&a, "alvo").unwrap_or("").to_string();
                let dados = mapa_world(a.get("dados"), "dados")?;
                let t2 = tipo.clone();
                let fora = c
                    .mudar(move |e| {
                        let fora: Vec<String> = [&origem, &alvo]
                            .into_iter()
                            .filter(|x| !x.is_empty() && e.entity(x).is_err())
                            .cloned()
                            .collect();
                        e.fire_event(&t2, &origem, &alvo, dados)?;
                        Ok(fora)
                    })
                    .await?;
                let mut t = format!("Evento '{tipo}' disparado.");
                if !fora.is_empty() {
                    t.push_str(&format!(
                        " Atenção: não há entidade {} no jogo em andamento.",
                        fora.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(" nem ")
                    ));
                }
                Ok(ToolOutput::texto(t))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "ui_escrever",
            G,
            "Escrever tela de UI",
            "Grava uma tela `ui/*.ui.ron`. Com erro de formato não grava, e diz a linha. Formato: `guia` `formatos 10`.",
            objeto(
                json!({
                    "caminho": { "type": "string", "description": "Ex.: ui/hud.ui.ron." },
                    "conteudo": { "type": "string" },
                    "forcar": { "type": "boolean" }
                }),
                &["caminho", "conteudo"],
                false,
            ),
            |c, a, ctx| async move {
                let caminho = texto(&a, "caminho")?;
                if !caminho.ends_with(".ui.ron") {
                    return Err(ToolError::new("o arquivo de UI precisa terminar em .ui.ron"));
                }
                let real = c.sandbox.resolver_escrita(caminho)?;
                let rel = c.sandbox.relativo(&real);
                let conteudo = texto(&a, "conteudo")?.to_string();
                let diags = ui::validate::validar_texto(&conteudo, &rel);
                let erros = diags.iter().filter(|d| d.is_error()).count();
                let lista: Vec<String> = diags.iter().map(|d| d.to_string()).collect();
                if erros > 0 && !booleano(&a, "forcar", false) {
                    return Err(ToolError::new(format!(
                        "`{rel}` não foi gravado: {erros} erro(s) de formato:\n{}",
                        lista.join("\n")
                    )));
                }
                super::criacao::gravar(&ctx, caminho, conteudo.as_bytes(), &format!("tela {rel}"))?;
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "UI `{rel}` gravada ({} bytes){}",
                        conteudo.len(),
                        if lista.is_empty() { ".".to_string() } else { format!("; diagnósticos:\n{}", lista.join("\n")) }
                    ),
                    json!({ "caminho": rel, "diagnosticos": lista }),
                ))
            },
        )
        .destrutiva(),
    ]
}
