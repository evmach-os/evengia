//! Ferramentas `blender_*`: operações do add-on próprio num Blender oculto ou aberto. O add-on só lê
//! e grava dentro do projeto; Python livre pede confirmação do usuário ou o modo autônomo.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use blender::{Blender, Modo, OP_PYTHON};
use exportar::procedencia::{Origem, Procedencia};
use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::history::AUTOR_CLAUDE_ID;
use crate::permissions::Risco;
use crate::tool::{Content, ToolDef, ToolError, ToolGroup, ToolOutput};

/// Argumentos de operação que podem ser o arquivo gravado.
const SAIDAS: &[&str] = &["arquivo", "destino", "saida"];

fn sessao(raiz: &Path) -> Result<Arc<Blender>, ToolError> {
    // sem o prefixo `\\?\`, que o Blender não entende
    let raiz = PathBuf::from(crate::sandbox::caminho_exibicao(raiz));
    blender::compartilhado(&raiz).map_err(|e| ToolError::new(e.to_string()))
}

/// Máximo de imagens no resultado de uma operação.
const IMAGENS_MAX: usize = 6;

/// Textos do resultado que podem ser arquivos.
fn textos(v: &Value, saida: &mut Vec<String>) {
    match v {
        Value::String(s) if !saida.contains(s) => saida.push(s.clone()),
        Value::Array(l) => l.iter().for_each(|x| textos(x, saida)),
        Value::Object(o) => o.values().for_each(|x| textos(x, saida)),
        _ => {}
    }
}

/// Anota a origem do que a operação gravou em `assets/`: feito aqui, sem licença de terceiros. O que já tem
/// registro (um modelo importado e editado) fica com o dele.
fn registrar_procedencia(sandbox: &crate::ProjectSandbox, v: &Value) {
    let mut nomes = Vec::new();
    textos(v, &mut nomes);
    let atual = Procedencia::ler(sandbox.raiz()).unwrap_or_default();
    for n in nomes.iter().filter(|n| n.starts_with("assets/")) {
        let existe = sandbox.resolver(n).is_ok_and(|p| p.is_file());
        if !existe || atual.arquivos.contains_key(n) {
            continue;
        }
        let origem = Origem {
            origem: "feito no Blender".into(),
            licenca: "do projeto".into(),
            data: crate::history::horario_iso(std::time::SystemTime::now()),
            ..Origem::default()
        };
        if let Err(e) = Procedencia::registrar(sandbox.raiz(), n, origem) {
            tracing::warn!("procedência de {n}: {e}");
        }
    }
}

/// PNG do projeto citados no resultado de uma operação, para quem pediu ver o que saiu.
fn imagens_do_resultado(sandbox: &crate::ProjectSandbox, v: &Value) -> Vec<(String, Vec<u8>)> {
    let mut nomes = Vec::new();
    textos(v, &mut nomes);
    nomes
        .into_iter()
        .filter(|n| n.to_lowercase().ends_with(".png"))
        .filter_map(|n| {
            let real = sandbox.resolver(&n).ok()?;
            Some((sandbox.relativo(&real), std::fs::read(real).ok()?))
        })
        .take(IMAGENS_MAX)
        .collect()
}

/// Arquivos soltos de uma pasta.
fn arquivos_em(pasta: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect()
}

