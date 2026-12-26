//! Grupo IA e projeto: empacotar o projeto e as eras (avançar o mundo agregado, abrir uma era
//! da linha do tempo).

use serde_json::json;

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::IaProjeto;

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "projeto_empacotar",
            G,
            "Empacotar projeto",
            "Gera um pacote `*.evpack` (zip determinístico sem `.evengia/`, caches, `bin/`, `obj/` e temporários) que abre em outra máquina com a engine. Padrão: `.evengia/pacotes/<nome>.evpack`.",
            objeto(
                json!({ "saida": { "type": "string", "description": "Arquivo `.evpack` relativo ao projeto." } }),
                &[],
                false,
            ),
            |c, a, ctx| async move {
                let saida = match texto_opcional(&a, "saida").filter(|s| !s.trim().is_empty()) {
                    Some(s) => {
                        if !s.ends_with(".evpack") {
                            return Err(ToolError::new("o pacote precisa terminar em .evpack"));
                        }
                        c.sandbox.resolver_escrita(s)?
                    }
                    None => {
                        let nome = c.ler(|e| Ok(e.project().manifesto.nome.clone())).await?;
                        c.sandbox
                            .raiz()
                            .join(".evengia")
                            .join("pacotes")
                            .join(format!("{}.evpack", id_base(&nome)))
                    }
                };
                if let Some(p) = saida.parent() {
                    std::fs::create_dir_all(p).map_err(|e| ToolError::new(e.to_string()))?;
                }
                ctx.desfazer().antes_de_gravar(&saida)?;
                let destino = saida.clone();
                let r = c.ler(move |e| e.pack_project(&destino)).await?;
                ctx.desfazer().depois_de_gravar(&saida);
                let rel = c.sandbox.relativo(&saida);
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "Pacote `{rel}`: {} arquivo(s), {} → {} bytes{}.",
                        r.arquivos,
                        r.bytes_originais,
                        r.bytes_pacote,
                        if r.ignorados.is_empty() { String::new() } else { format!(" ({} ignorado(s))", r.ignorados.len()) }
                    ),
                    json!({ "saida": rel, "arquivos": r.arquivos, "bytes_originais": r.bytes_originais, "bytes_pacote": r.bytes_pacote, "ignorados": r.ignorados }),
                ))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "eras_avancar",
            G,
            "Avançar eras",
            "Avança o mundo agregado (clima, vegetação, populações, culturas) por anos simulados; com `snapshot`, grava ao fim um snapshot nomeado e a era na linha do tempo.",
            objeto(
                json!({
                    "anos": { "type": "number", "exclusiveMinimum": 0, "maximum": 1000000 },
                    "snapshot": { "type": "string" }
                }),
                &["anos"],
                false,
            ),
            |c, a, _ctx| async move {
                let anos = numero_ou(&a, "anos", 1.0);
                let snap = texto_opcional(&a, "snapshot").map(str::to_string);
                let r = c.mudar(move |e| e.fast_forward(anos, snap.as_deref())).await?;
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "{anos} ano(s) avançados em {:.2} s ({} blocos, {} passos de física); ano final {}, {}{}.",
                        r.segundos_parede,
                        r.relatorio.blocos,
                        r.relatorio.passos_fisica,
                        r.relatorio.ano_final,
                        r.relatorio.relogio,
                        r.snapshot.as_ref().map(|p| format!("; snapshot {}", crate::sandbox::caminho_exibicao(p))).unwrap_or_default()
                    ),
                    json!({ "relatorio": serde_json::to_value(&r.relatorio).unwrap_or_default(), "anos_mundo": r.estado.anos_mundo }),
                ))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "eras_abrir",
            G,
            "Abrir era",
            "Abre o mundo no ponto de uma era da linha do tempo (veja `eras_linha_do_tempo`).",
            objeto(json!({ "nome": { "type": "string" } }), &["nome"], false),
            |c, a, _ctx| async move {
                let nome = texto(&a, "nome")?.to_string();
                let n2 = nome.clone();
                let s = c.mudar(move |e| e.open_era(&n2)).await?;
                Ok(ToolOutput::texto(format!("Era '{nome}' aberta ({:.1} anos do mundo, passo {}).", s.anos_mundo, s.passo)))
            },
        )
        .destrutiva(),
    ]
}
