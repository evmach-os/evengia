//! Grupo Cena: objetos híbridos (malha, sprite e emissor), o grosso do cenário e dos personagens de
//! um jogo. Os campos são os de `world::scene::{ModeloDef, SpriteDef, EmissorDef}`.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use world::scene::{EmissorDef, EntityKind, FisicaDef, ModeloDef, SpriteDef, TipoCorpo};

use super::modelagem::adicionar_entidade;
use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{ToolContext, ToolDef, ToolError, ToolGroup, ToolResult};

const G: ToolGroup = ToolGroup::Cena;

/// Campos da entidade, e não do objeto.
const DA_ENTIDADE: &[&str] = &["id", "nome", "tags", "posicao", "rotacao_graus", "escala"];

/// O objeto a partir dos argumentos que não são da entidade.
fn definicao<T: DeserializeOwned>(a: &Value, topico: &str) -> Result<T, ToolError> {
    let campos: Map<String, Value> = a
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| !DA_ENTIDADE.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    crate::campos::ler(&Value::Object(campos), "").map_err(|e| {
        ToolError::new(format!(
            "{} Todos os campos: `guia` com `topico: \"{topico}\"`.",
            e.mensagem
        ))
    })
}

fn etiquetas(a: &Value) -> Vec<String> {
    a.get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn esquema(mut p: Value, obrigatorios: &[&str]) -> Value {
    p["id"] = json!({ "type": "string" });
    p["nome"] = json!({ "type": "string" });
    p["tags"] = json!({ "type": "array", "items": { "type": "string" }, "description": "Etiquetas. O jogador leva `jogador`." });
    objeto(p, obrigatorios, true)
}

/// Confere um arquivo do projeto e devolve o caminho relativo.
fn arquivo(c: &Ctx, caminho: &str) -> Result<String, ToolError> {
    let real = c.sandbox.resolver(caminho)?;
    if !real.is_file() {
        return Err(ToolError::new(format!(
            "`{caminho}` não existe no projeto. Veja o que há com `arquivo_listar`, ou traga com `asset_importar`."
        )));
    }
    Ok(c.sandbox.relativo(&real))
}

fn nome_base(caminho: &str) -> String {
    let n = caminho.rsplit(['/', ':']).next().unwrap_or(caminho);
    n.split('.').next().unwrap_or("objeto").to_string()
}

/// Física de `modelo_colocar`: um nome ou os campos de `FisicaDef`.
fn ler_fisica(v: Option<&Value>) -> Result<Option<FisicaDef>, ToolError> {
    let tipo = match v {
        None | Some(Value::Null) => TipoCorpo::Estatico,
        Some(Value::String(s)) => match s.as_str() {
            "nenhuma" => return Ok(None),
            "solto" => TipoCorpo::Dinamico,
            _ => TipoCorpo::Estatico,
        },
        Some(o) => {
            return crate::campos::ler(o, "fisica").map(Some);
        }
    };
    Ok(Some(FisicaDef {
        tipo,
        ..Default::default()
    }))
}

/// `modelo_colocar`: escala e apoia o modelo pelos limites dele.
pub(super) async fn colocar_modelo(c: &Ctx, ctx: &ToolContext, mut a: Value) -> ToolResult {
    let mut pedido = match texto_opcional(&a, "modelo").map(str::trim) {
        Some(m) if !m.is_empty() => m.to_string(),
        // quem só disse que é um personagem recebe um de verdade, que anda
        _ if a.get("personagem").is_some_and(|p| !p.is_null()) => {
            format!("{}{}", super::kit::PREFIXO, super::kit::JOGADOR)
        }
        _ => {
            return Err(ToolError::new(
                "diga o `modelo`: `kit:<nome>` (`kit_listar` mostra as peças prontas), um arquivo do projeto ou uma forma pronta",
            ));
        }
    };
    let mut do_kit = None;
    if let Some(p) =
        (pedido.strip_prefix(super::kit::PREFIXO)).and_then(|n| super::kit::de_gerador(n.trim()))
    {
        return colocar_gerador(c, a, &p).await;
    }
    if let Some(nome) = pedido.strip_prefix(super::kit::PREFIXO) {
        let (rel, peca) = super::kit::trazer(ctx, nome.trim())?;
        pedido = rel;
        let sem = |a: &Value, k: &str| a.get(k).is_none_or(Value::is_null);
        if peca.categoria == "personagens" {
            // parado no lugar também é personagem: fica em pé, respira e pode andar depois
            if sem(&a, "personagem") && sem(&a, "fisica") {
                a["personagem"] = json!({});
            }
            if sem(&a, "material") {
                a["material"] = json!("carne");
            }
            if sem(&a, "animacao") && peca.clipes.iter().any(|x| x == "parado") {
                a["animacao"] = json!({ "inicial": "parado" });
            }
        } else if !peca.colide && sem(&a, "fisica") {
            a["fisica"] = json!("nenhuma");
        }
        do_kit = Some(peca.nome);
    }
    let nome = pedido.strip_prefix("forma:").unwrap_or(&pedido).to_string();
    let forma = import::modelo::FORMAS.contains(&nome.as_str());
    let caminho = if forma {
        format!("forma:{nome}")
    } else {
        arquivo(c, &pedido).map_err(|e| {
            ToolError::new(format!(
                "{} Formas prontas: {}.",
                e.mensagem,
                import::modelo::FORMAS.join(", ")
            ))
        })?
    };
    let raiz = std::path::PathBuf::from(c.sandbox.raiz_exibicao());
    let c2 = caminho.clone();
    // FBX, OBJ e .blend passam pelo Blender aqui, o que pode levar alguns segundos
    let m = tokio::task::spawn_blocking(move || import::modelo::importar(&raiz, &c2))
        .await
        .map_err(|e| ToolError::new(e.to_string()))?
        .map_err(|e| ToolError::new(format!("`{pedido}` não abre: {e}")))?;
    let limites = m.modelo.limites;
    let medida = limites.max - limites.min;
    let tamanho = match a.get("tamanho") {
        Some(v) if !v.is_null() => Some(vec3_de(v, "tamanho")?),
        _ => None,
    };
    if tamanho.is_some() && !forma {
        return Err(ToolError::new(
            "`tamanho` é das formas prontas; num arquivo use `altura`, que mantém as proporções",
        ));
    }
    let escala = match (tamanho, a.get("altura").and_then(Value::as_f64)) {
        // o plano não tem altura: o tamanho dele vale nos eixos que existem
        (Some(t), _) => {
            // a cápsula pronta tem 0,5 m de largura; as outras, 1 m
            let lado = glam::Vec3::select(
                medida.cmpgt(glam::Vec3::splat(1e-3)),
                medida,
                glam::Vec3::ONE,
            );
            t.max(glam::Vec3::splat(if nome == "plano" { 1e-3 } else { 0.0 })) / lado
        }
        (None, Some(h)) if medida.y > 0.0 => glam::Vec3::splat(h as f32 / medida.y),
        _ => glam::Vec3::ONE,
    };
    if escala.min_element() <= 0.0 {
        return Err(ToolError::new("`tamanho` e `altura` devem ser positivos"));
    }
    let personagem = opcional(&a, "personagem")?;
    let veiculo = opcional(&a, "veiculo")?;
    if personagem.is_some() && veiculo.is_some() {
        return Err(ToolError::new(
            "escolha `personagem` ou `veiculo`, não os dois",
        ));
    }
    let e_personagem = personagem.is_some();
    // personagem e veículo têm corpo próprio
    let fisica = if a.get("fisica").is_none() && (personagem.is_some() || veiculo.is_some()) {
        None
    } else {
        ler_fisica(a.get("fisica"))?
    };
    let mut visuais: BTreeMap<String, String> = opcional(&a, "visuais")?.unwrap_or_default();
    for v in visuais.values_mut() {
        *v = arquivo(c, v)?;
    }
    let cor = a.get("cor").and_then(Value::as_array).map(|v| {
        let n = |i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(1.0) as f32;
        [n(0), n(1), n(2), n(3)]
    });
    let kind = EntityKind::Modelo(Box::new(ModeloDef {
        caminho: caminho.clone(),
        visuais,
        cor,
        material: texto_opcional(&a, "material").unwrap_or("").to_string(),
        fisica,
        personagem,
        veiculo,
        animacao: opcional(&a, "animacao")?,
        juntas: opcional(&a, "juntas")?.unwrap_or_default(),
        sem_sombra: booleano(&a, "sem_sombra", false),
        ..ModeloDef::default()
    }));
    let base = match a.get("posicao") {
        Some(v) if !v.is_null() => vec3_de(v, "posicao")?,
        _ => glam::Vec3::ZERO,
    };
    let giro = numero_ou(&a, "giro_graus", 0.0);
    a["posicao"] = vec3_json(base - glam::Vec3::Y * limites.min.y * escala.y);
    a["escala"] = vec3_json(escala);
    a["rotacao_graus"] = json!([0.0, giro, 0.0]);
    let r = medida * escala;
    let clipes: Vec<&str> = m.modelo.clipes.iter().map(|x| x.nome.as_str()).collect();
    let mut feito = format!(
        "`{caminho}` colocado, com {:.2}×{:.2}×{:.2} m",
        r.x, r.y, r.z
    );
    if !clipes.is_empty() {
        feito.push_str(&format!("; clipes: {}", clipes.join(", ")));
    }
    for aviso in &m.avisos {
        feito.push_str(&format!("; {aviso}"));
    }
    if e_personagem && !etiquetas(&a).iter().any(|t| t == "jogador") {
        let ha = c
            .ler(|e| {
                Ok(e.scene()
                    .entidades
                    .iter()
                    .any(|x| x.tags.iter().any(|t| t == "jogador")))
            })
            .await?;
        if !ha {
            feito.push_str(
                "; ATENÇÃO: nada na cena tem a etiqueta `jogador`, e sem ela o teclado não move ninguém",
            );
        }
    }
    if let Some(n) = &do_kit {
        feito.push_str(&format!("; peça `{n}` do kit"));
    }
    adicionar_entidade(c, &a, &nome_base(&nome), kind, etiquetas(&a), &feito).await
}

/// Peça do kit que a engine desenha (árvore): parada na cena, sem arquivo.
async fn colocar_gerador(c: &Ctx, mut a: Value, p: &super::kit::Peca) -> ToolResult {
    let falha = |m: String| ToolError::new(format!("kit ilegível: {m}"));
    let mut params = p.argumentos["params"].clone();
    if ler_fisica(a.get("fisica"))?.is_none() {
        params["colisor"] = json!(false);
    }
    let kind = EntityKind::Gerador {
        tipo: texto(&p.argumentos, "tipo")?.to_string(),
        params: valor_world(&params, "params").map_err(|e| falha(e.mensagem))?,
    };
    let alto = p.medidas.get(1).copied().unwrap_or(1.0);
    let escala = (a.get("altura").and_then(Value::as_f64)).map_or(1.0, |h| h as f32 / alto);
    if escala <= 0.0 {
        return Err(ToolError::new("`altura` deve ser positiva"));
    }
    let pos = match a.get("posicao") {
        Some(v) if !v.is_null() => vec3_de(v, "posicao")?,
        _ => glam::Vec3::ZERO,
    };
    // cada lugar vira a árvore para um lado: iguais, lado a lado, elas se repetiriam
    let giro = numero_ou(
        &a,
        "giro_graus",
        f64::from((pos.x * 37.0 + pos.z * 61.0).rem_euclid(360.0)),
    );
    a["posicao"] = vec3_json(pos);
    a["escala"] = json!(escala);
    a["rotacao_graus"] = json!([0.0, giro, 0.0]);
    let feito = format!(
        "peça `{}` do kit colocada, com {:.1} m",
        p.nome,
        alto * escala
    );
    adicionar_entidade(c, &a, &p.nome, kind, etiquetas(&a), &feito).await
}

/// Campo opcional com um tipo da engine.
fn opcional<T: DeserializeOwned>(a: &Value, campo: &str) -> Result<Option<T>, ToolError> {
    match a.get(campo) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => crate::campos::ler(v, campo).map(Some),
    }
}

