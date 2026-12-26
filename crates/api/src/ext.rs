//! Extensão `api` do mundo: executa os comandos da API que mudam o mundo vivo sem ser operação
//! de cena (ativar câmera com transição, tirar ou mover uma entidade só no mundo vivo, avançar
//! eras). Eles viajam como `InputEvent::Jogo { tipo: "api.*" }`, então entram no replay e no
//! anel de voltar no tempo como qualquer entrada, e o mundo os reaplica igual na reprodução.

use world::eras::EraOptions;
use world::scene::SceneGame;
use world::{CameraTransition, InputEvent, SceneOp, Value, ValueMap, World, WorldExtension};

/// Nome da extensão (chave do blob no snapshot).
pub const NOME_EXTENSAO_API: &str = "api";
/// Prefixo dos comandos.
pub const PREFIXO_COMANDO: &str = "api.";

/// Comando: troca a câmera ativa (alvo = id, vazio = nenhuma; dado `transicao_s`).
pub const CMD_CAMERA: &str = "api.camera";
/// Comando: tira uma entidade do mundo vivo (alvo = id).
pub const CMD_DESPAWN: &str = "api.despawn";
/// Comando: move uma entidade do mundo vivo (alvo = id; dado `transform`).
pub const CMD_MOVER: &str = "api.mover";
/// Comando: avança eras (dado `anos`).
pub const CMD_ERAS: &str = "api.eras";
/// Comando: hora do dia (dado `hora`, 0..24; o relógio anda para a frente até ela).
pub const CMD_HORA: &str = "api.hora";
/// Comando: tempo (dado `estado`: `clear`, `rain`, `thunder`; `centro` vec3 da chuva).
pub const CMD_CLIMA: &str = "api.clima";
/// Comando: bloco de 1 m de material num ponto (dados `ponto`, `material`; vazio/`ar` = tira as
/// partículas do cubo).
pub const CMD_BLOCO: &str = "api.bloco";
/// Comando: propriedades de jogo de uma entidade viva (alvo = id; dado `props`, mapa).
pub const CMD_PROPS: &str = "api.props";
/// Comando: nome para exibir de uma entidade viva (alvo = id; dado `nome`).
pub const CMD_NOME: &str = "api.nome";
/// Comando: cria uma entidade só no mundo vivo (dado `entidade`, `SceneEntity`; o id vira
/// único se já existir).
pub const CMD_CRIAR: &str = "api.criar";
/// Id da nuvem criada pelo comando de clima.
pub const ID_NUVEM_API: &str = "clima_api";

/// Extensão `api` (sem estado próprio no snapshot).
#[derive(Debug, Default)]
pub struct ApiExtension {
    /// Resultado do último comando (a engine lê logo depois de aplicar a entrada).
    pub ultimo: Option<Result<Value, String>>,
}

impl ApiExtension {
    /// Extensão nova.
    pub fn new() -> Self {
        Self::default()
    }

    /// Em caixa, para `WorldOptions::extensoes`.
    pub fn boxed<G: SceneGame>() -> Box<dyn WorldExtension<G>> {
        Box::new(Self::new())
    }
}

fn jogo(tipo: &str, alvo: &str, dados: ValueMap) -> InputEvent {
    InputEvent::Jogo {
        tipo: tipo.to_string(),
        origem: "api".into(),
        alvo: alvo.to_string(),
        dados,
    }
}

/// Entrada que ativa uma câmera (`None` = nenhuma) com transição (0 = corte seco).
pub fn comando_camera(id: Option<&str>, transicao_s: f32) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert("transicao_s".into(), Value::Float(transicao_s as f64));
    jogo(CMD_CAMERA, id.unwrap_or(""), d)
}

/// Entrada que tira uma entidade do mundo vivo.
pub fn comando_despawn(id: &str) -> InputEvent {
    jogo(CMD_DESPAWN, id, ValueMap::new())
}

/// Entrada que move uma entidade do mundo vivo.
pub fn comando_mover(id: &str, t: &sim_core::Transform) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert(
        "transform".into(),
        Value::from_serialize(t).unwrap_or(Value::Map(ValueMap::new())),
    );
    jogo(CMD_MOVER, id, d)
}

/// Entrada que define a hora do dia (0..24).
pub fn comando_hora(hora: f64) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert("hora".into(), Value::Float(hora));
    jogo(CMD_HORA, "", d)
}

/// Entrada que troca o tempo (`clear`, `rain`, `thunder`), com a chuva centrada em `centro`.
pub fn comando_clima(estado: &str, centro: glam::Vec3) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert("estado".into(), Value::Text(estado.to_string()));
    d.insert("centro".into(), Value::Vec3(centro));
    jogo(CMD_CLIMA, "", d)
}

