//! Criar arquivos do jogo com formato conferido: material físico, material visual, prefab e
//! importação de assets; e os modelos de jogo e projetos.

use std::path::{Path, PathBuf};

use exportar::procedencia::{Origem, Procedencia};
use game::GameRules;
use serde_json::{Value, json};
use world::prefab::PrefabDef;

use super::PROJETO_CRIAR;
use super::util::*;
use super::{Ctx, ferramenta};
use crate::criacao_livre::{self, PastasDoSistema, Veredito};
use crate::history::AUTOR_CLAUDE_ID;
use crate::modelos;
use crate::permissions::Risco;
use crate::tool::{ToolContext, ToolDef, ToolError, ToolGroup, ToolOutput};
use crate::troca::{self, Efeito};

/// Grava um arquivo do projeto com desfazer.
pub(crate) fn gravar(
    ctx: &ToolContext,
    caminho: &str,
    dados: &[u8],
    descricao: &str,
) -> Result<String, ToolError> {
    let real = ctx.sandbox().resolver_escrita(caminho)?;
    let rel = ctx.sandbox().relativo(&real);
    super::mudancas::tentou();
    let antes = std::fs::read(&real).ok();
    if antes.as_deref() == Some(dados) {
        return Ok(rel);
    }
    let bytes = |n: usize| json!(format!("{n} bytes"));
    super::mudancas::somar(vec![super::mudancas::Mudanca {
        onde: rel.clone(),
        antes: antes.map_or(Value::Null, |a| bytes(a.len())),
        depois: bytes(dados.len()),
    }]);
    let mut edicao = ctx.desfazer().abrir(AUTOR_CLAUDE_ID, descricao);
    edicao.antes(&real)?;
    if let Some(p) = real.parent() {
        std::fs::create_dir_all(p).map_err(|e| ToolError::new(format!("{rel}: {e}")))?;
    }
    crate::tools::arquivos::escrita_atomica(&real, dados)
        .map_err(|e| ToolError::new(format!("{rel}: {e}")))?;
    edicao.concluir();
    Ok(rel)
}

/// Nome para arquivo: minúsculas, sem acento nem separador de pasta.
pub(super) fn nome_de_arquivo(nome: &str) -> Result<String, ToolError> {
    let n: String = nome
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'ê' | 'è' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ô' | 'õ' | 'ò' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() || c == '-' => c,
            _ => '_',
        })
        .take(60)
        .collect();
    if n.chars().any(|c| c.is_ascii_alphanumeric()) {
        Ok(n)
    } else {
        Err(ToolError::new(format!("nome inválido: `{nome}`")))
    }
}

/// Regravar um material o escreve só com os campos que esta engine conhece: os outros se perderiam.
fn nao_perder_campos(real: &Path, rel: &str) -> Result<(), ToolError> {
    let Ok(texto) = std::fs::read_to_string(real) else {
        return Ok(());
    };
    let campos: Vec<String> = materials::parse_material(&texto, real)
        .diagnostics
        .iter()
        .filter_map(|d| {
            Some(format!(
                "`{}` (linha {})",
                d.unknown_field.as_ref()?,
                d.line
            ))
        })
        .collect();
    if campos.is_empty() {
        return Ok(());
    }
    Err(ToolError::new(format!(
        "`{rel}` tem campo que esta engine não conhece, e gravar por cima o apagaria: {}. Nada foi alterado. \
         Mude o arquivo com `arquivo_editar`, ou use outro nome",
        campos.join(", ")
    )))
}

const EXTENSOES: &[&str] = &[
    "png", "glb", "gltf", "fbx", "obj", "blend", "wav", "ogg", "mhm", "osim",
];

/// Confere a origem de uma importação e diz onde ela fica no projeto.
fn destino_do_asset(origem: &Path, nome: Option<&str>) -> Result<String, ToolError> {
    let ext = origem
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_lowercase)
        .filter(|e| EXTENSOES.contains(&e.as_str()))
        .ok_or_else(|| {
            ToolError::new(format!(
                "formato não aceito; use um destes: {}",
                EXTENSOES.join(", ")
            ))
        })?;
    let base = nome.or_else(|| origem.file_stem().and_then(|s| s.to_str()));
    let nome = nome_de_arquivo(base.unwrap_or("asset"))?;
    let pasta = if matches!(ext.as_str(), "wav" | "ogg") {
        "audio"
    } else {
        "assets"
    };
    Ok(format!("{pasta}/{nome}.{ext}"))
}

