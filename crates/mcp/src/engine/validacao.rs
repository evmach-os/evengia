//! Grupo Validação: compilação dos scripts C# (`evengia-scripthost --check`), formatação
//! (`dotnet format`, se houver `.csproj`), validação de esquema de todos os RON do projeto e
//! análise da fase do jogo. Erros sempre com arquivo e linha.

use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};
use crate::validacao::{formatar_scripts, validar, validar_scripts};

const G: ToolGroup = ToolGroup::Validacao;

fn lista(diags: &[crate::validacao::Diagnostico], max: usize) -> String {
    let mut s = diags
        .iter()
        .take(max)
        .map(|d| d.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    if diags.len() > max {
        s.push_str(&format!("\n… e mais {}", diags.len() - max));
    }
    s
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "scripts_validar",
            G,
            "Validar scripts C#",
            "Compila os scripts C# de `scripts/` e devolve os erros e avisos com arquivo, linha e coluna (`scripts/Porta.cs:12:9: erro[CS0103]: ...`).",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let raiz = std::path::PathBuf::from(c.sandbox.raiz_exibicao());
                let r = tokio::task::spawn_blocking(move || validar_scripts(&raiz))
                    .await
                    .map_err(|e| ToolError::new(format!("verificação interrompida: {e}")))?
                    .map_err(ToolError::new)?;
                let erros = r.diagnosticos.iter().filter(|d| d.eh_erro()).count();
                let texto = if r.arquivos == 0 {
                    "Nenhum script C# em scripts/.".to_string()
                } else if r.diagnosticos.is_empty() {
                    format!("Scripts ok: {} arquivo(s) compilados sem erros ({} ms). {}", r.arquivos, r.duracao_ms, r.resumo)
                } else {
                    format!(
                        "{erros} erro(s), {} aviso(s) em {} arquivo(s):\n{}\n{}",
                        r.diagnosticos.len() - erros,
                        r.arquivos,
                        lista(&r.diagnosticos, 200),
                        r.resumo
                    )
                };
                Ok(ToolOutput::texto_e_json(
                    texto,
                    json!({ "ok": r.ok(), "arquivos": r.arquivos, "diagnosticos": r.diagnosticos, "codigo_saida": r.codigo_saida }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "scripts_formatar",
            G,
            "Formatar scripts C#",
            "Confere (ou aplica, com `aplicar`) `dotnet format` no `.csproj` do projeto, se houver.",
            objeto(json!({ "aplicar": { "type": "boolean" } }), &[], false),
            |c, a, ctx| async move {
                let raiz = std::path::PathBuf::from(c.sandbox.raiz_exibicao());
                let aplicar = booleano(&a, "aplicar", false);
                // o formatador escolhe sozinho o que muda
                let scripts: Vec<std::path::PathBuf> = walkdir::WalkDir::new(c.sandbox.raiz())
                    .into_iter()
                    .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".evengia" | "bin" | "obj")))
                    .filter_map(Result::ok)
                    .map(walkdir::DirEntry::into_path)
                    .filter(|p| aplicar && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("cs")))
                    .collect();
                for f in &scripts {
                    ctx.desfazer().antes_de_gravar(f)?;
                }
                let r = tokio::task::spawn_blocking(move || formatar_scripts(&raiz, aplicar))
                    .await
                    .map_err(|e| ToolError::new(format!("formatação interrompida: {e}")))?
                    .map_err(ToolError::new)?;
                for f in &scripts {
                    ctx.desfazer().depois_de_gravar(f);
                }
                let ok = r.codigo == 0;
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "dotnet format {} (código {}).\n{}{}",
                        if ok { if aplicar { "aplicado" } else { "sem mudanças pendentes" } } else { "encontrou problemas" },
                        r.codigo,
                        r.stdout.trim(),
                        r.stderr.trim()
                    ),
                    json!({ "ok": ok, "codigo": r.codigo }),
                ))
            },
        )
        .idempotente(),
        ferramenta(
            c,
            "projeto_validar",
            G,
            "Validar arquivos do projeto",
            "Valida os arquivos de dados do projeto, ou só os de `caminhos`. Cada problema sai como `arquivo:linha:coluna: erro[código]: mensagem`. Rode antes de dar algo por pronto.",
            objeto(
                json!({
                    "caminhos": { "type": "array", "items": { "type": "string" } },
                    "scripts": { "type": "boolean", "description": "Também compila os scripts C# (padrão: false)." }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let raiz = std::path::PathBuf::from(c.sandbox.raiz_exibicao());
                let mut alvos = Vec::new();
                for p in a.get("caminhos").and_then(Value::as_array).cloned().unwrap_or_default() {
                    let p = p.as_str().ok_or_else(|| ToolError::new("`caminhos` deve ser uma lista de textos"))?;
                    alvos.push(c.sandbox.resolver(p)?);
                }
                if alvos.is_empty() {
                    alvos.push(raiz.clone());
                }
                let com_scripts = booleano(&a, "scripts", false);
                let (mut rel, scripts) = tokio::task::spawn_blocking(move || {
                    let r = validar(&alvos, &raiz);
                    let s = com_scripts.then(|| validar_scripts(&raiz));
                    (r, s)
                })
                .await
                .map_err(|e| ToolError::new(format!("validação interrompida: {e}")))?;
                let mut extra = String::new();
                match scripts {
                    // o resumo conta também os erros de C#
                    Some(Ok(s)) => rel.diagnosticos.extend(s.diagnosticos),
                    Some(Err(e)) => extra = format!("\nScripts não verificados: {e}"),
                    None => {}
                }
                let diags = &rel.diagnosticos;
                let erros = diags.iter().filter(|d| d.eh_erro()).count();
                let texto = format!(
                    "{}{}{}",
                    if erros == 0 { "Validação ok: " } else { "Validação com erros: " },
                    rel.resumo(),
                    if diags.is_empty() { extra } else { format!("{extra}\n{}", lista(diags, 300)) }
                );
                Ok(ToolOutput::texto_e_json(
                    texto,
                    json!({ "ok": erros == 0, "erros": erros, "arquivos": rel.arquivos, "diagnosticos": diags, "ignorados": rel.ignorados }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "jogo_analisar",
            G,
            "Analisar a fase",
            "Análise estática das regras de jogo no jogo em andamento: objetivos bloqueados e a ordem possível, ciclos de dependência, vitória/derrota alcançáveis e referências quebradas (entidades, diálogos, roteiros).",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let a = c.ler(|e| Ok(e.analyze_game())).await?;
                let problemas: Vec<Value> = a
                    .problemas
                    .iter()
                    .map(|p| json!({ "gravidade": format!("{:?}", p.gravidade).to_lowercase(), "codigo": p.codigo, "local": p.local, "mensagem": p.mensagem }))
                    .collect();
                let mut texto = if a.simulacao {
                    format!(
                        "Cena de simulação (sem objetivos, vitória nem derrota: não há partida) · {} problema(s)",
                        a.problemas.len()
                    )
                } else {
                    format!(
                        "{} · vitória {} · derrota {} · {} problema(s)",
                        if a.ok() { "Fase sem erros" } else { "Fase com erros" },
                        if a.vitoria_alcancavel { "alcançável" } else { "INALCANÇÁVEL" },
                        if a.derrota_alcancavel { "alcançável" } else { "inalcançável" },
                        a.problemas.len()
                    )
                };
                if !a.ordem_objetivos.is_empty() {
                    texto.push_str(&format!("\nOrdem dos objetivos: {}", a.ordem_objetivos.join(" → ")));
                }
                for (o, m) in &a.objetivos_bloqueados {
                    texto.push_str(&format!("\nObjetivo bloqueado '{o}': {m}"));
                }
                for p in &a.problemas {
                    texto.push_str(&format!("\n{:?} [{}] {}: {}", p.gravidade, p.codigo, p.local, p.mensagem));
                }
                Ok(ToolOutput::texto_e_json(
                    texto,
                    json!({
                        "ok": a.ok(), "problemas": problemas, "ordem_objetivos": a.ordem_objetivos,
                        "objetivos_bloqueados": a.objetivos_bloqueados, "ciclos": a.ciclos,
                        "vitoria_alcancavel": a.vitoria_alcancavel, "derrota_alcancavel": a.derrota_alcancavel,
                        "simulacao": a.simulacao,
                    }),
                ))
            },
        )
        .somente_leitura(),
    ]
}
