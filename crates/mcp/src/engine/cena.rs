//! Grupo Cena: compositor (operações com desfazer e autor Claude), prefabs, pintura de
//! materiais, ambiente e clima, fontes, luzes, câmeras, marcadores, cenas (nova, salvar,
//! carregar), desfazer/refazer e snapshots.

use glam::Vec3;
use serde_json::{Value, json};
use sim_core::Transform;
use world::scene::{EntityKind, LightDef, Region, SourceDef};
use world::{Author, CameraOp, SceneOp};

use super::modelagem::adicionar_entidade;
use super::util::*;
use super::{Ctx, ferramenta, saida_aplicada};
use crate::tool::{ToolDef, ToolError, ToolGroup, ToolOutput};

const G: ToolGroup = ToolGroup::Cena;

fn regiao_de(v: &Value) -> Result<Region, ToolError> {
    if v.get("caixa").is_some() || v.get("esfera").is_some() {
        so_campos(v, "regiao", &["caixa", "esfera"])?;
    }
    if let Some(c) = v.get("caixa") {
        so_campos(c, "regiao.caixa", &["min", "max"])?;
        let min = vec3_de(c.get("min").unwrap_or(&Value::Null), "regiao.caixa.min")?;
        let max = vec3_de(c.get("max").unwrap_or(&Value::Null), "regiao.caixa.max")?;
        return Ok(Region::Caixa {
            min: min.min(max),
            max: min.max(max),
        });
    }
    if let Some(e) = v.get("esfera") {
        so_campos(e, "regiao.esfera", &["centro", "raio"])?;
        let centro = match e.get("centro") {
            Some(c) => vec3_de(c, "regiao.esfera.centro")?,
            None => Vec3::ZERO,
        };
        let raio = e.get("raio").and_then(Value::as_f64).unwrap_or(1.0) as f32;
        return Ok(Region::Esfera { centro, raio });
    }
    serde_json::from_value(v.clone()).map_err(|_| {
        ToolError::new(
            "`regiao` deve ser {\"caixa\": {\"min\": [..], \"max\": [..]}} ou {\"esfera\": {\"centro\": [..], \"raio\": r}}",
        )
    })
}

fn fonte_de(a: &Value) -> Result<SourceDef, ToolError> {
    let tipo = texto(a, "tipo")?.to_lowercase();
    // cada tipo tem os seus: `umidade` num vento não faria nada
    let proprios: &[&str] = match tipo.as_str() {
        "chuva" | "nuvem" => &["umidade", "altitude", "area", "taxa", "deriva"],
        "nascente" => &["taxa", "material", "velocidade"],
        "vento" => &["direcao", "velocidade", "rajada", "area"],
        "ignicao" | "fogo" => &["temperatura", "raio", "instante", "pos"],
        _ => &["temperatura", "area"],
    };
    let comuns = ["tipo", "id", "posicao", "rotacao_graus", "escala"];
    so_campos(a, &tipo, &[proprios, &comuns[..]].concat())?;
    let area2 = |padrao: [f64; 2]| -> Value {
        a.get("area")
            .and_then(Value::as_array)
            .filter(|l| l.len() == 2)
            .map(|l| {
                json!([
                    l[0].as_f64().unwrap_or(padrao[0]),
                    l[1].as_f64().unwrap_or(padrao[1])
                ])
            })
            .unwrap_or(json!(padrao))
    };
    let area3 = || -> Result<Value, ToolError> {
        Ok(match a.get("area") {
            None | Some(Value::Null) => Value::Null,
            Some(v) => vec3_json(vec3_de(v, "area")?),
        })
    };
    let j = match tipo.as_str() {
        "chuva" | "nuvem" => json!({ "Nuvem": {
            "umidade": numero_ou(a, "umidade", if tipo == "chuva" { 0.9 } else { 0.6 }),
            "altitude": numero_ou(a, "altitude", 20.0),
            "area": area2([8.0, 8.0]),
            "taxa": numero_ou(a, "taxa", if tipo == "chuva" { 10.0 } else { 4.0 }),
            "deriva": booleano(a, "deriva", true),
        }}),
        "nascente" => json!({ "Nascente": {
            "taxa": numero_ou(a, "taxa", 1.0),
            "material": texto_opcional(a, "material").unwrap_or("agua"),
            "velocidade": vec3_opcional(a, "velocidade")?.map(vec3_json).unwrap_or(json!([0.0, 0.0, 0.0])),
        }}),
        "vento" => json!({ "Vento": {
            "direcao": vec3_opcional(a, "direcao")?.map(vec3_json).unwrap_or(json!([1.0, 0.0, 0.0])),
            "velocidade": numero_ou(a, "velocidade", 5.0),
            "rajada": numero_ou(a, "rajada", 1.0),
            "area": area3()?,
        }}),
        "ignicao" | "fogo" => json!({ "Ignicao": {
            "pos": vec3_opcional(a, "pos")?.map(vec3_json).unwrap_or(json!([0.0, 0.0, 0.0])),
            "temperatura": numero_ou(a, "temperatura", 600.0),
            "raio": numero_ou(a, "raio", 0.5),
            "instante": numero_ou(a, "instante", 0.0),
        }}),
        "temperatura" => json!({ "Temperatura": {
            "curva": { "base": numero(a, "temperatura") },
            "area": area3()?,
        }}),
        outro => {
            return Err(ToolError::new(format!(
                "tipo de fonte desconhecido: `{outro}` (chuva, nuvem, nascente, vento, ignicao, temperatura)"
            )));
        }
    };
    serde_json::from_value(j).map_err(|e| ToolError::new(format!("fonte inválida: {e}")))
}