/// Caminho que pode sair do projeto: absoluto ou com `..`.
fn caminho_de_fora(v: Option<&Value>) -> bool {
    v.and_then(Value::as_str).is_some_and(|s| {
        let p = Path::new(s);
        p.is_absolute()
            || s.starts_with(['/', '\\'])
            || s.contains(':')
            || p.components().any(|c| c == std::path::Component::ParentDir)
    })
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    let mut v = arquivos(c);
    v.extend(projetos(c));
    v
}

fn arquivos(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "material_criar",
            ToolGroup::Modelagem,
            "Criar material físico",
            "Grava um material físico a partir de `base`, mudando só os campos de `mudancas` (a forma que `material_inspecionar` mostra).",
            objeto(
                json!({
                    "nome": { "type": "string" },
                    "base": { "type": "string", "description": "Material de partida (padrão: pedra)." },
                    "mudancas": { "type": "object" }
                }),
                &["nome"],
                false,
            ),
            |c, a, ctx| async move {
                let nome = nome_de_arquivo(materials::strip_mb_prefix(texto(&a, "nome")?))?;
                let rel = format!("materiais/{nome}.material.ron");
                nao_perder_campos(&ctx.sandbox().raiz().join(&rel), &rel)?;
                let base = texto_opcional(&a, "base").unwrap_or("pedra").to_string();
                let b2 = base.clone();
                let def = c
                    .ler(move |e| {
                        let reg = &e.world().materiais;
                        Ok(reg.try_id(materials::strip_mb_prefix(&b2)).map(|id| reg.get(id).clone()))
                    })
                    .await?
                    .ok_or_else(|| ToolError::new(format!("material base `{base}` não existe")))?;
                let mut j = serde_json::to_value(&def).map_err(|e| ToolError::new(e.to_string()))?;
                if let Some(m) = a.get("mudancas") {
                    mesclar(&mut j, m);
                }
                sem_nulos(&mut j);
                j["name"] = json!(nome);
                if a.pointer("/mudancas/display_name").is_none() {
                    j["display_name"] = json!(texto(&a, "nome")?.trim());
                }
                let novo: materials::MaterialDef = crate::campos::ler(&j, "mudancas")?;
                let ron = world::format::to_ron_pretty(&novo).map_err(|e| ToolError::new(e.to_string()))?;
                let rel = gravar(&ctx, &rel, ron.as_bytes(), &format!("material {nome}"))?;
                Ok(ToolOutput::texto_e_json(
                    format!("Material `{nome}` gravado em `{rel}` a partir de `{base}`."),
                    json!({ "nome": nome, "caminho": rel }),
                ))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "visual_criar",
            ToolGroup::Modelagem,
            "Criar material visual",
            "Grava `assets/<nome>.visual.ron`, o material PBR de um Modelo (só aparência; use em `visuais`). As texturas são PNG do projeto.",
            objeto(
                json!({
                    "nome": { "type": "string" },
                    "cor_base": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "RGBA linear, 0 a 1." },
                    "metalico": { "type": "number", "minimum": 0, "maximum": 1 },
                    "rugosidade": { "type": "number", "minimum": 0, "maximum": 1 },
                    "emissivo": { "type": "array", "items": { "type": "number" }, "minItems": 3, "maxItems": 3 },
                    "forca_normal": { "type": "number" },
                    "forca_oclusao": { "type": "number" },
                    "tex_cor": { "type": "string" },
                    "tex_metal_rug": { "type": "string", "description": "Rugosidade no G, metálico no B." },
                    "tex_normal": { "type": "string" },
                    "tex_oclusao": { "type": "string" },
                    "tex_emissivo": { "type": "string" },
                    "alfa": { "type": "string", "enum": ["Opaco", "Recorte", "Mistura"] },
                    "limiar_alfa": { "type": "number", "minimum": 0, "maximum": 1 },
                    "dois_lados": { "type": "string", "enum": ["auto", "sim", "nao"], "description": "Mostra o avesso das faces. `auto` (padrão): só nas malhas abertas." },
                    "sem_luz": { "type": "boolean" },
                    "pixelada": { "type": "boolean", "description": "Sem suavização (pixel art)." }
                }),
                &["nome"],
                false,
            ),
            |c, a, ctx| async move {
                let nome = nome_de_arquivo(texto(&a, "nome")?)?;
                let mut m: visual::ArquivoVisual = serde_json::from_value(a.clone())
                    .map_err(|e| ToolError::new(format!("material inválido: {e}")))?;
                for t in [
                    &mut m.tex_cor,
                    &mut m.tex_metal_rug,
                    &mut m.tex_normal,
                    &mut m.tex_oclusao,
                    &mut m.tex_emissivo,
                ]
                .into_iter()
                .flatten()
                {
                    let real = c.sandbox.resolver(t)?;
                    if !real.is_file() {
                        return Err(ToolError::new(format!("textura `{t}` não existe no projeto")));
                    }
                    *t = c.sandbox.relativo(&real);
                }
                let ron = world::format::to_ron_pretty(&m).map_err(|e| ToolError::new(e.to_string()))?;
                let rel = gravar(&ctx, &format!("assets/{nome}.visual.ron"), ron.as_bytes(), &format!("material visual {nome}"))?;
                Ok(ToolOutput::texto_e_json(format!("Material visual gravado em `{rel}`."), json!({ "caminho": rel })))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "prefab_criar",
            ToolGroup::Cena,
            "Criar prefab",
            "Grava um prefab a partir de entidades da cena (a primeira dá a origem) ou de uma `definicao` (params, entidades, game). A cena não muda; coloque com `prefab_colocar`.",
            objeto(
                json!({
                    "nome": { "type": "string" },
                    "descricao": { "type": "string" },
                    "categoria": { "type": "string" },
                    "entidades": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "definicao": { "type": "object" }
                }),
                &["nome"],
                false,
            ),
            |c, a, ctx| async move {
                let titulo = texto(&a, "nome")?.trim().to_string();
                let nome = nome_de_arquivo(&titulo)?;
                let ids: Vec<String> = a
                    .get("entidades")
                    .and_then(Value::as_array)
                    .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                let mut def = match (a.get("definicao"), ids.is_empty()) {
                    (Some(d), true) => {
                        let mut d = d.clone();
                        d["nome"] = json!(titulo);
                        let def: PrefabDef<GameRules> = crate::campos::ler(&d, "definicao")?;
                        for x in &def.entidades {
                            super::conferir::entidade_nova(x)?;
                        }
                        def
                    }
                    (None, false) => {
                        let mut def = PrefabDef::new(&titulo);
                        def.entidades = c
                            .ler(move |e| {
                                ids.iter()
                                    .map(|id| {
                                        e.scene().entidades.iter().find(|x| x.id == *id).cloned().ok_or_else(|| {
                                            api::ApiError::not_found(format!("entidade `{id}` não está na cena autoral"))
                                        })
                                    })
                                    .collect::<Result<Vec<_>, _>>()
                            })
                            .await?;
                        let origem = def.entidades[0].transform.translation;
                        for x in &mut def.entidades {
                            x.transform.translation -= origem;
                        }
                        def
                    }
                    _ => return Err(ToolError::new("informe `entidades` ou `definicao`, um só")),
                };
                if let Some(d) = texto_opcional(&a, "descricao") {
                    def.descricao = d.to_string();
                }
                if let Some(d) = texto_opcional(&a, "categoria") {
                    def.categoria = d.to_string();
                }
                let ron = def.to_ron_string().map_err(|e| ToolError::new(e.to_string()))?;
                let rel = gravar(&ctx, &format!("prefabs/{nome}.prefab.ron"), ron.as_bytes(), &format!("prefab {nome}"))?;
                let real = c.sandbox.resolver(&rel)?;
                let r = crate::validacao::validar(&[real], c.sandbox.raiz());
                let avisos: Vec<String> = r.diagnosticos.iter().map(ToString::to_string).collect();
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "Prefab `{rel}` gravado com {} entidade(s).{}",
                        def.entidades.len(),
                        if avisos.is_empty() { String::new() } else { format!("\n{}", avisos.join("\n")) }
                    ),
                    json!({ "caminho": rel, "diagnosticos": avisos }),
                ))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "asset_importar",
            ToolGroup::Modelagem,
            "Importar arquivo de asset",
            "Copia para o projeto um modelo (GLB, glTF, FBX, OBJ, .blend, .mhm, .osim), PNG, WAV ou OGG e registra a procedência. WAV entra no volume padrão do projeto, com o original guardado. `origem` fora do projeto pede confirmação.",
            objeto(
                json!({
                    "origem": { "type": "string" },
                    "nome": { "type": "string", "description": "Nome no projeto, sem extensão." },
                    "licenca": { "type": "string" },
                    "restricao": { "type": "string", "description": "Ex.: não comercial." },
                    "sobrescrever": { "type": "boolean" }
                }),
                &["origem"],
                false,
            ),
            |c, a, ctx| async move {
                let origem = texto(&a, "origem")?;
                // fora do projeto só chega aqui depois da confirmação do usuário
                let real = if caminho_de_fora(a.get("origem")) {
                    std::fs::canonicalize(origem).map_err(|e| ToolError::new(format!("{origem}: {e}")))?
                } else {
                    c.sandbox.resolver(origem)?
                };
                let rel = destino_do_asset(&real, texto_opcional(&a, "nome"))?;
                if !booleano(&a, "sobrescrever", false) && c.sandbox.resolver(&rel)?.exists() {
                    return Err(ToolError::new(format!("`{rel}` já existe; dê outro `nome` ou use `sobrescrever: true`")));
                }
                let mut dados = tokio::fs::read(&real).await.map_err(|e| ToolError::new(format!("{origem}: {e}")))?;
                let volume = if rel.to_lowercase().ends_with(".wav") {
                    super::assets::no_volume(c.sandbox.raiz(), &rel, &mut dados).await
                } else {
                    String::new()
                };
                let rel = gravar(&ctx, &rel, &dados, &format!("importar {rel}"))?;
                let registro = Procedencia::registrar(
                    c.sandbox.raiz(),
                    &rel,
                    Origem {
                        origem: "importado".into(),
                        licenca: texto_opcional(&a, "licenca").unwrap_or("").into(),
                        restricao: texto_opcional(&a, "restricao").unwrap_or("").into(),
                        pedido: real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                        data: crate::history::horario_iso(std::time::SystemTime::now()),
                        ..Origem::default()
                    },
                );
                let mut t = format!("`{rel}` importado ({} bytes).{volume}", dados.len());
                if let Err(e) = registro {
                    t.push_str(&format!(" Procedência não registrada: {e}."));
                }
                let resumo = conferir_modelo(c.sandbox.raiz(), &rel).await;
                if let Some((texto, _)) = &resumo {
                    t.push_str(texto);
                }
                Ok(ToolOutput::texto_e_json(
                    t,
                    json!({ "caminho": rel, "bytes": dados.len(), "modelo": resumo.map(|(_, j)| j) }),
                ))
            },
        )
        .aditiva()
        .com_risco(|a| Risco::fora_se(caminho_de_fora(a.get("origem")))),
        ferramenta(
            c,
            "licencas_listar",
            ToolGroup::Leitura,
            "Licenças dos assets",
            "Procedência de cada asset do projeto (origem, modelo que gerou, licença, restrição) e os avisos que a exportação vai dar.",
            sem_argumentos(),
            |c, _a, _ctx| async move {
                let raiz = c.sandbox.raiz();
                let p = Procedencia::ler(raiz).map_err(|e| ToolError::new(e.to_string()))?;
                let avisos = p.avisos(raiz);
                let mut t: String = p
                    .arquivos
                    .iter()
                    .map(|(k, o)| {
                        let licenca = if o.licenca.is_empty() { "não informada" } else { &o.licenca };
                        format!("- {k}: {}{} · licença: {licenca}\n", o.origem, if o.modelo.is_empty() { String::new() } else { format!(" por {}", o.modelo) })
                    })
                    .collect();
                if avisos.is_empty() {
                    t.push_str("Sem avisos.");
                } else {
                    t.push_str(&format!("Avisos:\n- {}", avisos.join("\n- ")));
                }
                Ok(ToolOutput::texto_e_json(t, json!({ "arquivos": p.arquivos, "avisos": avisos })))
            },
        )
        .somente_leitura(),
    ]
}