fn e_python(a: &Value) -> bool {
    a.get("operacao").and_then(Value::as_str).map(str::trim) == Some(OP_PYTHON)
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "blender_estado",
            ToolGroup::Leitura,
            "Estado do Blender",
            "Diz se o Blender está instalado e ligado, a versão e as tarefas dele. Com `operacoes`, lista as operações do add-on com os argumentos (sem abrir o programa); `filtro` limita pelo nome.",
            objeto(
                json!({ "operacoes": { "type": "boolean" }, "filtro": { "type": "string" } }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let s = sessao(c.sandbox.raiz())?;
                let com_ops = booleano(&a, "operacoes", false);
                let filtro = texto_opcional(&a, "filtro").unwrap_or("").to_lowercase();
                tokio::task::spawn_blocking(move || {
                    let e = s.estado();
                    let mut t = match (&e.instalacao, &e.problema) {
                        (_, Some(p)) => format!("Blender indisponível: {p}."),
                        (Some(i), None) => format!(
                            "Blender {} instalado; {}.",
                            i.versao_texto(),
                            if e.conectado { "ligado" } else { "desligado (abre sozinho na primeira operação)" }
                        ),
                        (None, None) => "Blender não encontrado.".to_string(),
                    };
                    let mut dados = json!({ "estado": e });
                    if com_ops {
                        let ops: Vec<_> = blender::catalogo(None)
                            .map_err(|e| ToolError::new(e.to_string()))?
                            .into_iter()
                            .filter(|o| o.nome.to_lowercase().contains(&filtro))
                            .collect();
                        for o in &ops {
                            let args: Vec<String> = o
                                .argumentos
                                .iter()
                                .map(|(n, x)| {
                                    let mut s = format!(
                                        "\n    {n}{}: {}, {}",
                                        if x.obrigatorio { "" } else { "?" },
                                        x.tipo,
                                        x.descricao
                                    );
                                    if !x.opcoes.is_empty() {
                                        s.push_str(&format!(" [{}]", x.opcoes.join(" | ")));
                                    }
                                    if let Some(p) = x.padrao.as_ref().filter(|p| !p.is_null()) {
                                        s.push_str(&format!(" (padrão: {p})"));
                                    }
                                    s
                                })
                                .collect();
                            t.push_str(&format!("\n- {}: {}{}", o.nome, o.descricao, args.concat()));
                        }
                        dados["operacoes"] = json!(ops);
                        dados["receitas"] = blender::receitas(None).map_err(|e| ToolError::new(e.to_string()))?;
                    }
                    Ok(ToolOutput::texto_e_json(t, dados))
                })
                .await
                .map_err(|e| ToolError::new(e.to_string()))?
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "blender_executar",
            ToolGroup::Modelagem,
            "Executar no Blender",
            "Executa uma operação do add-on num Blender oculto e devolve uma tarefa. Lista com argumentos: `blender_estado` com `operacoes`. Caminhos do projeto; lá, Z é para cima. As imagens gravadas voltam no resultado: `render.previa` confere, `render.imagem` faz sprites e ícones, `uv.assar` texturas. Móveis e construções: `peca.montar` por medidas, `peca.mudar` e `peca.levar`. Exporte o resto com `arquivo.exportar`. `python.executar` roda Python livre e pede confirmação fora do modo autônomo.",
            objeto(
                json!({
                    "operacao": { "type": "string" },
                    "argumentos": { "type": "object" },
                    "limite_s": { "type": "integer", "minimum": 1, "maximum": 3600, "description": "Padrão: 300." }
                }),
                &["operacao"],
                false,
            ),
            |c, a, ctx| async move {
                let python = e_python(&a);
                let op = texto(&a, "operacao")?.trim().to_string();
                let args = a.get("argumentos").cloned().unwrap_or_else(|| json!({}));
                let prazo = Duration::from_secs(inteiro_opcional(&a, "limite_s").unwrap_or(300));
                let mut edicao = ctx.desfazer().abrir(AUTOR_CLAUDE_ID, format!("Blender: {op}"));
                for campo in SAIDAS {
                    if let Some(p) = texto_opcional(&args, campo) {
                        edicao.antes(&c.sandbox.resolver_escrita(p)?)?;
                    }
                }
                // operações que gravam vários arquivos numa pasta: o que já havia entra no desfazer
                // agora, e o que aparecer, no fim
                let pasta = match texto_opcional(&args, "pasta") {
                    Some(p) => Some(c.sandbox.resolver_escrita(p)?),
                    None => None,
                };
                let havia = pasta.as_deref().map(arquivos_em).unwrap_or_default();
                if pasta.is_some() {
                    for f in &havia {
                        edicao.antes(f)?;
                    }
                }
                let sandbox = c.sandbox.clone();
                let s = sessao(c.sandbox.raiz())?;
                let id = ctx.tarefas().iniciar("blender_executar", &format!("Blender: {op}"), move |and| async move {
                    // o Python fica liberado só durante a chamada autorizada, uma de cada vez
                    static VEZ: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
                    let vez = if python { Some(VEZ.lock().await) } else { None };
                    let r = tokio::task::spawn_blocking(move || {
                        if python {
                            s.permitir_python(true);
                        }
                        let r = s.iniciar(&op, args).and_then(|id| {
                            s.aguardar_com(id, prazo, |t| {
                                and.progresso(t.fracao, t.texto.clone());
                                !and.cancelada()
                            })
                        });
                        if python {
                            s.permitir_python(false);
                        }
                        r
                    })
                    .await;
                    drop(vez);
                    // mesmo com erro, a operação pode ter gravado algo
                    for f in pasta.as_deref().map(arquivos_em).unwrap_or_default() {
                        if !havia.contains(&f) {
                            edicao.criado(&f);
                        }
                    }
                    edicao.concluir();
                    let v = r
                        .map_err(|e| ToolError::new(format!("operação interrompida: {e}")))?
                        .map_err(|e| ToolError::new(e.to_string()))?;
                    registrar_procedencia(&sandbox, &v);
                    let imagens = imagens_do_resultado(&sandbox, &v);
                    let mut saida = ToolOutput::json(v);
                    for (nome, png) in imagens {
                        saida.conteudo.push(Content::texto(format!("`{nome}`:")));
                        saida.conteudo.push(Content::png(&png));
                    }
                    Ok(saida)
                });
                Ok(super::tarefas::iniciada(&id, "Operação enviada ao Blender"))
            },
        )
        .destrutiva()
        .com_risco(|a| if e_python(a) { Risco::Livre } else { Risco::Nenhum }),
        ferramenta(
            c,
            "blender_abrir",
            ToolGroup::Modelagem,
            "Abrir no Blender",
            "Abre o Blender com janela para o usuário trabalhar, com um modelo do projeto dentro se `caminho` for dado: ao salvar lá, o arquivo volta para o projeto e o jogo recarrega.",
            objeto(json!({ "caminho": { "type": "string" } }), &[], false),
            |c, a, ctx| async move {
                let rel = match texto_opcional(&a, "caminho").filter(|p| !p.trim().is_empty()) {
                    Some(p) => {
                        let real = c.sandbox.resolver_escrita(p)?;
                        if !real.is_file() {
                            return Err(ToolError::new(format!("`{p}` não existe no projeto")));
                        }
                        Some(c.sandbox.relativo(&real))
                    }
                    None => None,
                };
                let s = sessao(c.sandbox.raiz())?;
                let id = ctx.tarefas().iniciar("blender_abrir", "Abrir no Blender", move |_and| async move {
                    let t = match &rel {
                        Some(r) => format!("`{r}` aberto no Blender."),
                        None => "Blender aberto.".to_string(),
                    };
                    tokio::task::spawn_blocking(move || match rel {
                        Some(r) => s.enviar_objeto(&r).map(|_| ()),
                        None => s.abrir(Modo::Visivel),
                    })
                    .await
                    .map_err(|e| ToolError::new(e.to_string()))?
                    .map_err(|e| ToolError::new(e.to_string()))?;
                    Ok(ToolOutput::texto(t))
                });
                Ok(super::tarefas::iniciada(&id, "Abrindo o Blender"))
            },
        )
        .aditiva(),
    ]
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn imagens_citadas_no_resultado() {
        let pasta = std::env::temp_dir().join(format!("evengia-imagens-{}", std::process::id()));
        std::fs::create_dir_all(pasta.join("assets")).unwrap();
        std::fs::write(pasta.join("assets/a.png"), b"png").unwrap();
        let sandbox = crate::ProjectSandbox::new(&pasta).unwrap();
        let v = json!({ "arquivo": "assets/a.png", "x": ["assets/a.png", "../fora.png", "assets/b.png", 3] });
        let i = imagens_do_resultado(&sandbox, &v);
        assert_eq!(i.len(), 1);
        assert_eq!(i[0].0, "assets/a.png");
        std::fs::remove_dir_all(&pasta).ok();
    }

    #[test]
    fn python_livre_e_reconhecido_mesmo_com_espacos() {
        assert!(e_python(&json!({ "operacao": OP_PYTHON })));
        assert!(e_python(&json!({ "operacao": format!(" {OP_PYTHON} ") })));
        assert!(!e_python(&json!({ "operacao": "malha.booleana" })));
    }
}