fn camera_props() -> Value {
    json!({
        "id": { "type": "string" },
        "nome": { "type": "string" },
        "modo": { "type": "object", "description": "Modo da câmera (world::CameraMode): {\"Free\": {\"position\": [x,y,z], \"yaw\": graus, \"pitch\": graus}}, {\"Orbit\": {\"center\": {\"Point\": [x,y,z]}, \"radius\": 20, \"height\": 8, \"speed_deg_s\": 10}}, {\"ThirdPerson\": {\"target\": \"jogador\", \"distance\": 4, \"height\": 1.6, \"min_distance\": 1, \"spring\": 8, \"yaw\": 0, \"pitch\": -10}}, {\"FixedLookAt\": {\"position\": [x,y,z], \"target\": \"id\"}}, {\"Head\": {\"entity\": \"id\"}}, {\"Rail\": ...}, {\"Side2D\": ...}, {\"Top2D\": ...}." },
        "fov_deg": { "type": "number", "minimum": 1, "maximum": 179, "description": "Campo de visão vertical, graus (padrão: 60)." },
        "ativar": { "type": "boolean", "description": "Também ativa a câmera (padrão: false)." }
    })
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "cena_aplicar_ops",
            G,
            "Aplicar operações de cena",
            "Várias operações do compositor num passo de desfazer: AdicionarEntidade {entidade}, RemoverEntidade {id}, Transformar {id, transform}, DefinirPropriedade {id, caminho, valor}, Renomear, ColocarPrefab, PintarMaterial, DefinirAmbiente, Camera, Fonte, Jogo, Lote {ops}. Entidades: `guia` `formatos 4.4`. Vetores em `params` e `props`: {\"x\", \"y\", \"z\"}.",
            objeto(
                json!({
                    "ops": { "type": "array", "items": { "type": "object" }, "minItems": 1 },
                    "passo_unico": { "type": "boolean", "description": "Desfaz tudo junto e, se uma falhar, nenhuma fica (padrão: true)." }
                }),
                &["ops"],
                false,
            ),
            |c, a, _ctx| async move {
                let ops: Vec<SceneOp> = a
                    .get("ops")
                    .and_then(Value::as_array)
                    .map(|l| {
                        l.iter()
                            .enumerate()
                            .map(|(i, o)| {
                                crate::campos::ler::<SceneOp>(o, &format!("ops.{i}"))
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?
                    .unwrap_or_default();
                let unico = booleano(&a, "passo_unico", true);
                let n = ops.len();
                let json = a.get("ops").and_then(Value::as_array).cloned().unwrap_or_default();
                super::mudancas::tentou();
                let r = c
                    .mudar(move |e| {
                        let mut novas = Default::default();
                        for (i, o) in json.iter().enumerate() {
                            super::conferir::operacao(e, &mut novas, o, &format!("ops.{i}"))
                                .map_err(|x| api::ApiError::invalid(x.mensagem))?;
                        }
                        e.apply_ops(ops, Author::Claude, unico)
                    })
                    .await?;
                Ok(saida_aplicada(&format!("{n} operação(ões) aplicada(s)"), &r))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "prefab_colocar",
            G,
            "Colocar prefab",
            "Coloca uma instância de prefab (`prefabs/casa.prefab.ron` ou o nome na biblioteca) com parâmetros (ex.: {\"material\": \"pedra\", \"com_chamine\": true}).",
            objeto(
                json!({
                    "caminho": { "type": "string" },
                    "id": { "type": "string" },
                    "nome": { "type": "string" },
                    "params": { "type": "object" }
                }),
                &["caminho"],
                true,
            ),
            |c, a, _ctx| async move {
                let caminho = texto(&a, "caminho")?.to_string();
                let op = SceneOp::ColocarPrefab {
                    id: texto_opcional(&a, "id").map(str::to_string),
                    caminho: caminho.clone(),
                    params: mapa_world(a.get("params"), "params")?,
                    transform: transform_de(&a, Transform::IDENTITY)?,
                    nome: texto_opcional(&a, "nome").unwrap_or("").to_string(),
                };
                c.aplicar_e_responder(&format!("Prefab `{caminho}` colocado"), vec![op]).await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "entidade_mover",
            G,
            "Mover entidade",
            "Posiciona, gira e/ou escala uma entidade. Na cena vira operação `Transformar` com desfazer; dentro de prefab ou criada em jogo, só no jogo em andamento.",
            objeto(json!({ "id": { "type": "string" } }), &["id"], true),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let i2 = id.clone();
                // criada em jogo não está na cena, e a resposta já traz a posição nova
                if c.ler(move |e| Ok(e.scene().entity(&i2).is_some())).await? {
                    super::mudancas::tentou();
                }
                let a2 = a.clone();
                let v = c
                    .mudar(move |e| {
                        let base = match e.scene().entity(&id) {
                            Some(d) => d.transform,
                            None => e.entity(&id)?.transform,
                        };
                        let t = transform_de(&a2, base)
                            .map_err(|x| api::ApiError::invalid(x.mensagem))?;
                        e.move_entity(&id, t, Author::Claude)
                    })
                    .await?;
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "'{}' movida para ({:.2}, {:.2}, {:.2}); entrou no desfazer com autor \"claude\".",
                        v.id, v.transform.translation.x, v.transform.translation.y, v.transform.translation.z
                    ),
                    super::leitura::entidade_json(&v, true),
                ))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "entidade_remover",
            G,
            "Remover entidade",
            "Apaga uma entidade da cena e do jogo em andamento.",
            objeto(json!({ "id": { "type": "string" } }), &["id"], false),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                c.aplicar_e_responder(&format!("Entidade '{id}' removida"), vec![SceneOp::RemoverEntidade { id }]).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "entidade_propriedade",
            G,
            "Definir propriedade",
            "Muda (ou apaga, sem `valor`) um campo por caminho: `kind.material`, `transform.translation.y`, `tags`; sem `id`, da cena: `sim.dt`, `ambiente.hora_inicial`, `variaveis.ouro`.",
            objeto(
                json!({
                    "id": { "type": "string" },
                    "caminho": { "type": "string" },
                    "valor": { "description": "Valor novo (qualquer JSON; vetores como {\"x\":..,\"y\":..,\"z\":..})." }
                }),
                &["caminho"],
                false,
            ),
            |c, a, _ctx| async move {
                let id = texto_opcional(&a, "id").map(str::to_string);
                let caminho = texto(&a, "caminho")?.to_string();
                let valor = match a.get("valor") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(valor_world(v, "valor")?),
                };
                let desc = format!("Propriedade `{caminho}` de {} definida", id.as_deref().map(|i| format!("'{i}'")).unwrap_or_else(|| "cena".into()));
                let op = json!({ "DefinirPropriedade": { "id": id, "caminho": caminho, "valor": a.get("valor") } });
                c.ler(move |e| {
                    super::conferir::operacao(e, &mut Default::default(), &op, "")
                        .map_err(|x| api::ApiError::invalid(x.mensagem))
                })
                .await?;
                c.aplicar_e_responder(&desc, vec![SceneOp::DefinirPropriedade { id, caminho, valor }]).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "entidade_renomear",
            G,
            "Renomear entidade",
            "Troca o nome e/ou o id de uma entidade (referências de câmera acompanham).",
            objeto(
                json!({ "id": { "type": "string" }, "nome": { "type": "string" }, "novo_id": { "type": "string" } }),
                &["id"],
                false,
            ),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let op = SceneOp::Renomear {
                    id: id.clone(),
                    nome: texto_opcional(&a, "nome").map(str::to_string),
                    novo_id: texto_opcional(&a, "novo_id").map(str::to_string),
                };
                c.aplicar_e_responder(&format!("'{id}' renomeada"), vec![op]).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "material_pintar",
            G,
            "Pintar material",
            "Troca o material do terreno e das partículas sólidas dentro de uma região (caixa ou esfera, relativa à posição), opcionalmente só sobre um material (`apenas`).",
            objeto(
                json!({
                    "material": { "type": "string" },
                    "regiao": { "type": "object", "description": "{\"caixa\": {\"min\": [x,y,z], \"max\": [x,y,z]}} ou {\"esfera\": {\"centro\": [x,y,z], \"raio\": r}}." },
                    "apenas": { "type": "string" },
                    "id": { "type": "string" }
                }),
                &["material", "regiao"],
                true,
            ),
            |c, a, _ctx| async move {
                let material = texto(&a, "material")?.to_string();
                let op = SceneOp::PintarMaterial {
                    id: texto_opcional(&a, "id").map(str::to_string),
                    regiao: regiao_de(a.get("regiao").unwrap_or(&Value::Null))?,
                    material: material.clone(),
                    apenas: texto_opcional(&a, "apenas").map(str::to_string),
                    transform: transform_de(&a, Transform::IDENTITY)?,
                };
                c.aplicar_e_responder(&format!("Material '{material}' pintado"), vec![op]).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "ambiente_definir",
            G,
            "Definir ambiente e clima",
            "Ajusta o ambiente da cena: hora inicial, dia do ano, clima (Temperado, Tropical, Arido, Frio, Polar), temperatura média, amplitudes, umidade base, vento predominante e aceleração do tempo.",
            objeto(
                json!({
                    "hora_inicial": { "type": "number", "minimum": 0, "maximum": 24 },
                    "dia_do_ano": { "type": "number", "minimum": 0, "maximum": 365 },
                    "clima": { "type": "string", "enum": ["Temperado", "Tropical", "Arido", "Frio", "Polar"] },
                    "temperatura_media": { "type": "number" },
                    "amplitude_diaria": { "type": "number" },
                    "amplitude_sazonal": { "type": "number" },
                    "umidade_base": { "type": "number", "minimum": 0, "maximum": 1 },
                    "latitude": { "type": "number" },
                    "aceleracao_tempo": { "type": "number", "exclusiveMinimum": 0 },
                    "vento": {
                        "type": "object",
                        "properties": { "direcao": esquema_vec3("Para onde sopra."), "velocidade": { "type": "number" }, "rajada": { "type": "number" } }
                    }
                }),
                &[],
                false,
            ),
            |c, a, _ctx| async move {
                let mut ops = Vec::new();
                let mut prop = |caminho: &str, v: world::Value| {
                    ops.push(SceneOp::DefinirPropriedade { id: None, caminho: format!("ambiente.{caminho}"), valor: Some(v) });
                };
                for campo in ["hora_inicial", "dia_do_ano", "temperatura_media", "amplitude_diaria", "amplitude_sazonal", "umidade_base", "latitude", "aceleracao_tempo"] {
                    if let Some(n) = numero(&a, campo) {
                        prop(campo, world::Value::Float(n));
                    }
                }
                if let Some(cl) = texto_opcional(&a, "clima") {
                    prop("clima", world::Value::Text(cl.to_string()));
                }
                if let Some(v) = a.get("vento") {
                    if let Some(d) = v.get("direcao") {
                        prop("vento.direcao", world::Value::Vec3(vec3_de(d, "vento.direcao")?));
                    }
                    if let Some(x) = v.get("velocidade").and_then(Value::as_f64) {
                        prop("vento.velocidade", world::Value::Float(x));
                    }
                    if let Some(x) = v.get("rajada").and_then(Value::as_f64) {
                        prop("vento.rajada", world::Value::Float(x));
                    }
                }
                if ops.is_empty() {
                    return Err(ToolError::new("informe ao menos um campo do ambiente"));
                }
                let n = ops.len();
                c.aplicar_e_responder(&format!("Ambiente ajustado ({n} campo(s))"), ops).await
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "fonte_criar",
            G,
            "Criar fonte de clima (chuva, nascente, vento, fogo)",
            "Fonte ou clima numa posição: `chuva` e `nuvem` (umidade 0 a 1, altitude, area [x, z], taxa mm/h), `nascente` (taxa L/s, material, velocidade), `vento` (direcao, velocidade, rajada, area), `ignicao` (temperatura °C, raio, instante s), `temperatura` (temperatura, area).",
            objeto(
                json!({
                    "tipo": { "type": "string", "enum": ["chuva", "nuvem", "nascente", "vento", "ignicao", "temperatura"] },
                    "id": { "type": "string" },
                    "umidade": { "type": "number" }, "altitude": { "type": "number" }, "area": { "type": "array", "items": { "type": "number" } },
                    "taxa": { "type": "number" }, "deriva": { "type": "boolean" }, "material": { "type": "string" },
                    "velocidade": { "type": ["number", "array"] }, "direcao": esquema_vec3("Direção (vento)."), "rajada": { "type": "number" },
                    "temperatura": { "type": "number" }, "raio": { "type": "number" }, "instante": { "type": "number" }, "pos": esquema_vec3("Posição local (ignição).")
                }),
                &["tipo"],
                true,
            ),
            |c, a, _ctx| async move {
                // `velocidade` é vetor na nascente e número no vento.
                let mut a2 = a.clone();
                if texto_opcional(&a, "tipo") == Some("nascente") && a.get("velocidade").is_some_and(Value::is_number) {
                    a2.as_object_mut().map(|m| m.remove("velocidade"));
                }
                let fonte = fonte_de(&a2)?;
                let nome = fonte.name();
                let op = SceneOp::Fonte {
                    id: texto_opcional(&a, "id").map(str::to_string),
                    fonte,
                    transform: transform_de(&a, Transform::IDENTITY)?,
                };
                c.aplicar_e_responder(&format!("Fonte '{nome}' criada"), vec![op]).await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "luz_criar",
            G,
            "Criar luz",
            "Luz na cena: `Sol` (direcional, pode acompanhar o sol do ambiente), `Ponto`, `Holofote` ou `Ambiente`.",
            objeto(
                json!({
                    "id": { "type": "string" }, "nome": { "type": "string" },
                    "tipo": { "type": "string", "enum": ["Sol", "Ponto", "Holofote", "Ambiente"] },
                    "cor": esquema_vec3("Cor RGB 0..1 (padrão: [1, 0,97, 0,9])."),
                    "intensidade": { "type": "number" }, "alcance": { "type": "number" }, "angulo_deg": { "type": "number" },
                    "sombras": { "type": "boolean" }, "acompanha_sol": { "type": "boolean" }
                }),
                &[],
                true,
            ),
            |c, a, _ctx| async move {
                let tipo = texto_opcional(&a, "tipo").unwrap_or("Sol");
                let j = json!({
                    "tipo": tipo,
                    "cor": vec3_opcional(&a, "cor")?.map(vec3_json).unwrap_or(json!([1.0, 0.97, 0.9])),
                    "intensidade": numero_ou(&a, "intensidade", 1.0),
                    "alcance": numero_ou(&a, "alcance", 10.0),
                    "angulo_deg": numero_ou(&a, "angulo_deg", 45.0),
                    "sombras": booleano(&a, "sombras", tipo == "Sol"),
                    "acompanha_sol": booleano(&a, "acompanha_sol", tipo == "Sol"),
                });
                let luz: LightDef = serde_json::from_value(j).map_err(|e| ToolError::new(format!("luz inválida: {e}")))?;
                adicionar_entidade(&c, &a, "luz", EntityKind::Luz(luz), Vec::new(), "Luz criada").await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "camera_definir",
            G,
            "Criar ou alterar câmera",
            "Cria ou atualiza uma câmera da cena a partir do modo em JSON; com `ativar`, também a torna a câmera ativa.",
            objeto(camera_props(), &["id", "modo"], false),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let nome = texto_opcional(&a, "nome").unwrap_or("").to_string();
                let modo = a.get("modo").cloned().unwrap_or_default();
                crate::campos::recusar(&crate::campos::desconhecidos::<world::camera::CameraMode>(&modo), "modo")?;
                let modo = modo.to_string();
                super::mudancas::tentou();
                let fov = numero_ou(&a, "fov_deg", 60.0) as f32;
                let ativar = booleano(&a, "ativar", false);
                let (v, r) = c
                    .mudar(move |e| {
                        let v = e.upsert_camera_json(&id, &nome, &modo, fov, Author::Claude)?;
                        let r = if ativar {
                            e.apply_ops(vec![SceneOp::Camera(CameraOp::Ativar { id: Some(id.clone()) })], Author::Claude, true)?;
                            Some(e.set_active_camera(&id, 0.0)?)
                        } else {
                            None
                        };
                        Ok((v, r))
                    })
                    .await?;
                Ok(ToolOutput::texto_e_json(
                    format!(
                        "Câmera '{}' definida{} (entrou no desfazer com autor \"claude\").",
                        v.id,
                        if r.is_some() { " e ativada" } else { "" }
                    ),
                    json!({ "id": v.id, "ativa": r.is_some() || v.ativa, "modo": serde_json::from_str::<Value>(&v.modo_json).unwrap_or(Value::Null) }),
                ))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "camera_ativar",
            G,
            "Ativar câmera",
            "Ativa uma câmera no jogo em andamento e, com `na_cena` (padrão), também como câmera inicial da cena.",
            objeto(
                json!({
                    "id": { "type": "string" },
                    "transicao_s": { "type": "number", "minimum": 0, "description": "Duração da transição, s (0 = corte seco)." },
                    "na_cena": { "type": "boolean" }
                }),
                &["id"],
                false,
            ),
            |c, a, _ctx| async move {
                let id = texto(&a, "id")?.to_string();
                let t = numero_ou(&a, "transicao_s", 0.0) as f32;
                let na_cena = booleano(&a, "na_cena", true);
                let v = c
                    .mudar(move |e| {
                        if na_cena {
                            e.apply_ops(vec![SceneOp::Camera(CameraOp::Ativar { id: Some(id.clone()) })], Author::Claude, true)?;
                        }
                        e.set_active_camera(&id, t)
                    })
                    .await?;
                Ok(ToolOutput::texto(format!("Câmera '{}' ativa.", v.id)))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "marcador_criar",
            G,
            "Criar marcador",
            "Marcador de jogo (`spawn`, `checkpoint`, `gatilho`, ponto de interesse) com propriedades.",
            objeto(
                json!({
                    "id": { "type": "string" }, "nome": { "type": "string" },
                    "tipo": { "type": "string" },
                    "props": { "type": "object" },
                    "tags": { "type": "array", "items": { "type": "string" } }
                }),
                &["tipo"],
                true,
            ),
            |c, a, _ctx| async move {
                let tipo = texto(&a, "tipo")?.to_string();
                let props = mapa_world(a.get("props"), "props")?;
                let tags = a
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
                    .unwrap_or_default();
                let base = tipo.clone();
                adicionar_entidade(&c, &a, &base, EntityKind::Marcador { tipo: tipo.clone(), props }, tags, &format!("Marcador '{tipo}' criado")).await
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "cena_nova",
            G,
            "Criar cena nova",
            "Cria e abre uma cena vazia em `caminho`, com câmera e sol (e chão plano, se pedido).",
            objeto(
                json!({
                    "caminho": { "type": "string", "description": "Ex.: cenas/vale.scene.ron." },
                    "nome": { "type": "string" },
                    "dim": { "type": "string", "enum": ["3d", "2d"], "description": "Padrão: 3d." },
                    "chao": { "type": "boolean", "description": "Acrescenta um chão plano de terra (padrão: false)." },
                    "sobrescrever": { "type": "boolean" }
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
                    return Err(ToolError::new(format!("`{caminho}` já existe; use `sobrescrever: true` ou `cena_carregar`")));
                }
                let rel = c.sandbox.relativo(&real);
                let nome = texto_opcional(&a, "nome").unwrap_or("Cena nova").to_string();
                let d2 = texto_opcional(&a, "dim") == Some("2d");
                let chao = booleano(&a, "chao", false);
                let mut cena = world::Scene::<game::GameRules>::new(&nome, if d2 { sim_core::Dim::D2 } else { sim_core::Dim::D3 });
                let camera = world::CameraDef {
                    id: "cam_principal".into(),
                    name: "Principal".into(),
                    mode: world::camera::CameraMode::Free { position: Vec3::new(0.0, 6.0, 18.0), yaw: 0.0, pitch: -15.0 },
                    fov_deg: 60.0,
                    near: 0.05,
                    far: 2000.0,
                };
                let mut entidades = vec![(
                    "cam_principal",
                    "Principal",
                    EntityKind::Camera(camera),
                )];
                let sol: LightDef = serde_json::from_value(json!({
                    "tipo": "Sol", "cor": [1.0, 0.97, 0.9], "intensidade": 1.0, "alcance": 10.0,
                    "angulo_deg": 45.0, "sombras": true, "acompanha_sol": true
                }))
                .map_err(|e| ToolError::new(e.to_string()))?;
                entidades.push(("sol", "Sol", EntityKind::Luz(sol)));
                if chao {
                    entidades.push(("chao", "Chão", EntityKind::Gerador {
                        tipo: "plano".into(),
                        params: valor_world(&json!({ "material": "terra" }), "params")?,
                    }));
                }
                for (id, nome, kind) in entidades {
                    let mut e = world::scene::SceneEntity::new(id, kind);
                    e.nome = nome.to_string();
                    cena.entidades.push(e);
                }
                cena.camera_ativa = Some("cam_principal".into());
                if let Some(p) = real.parent() {
                    std::fs::create_dir_all(p).map_err(|e| ToolError::new(e.to_string()))?;
                }
                ctx.desfazer().antes_de_gravar(&real)?;
                cena.save(&real).map_err(|e| ToolError::new(e.to_string()))?;
                ctx.desfazer().depois_de_gravar(&real);
                let rel2 = rel.clone();
                let info = c.mudar(move |e| e.load_scene(&rel2)).await?;
                Ok(ToolOutput::texto_e_json(
                    format!("Cena `{rel}` criada e aberta ({}, {}).", info.dim, if chao { "com chão" } else { "sem chão" }),
                    json!({ "caminho": rel, "dim": info.dim }),
                ))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "cena_salvar",
            G,
            "Salvar cena",
            "Grava a cena no arquivo atual ou num caminho novo (`*.scene.ron`, dentro do projeto).",
            objeto(json!({ "caminho": { "type": "string" } }), &[], false),
            |c, a, ctx| async move {
                let caminho = match texto_opcional(&a, "caminho").filter(|s| !s.trim().is_empty()) {
                    Some(p) => {
                        let real = c.sandbox.resolver_escrita(p)?;
                        c.sandbox.relativo(&real)
                    }
                    None => {
                        let atual = c.ler(|e| Ok(e.scene_path().to_string())).await?;
                        let real = c.sandbox.resolver_escrita(&atual)?;
                        c.sandbox.relativo(&real)
                    }
                };
                let real = c.sandbox.resolver_escrita(&caminho)?;
                let rel = c.salvar_cena(&ctx, caminho, &real).await?;
                Ok(ToolOutput::texto_e_json(format!("Cena salva em `{rel}`."), json!({ "caminho": rel })))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "cena_carregar",
            G,
            "Carregar cena",
            "Abre outra cena do projeto num mundo novo (histórico novo). Com caminho vazio, refaz o jogo em andamento a partir da cena atual (o \"parar\" do editor).",
            objeto(json!({ "caminho": { "type": "string" } }), &["caminho"], false),
            |c, a, _ctx| async move {
                let caminho = texto(&a, "caminho")?.trim().to_string();
                let rel = if caminho.is_empty() {
                    String::new()
                } else {
                    c.sandbox.relativo(&c.sandbox.resolver(&caminho)?)
                };
                let info = c.mudar(move |e| e.load_scene(&rel)).await?;
                Ok(ToolOutput::texto_e_json(
                    format!("Cena `{}` aberta ({}).", info.cena, info.dim),
                    json!({ "cena": info.cena, "dim": info.dim }),
                ))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "desfazer",
            G,
            "Desfazer",
            "Desfaz o último passo, de cena ou de arquivo. Recusa se ele não for seu, a não ser com `apenas_claude: false`.",
            objeto(
                json!({
                    "apenas_claude": { "type": "boolean", "description": "Recusa se o último passo não for do Claude (padrão: true)." },
                    "forcar": { "type": "boolean", "description": "Desfaz um arquivo mesmo que ele tenha mudado depois (padrão: false)." }
                }),
                &[],
                false,
            ),
            |c, a, ctx| async move {
                let apenas_claude = booleano(&a, "apenas_claude", true);
                // sem engine (projeto que não abre), os arquivos ainda podem ser desfeitos
                let cena = c.ler(|e| Ok(e.history().clone())).await.unwrap_or_default();
                if ctx.desfazer().ultimo(&cena).is_some() {
                    let e = ctx.desfazer().desfazer(booleano(&a, "forcar", false))?;
                    return Ok(ToolOutput::texto_e_json(
                        format!("Desfeito: {} ({}).", e.descricao, e.caminhos.join(", ")),
                        json!({ "desfeito": e.descricao, "caminhos": e.caminhos }),
                    ));
                }
                let (desc, h) = c
                    .mudar(move |e| {
                        let ultimo = e
                            .history()
                            .entradas
                            .iter()
                            .rev()
                            .find(|x| !x.desfeita)
                            .cloned()
                            .ok_or_else(|| api::ApiError::precondition("nada para desfazer"))?;
                        if apenas_claude && ultimo.autor != Author::Claude {
                            return Err(api::ApiError::precondition(format!(
                                "o último passo (\"{}\") é de {}, não do Claude; peça ao usuário ou use `apenas_claude: false` só se ele pedir",
                                ultimo.descricao,
                                ultimo.autor.as_str()
                            )));
                        }
                        let h = e.undo()?;
                        Ok((ultimo.descricao, h))
                    })
                    .await?;
                Ok(ToolOutput::texto_e_json(
                    format!("Desfeito: {desc}."),
                    json!({ "desfeito": desc, "historico": h.entradas.len() }),
                ))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "refazer",
            G,
            "Refazer",
            "Refaz o último passo desfeito, de cena ou de arquivo.",
            objeto(json!({ "forcar": { "type": "boolean" } }), &[], false),
            |c, a, ctx| async move {
                let forcar = booleano(&a, "forcar", false);
                let cena = c.ler(|e| Ok(e.history().clone())).await.unwrap_or_default();
                let arquivo = |e: crate::EdicaoArquivos| {
                    ToolOutput::texto_e_json(
                        format!("Refeito: {} ({}).", e.descricao, e.caminhos.join(", ")),
                        json!({ "refeito": e.descricao, "caminhos": e.caminhos }),
                    )
                };
                if ctx.desfazer().proximo(&cena).is_some() {
                    return Ok(arquivo(ctx.desfazer().refazer(forcar)?));
                }
                let h = match c.mudar(|e| e.redo()).await {
                    Ok(h) => h,
                    // a cena não tem mais o que refazer, mas pode sobrar um arquivo
                    Err(e) if ctx.desfazer().listar().iter().any(|x| x.desfeita) => {
                        return ctx.desfazer().refazer(forcar).map(arquivo).map_err(|_| e);
                    }
                    Err(e) => return Err(e),
                };
                let ultimo = h.entradas.iter().rev().find(|x| !x.desfeita).map(|x| x.descricao.clone()).unwrap_or_default();
                Ok(ToolOutput::texto(format!("Refeito: {ultimo}.")))
            },
        )
        .destrutiva(),
        ferramenta(
            c,
            "snapshot_salvar",
            G,
            "Salvar snapshot",
            "Grava o estado atual do jogo em andamento como snapshot nomeado (`.evengia/snapshots/<nome>.evsnap`).",
            objeto(json!({ "nome": { "type": "string" } }), &["nome"], false),
            |c, a, _ctx| async move {
                let nome = texto(&a, "nome")?.to_string();
                // só a cópia segura a engine; comprimir e gravar é fora dela
                let copia = c.mudar(move |e| e.capturar_snapshot(&nome)).await?;
                let s = tokio::task::spawn_blocking(move || copia.gravar())
                    .await
                    .map_err(|e| ToolError::new(e.to_string()))?
                    .map_err(super::erro_api)?;
                Ok(ToolOutput::texto_e_json(
                    format!("Snapshot '{}' gravado (passo {}, {} bytes).", s.nome, s.passo, s.tamanho),
                    json!({ "nome": s.nome, "passo": s.passo, "tamanho": s.tamanho }),
                ))
            },
        )
        .aditiva(),
        ferramenta(
            c,
            "snapshot_carregar",
            G,
            "Carregar snapshot",
            "Volta o jogo em andamento a um snapshot nomeado (a cena não muda).",
            objeto(json!({ "nome": { "type": "string" } }), &["nome"], false),
            |c, a, _ctx| async move {
                let nome = texto(&a, "nome")?.to_string();
                let n2 = nome.clone();
                let s = c.mudar(move |e| e.load_snapshot(&n2)).await?;
                Ok(ToolOutput::texto(format!("Snapshot '{nome}' carregado (passo {}).", s.passo)))
            },
        )
        .destrutiva(),
    ]
}