/// Abre um GLB ou glTF recém-chegado e resume o que há nele. Os outros formatos passam pelo Blender
/// na primeira vez que o jogo os usa, então não são abertos aqui.
pub(super) async fn conferir_modelo(raiz: &Path, rel: &str) -> Option<(String, Value)> {
    if !(rel.ends_with(".glb") || rel.ends_with(".gltf")) {
        return None;
    }
    let raiz = PathBuf::from(crate::sandbox::caminho_exibicao(raiz));
    let rel = rel.to_string();
    let r = tokio::task::spawn_blocking(move || import::modelo::importar(&raiz, &rel)).await;
    Some(match r {
        Ok(Ok(i)) => {
            let m = &i.modelo;
            let t = m.limites.max - m.limites.min;
            let clipes: Vec<&str> = m.clipes.iter().map(|c| c.nome.as_str()).collect();
            let avisos: Vec<String> = i.avisos.iter().map(ToString::to_string).collect();
            let mut texto = format!(
                " {} triângulos, {} material(is), {:.2}×{:.2}×{:.2} m, clipes: {}.",
                m.triangulos(),
                m.materiais.len(),
                t.x,
                t.y,
                t.z,
                if clipes.is_empty() {
                    "nenhum".to_string()
                } else {
                    clipes.join(", ")
                }
            );
            for a in &avisos {
                texto.push_str(&format!("\n- {a}"));
            }
            let dados = json!({
                "triangulos": m.triangulos(), "materiais": m.materiais.len(),
                "tamanho": [t.x, t.y, t.z], "clipes": clipes, "avisos": avisos,
            });
            (texto, dados)
        }
        Ok(Err(e)) => (
            format!(" O modelo não abre: {e}."),
            json!({ "erro": e.to_string() }),
        ),
        Err(e) => (
            format!(" O modelo não abre: {e}."),
            json!({ "erro": e.to_string() }),
        ),
    })
}