/// Entrada que põe (ou tira, com material vazio ou `ar`) um bloco de 1 m num ponto.
pub fn comando_bloco(ponto: glam::Vec3, material: &str) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert("ponto".into(), Value::Vec3(ponto));
    d.insert("material".into(), Value::Text(material.to_string()));
    jogo(CMD_BLOCO, "", d)
}

/// Entrada que define propriedades de jogo de uma entidade viva.
pub fn comando_props(id: &str, props: ValueMap) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert("props".into(), Value::Map(props));
    jogo(CMD_PROPS, id, d)
}

/// Entrada que troca o nome para exibir de uma entidade viva.
pub fn comando_nome(id: &str, nome: &str) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert("nome".into(), Value::Text(nome.to_string()));
    jogo(CMD_NOME, id, d)
}

/// Entrada que cria uma entidade só no mundo vivo.
pub fn comando_criar(e: &world::SceneEntity) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert(
        "entidade".into(),
        Value::from_serialize(e).unwrap_or(Value::Map(ValueMap::new())),
    );
    jogo(CMD_CRIAR, &e.id, d)
}

/// Entrada que avança `anos` de eras.
pub fn comando_eras(anos: f64) -> InputEvent {
    let mut d = ValueMap::new();
    d.insert("anos".into(), Value::Float(anos));
    jogo(CMD_ERAS, "", d)
}

