//! Grupo Leitura: estado da engine, cena, entidades, corpos, partículas, materiais, logs,
//! histórico, câmeras, jogo, snapshots, scripts, eras e projeto. Nada aqui altera o projeto.

use std::fmt::Write as _;

use api::{EntityView, LogLevel};
use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::Leitura;

/// Entidade em JSON (resumida ou completa).
pub(crate) fn entidade_json(v: &EntityView, completa: bool) -> Value {
    let mut o = json!({
        "id": v.id,
        "nome": v.nome,
        "tipo": v.tipo,
        "tipo_mundo": v.tipo_mundo,
        "posicao": vec3_json(v.transform.translation),
        "vivo": v.vivo,
        "tags": v.tags,
        "autoral": v.autoral,
    });
    if let Some(g) = &v.grupo {
        o["grupo"] = json!(g);
    }
    if completa {
        o["transform"] = transform_json(&v.transform);
        o["vida"] = json!(v.vida);
        o["props"] = serde_json::to_value(&v.props).unwrap_or(Value::Null);
    }
    o
}

fn esquema_mundo() -> Value {
    json!({ "type": "string", "enum": ["jogo", "editor"], "description": "Padrão: o jogo aberto, se houver." })
}

/// A consulta é ao jogo aberto em janela, e não ao mundo do editor.
fn no_jogo(ctx: &crate::ToolContext, a: &Value) -> Result<bool, ToolError> {
    let aberto = ctx.jogo().atual().is_some();
    match texto_opcional(a, "mundo") {
        Some("editor") => Ok(false),
        Some("jogo") if !aberto => Err(ToolError::new(
            "o jogo não está aberto: abra com `jogo_abrir`",
        )),
        _ => Ok(aberto),
    }
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "engine_info",
            G,
            "Informações da engine",
            "Versão da engine e da API, projeto e cena abertos, dimensão (2D/3D), modo (editor/headless), capacidades (screenshot, rewind, scripts...) e o estado da simulação.",
            sem_argumentos(),
            |c, _a, ctx| async move {
                let versao = ctx.versao_protocolo();
                let (info, estado, cenas) = c
                    .ler(|e| Ok((e.info(), e.state(), e.project().scenes())))
                    .await?;
                let dados = json!({
                    "engine_version": info.versao_engine,
                    "api_version": info.versao_api,
                    "project_name": info.projeto,
                    "project_dir": crate::sandbox::caminho_exibicao(&info.pasta_projeto),
                    "scene": info.cena,
                    "dim": info.dim,
                    "mode": info.modo.as_str(),
                    "capabilities": info.capacidades,
                    "cenas_do_projeto": cenas,
                    "simulacao": {
                        "tocando": estado.tocando,
                        "passo": estado.passo,
                        "tempo_s": estado.tempo_s,
                        "particulas": estado.particulas,
                        "corpos": estado.corpos,
                    },
                    "mcp": {
                        "revisao_sessao": versao,
                        "revisoes_suportadas": crate::protocol::VERSOES_SUPORTADAS,
                        "engine_conectada": true,
                    },
                });
                let texto = format!(
                    "Evengia {} (API v{}) · projeto \"{}\" · cena {} ({}) · modo {} · {} partículas, passo {}, {}\nCapacidades: {}",
                    info.versao_engine,
                    info.versao_api,
                    info.projeto,
                    info.cena,
                    info.dim,
                    info.modo.as_str(),
                    estado.particulas,
                    estado.passo,
                    if estado.tocando { "tocando" } else { "pausada" },
                    info.capacidades.join(", ")
                );
                Ok(ToolOutput::texto_e_json(texto, dados))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "projeto_info",
            G,
            "Projeto aberto",
            "Manifesto do projeto (nome, versão da engine, cena inicial, configurações), cenas e prefabs.",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let (aberto, cenas, prefabs) = c
                    .ler(|e| {
                        let p = e.project();
                        Ok((p.manifesto.clone(), p.scenes(), p.prefabs()))
                    })
                    .await?;
                // o arquivo pode ter mudado depois de o projeto abrir, e é dele que o jogo parte
                let arquivo = c.sandbox.raiz().join(crate::launcher::MANIFESTO_PROJETO);
                let (m, aviso) = match std::fs::read_to_string(&arquivo)
                    .map_err(|e| e.to_string())
                    .and_then(|t| world::ProjectManifest::from_ron_str(&t).map_err(|e| e.to_string()))
                {
                    Ok(m) => (m, String::new()),
                    Err(e) => (
                        aberto,
                        format!("\nATENÇÃO: o manifesto gravado está com erro, e o que se vê é o de quando o projeto abriu: {e}"),
                    ),
                };
                let dados = json!({
                    "nome": m.nome,
                    "versao_engine": m.versao_engine,
                    "cena_inicial": m.cena_inicial,
                    "configuracoes": serde_json::to_value(&m.configuracoes).unwrap_or(Value::Null),
                    "dependencias_externas": serde_json::to_value(&m.dependencias_externas).unwrap_or(Value::Null),
                    "cenas": cenas,
                    "prefabs": prefabs,
                });
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "Projeto \"{}\" (engine {}), cena inicial {}\nCenas: {}\nPrefabs: {}{aviso}",
                        m.nome,
                        m.versao_engine,
                        m.cena_inicial,
                        cenas.join(", "),
                        prefabs.join(", ")
                    ),
                    dados,
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "cena_ler",
            G,
            "Ler a cena",
            "O que há na cena aberta: caminho, nome, dimensão e objetos, como serão salvos. Com o texto RON completo, se pedido.",
            objeto(
                json!({
                    "incluir_texto": { "type": "boolean", "description": "Inclui o RON da cena (padrão: true)." },
                    "max_caracteres": { "type": "integer", "minimum": 1000, "description": "Corta o RON neste tamanho (padrão: 60000)." }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let incluir = booleano(&a, "incluir_texto", true);
                let max = inteiro_opcional(&a, "max_caracteres").unwrap_or(60_000) as usize;
                let (caminho, texto, nome, dim, ids, dirty) = c
                    .ler(|e| {
                        let (caminho, texto) = e.scene_text()?;
                        let s = e.scene();
                        let ids: Vec<(String, String)> = s
                            .entidades
                            .iter()
                            .map(|x| (x.id.clone(), x.kind.name().to_string()))
                            .collect();
                        Ok((
                            caminho,
                            texto,
                            s.nome.clone(),
                            format!("{:?}", s.dim),
                            ids,
                            e.editor().history().len(),
                        ))
                    })
                    .await?;
                let mut saida = format!(
                    "Cena `{caminho}` \"{nome}\" ({dim}), {} entidades: {}\nHistórico de edição: {dirty} entradas.",
                    ids.len(),
                    ids.iter()
                        .map(|(i, k)| format!("{i} ({k})"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                if incluir {
                    let n = texto.chars().count();
                    let corpo: String = texto.chars().take(max).collect();
                    let _ = write!(saida, "\n\n{corpo}");
                    if n > max {
                        let _ = write!(saida, "\n… (cortado em {max} de {n} caracteres)");
                    }
                }
                Ok(ToolOutput::texto_e_json(
                    saida,
                    json!({
                        "caminho": caminho,
                        "nome": nome,
                        "dim": dim,
                        "entidades": ids.iter().map(|(i, k)| json!({"id": i, "tipo": k})).collect::<Vec<_>>(),
                    }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "entidades_listar",
            G,
            "Listar entidades",
            "Objetos da cena, com posição: lista tudo ou filtra por tipo (`player`, `npc`, `body`, `asset`, `light`, `camera`, `trigger`...) e etiqueta.",
            objeto(
                json!({
                    "tipo": { "type": "string" },
                    "tag": { "type": "string" },
                    "limite": { "type": "integer", "minimum": 1, "maximum": 5000, "description": "Padrão: 300." }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let tipo = texto_opcional(&a, "tipo").unwrap_or("").to_string();
                let tag = texto_opcional(&a, "tag").unwrap_or("").to_string();
                let limite = inteiro_opcional(&a, "limite").unwrap_or(300) as usize;
                let lista = c.ler(move |e| Ok(e.entities(&tipo, &tag))).await?;
                let total = lista.len();
                let mut linhas = Vec::new();
                let mut itens = Vec::new();
                for v in lista.iter().take(limite) {
                    let p = v.transform.translation;
                    linhas.push(format!(
                        "{} \"{}\" [{}] em ({:.2}, {:.2}, {:.2}){}{}",
                        v.id,
                        v.nome,
                        v.tipo,
                        p.x,
                        p.y,
                        p.z,
                        if v.vivo { "" } else { " (morta)" },
                        if v.tags.is_empty() {
                            String::new()
                        } else {
                            format!(" #{}", v.tags.join(" #"))
                        }
                    ));
                    itens.push(entidade_json(v, false));
                }
                let mut texto = format!("{total} entidade(s):\n{}", linhas.join("\n"));
                if total > limite {
                    let _ = write!(texto, "\n… (mostrando {limite}; use `limite`, `tipo` ou `tag`)");
                }
                Ok(ToolOutput::texto_e_json(
                    texto,
                    json!({ "total": total, "entidades": itens }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "entidade_inspecionar",
            G,
            "Inspecionar entidade",
            "Tudo sobre um objeto da cena, pelo id: posição, vida, etiquetas, propriedades de jogo, grupo e a definição na cena.",
            objeto(json!({ "id": { "type": "string" } }), &["id"], false),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let (v, def) = c
                    .ler(move |e| {
                        let v = e.entity(&id)?;
                        let def = e
                            .scene()
                            .entity(&id)
                            .and_then(|d| serde_json::to_value(d).ok());
                        Ok((v, def))
                    })
                    .await?;
                let mut dados = entidade_json(&v, true);
                if let Some(d) = def {
                    dados["definicao"] = d;
                }
                Ok(ToolOutput::json(dados))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "superficie_em",
            G,
            "Achar onde apoiar",
            "O que há embaixo de um ponto (x, z): a primeira superfície de cima para baixo, com altura, normal, entidade e material. Para apoiar algo, use a altura de `ponto` em `modelo_colocar`. Sob um teto, comece abaixo dele com `de_altura`.",
            objeto(
                json!({
                    "x": { "type": "number" },
                    "z": { "type": "number" },
                    "de_altura": { "type": "number", "description": "Altura de onde olhar para baixo, m (padrão: 200)." },
                    "ignorar": { "type": "array", "items": { "type": "string" }, "description": "Ids a atravessar, como o do próprio objeto que vai mudar de lugar." }
                }),
                &["x", "z"],
                false,
            ),
            |c, a, _ctx| async move {
                /// Até onde procura abaixo da altura zero, m.
                const FUNDO: f32 = 1000.0;
                let de = numero_ou(&a, "de_altura", 200.0) as f32;
                let origem = glam::Vec3::new(
                    numero_ou(&a, "x", 0.0) as f32,
                    de,
                    numero_ou(&a, "z", 0.0) as f32,
                );
                let ignorar: Vec<String> = a
                    .get("ignorar")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                let r = c
                    .mudar(move |e| {
                        for id in &ignorar {
                            e.entity(id)?;
                        }
                        let ids: Vec<&str> = ignorar.iter().map(String::as_str).collect();
                        let alcance = (de + FUNDO).max(1.0);
                        e.raio(origem, glam::Vec3::NEG_Y, alcance, &ids)
                    })
                    .await?;
                let Some(r) = r else {
                    return Ok(ToolOutput::texto_e_json(
                        format!("Nada embaixo de ({}, {}) a partir de {de} m.", origem.x, origem.z),
                        json!({ "achou": false }),
                    ));
                };
                let em = if r.entidade.is_empty() {
                    "terreno ou material solto".to_string()
                } else {
                    format!("`{}`", r.entidade)
                };
                Ok(ToolOutput::texto_e_json(
                    format!("Superfície a {:.3} m de altura: {em}, material {}.", r.ponto.y, r.material),
                    json!({
                        "achou": true,
                        "ponto": vec3_json(r.ponto),
                        "normal": vec3_json(r.normal),
                        "entidade": r.entidade,
                        "material": r.material,
                    }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "corpo_inspecionar",
            G,
            "Inspecionar corpo articulado",
            "Ossos, músculos (ativação, tensão), ângulos das juntas, centro de massa, apoio, dor e temperatura de um corpo articulado.",
            objeto(json!({ "id": { "type": "string" } }), &["id"], false),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let info = c.ler(move |e| e.inspect_body(&id)).await?;
                Ok(ToolOutput::json(
                    serde_json::to_value(&info).unwrap_or(Value::Null),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "particulas_ler",
            G,
            "Ler partículas",
            "Partículas vivas numa caixa (ou todas): resumo por material (quantidade, temperatura e umidade médias) e, até `limite`, a lista com posição, material, temperatura e umidade.",
            objeto(
                json!({
                    "min": esquema_vec3("Canto mínimo da caixa."),
                    "max": esquema_vec3("Canto máximo da caixa."),
                    "limite": { "type": "integer", "minimum": 0, "maximum": 5000, "description": "Partículas listadas (padrão: 50; 0 = só o resumo)." }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let caixa = match (vec3_opcional(&a, "min")?, vec3_opcional(&a, "max")?) {
                    (Some(a), Some(b)) => Some((a, b)),
                    (None, None) => None,
                    _ => return Err(ToolError::new("informe `min` e `max` juntos")),
                };
                let limite = inteiro_opcional(&a, "limite").unwrap_or(50) as usize;
                let lote = c.ler(move |e| Ok(e.read_particles(caixa, 0))).await?;
                let mut por_material: std::collections::BTreeMap<String, (usize, f64, f64)> =
                    Default::default();
                for (i, m) in lote.materiais.iter().enumerate() {
                    let ent = por_material.entry(m.clone()).or_default();
                    ent.0 += 1;
                    ent.1 += lote.temperaturas[i] as f64;
                    ent.2 += lote.umidades[i] as f64;
                }
                let resumo: Vec<Value> = por_material
                    .iter()
                    .map(|(m, (n, t, u))| {
                        json!({
                            "material": m,
                            "quantidade": n,
                            "temperatura_media": t / *n as f64,
                            "umidade_media": u / *n as f64,
                        })
                    })
                    .collect();
                let lista: Vec<Value> = (0..lote.ids.len().min(limite))
                    .map(|i| {
                        json!({
                            "id": lote.ids[i],
                            "posicao": [lote.posicoes[3*i], lote.posicoes[3*i+1], lote.posicoes[3*i+2]],
                            "material": lote.materiais[i],
                            "temperatura": lote.temperaturas[i],
                            "umidade": lote.umidades[i],
                        })
                    })
                    .collect();
                let texto = format!(
                    "{} partícula(s){}. Por material: {}",
                    lote.ids.len(),
                    if caixa.is_some() { " na caixa" } else { "" },
                    por_material
                        .iter()
                        .map(|(m, (n, t, _))| format!("{m} {n} ({:.1} °C)", t / *n as f64))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                Ok(ToolOutput::texto_e_json(
                    texto,
                    json!({ "total": lote.ids.len(), "por_material": resumo, "particulas": lista }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "material_inspecionar",
            G,
            "Inspecionar material",
            "Parâmetros físicos, térmicos e visuais de um material carregado (biblioteca padrão + `materiais/` do projeto). Sem `nome`, lista os materiais disponíveis.",
            objeto(json!({ "nome": { "type": "string" } }), &[], false),
            |c, a, _ctx| async move {
                let nome = texto_opcional(&a, "nome").map(str::to_string);
                let r = c
                    .ler(move |e| {
                        let reg = &e.world().materiais;
                        Ok(match nome {
                            None => Err(reg.names().map(str::to_string).collect::<Vec<_>>()),
                            Some(n) => {
                                let n = materials::strip_mb_prefix(&n).to_string();
                                match reg.try_id(&n) {
                                    Some(id) => Ok(serde_json::to_value(reg.get(id)).unwrap_or(Value::Null)),
                                    None => Err(reg.names().map(str::to_string).collect::<Vec<_>>()),
                                }
                            }
                        })
                    })
                    .await?;
                match r {
                    Ok(def) => Ok(ToolOutput::json(def)),
                    Err(nomes) => Ok(ToolOutput::texto_e_json(
                        format!(
                            "{} material(is) carregado(s): {}",
                            nomes.len(),
                            nomes.join(", ")
                        ),
                        json!({ "materiais": nomes }),
                    )),
                }
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "simulacao_estado",
            G,
            "Estado e métricas da simulação",
            "Tocando/pausada, passo, tempo, velocidade, partículas, restrições, corpos, hash, hora do dia e métricas (massa, energias, custo do passo, regiões dos níveis de detalhe).",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let (s, m) = c.ler(|e| Ok((e.state(), e.metrics()))).await?;
                let dados = json!({
                    "tocando": s.tocando, "passo": s.passo, "tempo_s": s.tempo_s, "velocidade": s.velocidade,
                    "particulas": s.particulas, "restricoes": s.restricoes, "corpos": s.corpos,
                    "hash": format!("{:016x}", s.hash), "anos_mundo": s.anos_mundo,
                    "hora_do_dia": s.hora_do_dia, "dia_do_ano": s.dia_do_ano,
                    "metricas": {
                        "massa_total": m.massa_total, "energia_cinetica": m.energia_cinetica,
                        "energia_potencial": m.energia_potencial, "energia_termica": m.energia_termica,
                        "passo_ms": m.passo_ms, "passo_ms_medio": m.passo_ms_medio,
                        "regioes_ativas": m.regioes_ativas, "regioes_reduzidas": m.regioes_reduzidas,
                        "regioes_agregadas": m.regioes_agregadas, "passos_descartados": m.passos_descartados,
                    }
                });
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "{} · passo {} · {:.2} s · ×{} · {} partículas, {} restrições, {} corpos · {:.1} h, dia {:.0} · passo {:.2} ms (média {:.2} ms) · energia cinética {:.2} J",
                        if s.tocando { "Tocando" } else { "Pausada" },
                        s.passo, s.tempo_s, s.velocidade, s.particulas, s.restricoes, s.corpos,
                        s.hora_do_dia, s.dia_do_ano, m.passo_ms, m.passo_ms_medio, m.energia_cinetica
                    ),
                    dados,
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "logs_ler",
            G,
            "Ler logs da engine",
            "Últimas linhas de log da engine (simulação, mundo, scripts, gRPC), a partir de um nível.",
            objeto(
                json!({
                    "max": { "type": "integer", "minimum": 1, "maximum": 2000, "description": "Padrão: 100." },
                    "nivel": { "type": "string", "enum": ["trace", "debug", "info", "warn", "error"], "description": "Nível mínimo (padrão: info)." }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let max = inteiro_opcional(&a, "max").unwrap_or(100) as usize;
                let nivel = LogLevel::parse(texto_opcional(&a, "nivel").unwrap_or("info"))
                    .unwrap_or(LogLevel::Info);
                let linhas = c.ler(move |e| Ok(e.logs(max, nivel))).await?;
                let texto = linhas
                    .iter()
                    .map(|l| format!("[{}] {} {}: {}", l.horario_ms, l.nivel.as_str(), l.origem, l.mensagem))
                    .collect::<Vec<_>>()
                    .join("\n");
                Ok(ToolOutput::texto(if texto.is_empty() {
                    "Nenhuma linha de log nesse nível.".to_string()
                } else {
                    texto
                }))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "historico_edicao",
            G,
            "Histórico de edição da cena",
            "Passos do desfazer da cena, com autor (`user`, `claude`, `script`, `ai-builder`), descrição e se foi desfeito. Use para conferir o que o Claude mudou antes de `desfazer`.",
            objeto(
                json!({ "limite": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Padrão: 30 (os mais recentes)." } }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let limite = inteiro_opcional(&a, "limite").unwrap_or(30) as usize;
                let h = c.ler(|e| Ok(e.history().clone())).await?;
                let inicio = h.entradas.len().saturating_sub(limite);
                let ultimas = &h.entradas[inicio..];
                let texto = if ultimas.is_empty() {
                    "Histórico de edição vazio.".to_string()
                } else {
                    ultimas
                        .iter()
                        .map(|x| {
                            format!(
                                "#{} [{}] {}{}",
                                x.indice,
                                x.autor.as_str(),
                                x.descricao,
                                if x.desfeita { " (desfeita)" } else { "" }
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                Ok(ToolOutput::texto_e_json(
                    texto,
                    json!({ "total": h.entradas.len(), "entradas": serde_json::to_value(ultimas).unwrap_or(Value::Null) }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "cameras_listar",
            G,
            "Listar câmeras",
            "Câmeras do mundo (id, nome, modo, campo de visão) e qual está ativa.",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let cams = c.ler(|e| Ok(e.cameras())).await?;
                let itens: Vec<Value> = cams
                    .iter()
                    .map(|x| {
                        json!({
                            "id": x.id, "nome": x.nome, "ativa": x.ativa, "fov_deg": x.fov_deg,
                            "modo": serde_json::from_str::<Value>(&x.modo_json).unwrap_or(Value::Null),
                        })
                    })
                    .collect();
                Ok(ToolOutput::texto_e_json(
                    cams.iter()
                        .map(|x| format!("{}{} \"{}\" {}", x.id, if x.ativa { " (ativa)" } else { "" }, x.nome, x.modo_json))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    json!({ "cameras": itens }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "jogo_estado",
            G,
            "Estado do jogo",
            "Variáveis, objetivos (`locked`, `active`, `done`, `failed`), resultado, diálogo, música e, com `inventario_de`, o inventário de uma entidade. Com o jogo aberto em janela, são os dele, e `jogo_aberto` traz a situação da janela; senão, os do mundo do editor. `mundo` diz de qual.",
            objeto(json!({ "inventario_de": { "type": "string" }, "mundo": esquema_mundo() }), &[], false),
            |c, a, ctx| async move {
                let quem = texto_opcional(&a, "inventario_de").map(str::to_string);
                if no_jogo(&ctx, &a)? {
                    let aberto = super::jogo_real::situacao(ctx.jogo()).await?;
                    // carregando ou parado num erro, não há mundo para ler: quem espera a carga vê só isto
                    if aberto["carregando"] == true || aberto["erro"].as_str().is_some_and(|e| !e.is_empty()) {
                        return Ok(ToolOutput::json(json!({ "mundo": "jogo", "jogo_aberto": aberto })));
                    }
                    let m = super::jogo_real::mundo(ctx.jogo(), Vec::new(), quem).await?;
                    return Ok(ToolOutput::json(json!({
                        "mundo": "jogo",
                        "jogo_aberto": aberto,
                        "variaveis": m.variaveis,
                        "objetivos": m.objetivos,
                        "resultado": m.resultado,
                        "dialogo": m.dialogo,
                        "musica": m.musica,
                        "inventario": m.inventario,
                    })));
                }
                let (vars, (objs, outcome), dialogo, musica, inv) = c
                    .ler(move |e| {
                        Ok((
                            e.vars(),
                            e.objectives(),
                            e.dialog(),
                            e.music_state(),
                            quem.map(|q| e.inventory(&q)),
                        ))
                    })
                    .await?;
                let objetivos: Vec<Value> = objs
                    .iter()
                    .map(|o| {
                        json!({
                            "id": o.id, "titulo": o.titulo, "situacao": format!("{:?}", o.status).to_lowercase(),
                            "opcional": o.opcional, "depende_de": o.depende_de,
                        })
                    })
                    .collect();
                let aberto = if ctx.jogo().atual().is_some() {
                    Some(super::jogo_real::situacao(ctx.jogo()).await?)
                } else {
                    None
                };
                let dados = json!({
                    "mundo": "editor",
                    "jogo_aberto": aberto,
                    "variaveis": serde_json::to_value(&vars).unwrap_or(Value::Null),
                    "objetivos": objetivos,
                    "resultado": serde_json::to_value(&outcome).unwrap_or(Value::Null),
                    "dialogo": serde_json::to_value(&dialogo).unwrap_or(Value::Null),
                    "musica": musica,
                    "inventario": serde_json::to_value(&inv).unwrap_or(Value::Null),
                });
                Ok(ToolOutput::json(dados))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "jogo_avaliar",
            G,
            "Avaliar condição",
            "Valor de uma expressão: `pos(\"jogador\")`, `distance(\"jogador\",\"porta\") < 2`, `var(\"chaves\") >= 2`. Com o jogo aberto em janela, vale nele; senão, no mundo do editor. A resposta diz em qual. Linguagem: `guia` `formatos 6`.",
            objeto(json!({ "expressao": { "type": "string" }, "mundo": esquema_mundo() }), &["expressao"], false),
            |c, a, ctx| async move {
                let expr = texto(&a, "expressao")?.to_string();
                if no_jogo(&ctx, &a)? {
                    let m = super::jogo_real::mundo(ctx.jogo(), vec![expr.clone()], None).await?;
                    let v = m.valores.into_iter().next().unwrap_or_default();
                    if !v.erro.is_empty() {
                        return Err(ToolError::new(format!("expressão inválida: {}", v.erro)));
                    }
                    return Ok(ToolOutput::texto_e_json(
                        format!("{expr} = {} (no jogo aberto, passo {})", v.valor, m.passo),
                        json!({ "valor": v.valor, "verdadeiro": v.verdadeiro, "mundo": "jogo", "passo": m.passo }),
                    ));
                }
                let e2 = expr.clone();
                let r = c.ler(move |e| Ok(e.evaluate(&e2))).await?;
                match r {
                    Ok(v) => Ok(ToolOutput::texto_e_json(
                        format!("{expr} = {} (no mundo do editor)", valor_json(&v)),
                        json!({ "valor": valor_json(&v), "verdadeiro": v.truthy(), "mundo": "editor" }),
                    )),
                    Err(m) => Err(ToolError::new(format!("expressão inválida: {m}"))),
                }
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "snapshots_listar",
            G,
            "Listar snapshots",
            "Snapshots nomeados gravados (passo, anos do mundo, tamanho), os guardados em memória (checkpoints) e os passos disponíveis para voltar no tempo.",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let (lista, memoria, passos) = c
                    .ler(|e| Ok((e.snapshots()?, e.memory_snapshots(), e.rewind_steps())))
                    .await?;
                let itens: Vec<Value> = lista
                    .iter()
                    .map(|s| json!({"nome": s.nome, "passo": s.passo, "anos_mundo": s.anos_mundo, "tamanho": s.tamanho}))
                    .collect();
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "{} snapshot(s): {}\nEm memória: {}\nVoltar no tempo: {} ponto(s)",
                        lista.len(),
                        lista.iter().map(|s| format!("{} (passo {})", s.nome, s.passo)).collect::<Vec<_>>().join(", "),
                        memoria.join(", "),
                        passos.len()
                    ),
                    json!({ "snapshots": itens, "em_memoria": memoria, "passos_voltar": passos }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "scripts_estado",
            G,
            "Estado dos scripts C#",
            "O que o host de scripts C# reportou na última compilação (estado, scripts carregados, diagnósticos). No modo headless não há host rodando: use `scripts_validar` para compilar.",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let s = c.ler(|e| Ok(e.script_status())).await?;
                let diags: Vec<Value> = s
                    .diagnosticos
                    .iter()
                    .map(|d| json!({"arquivo": d.arquivo, "linha": d.linha, "coluna": d.coluna, "severidade": d.severidade, "codigo": d.codigo, "mensagem": d.mensagem}))
                    .collect();
                let texto = if s.host.is_empty() {
                    "Nenhum host de scripts reportou nesta sessão (use `scripts_validar`).".to_string()
                } else {
                    format!(
                        "Host {}: {} · scripts: {} · {} diagnóstico(s){}",
                        s.host,
                        s.estado,
                        s.scripts.join(", "),
                        s.diagnosticos.len(),
                        s.diagnosticos.iter().map(|d| format!("\n{d}")).collect::<String>()
                    )
                };
                Ok(ToolOutput::texto_e_json(
                    texto,
                    json!({ "host": s.host, "estado": s.estado, "scripts": s.scripts, "diagnosticos": diags, "recargas": s.recargas }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            "eras_linha_do_tempo",
            G,
            "Linha do tempo das eras",
            "Eras gravadas do projeto (nome, passo, anos do mundo, ano e dia), para abrir com `eras_abrir`.",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let eras = c.ler(|e| e.timeline()).await?;
                Ok(ToolOutput::texto_e_json(
                    if eras.is_empty() {
                        "Nenhuma era gravada.".to_string()
                    } else {
                        eras.iter()
                            .map(|x| format!("{}: {:.1} anos (ano {}), passo {}", x.nome, x.anos_mundo, x.ano, x.passo))
                            .collect::<Vec<_>>()
                            .join("\n")
                    },
                    json!({ "eras": serde_json::to_value(&eras).unwrap_or(Value::Null) }),
                ))
            },
        )
        .somente_leitura(),
    ]
}