fn projetos(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "modelos_de_jogo",
            ToolGroup::Leitura,
            "Modelos de jogo",
            "Modelos de jogo prontos para começar (menu, HUD, som, save, vitória e derrota). Com `nome`, devolve o `ROTEIRO.md` dele: como estender.",
            objeto(json!({ "nome": { "type": "string" } }), &[], false),
            |_c, a, _ctx| async move {
                let l = modelos::listar();
                if let Some(n) = texto_opcional(&a, "nome") {
                    let m = achar_modelo(&l, n)?;
                    let t = std::fs::read_to_string(m.pasta.join("ROTEIRO.md"))
                        .map_err(|e| ToolError::new(format!("ROTEIRO.md de `{n}`: {e}")))?;
                    return Ok(ToolOutput::texto(t));
                }
                if l.is_empty() {
                    return Err(ToolError::new("esta instalação não tem a pasta templates/jogos"));
                }
                Ok(ToolOutput::texto_e_json(
                    l.iter().map(|m| format!("- `{}`: {}. {}", m.nome, m.titulo, m.descricao)).collect::<Vec<_>>().join("\n"),
                    json!({ "modelos": l.iter().map(|m| json!({ "nome": m.nome, "titulo": m.titulo, "descricao": m.descricao })).collect::<Vec<_>>() }),
                ))
            },
        )
        .somente_leitura(),
        ferramenta(
            c,
            PROJETO_CRIAR,
            ToolGroup::IaProjeto,
            "Criar projeto ou aplicar modelo",
            "Cria um projeto, básico ou de um de `modelos_de_jogo`. Em pasta de trabalho sem projeto, cria nela ou em `pasta` sem confirmação e sem trocar arquivos. Com projeto aberto, pede confirmação: aplica o modelo nele ou, com `pasta`, cria outro.",
            objeto(
                json!({
                    "modelo": { "type": "string", "description": "Nome de `modelos_de_jogo` (vazio = projeto básico)." },
                    "nome": { "type": "string", "description": "Nome do jogo, que vai também para o título do menu." },
                    "pasta": { "type": "string", "description": "Subpasta nova da pasta de trabalho. Com um projeto aberto: pasta nova, absoluta ou ao lado dele." },
                    "sobrescrever": { "type": "boolean" }
                }),
                &["nome"],
                false,
            ),
            |c, a, ctx| async move {
                let nome = texto(&a, "nome")?.trim().to_string();
                let modelo = texto_opcional(&a, "modelo").map(str::to_string);
                // decide de novo, agora na hora de gravar: a pasta pode ter mudado
                let raiz = c.sandbox.raiz().to_path_buf();
                match criacao_livre::avaliar(&raiz, &a, &PastasDoSistema::atuais()) {
                    Veredito::Livre(alvo) => return primeiro_projeto(&ctx, raiz, alvo, nome, modelo).await,
                    Veredito::Recusa(m) if ctx.dispensada => return Err(ToolError::recusa(m)),
                    _ if ctx.dispensada => {
                        return Err(ToolError::recusa("Recusado: a pasta de trabalho mudou durante a chamada; repita."));
                    }
                    _ => {}
                }
                let criar = move |pasta: &Path| api::criar_projeto(pasta, &nome, modelo.as_deref()).map_err(super::erro_api);
                if let Some(p) = texto_opcional(&a, "pasta") {
                    let pai = c.sandbox.raiz().parent().unwrap_or(c.sandbox.raiz());
                    let alvo = pai.join(p);
                    criar(&alvo)?;
                    let alvo = crate::sandbox::caminho_exibicao(&alvo);
                    return Ok(ToolOutput::texto_e_json(
                        format!("Projeto criado em {alvo}. Abra com `projeto_abrir`.\n\n{}", super::kit::resumo()),
                        json!({ "pasta": alvo }),
                    ));
                }
                let tmp = c.sandbox.raiz().join(".evengia").join(format!("modelo-{}", crate::util::novo_id_sessao()));
                let r = criar(&tmp).and_then(|_| aplicar_modelo(&ctx, &tmp, booleano(&a, "sobrescrever", false)));
                let _ = std::fs::remove_dir_all(&tmp);
                let Aplicado { arquivos: n, copia } = r?;
                let mut t = format!("Modelo aplicado neste projeto: {n} arquivo(s).");
                let mut dados = json!({ "arquivos": n });
                if let Some((trocados, pasta)) = copia {
                    let pasta = c.sandbox.relativo(&pasta);
                    t.push_str(&format!(
                        " Trocados: {}. O que havia neles ficou em `{pasta}`, com `indice.txt` dizendo a origem de cada um; diga isto ao usuário.",
                        troca::listar(&trocados)
                    ));
                    dados["trocados"] = json!(trocados);
                    dados["copia"] = json!(pasta);
                }
                t.push_str(&format!(
                    " Veja a cena inicial em `projeto_info` e abra com `cena_carregar`.\n\n{}",
                    super::kit::resumo()
                ));
                Ok(ToolOutput::texto_e_json(t, dados))
            },
        )
        .destrutiva()
        .com_risco(|a| Risco::fora_se(a.get("pasta").is_some_and(|p| !p.is_null()))),
        ferramenta(
            c,
            "projeto_abrir",
            ToolGroup::IaProjeto,
            "Abrir outro projeto",
            "Troca o projeto deste servidor (e do editor, se aberto). As permissões, o modo autônomo e o teto passam a ser os do outro projeto. Sempre pede confirmação do usuário.",
            objeto(json!({ "pasta": { "type": "string" } }), &["pasta"], false),
            |c, a, ctx| async move {
                let pai = c.sandbox.raiz().parent().unwrap_or(c.sandbox.raiz());
                let alvo = pai.join(texto(&a, "pasta")?);
                if !alvo.join(crate::launcher::MANIFESTO_PROJETO).is_file() {
                    return Err(ToolError::new(format!("{} não é um projeto da Evengia", alvo.display())));
                }
                let r = ctx.abrir_projeto(alvo).await?;
                Ok(ToolOutput::texto(r))
            },
        )
        .destrutiva()
        .com_risco(|_| Risco::ForaDoProjeto),
    ]
}