fn executar<G: SceneGame>(
    w: &mut World<G>,
    tipo: &str,
    alvo: &str,
    dados: &ValueMap,
) -> Result<Value, String> {
    match tipo {
        CMD_CAMERA => {
            let t = dados
                .get("transicao_s")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as f32;
            let transicao = if t > 0.0 {
                CameraTransition::Smooth { duration_s: t }
            } else {
                CameraTransition::Cut
            };
            let id = (!alvo.is_empty()).then_some(alvo);
            w.set_active_camera(id, transicao)
                .map_err(|e| e.to_string())?;
            Ok(Value::Text(alvo.to_string()))
        }
        CMD_DESPAWN => {
            if !w.entities.contains_key(alvo) {
                return Err(format!("entidade '{alvo}' não existe"));
            }
            if w.scene.entity(alvo).is_some() {
                w.apply_scene_op(&SceneOp::RemoverEntidade {
                    id: alvo.to_string(),
                })
                .map_err(|e| e.to_string())?;
            }
            w.despawn_entity(alvo);
            Ok(Value::Text(alvo.to_string()))
        }
        CMD_MOVER => {
            let t: sim_core::Transform = dados
                .get("transform")
                .ok_or("'api.mover' sem 'transform'")?
                .deserialize_into()
                .map_err(|e| format!("transformação inválida: {e}"))?;
            w.move_entity(alvo, t).map_err(|e| e.to_string())?;
            Ok(Value::Text(alvo.to_string()))
        }
        CMD_ERAS => {
            let anos = dados
                .get("anos")
                .and_then(Value::as_f64)
                .ok_or("'api.eras' sem 'anos'")?;
            if !(anos.is_finite() && anos > 0.0) {
                return Err(format!("anos inválidos: {anos}"));
            }
            let rel = w
                .fast_forward_era(&EraOptions::years(anos), None)
                .map_err(|e| e.to_string())?;
            Value::from_serialize(&rel).map_err(|e| e.to_string())
        }
        CMD_HORA => {
            let hora = dados
                .get("hora")
                .and_then(Value::as_f64)
                .filter(|h| h.is_finite())
                .ok_or("'api.hora' sem 'hora'")?
                .rem_euclid(24.0);
            let delta = (hora - w.clock.hour_of_day()).rem_euclid(24.0);
            w.clock.tempo_s += delta * 3600.0;
            w.emit(world::WorldEvent::new("world.time_set", "api", "").with("hora", hora));
            Ok(Value::Float(hora))
        }
        CMD_CLIMA => {
            let estado = dados.get("estado").and_then(Value::as_str).unwrap_or("");
            let centro = dados
                .get("centro")
                .and_then(Value::as_vec3)
                .unwrap_or(glam::Vec3::ZERO);
            match estado {
                "clear" | "limpo" => {
                    for c in &mut w.climate.nuvens {
                        c.agua = 0.0;
                        c.chovendo = false;
                    }
                    if w.scene.entity(ID_NUVEM_API).is_some() {
                        w.apply_scene_op(&SceneOp::RemoverEntidade {
                            id: ID_NUVEM_API.to_string(),
                        })
                        .map_err(|e| e.to_string())?;
                    }
                }
                "rain" | "chuva" | "thunder" | "tempestade" => {
                    let forte = matches!(estado, "thunder" | "tempestade");
                    let fonte = world::SourceDef::Nuvem {
                        umidade: 1.0,
                        altitude: 12.0,
                        area: glam::Vec2::new(10.0, 10.0),
                        taxa: if forte { 40.0 } else { 10.0 },
                        deriva: false,
                    };
                    w.apply_scene_op(&SceneOp::Fonte {
                        id: Some(ID_NUVEM_API.to_string()),
                        fonte,
                        transform: sim_core::Transform::from_translation(glam::Vec3::new(
                            centro.x, 0.0, centro.z,
                        )),
                    })
                    .map_err(|e| e.to_string())?;
                }
                outro => {
                    return Err(format!(
                        "tempo '{outro}' desconhecido (use clear, rain ou thunder)"
                    ));
                }
            }
            w.emit(world::WorldEvent::new("world.weather_set", "api", "").with("estado", estado));
            Ok(Value::Text(estado.to_string()))
        }
        CMD_BLOCO => {
            let p = dados
                .get("ponto")
                .and_then(Value::as_vec3)
                .ok_or("'api.bloco' sem 'ponto'")?;
            let material = dados.get("material").and_then(Value::as_str).unwrap_or("");
            if material.is_empty() || matches!(material, "ar" | "air") {
                let caixa = sim_core::Aabb {
                    min: p - glam::Vec3::splat(0.5),
                    max: p + glam::Vec3::splat(0.5),
                };
                let ids = w.sim.particles_in(&caixa);
                let fixas = ids.len();
                for i in ids {
                    w.sim.despawn_particle(i);
                }
                return Ok(Value::Int(fixas as i64));
            }
            if w.materiais.try_id(material).is_none() {
                return Err(format!("material '{material}' não existe"));
            }
            let id = w.scene.unique_id("bloco");
            let mut params = ValueMap::new();
            params.insert("tamanho".into(), Value::Vec3(glam::Vec3::ONE));
            params.insert("material".into(), Value::Text(material.to_string()));
            let e = world::SceneEntity::new(
                &id,
                world::scene::EntityKind::Gerador {
                    tipo: "bloco".into(),
                    params: Value::Map(params),
                },
            )
            .at(p);
            w.apply_scene_op(&SceneOp::AdicionarEntidade {
                entidade: e,
                indice: None,
            })
            .map_err(|e| e.to_string())?;
            Ok(Value::Text(id))
        }
        CMD_PROPS => {
            let props = dados
                .get("props")
                .and_then(Value::as_map)
                .cloned()
                .unwrap_or_default();
            let e = w
                .entity_mut(alvo)
                .ok_or_else(|| format!("entidade '{alvo}' não existe"))?;
            let nomes: Vec<Value> = props.keys().map(|k| Value::Text(k.clone())).collect();
            e.props.extend(props);
            w.emit(
                world::WorldEvent::new("entity.parameters_changed", alvo, "")
                    .with("nomes", Value::List(nomes)),
            );
            Ok(Value::Text(alvo.to_string()))
        }
        CMD_NOME => {
            let nome = dados.get("nome").and_then(Value::as_str).unwrap_or("");
            let e = w
                .entity_mut(alvo)
                .ok_or_else(|| format!("entidade '{alvo}' não existe"))?;
            e.nome = nome.to_string();
            Ok(Value::Text(nome.to_string()))
        }
        CMD_CRIAR => {
            let mut e: world::SceneEntity = dados
                .get("entidade")
                .ok_or("'api.criar' sem 'entidade'")?
                .deserialize_into()
                .map_err(|e| format!("entidade inválida: {e}"))?;
            let base = if e.id.trim().is_empty() {
                e.kind_name().to_string()
            } else {
                e.id.clone()
            };
            e.id = w.scene.unique_id(&base);
            let id = e.id.clone();
            w.apply_scene_op(&SceneOp::AdicionarEntidade {
                entidade: e,
                indice: None,
            })
            .map_err(|e| e.to_string())?;
            Ok(Value::Text(id))
        }
        outro => Err(format!("comando da api desconhecido '{outro}'")),
    }
}

impl<G: SceneGame> WorldExtension<G> for ApiExtension {
    fn name(&self) -> &str {
        NOME_EXTENSAO_API
    }

    fn on_input(&mut self, world: &mut World<G>, entrada: &InputEvent) -> bool {
        match entrada {
            InputEvent::Jogo {
                tipo, alvo, dados, ..
            } if tipo.starts_with(PREFIXO_COMANDO) => {
                self.ultimo = Some(executar(world, tipo, alvo, dados));
                true
            }
            _ => false,
        }
    }
}