fn fisica() -> Value {
    json!({ "type": "object", "description": "Corpo rígido: {\"tipo\": \"Estatico\" | \"Dinamico\" | \"Cinematico\", \"massa\": kg, \"atrito\": n, \"quique\": 0..1, \"sensor\": bool}. Sem ela, só visual." })
}

fn personagem() -> Value {
    json!({ "type": "object", "description": "Anda, pula e sobe degraus: {\"altura\": 1.8, \"raio\": 0.3, \"velocidade\": 4, \"corrida\": 7, \"pulo\": 1.1}. `{}` usa os padrões." })
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    let mut colocar = json!({
        "modelo": { "type": "string", "description": "`kit:<nome>`, de `kit_listar`; arquivo do projeto (GLB, glTF, FBX, OBJ, .blend); ou forma pronta: caixa, esfera, cilindro, capsula, plano, cone. Com `personagem`, padrão: um do kit." },
        "posicao": esquema_vec3("Onde a base encosta, m (Y para cima)."),
        "tamanho": esquema_vec3("Forma pronta: largura, altura e profundidade, m."),
        "altura": { "type": "number", "exclusiveMinimum": 0, "description": "Arquivo: altura final, m, com as mesmas proporções." },
        "giro_graus": { "type": "number", "description": "Giro em torno de Y." },
        "fisica": { "type": ["string", "object"], "description": "`parado` (padrão): cenário com colisor. `solto`: cai e pode ser empurrado. `nenhuma`: só visual. Ou os campos: {\"tipo\": \"Dinamico\", \"massa\": 5, \"quique\": 0.4}." },
        "material": { "type": "string", "description": "Material físico: massa, atrito e som (padrão: madeira)." },
        "cor": { "type": "array", "items": { "type": "number", "minimum": 0, "maximum": 1 }, "minItems": 3, "maxItems": 4, "description": "RGB ou RGBA linear que multiplica o material." },
        "visuais": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Troca de materiais visuais: nome no modelo, ou `*` para todos → `assets/<nome>.visual.ron` (de `visual_criar`)." },
        "personagem": personagem(),
        "veiculo": { "type": "object", "description": "Rodas e motor. Campos em `guia` `formatos 4.9`." },
        "animacao": { "type": "object", "description": "{\"inicial\": clipe, \"clipes\": {\"andar\": \"Walk\"}}. No personagem, parado, andar, correr, pular, cair, atacar, ferido e morrer tocam sozinhos." },
        "juntas": { "type": "array", "items": { "type": "object" }, "description": "Prende a outro corpo: [{\"com\": id, \"tipo\": {\"Dobradica\": {\"eixo\": [0, 1, 0]}}}]. `com` vazio = o mundo." },
        "sem_sombra": { "type": "boolean" }
    });
    for (k, v) in esquema(json!({}), &[])["properties"]
        .as_object()
        .into_iter()
        .flatten()
    {
        if ["id", "nome", "tags"].contains(&k.as_str()) {
            colocar[k] = v.clone();
        }
    }
    vec![
        ferramenta(
            c,
            "modelo_colocar",
            G,
            "Colocar modelo",
            "Põe na cena um objeto, personagem ou veículo com malha, colisor e animação, a base apoiada em `posicao`.",
            objeto(colocar, &[], false),
            |c, a, ctx| async move { colocar_modelo(&c, &ctx, a).await },
        )
        .aditiva(),
        ferramenta(
            c,
            "sprite_colocar",
            G,
            "Colocar sprite",
            "Coloca na cena uma imagem PNG do projeto, parada ou com animação por folha de quadros. Para jogos 2D, placas e marcas.",
            esquema(
                json!({
                    "imagem": { "type": "string", "description": "PNG do projeto." },
                    "tamanho": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "Metros [largura, altura] (padrão: [1, 1])." },
                    "folha": { "type": "array", "items": { "type": "integer", "minimum": 1 }, "minItems": 2, "maxItems": 2, "description": "[colunas, linhas]." },
                    "animacoes": { "type": "object", "description": "Nome → [primeiro quadro, quantidade, quadros por segundo]: {\"andar\": [0, 6, 10]}." },
                    "inicial": { "type": "string", "description": "Animação ao nascer." },
                    "cor": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                    "camada": { "type": "integer", "description": "Maior = na frente." },
                    "voltado": { "type": "boolean", "description": "Sempre virado para a câmera (3D)." },
                    "fisica": fisica(),
                    "personagem": personagem()
                }),
                &["imagem"],
            ),
            |c, a, _ctx| async move {
                let mut s: SpriteDef = definicao(&a, "formatos 4.9")?;
                s.imagem = arquivo(&c, &s.imagem)?;
                let rel = s.imagem.clone();
                adicionar_entidade(
                    &c,
                    &a,
                    &nome_base(&rel),
                    EntityKind::Sprite(Box::new(s)),
                    etiquetas(&a),
                    &format!("Sprite `{rel}` colocado"),
                )
                .await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "emissor_criar",
            G,
            "Criar emissor de efeito",
            "Efeito só visual (fumaça, faíscas, poeira, brilho): não toca a simulação. Para água, fogo e areia de verdade, use materiais e fontes.",
            esquema(
                json!({
                    "imagem": { "type": "string", "description": "PNG do projeto (vazio = disco suave)." },
                    "taxa": { "type": "number", "description": "Partículas por segundo (padrão: 20)." },
                    "rajada": { "type": "integer", "minimum": 0, "description": "Quantas saem de uma vez." },
                    "duracao": { "type": "number", "description": "Segundos (0 = contínuo)." },
                    "vida": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[mínima, máxima], s." },
                    "velocidade": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[mínima, máxima], m/s." },
                    "cone": { "type": "number", "description": "Abertura em volta de +Y, graus." },
                    "raio": { "type": "number", "description": "Raio de nascimento, m." },
                    "tamanho": { "type": "array", "items": { "type": "number" }, "minItems": 2, "maxItems": 2, "description": "[começo, fim], m." },
                    "cor_inicio": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                    "cor_fim": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4 },
                    "gravidade": { "type": "number", "description": "Negativo sobe." },
                    "arrasto": { "type": "number" },
                    "aditivo": { "type": "boolean", "description": "Soma luz (fogo, magia)." },
                    "desligado": { "type": "boolean", "description": "Só emite com o efeito `Emitir`." }
                }),
                &[],
            ),
            |c, a, _ctx| async move {
                let mut e: EmissorDef = definicao(&a, "formatos 4.9")?;
                if !e.imagem.is_empty() {
                    e.imagem = arquivo(&c, &e.imagem)?;
                }
                adicionar_entidade(
                    &c,
                    &a,
                    "emissor",
                    EntityKind::Emissor(Box::new(e)),
                    etiquetas(&a),
                    "Emissor criado",
                )
                .await
            },
        )
        .aditiva(),
    ]
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn campos_da_entidade_ficam_fora_da_definicao() {
        let a = json!({
            "caminho": "forma:caixa", "id": "x", "tags": ["a"], "posicao": [0, 1, 0],
            "fisica": { "tipo": "Dinamico", "massa": 5 }, "cor": [1, 0, 0, 1]
        });
        let m: ModeloDef = definicao(&a, "formatos 4.9").unwrap();
        assert_eq!(m.caminho, "forma:caixa");
        assert!(m.fisica.is_some() && m.cor.is_some());
        let e = definicao::<ModeloDef>(
            &json!({ "caminho": "x", "fisica": { "peso": 1 } }),
            "formatos 4.9",
        )
        .unwrap_err();
        assert!(e.mensagem.contains("peso") && e.mensagem.contains("formatos 4.9"));
        assert_eq!(nome_base("assets/bau.glb"), "bau");
        assert_eq!(nome_base("forma:caixa"), "caixa");
    }

    #[test]
    fn sprite_e_emissor() {
        let s: SpriteDef = definicao(
            &json!({ "imagem": "a.png", "tamanho": [1, 2], "folha": [4, 1], "animacoes": { "andar": [0, 4, 8] } }),
            "formatos 4.9",
        )
        .unwrap();
        assert_eq!(s.folha, (4, 1));
        let e: EmissorDef = definicao(
            &json!({ "taxa": 5, "vida": [1, 2], "aditivo": true }),
            "formatos 4.9",
        )
        .unwrap();
        assert!(e.aditivo);
    }
}