fn achar_modelo<'a>(
    l: &'a [modelos::ModeloJogo],
    nome: &str,
) -> Result<&'a modelos::ModeloJogo, ToolError> {
    l.iter().find(|m| m.nome == nome).ok_or_else(|| {
        let nomes: Vec<&str> = l.iter().map(|m| m.nome.as_str()).collect();
        ToolError::new(format!(
            "modelo `{nome}` não existe; há: {}",
            nomes.join(", ")
        ))
    })
}

/// O primeiro projeto da pasta de trabalho, sem trocar nada do que há nela.
async fn primeiro_projeto(
    ctx: &ToolContext,
    raiz: PathBuf,
    alvo: PathBuf,
    nome: String,
    modelo: Option<String>,
) -> crate::tool::ToolResult {
    let desfazer = ctx.desfazer().clone();
    let na_raiz = alvo == raiz;
    let feito = tokio::task::spawn_blocking(move || {
        criacao_livre::criar(&raiz, &alvo, &nome, modelo.as_deref(), &desfazer)
    })
    .await
    .map_err(|e| ToolError::new(e.to_string()))?
    .map_err(ToolError::new)?;
    let pasta = crate::sandbox::caminho_exibicao(&feito.pasta);
    let n = feito.arquivos.len();
    let seguir = if na_raiz {
        "É o projeto desta ligação: veja a cena inicial em `projeto_info` e abra com `cena_carregar`. `.mcp.json` e `.claude/` não foram criados nem mudados: são de quem ligou você.".to_string()
    } else {
        format!(
            "Esta ligação continua na pasta de cima: para trabalhar no projeto, `projeto_abrir` com `pasta: \"{pasta}\"` (o usuário confirma), ou peça a ele para abrir você nessa pasta."
        )
    };
    let mostra = feito.arquivos[..n.min(12)].join(", ");
    let mais = if n > 12 {
        format!(" e mais {}", n - 12)
    } else {
        String::new()
    };
    Ok(ToolOutput::texto_e_json(
        format!(
            "Projeto criado em {pasta}: {n} arquivos novos, nenhum trocado ({mostra}{mais}). {seguir}\nJogar, exportar e apagar continuam pedindo a confirmação do usuário.\n\n{}",
            super::kit::resumo()
        ),
        json!({ "pasta": pasta, "arquivos": n }),
    ))
}

