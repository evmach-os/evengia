//! Grupo Modelagem: formas SDF, geradores (terreno, árvore, rocha, corpo e os demais),
//! importação de glTF/.mhm/.osim e geração de mundo. Tudo vira operação de cena com autor Claude.

use serde_json::{Value, json};
use sim_core::Transform;
use world::scene::{EntityKind, SceneEntity};
use world::{Author, SceneOp};

use super::util::*;
use super::{Ctx, ferramenta, saida_aplicada};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput, ToolResult};

const G: ToolGroup = ToolGroup::Modelagem;

/// Etiquetas pedidas (`tags`) mais `no_chao` se `assentar`.
fn etiquetas(a: &Value, assentar_padrao: bool) -> Vec<String> {
    let mut tags: Vec<String> = a
        .get("tags")
        .and_then(Value::as_array)
        .map(|l| {
            l.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if booleano(a, "no_chao", assentar_padrao) && !tags.iter().any(|t| t == "no_chao") {
        tags.push("no_chao".into());
    }
    tags
}

fn props_comuns(mut p: Value, assentar: bool) -> Value {
    p["id"] = json!({ "type": "string" });
    p["nome"] = json!({ "type": "string" });
    p["tags"] = json!({ "type": "array", "items": { "type": "string" } });
    if assentar {
        p["no_chao"] = json!({ "type": "boolean", "description": "Assenta no que estiver embaixo (padrão: true)." });
    }
    p
}

/// Acrescenta uma entidade à cena (id gerado a partir de `base` se faltar).
pub(crate) async fn adicionar_entidade(
    c: &Ctx,
    a: &Value,
    base: &str,
    kind: EntityKind,
    tags: Vec<String>,
    descricao: &str,
) -> ToolResult {
    let id = texto_opcional(a, "id").map(str::to_string);
    if id
        .as_deref()
        .is_some_and(|i| i.trim().is_empty() || i.contains('/'))
    {
        return Err(ToolError::new("`id` não pode ser vazio nem conter `/`"));
    }
    let nome = texto_opcional(a, "nome").unwrap_or("").to_string();
    let transform = transform_de(a, Transform::IDENTITY)?;
    let base = id_base(base);
    let mut entidade = SceneEntity {
        id: id.clone().unwrap_or_else(|| base.clone()),
        nome,
        transform,
        tags,
        kind,
        quando: None,
        chance: None,
    };
    super::conferir::entidade_nova(&entidade)?;
    let r = c
        .mudar(move |e| {
            entidade.id = id.unwrap_or_else(|| e.scene().unique_id(&base));
            e.apply_ops(
                vec![SceneOp::AdicionarEntidade {
                    entidade,
                    indice: None,
                }],
                Author::Claude,
                true,
            )
        })
        .await?;
    Ok(saida_aplicada(descricao, &r))
}

fn especie_corpo(s: &str) -> &str {
    match s.to_lowercase().as_str() {
        "humanoide" | "humano" | "humanoid" => "Humanoid",
        "quadrupede" | "quadrúpede" | "quadruped" => "Quadruped",
        "criatura" | "bicho" | "critter" => "Critter",
        "verme" | "minhoca" | "worm" => "Worm",
        _ => "",
    }
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "sdf_criar",
            G,
            "Criar forma SDF",
            "Forma preenchida de partículas do material. `forma`: {\"Esfera\": {\"raio\": 0.5}}, {\"Caixa\": {\"meias\": [x,y,z]}}, {\"Cilindro\": {\"raio\", \"meia_altura\"}}, Capsula, Elipsoide, Toro, Plano; {\"Uniao\": [..]}, {\"Intersecao\": [..]}, {\"Subtracao\": {\"base\", \"menos\": [..]}}, {\"UniaoSuave\": {\"k\", \"filhos\"}}, {\"Transformada\": {\"translacao\", \"rotacao_graus\", \"filho\"}}.",
            objeto(
                props_comuns(
                    json!({
                        "forma": { "type": "object", "description": "Árvore SDF (ver descrição)." },
                        "material": { "type": "string", "description": "Material (ex.: pedra, madeira, argila)." }
                    }),
                    false,
                ),
                &["forma", "material"],
                true,
            ),
            |c, a, _ctx| async move {
                let forma = valor_world(a.get("forma").unwrap_or(&Value::Null), "forma")?;
                let material = texto(&a, "material")?.to_string();
                let tags = etiquetas(&a, false);
                adicionar_entidade(&c, &a, "forma", EntityKind::Sdf { forma, material }, tags, "Forma SDF criada").await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "sdf_editar",
            G,
            "Editar forma SDF",
            "Troca a árvore SDF e/ou o material de uma forma SDF existente (um passo de desfazer).",
            objeto(
                json!({
                    "id": { "type": "string" },
                    "forma": { "type": "object", "description": "Árvore SDF nova (ver `sdf_criar`)." },
                    "material": { "type": "string" }
                }),
                &["id"],
                false,
            ),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let mut ops = Vec::new();
                if let Some(f) = a.get("forma") {
                    ops.push(SceneOp::DefinirPropriedade {
                        id: Some(id.clone()),
                        caminho: "kind.forma".into(),
                        valor: Some(valor_world(f, "forma")?),
                    });
                }
                if let Some(m) = texto_opcional(&a, "material") {
                    ops.push(SceneOp::DefinirPropriedade {
                        id: Some(id.clone()),
                        caminho: "kind.material".into(),
                        valor: Some(world::Value::Text(m.to_string())),
                    });
                }
                if ops.is_empty() {
                    return Err(ToolError::new("informe `forma` e/ou `material`"));
                }
                c.aplicar_e_responder(&format!("Forma SDF '{id}' editada"), ops).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "terreno_gerar",
            G,
            "Gerar terreno",
            "Terreno por ruído, centrado na posição. `params` mescla os demais campos do gerador.",
            objeto(
                props_comuns(
                    json!({
                        "tamanho": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "Largura e profundidade [x, z], m (padrão: [64, 64])." },
                        "escala_altura": { "type": "number", "description": "Altura do relevo, m (padrão: 2)." },
                        "resolucao": { "type": "number", "description": "Lado da célula do mapa de alturas, m (padrão: 0,5)." },
                        "seed": { "type": "integer", "minimum": 0 },
                        "frequencia": { "type": "number", "description": "Padrão: 0,04." },
                        "oitavas": { "type": "integer", "minimum": 1, "maximum": 10 },
                        "cristas": { "type": "number", "description": "0..1 (padrão: 0,2)." },
                        "distorcao": { "type": "number" },
                        "rocha": { "type": "string", "description": "Material da rocha (padrão: pedra)." },
                        "solo": { "type": "string", "description": "Material da camada de solo (padrão: terra)." },
                        "espessura_solo": { "type": "number", "description": "m (padrão: 0,5)." },
                        "regiao_ativa": {
                            "type": "object",
                            "properties": { "min": esquema_vec3("Canto mínimo, relativo à entidade."), "max": esquema_vec3("Canto máximo.") },
                            "description": "Onde o solo vira partículas (padrão: min [-3,-4,-3], max [3,6,3])."
                        },
                        "espacamento_solo": { "type": "number", "description": "m (padrão: 0,2)." },
                        "params": { "type": "object", "description": "Campos extras do gerador, mesclados por cima." }
                    }),
                    false,
                ),
                &[],
                true,
            ),
            |c, a, _ctx| async move {
                let tamanho = a
                    .get("tamanho")
                    .and_then(Value::as_array)
                    .and_then(|l| Some((l.first()?.as_f64()?, l.get(1)?.as_f64()?)))
                    .unwrap_or((64.0, 64.0));
                let regiao = a.get("regiao_ativa");
                let rmin = regiao
                    .and_then(|r| r.get("min"))
                    .map(|v| vec3_de(v, "regiao_ativa.min"))
                    .transpose()?
                    .map(vec3_json)
                    .unwrap_or(json!([-3.0, -4.0, -3.0]));
                let rmax = regiao
                    .and_then(|r| r.get("max"))
                    .map(|v| vec3_de(v, "regiao_ativa.max"))
                    .transpose()?
                    .map(vec3_json)
                    .unwrap_or(json!([3.0, 6.0, 3.0]));
                let mut params = json!({
                    "parametros": {
                        "tamanho": [tamanho.0, tamanho.1],
                        "resolucao": numero_ou(&a, "resolucao", 0.5),
                        "origem": [-tamanho.0 / 2.0, 0.0, -tamanho.1 / 2.0],
                        "seed": inteiro_opcional(&a, "seed").unwrap_or(1),
                        "oitavas": inteiro_opcional(&a, "oitavas").unwrap_or(4),
                        "frequencia": numero_ou(&a, "frequencia", 0.04),
                        "escala_altura": numero_ou(&a, "escala_altura", 2.0),
                        "cristas": numero_ou(&a, "cristas", 0.2),
                        "distorcao": numero_ou(&a, "distorcao", 1.0),
                        "rocha": texto_opcional(&a, "rocha").unwrap_or("pedra"),
                        "camadas": [{
                            "material": texto_opcional(&a, "solo").unwrap_or("terra"),
                            "espessura": numero_ou(&a, "espessura_solo", 0.5),
                            "variacao": 0.0,
                            "inclinacao_max": 60.0,
                            "granular": true
                        }],
                    },
                    "regiao_ativa": { "min": rmin, "max": rmax },
                    "espacamento_solo": numero_ou(&a, "espacamento_solo", 0.2),
                });
                if let Some(extra) = a.get("params") {
                    mesclar(&mut params, extra);
                }
                let kind = EntityKind::Gerador {
                    tipo: "terreno".into(),
                    params: valor_world(&params, "params")?,
                };
                let tags = etiquetas(&a, false);
                adicionar_entidade(&c, &a, "terreno", kind, tags, "Terreno gerado").await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "arvore_gerar",
            G,
            "Gerar árvore",
            "Árvore ou arbusto procedural (galhos e folhas em partículas) de uma espécie e idade.",
            objeto(
                props_comuns(
                    json!({
                        "especie": { "type": "string", "enum": ["Carvalho", "Pinheiro", "Betula", "Samambaia", "Azaleia", "Aveleira", "Lavanda", "Cotoneaster", "Buxo", "AlecrimDoCampo", "Hibisco", "Sabugueiro", "Bambu"], "description": "Padrão: Carvalho. De Samambaia em diante são arbustos." },
                        "idade_anos": { "type": "number", "minimum": 0.5, "description": "Padrão: 10." },
                        "seed": { "type": "integer", "minimum": 0 },
                        "folhas": { "type": "boolean", "description": "Padrão: true." },
                        "params": { "type": "object", "description": "Campos extras do gerador de árvores (materiais, agrupamento...)." }
                    }),
                    true,
                ),
                &[],
                true,
            ),
            |c, a, _ctx| async move {
                let mut params = json!({
                    "versao": 1,
                    "especie": texto_opcional(&a, "especie").unwrap_or("Carvalho"),
                    "idade_anos": numero_ou(&a, "idade_anos", 10.0),
                    "seed": inteiro_opcional(&a, "seed").unwrap_or(1),
                    "folhas": booleano(&a, "folhas", true),
                });
                if let Some(extra) = a.get("params") {
                    mesclar(&mut params, extra);
                }
                let kind = EntityKind::Gerador {
                    tipo: "arvore".into(),
                    params: valor_world(&params, "params")?,
                };
                let tags = etiquetas(&a, true);
                adicionar_entidade(&c, &a, "arvore", kind, tags, "Árvore gerada").await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "rocha_gerar",
            G,
            "Gerar rocha",
            "Rocha procedural (forma facetada e rugosa) de partículas ligadas, que pode rachar.",
            objeto(
                props_comuns(
                    json!({
                        "tamanho": esquema_vec3("Dimensões [x, y, z], m (padrão: [1, 0,8, 1])."),
                        "rugosidade": { "type": "number", "description": "0..1 (padrão: 0,3)." },
                        "material": { "type": "string", "description": "Padrão: pedra." },
                        "seed": { "type": "integer", "minimum": 0 },
                        "params": { "type": "object" }
                    }),
                    true,
                ),
                &[],
                true,
            ),
            |c, a, _ctx| async move {
                let tamanho = vec3_opcional(&a, "tamanho")?
                    .map(vec3_json)
                    .unwrap_or(json!([1.0, 0.8, 1.0]));
                let mut params = json!({
                    "versao": 1,
                    "tamanho": tamanho,
                    "rugosidade": numero_ou(&a, "rugosidade", 0.3),
                    "material": texto_opcional(&a, "material").unwrap_or("pedra"),
                    "seed": inteiro_opcional(&a, "seed").unwrap_or(1),
                });
                if let Some(extra) = a.get("params") {
                    mesclar(&mut params, extra);
                }
                let kind = EntityKind::Gerador {
                    tipo: "rocha".into(),
                    params: valor_world(&params, "params")?,
                };
                let tags = etiquetas(&a, true);
                adicionar_entidade(&c, &a, "rocha", kind, tags, "Rocha gerada").await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "corpo_gerar",
            G,
            "Gerar corpo (personagem/criatura)",
            "Corpo articulado com músculos, simulado. Controladores: `equilibrio`, `marcha`, `jogador`, `animacao:<clipe>`, `ia:<...>`, `nenhum`. Personagem comum de jogo é `modelo_colocar`.",
            objeto(
                props_comuns(
                    json!({
                        "especie": { "type": "string", "enum": ["humanoide", "quadrupede", "criatura", "verme"], "description": "Padrão: humanoide." },
                        "altura": { "type": "number", "description": "m (padrão: 1,75 no humanoide)." },
                        "massa": { "type": "number", "description": "kg." },
                        "idade": { "type": "number" },
                        "controlador": { "type": "string", "description": "Padrão: equilibrio." },
                        "def": { "type": ["object", "string"], "description": "Definição completa ou caminho no projeto (substitui os campos acima)." }
                    }),
                    true,
                ),
                &[],
                true,
            ),
            |c, a, _ctx| async move {
                let def = match a.get("def") {
                    Some(Value::String(caminho)) => {
                        let real = c.sandbox.resolver(caminho)?;
                        if !real.is_file() {
                            return Err(ToolError::new(format!("`{caminho}` não existe no projeto")));
                        }
                        json!(c.sandbox.relativo(&real))
                    }
                    Some(v @ Value::Object(_)) => v.clone(),
                    _ => {
                        let especie = especie_corpo(texto_opcional(&a, "especie").unwrap_or("humanoide"));
                        if especie.is_empty() {
                            return Err(ToolError::new("`especie` deve ser humanoide, quadrupede, criatura ou verme"));
                        }
                        let mut d = json!({ "species": especie });
                        if let Some(h) = numero(&a, "altura") { d["height"] = json!(h); }
                        if let Some(m) = numero(&a, "massa") { d["mass"] = json!(m); }
                        if let Some(i) = numero(&a, "idade") { d["age"] = json!(i); }
                        d
                    }
                };
                let controlador = Some(texto_opcional(&a, "controlador").unwrap_or("equilibrio").to_string())
                    .filter(|s| !s.is_empty() && s != "nenhum");
                let kind = EntityKind::Corpo { def: valor_world(&def, "def")?, controlador };
                let tags = etiquetas(&a, true);
                adicionar_entidade(&c, &a, "corpo", kind, tags, "Corpo gerado").await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "gerador_criar",
            G,
            "Criar gerador procedural",
            "Tipo: `plano` (material, altura), `caixa_estatica` (meia, material), `bloco` (tamanho, material), `agua` (lago, rio, caixa), `agua_cenario`, `mapa_alturas`, `terreno`, `arvore`, `arvore_cenario`, `mata`, `rocha`, `sdf`, `spec`, `arquivo`. Parâmetros: `guia` `formatos 4.5`.",
            objeto(
                props_comuns(
                    json!({
                        "tipo": { "type": "string" },
                        "params": { "type": "object", "description": "Parâmetros do gerador (vetores como {\"x\":..,\"y\":..,\"z\":..} ou [x, y, z])." }
                    }),
                    true,
                ),
                &["tipo"],
                true,
            ),
            |c, a, _ctx| async move {
                let tipo = texto(&a, "tipo")?.to_string();
                let params = valor_world(a.get("params").unwrap_or(&json!({})), "params")?;
                let tags = etiquetas(&a, false);
                let base = tipo.clone();
                adicionar_entidade(&c, &a, &base, EntityKind::Gerador { tipo: tipo.clone(), params }, tags, &format!("Gerador '{tipo}' criado")).await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "modelo_importar",
            G,
            "Importar como partículas ou corpo",
            "Transforma um arquivo do projeto em matéria simulada: glTF, `*.asset.ron` ou `*.evpart` viram partículas, que queimam, molham e quebram; `*.mhm`, `*.osim` e `*.body.ron` viram corpo articulado. Para um objeto ou personagem comum, use `modelo_colocar`.",
            objeto(
                props_comuns(
                    json!({
                        "caminho": { "type": "string", "description": "Arquivo relativo ao projeto." },
                        "materiais": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Troca de materiais: nome no arquivo → nome a usar." },
                        "controlador": { "type": "string", "description": "Para corpos (padrão: equilibrio)." }
                    }),
                    true,
                ),
                &["caminho"],
                true,
            ),
            |c, a, _ctx| async move {
                let caminho = texto(&a, "caminho")?;
                let real = c.sandbox.resolver(caminho)?;
                if !real.is_file() {
                    return Err(ToolError::new(format!("`{caminho}` não existe no projeto")));
                }
                let rel = c.sandbox.relativo(&real);
                let minusculo = rel.to_lowercase();
                let base = std::path::Path::new(&rel)
                    .file_name()
                    .map(|n| n.to_string_lossy().split('.').next().unwrap_or("modelo").to_string())
                    .unwrap_or_else(|| "modelo".into());
                let kind = if minusculo.ends_with(".mhm") || minusculo.ends_with(".osim") || minusculo.ends_with(".body.ron") {
                    let controlador = Some(texto_opcional(&a, "controlador").unwrap_or("equilibrio").to_string())
                        .filter(|s| !s.is_empty() && s != "nenhum");
                    EntityKind::Corpo { def: world::Value::Text(rel.clone()), controlador }
                } else {
                    let materiais = a
                        .get("materiais")
                        .and_then(Value::as_object)
                        .map(|m| {
                            m.iter()
                                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                                .collect()
                        })
                        .unwrap_or_default();
                    EntityKind::Asset { caminho: rel.clone(), materiais }
                };
                let tags = etiquetas(&a, true);
                adicionar_entidade(&c, &a, &base, kind, tags, &format!("Modelo `{rel}` importado")).await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "mundo_gerar",
            G,
            "Gerar mundo",
            "Gera um mundo inteiro (relevo, rios, estradas, vilas, vegetação) numa cena nova e a abre. Campos de `params`: `guia` `formatos 13`.",
            objeto(
                json!({
                    "caminho": { "type": "string", "description": "Cena nova, ex.: cenas/mundo.scene.ron." },
                    "seed": { "type": "integer", "minimum": 0 },
                    "tamanho_m": { "type": "number", "minimum": 100, "description": "Lado do mundo, m (padrão: 1000)." },
                    "params": { "type": "object" },
                    "sobrescrever": { "type": "boolean", "description": "Permite trocar uma cena existente (padrão: false)." }
                }),
                &["caminho"],
                false,
            ),
            |c, a, ctx| async move {
                let caminho = texto(&a, "caminho")?;
                if !caminho.ends_with(".scene.ron") {
                    return Err(ToolError::new("a cena precisa terminar em .scene.ron"));
                }
                let real = c.sandbox.resolver_escrita(caminho)?;
                if real.exists() && !booleano(&a, "sobrescrever", false) {
                    return Err(ToolError::new(format!("`{caminho}` já existe; use `sobrescrever: true`")));
                }
                let rel = c.sandbox.relativo(&real);
                let mut params = serde_json::to_value(generators::worldgen::WorldGenParams::default())
                    .unwrap_or_else(|_| json!({}));
                params["tamanho_m"] = json!(numero_ou(&a, "tamanho_m", 1000.0));
                if let Some(s) = inteiro_opcional(&a, "seed") {
                    params["seed"] = json!(s);
                }
                if let Some(extra) = a.get("params") {
                    mesclar(&mut params, extra);
                }
                let params: generators::worldgen::WorldGenParams = crate::campos::ler(&params, "params")?;
                ctx.desfazer().antes_de_gravar(&real)?;
                let gravada = real.clone();
                let inicio = std::time::Instant::now();
                let cena = tokio::task::spawn_blocking(move || {
                    let plano = generators::worldgen::WorldPlan::generate(&params)
                        .map_err(|e| ToolError::new(format!("geração de mundo: {e}")))?;
                    let cena = world::worldgen::plan_to_scene::<game::GameRules>(&plano, &params);
                    if let Some(p) = real.parent() {
                        std::fs::create_dir_all(p).map_err(|e| ToolError::new(e.to_string()))?;
                    }
                    cena.save(&real).map_err(|e| ToolError::new(e.to_string()))?;
                    Ok::<_, ToolError>(cena.entidades.len())
                })
                .await
                .map_err(|e| ToolError::new(format!("geração interrompida: {e}")))??;
                ctx.desfazer().depois_de_gravar(&gravada);
                let rel2 = rel.clone();
                let info = c.mudar(move |e| e.load_scene(&rel2)).await?;
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "Mundo gerado em `{rel}` ({cena} entidades, {:.1} s) e aberto como cena atual ({}).",
                        inicio.elapsed().as_secs_f64(),
                        info.cena
                    ),
                    json!({ "caminho": rel, "entidades": cena }),
                ))
            },
        )
        .aditiva(),
    ]
}