/// O que `aplicar_modelo` fez.
struct Aplicado {
    arquivos: usize,
    /// Trocados, com a cópia do que havia.
    copia: Option<(Vec<String>, PathBuf)>,
}

/// Copia o projeto recém-criado em `de` para a raiz, com desfazer. Áreas protegidas (`.claude`,
/// `.mcp.json`) ficam como estão. O que já existia vai antes para uma cópia que fica em disco: o histórico da
/// engine some quando ela fecha.
fn aplicar_modelo(ctx: &ToolContext, de: &Path, sobrescrever: bool) -> Result<Aplicado, ToolError> {
    let mut pares = troca::comparar(ctx.sandbox(), de).map_err(ToolError::new)?;
    pares.retain(|p| p.efeito != Efeito::Igual);
    let saem: Vec<&troca::Par> = pares.iter().filter(|p| p.efeito == Efeito::Troca).collect();
    let nomes: Vec<String> = saem.iter().map(|p| p.rel.clone()).collect();
    if !sobrescrever {
        let outros: Vec<String> = nomes
            .iter()
            .filter(|r| *r != crate::launcher::MANIFESTO_PROJETO)
            .cloned()
            .collect();
        if !outros.is_empty() {
            return Err(ToolError::new(format!(
                "estes arquivos já existem com outro conteúdo; `sobrescrever: true` os troca, com a confirmação do usuário se ele já mudou algum: {}",
                troca::listar(&outros)
            )));
        }
    }
    // só sai o que estava na pergunta, ou o que a pessoa não mudou
    let mut fora = troca::da_pessoa(ctx.sandbox(), &nomes);
    fora.retain(|r| !ctx.trocas.contains(r));
    if !fora.is_empty() {
        return Err(ToolError::recusa(format!(
            "Recusado, e nada foi gravado: o projeto mudou depois da pergunta, e estes arquivos não estavam nela: {}. Repita.",
            troca::listar(&fora)
        )));
    }
    troca::cena_por_salvar(ctx.desfazer(), &nomes).map_err(ToolError::recusa)?;
    let copia = if saem.is_empty() {
        None
    } else {
        let reais: Vec<PathBuf> = saem.iter().map(|p| p.alvo.clone()).collect();
        let pasta = ctx
            .desfazer()
            .guardar_copia("aplicar um modelo de jogo", &reais)
            .map_err(|e| {
                ToolError::new(format!(
                    "nada foi trocado, porque a cópia do que existe falhou: {e}"
                ))
            })?;
        Some((nomes, pasta))
    };
    let mut edicao = ctx
        .desfazer()
        .abrir(AUTOR_CLAUDE_ID, "aplicar modelo de jogo")
        .com_copia();
    for p in &pares {
        edicao.antes(&p.alvo)?;
    }
    let mut feitos = 0;
    let mut falha = None;
    for p in &pares {
        let r = p
            .alvo
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::copy(&p.origem, &p.alvo));
        match r {
            Ok(_) => feitos += 1,
            Err(e) => {
                let onde = copia.as_ref().map_or(String::new(), |(_, c)| {
                    format!(
                        " O que havia está em `{}`; `desfazer` volta o que mudou.",
                        ctx.sandbox().relativo(c)
                    )
                });
                falha = Some(ToolError::new(format!("{}: {e}.{onde}", p.rel)));
                break;
            }
        }
    }
    // com falha no meio, o que já mudou também precisa poder ser desfeito
    edicao.concluir();
    falha.map_or(
        Ok(Aplicado {
            arquivos: feitos,
            copia,
        }),
        Err,
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nomes_nao_viram_caminhos() {
        assert_eq!(nome_de_arquivo("Pedra Mágica").unwrap(), "pedra_magica");
        assert_eq!(nome_de_arquivo("../../etc").unwrap(), "______etc");
        assert!(nome_de_arquivo("  ").is_err());
        assert!(nome_de_arquivo("../").is_err());
    }

    #[test]
    fn origem_de_fora_e_reconhecida() {
        for s in [
            "C:/x/a.glb",
            "C:a.glb",
            "\\\\srv\\a.glb",
            "/a.glb",
            "../a.glb",
            "assets/../../a.glb",
        ] {
            assert!(caminho_de_fora(Some(&json!(s))), "{s}");
        }
        assert!(!caminho_de_fora(Some(&json!("baixados/a.glb"))));
        assert!(!caminho_de_fora(None));
    }

    #[test]
    fn so_importa_formatos_de_asset() {
        assert_eq!(
            destino_do_asset(Path::new("x/Carro Azul.GLB"), None).unwrap(),
            "assets/carro_azul.glb"
        );
        assert_eq!(
            destino_do_asset(Path::new("tiro.wav"), Some("a/b")).unwrap(),
            "audio/a_b.wav"
        );
        assert!(destino_do_asset(Path::new("id_rsa"), None).is_err());
        assert!(destino_do_asset(Path::new("a.env"), None).is_err());
    }

    #[test]
    fn visual_volta_igual_do_ron() {
        let m: visual::ArquivoVisual = serde_json::from_value(
            json!({ "nome": "ouro", "metalico": 1.0, "tex_cor": "assets/o.png" }),
        )
        .unwrap();
        let t = world::format::to_ron_pretty(&m).unwrap();
        assert_eq!(
            world::format::from_ron_str::<visual::ArquivoVisual>(&t, "t").unwrap(),
            m
        );
    }
}
