//! Serviços do Control API do ModBridge sobre a engine.

use super::conv::{self, Papel};
use super::materia::{self, material_de};
use super::objetos;
use super::proto as mb;
use super::receitas::{self, Busca, Recusa};
use super::tarefas::{self, Quem, Tarefa};
use super::{Adaptador, ID_SESSAO, JOGO, MAX_MSG, PROTOCOLO, entrada, status};
use crate::config::CaptureRequest;
use crate::engine::{Engine, FollowOptions, LookTarget, MoveOptions};
use crate::error::{ApiError, ApiResult};
use glam::{Quat, Vec3};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};
use tokio_stream::Stream;
use tokio_stream::wrappers::BroadcastStream;
use tonic::{Request, Response, Status};
use world::scene::EntityKind;
use world::{SceneEntity, Value, ValueMap};

/// Serviços sobre o estado do adaptador.
#[derive(Clone)]
pub(crate) struct Servico {
    a: Arc<Adaptador>,
}

/// Roteador com todos os serviços do Control API.
pub(crate) fn rotas(a: Arc<Adaptador>) -> tonic::transport::server::Router {
    use mb::*;
    let s = Servico { a };
    macro_rules! svc {
        ($t:ty) => {
            <$t>::new(s.clone())
                .max_decoding_message_size(MAX_MSG)
                .max_encoding_message_size(MAX_MSG)
        };
    }
    tonic::transport::Server::builder()
        .tcp_nodelay(true)
        .add_service(svc!(session_server::SessionServer<Servico>))
        .add_service(svc!(player_server::PlayerServer<Servico>))
        .add_service(svc!(world_server::WorldServer<Servico>))
        .add_service(svc!(npc_server::NpcServer<Servico>))
        .add_service(svc!(companion_server::CompanionServer<Servico>))
        .add_service(svc!(perception_server::PerceptionServer<Servico>))
        .add_service(svc!(input_server::InputServer<Servico>))
        .add_service(svc!(media_server::MediaServer<Servico>))
        .add_service(svc!(events_server::EventsServer<Servico>))
}

impl Servico {
    async fn ler<R, F>(&self, f: F) -> Result<R, Status>
    where
        F: FnOnce(&Engine) -> ApiResult<R> + Send + 'static,
        R: Send + 'static,
    {
        self.a.h.call(f).await.map_err(status)?.map_err(status)
    }

    async fn mudar<R, F>(&self, f: F) -> Result<R, Status>
    where
        F: FnOnce(&mut Engine) -> ApiResult<R> + Send + 'static,
        R: Send + 'static,
    {
        self.a.h.call_mut(f).await.map_err(status)?.map_err(status)
    }
}

fn sessao(s: &str) -> Result<(), Status> {
    if s.is_empty() || s == ID_SESSAO {
        Ok(())
    } else {
        Err(Status::not_found(format!(
            "sessão \"{s}\" não existe (a engine tem só \"{ID_SESSAO}\")"
        )))
    }
}

fn sem_suporte(o_que: &str) -> Status {
    Status::unimplemented(format!(
        "a Evengia não suporta {o_que} (capacidade não declarada)"
    ))
}

/// Ação aposentada no protocolo 1.8 (a mensagem é a do contrato).
fn aposentada(dica: &str) -> Status {
    Status::unimplemented(format!("ação aposentada no protocolo 1.8: {dica}"))
}

const DECISAO_DO_HOST: &str = "decisão do host: get_blocks + break_block + place + walk";

fn ok(
    msg: &str,
    dados: Vec<(&str, mb::Value)>,
    entidade: Option<mb::EntityState>,
) -> mb::CommandReply {
    mb::CommandReply {
        code: mb::ResultCode::Ok as i32,
        message: msg.to_string(),
        data: dados.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        entity: entidade,
    }
}

fn resp<T>(v: T) -> Result<Response<T>, Status> {
    Ok(Response::new(v))
}

/// Jogador pelo id (vazio = o principal).
fn jogador(e: &Engine, id: &str) -> ApiResult<String> {
    if id.is_empty() {
        return conv::jogadores(e).into_iter().next().ok_or_else(|| {
            ApiError::not_found(
                "a cena não tem jogador (entidade com a etiqueta jogador ou player)",
            )
        });
    }
    let v = e.entity(id)?;
    if conv::papel(&v) == Papel::Jogador {
        Ok(id.to_string())
    } else {
        Err(ApiError::not_found(format!("'{id}' não é um jogador")))
    }
}

/// Confere o papel de uma entidade.
fn com_papel(e: &Engine, id: &str, p: Papel, nome: &str) -> ApiResult<()> {
    let v = e.entity(id)?;
    if conv::papel(&v) == p {
        Ok(())
    } else {
        Err(ApiError::not_found(format!("'{id}' não é {nome}")))
    }
}

fn estado(e: &Engine, id: &str) -> ApiResult<mb::EntityState> {
    let principal = conv::jogadores(e).into_iter().next();
    conv::estado(e, id, principal.as_deref())
        .ok_or_else(|| ApiError::not_found(format!("entidade '{id}' não existe")))
}

/// Teletransporta (yaw opcional, graus). Quem tem corpo rígido vai pela física, que zera a
/// velocidade e não varre o caminho.
fn teleportar(e: &mut Engine, id: &str, p: Vec3, yaw: Option<f32>) -> ApiResult<()> {
    if e.world().velocidade(id).is_none() {
        return e.teleport(id, p, yaw);
    }
    let yaw = yaw.filter(|y| y.is_finite());
    let personagem = e.world().e_personagem(id);
    let mut t = e
        .world()
        .entity(id)
        .ok_or_else(|| ApiError::not_found(format!("entidade '{id}' não existe")))?
        .transform;
    t.translation = p;
    if let Some(y) = yaw.filter(|_| !personagem) {
        t.rotation = Quat::from_rotation_y(-y.to_radians());
    }
    e.teleportar(id, t)?;
    if let Some(yaw) = yaw.filter(|_| personagem) {
        let pitch = conv::angulos(e, id).1;
        e.look(id, LookTarget::Angulos { yaw, pitch })?;
    }
    Ok(())
}

fn velocidade(speed: f64) -> f32 {
    if speed > 0.0 && speed.is_finite() {
        speed as f32
    } else {
        1.0
    }
}

/// Ponto onde a chuva cai: o jogador principal ou o centro dos limites da cena.
fn centro(e: &Engine) -> Vec3 {
    if let Some(j) = conv::jogadores(e).first()
        && let Some(p) = e.world().entity_position(j)
    {
        return p;
    }
    e.world()
        .sim
        .config
        .bounds
        .map_or(Vec3::ZERO, |b| (b.min + b.max) * 0.5)
}

fn slug(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let t = t.trim_matches('_').to_string();
    if t.is_empty() { "entidade".into() } else { t }
}

/// Entidade a criar a partir do tipo do `SpawnEntity`.
fn entidade_para(tipo: &str, nome: &str, extra: &ValueMap) -> ApiResult<SceneEntity> {
    let t = tipo.trim().trim_start_matches("evengia:");
    let txt = |k: &str| extra.get(k).and_then(Value::as_str).map(str::to_string);
    let base = txt("id").unwrap_or_else(|| slug(if nome.is_empty() { t } else { nome }));
    let (kind, tags): (EntityKind, Vec<String>) = if t == "npc" {
        (
            EntityKind::Marcador {
                tipo: "npc".into(),
                props: ValueMap::new(),
            },
            vec!["npc".into()],
        )
    } else if matches!(t, "companheiro" | "companion") {
        (
            EntityKind::Marcador {
                tipo: "companheiro".into(),
                props: ValueMap::new(),
            },
            vec!["companion".into()],
        )
    } else if let Some(m) = t.strip_prefix("marcador:") {
        (
            EntityKind::Marcador {
                tipo: m.to_string(),
                props: extra
                    .get("props")
                    .and_then(Value::as_map)
                    .cloned()
                    .unwrap_or_default(),
            },
            Vec::new(),
        )
    } else if let Some(c) = t
        .strip_prefix("prefab:")
        .or_else(|| t.ends_with(".prefab.ron").then_some(t))
    {
        (
            EntityKind::Prefab {
                caminho: c.to_string(),
                params: extra
                    .get("params")
                    .and_then(Value::as_map)
                    .cloned()
                    .unwrap_or_default(),
                overrides: Default::default(),
            },
            Vec::new(),
        )
    } else if let Some(esp) = t.strip_prefix("corpo:") {
        let def = match extra.get("def") {
            Some(d) => d.clone(),
            None => {
                let mut d = ValueMap::new();
                d.insert("species".into(), Value::Text(esp.to_string()));
                d.insert(
                    "height".into(),
                    extra.get("height").cloned().unwrap_or(Value::Float(1.7)),
                );
                d.insert(
                    "mass".into(),
                    extra.get("mass").cloned().unwrap_or(Value::Float(70.0)),
                );
                d.insert(
                    "seed".into(),
                    extra.get("seed").cloned().unwrap_or(Value::Int(1)),
                );
                Value::Map(d)
            }
        };
        (
            EntityKind::Corpo {
                def,
                controlador: Some(txt("controlador").unwrap_or_else(|| "equilibrio".into())),
            },
            vec!["no_chao".into()],
        )
    } else if let Some(c) = t.strip_prefix("asset:") {
        (
            EntityKind::Asset {
                caminho: c.to_string(),
                materiais: Default::default(),
            },
            Vec::new(),
        )
    } else if let Some(g) = t.strip_prefix("gerador:") {
        (
            EntityKind::Gerador {
                tipo: g.to_string(),
                params: extra
                    .get("params")
                    .cloned()
                    .unwrap_or(Value::Map(ValueMap::new())),
            },
            Vec::new(),
        )
    } else if !t.is_empty()
        && t.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.'))
    {
        // tipo de outro jogo ("zombie", "minecraft:villager"): NPC genérico com esse tipo
        let nome_tipo = t.rsplit(':').next().unwrap_or(t).to_string();
        (
            EntityKind::Marcador {
                tipo: nome_tipo,
                props: ValueMap::new(),
            },
            vec!["npc".into()],
        )
    } else {
        return Err(ApiError::invalid(format!(
            "tipo '{tipo}' inválido (use npc, companheiro, marcador:<tipo>, prefab:<caminho>, corpo:<espécie>, asset:<caminho>, gerador:<tipo> ou um nome simples, que vira um NPC desse tipo)"
        )));
    };
    let mut e = SceneEntity::new(&base, kind);
    e.nome = nome.to_string();
    e.tags = tags;
    if let Some(l) = extra.get("tags").and_then(Value::as_list) {
        e.tags
            .extend(l.iter().filter_map(Value::as_str).map(str::to_string));
    }
    Ok(e)
}

/// Cria uma entidade só no mundo vivo e devolve o estado dela.
fn criar(e: &mut Engine, mut ent: SceneEntity, pos: Vec3, yaw: f32) -> ApiResult<mb::EntityState> {
    ent.transform.translation = pos;
    ent.transform.rotation = Quat::from_rotation_y(-yaw.to_radians());
    let id = e.spawn_live(&ent)?;
    if yaw != 0.0 {
        let _ = e.look(&id, LookTarget::Angulos { yaw, pitch: 0.0 });
    }
    estado(e, &id)
}

/// Entidade mais perto na mira (cone de 30°) até `alcance` metros.
pub(crate) fn na_mira(e: &Engine, id: &str, alcance: f32) -> ApiResult<Option<String>> {
    let (eye, rot) =
        conv::olhos(e, id).ok_or_else(|| ApiError::not_found(format!("'{id}' sem posição")))?;
    let frente = rot * Vec3::Z;
    let mut melhor: Option<(f32, String)> = None;
    for v in e.entities("", "") {
        if v.id == id || !v.vivo || v.grupo.is_some() {
            continue;
        }
        let d = v.transform.translation + Vec3::Y * 0.8 - eye;
        let dist = d.length();
        if dist < alcance
            && dist > 1e-3
            && frente.angle_between(d / dist) < 30f32.to_radians()
            && melhor.as_ref().is_none_or(|(m, _)| dist < *m)
        {
            melhor = Some((dist, v.id));
        }
    }
    Ok(melhor.map(|(_, i)| i))
}

/// Comandos de chat (`/...`).
fn comando_chat(e: &mut Engine, jogador: &str, msg: &str) -> ApiResult<mb::CommandReply> {
    let partes: Vec<&str> = msg[1..].split_whitespace().collect();
    let num = |i: usize| -> ApiResult<f64> {
        partes
            .get(i)
            .and_then(|s| s.replace(',', ".").parse::<f64>().ok())
            .filter(|x| x.is_finite())
            .ok_or_else(|| ApiError::invalid(format!("'{msg}': número esperado na posição {i}")))
    };
    match partes.first().copied().unwrap_or("") {
        "tp" => {
            let p = Vec3::new(num(1)? as f32, num(2)? as f32, num(3)? as f32);
            teleportar(e, jogador, p, None)?;
            Ok(ok(
                "teletransportado",
                vec![("position", conv::valor(&Value::Vec3(p)))],
                None,
            ))
        }
        "hora" | "time" => {
            let h = match partes.get(1).copied() {
                Some("day" | "dia") => 9.0,
                Some("noon" | "meiodia") => 12.0,
                Some("night" | "noite") => 21.0,
                Some("midnight" | "meianoite") => 0.0,
                _ => num(1)?,
            };
            e.set_time_of_day(h)?;
            Ok(ok("hora definida", vec![("hora", conv::real(h))], None))
        }
        "tempo" | "weather" => {
            let t = partes.get(1).copied().unwrap_or("clear");
            let c = centro(e);
            e.set_weather(t, c)?;
            Ok(ok(
                "tempo definido",
                vec![("weather", conv::texto(t))],
                None,
            ))
        }
        "snapshot" => {
            let nome = partes
                .get(2)
                .copied()
                .ok_or_else(|| ApiError::invalid("uso: /snapshot salvar|carregar <nome>"))?;
            match partes.get(1).copied() {
                Some("salvar" | "save") => {
                    let i = e.save_snapshot(nome)?;
                    Ok(ok(
                        "snapshot gravado",
                        vec![
                            ("path", conv::texto(&i.caminho.display().to_string())),
                            ("step", conv::inteiro(i.passo as i64)),
                        ],
                        None,
                    ))
                }
                Some("carregar" | "load") => {
                    let s = e.load_snapshot(nome)?;
                    Ok(ok(
                        "snapshot carregado",
                        vec![("step", conv::inteiro(s.passo as i64))],
                        None,
                    ))
                }
                _ => Err(ApiError::invalid("uso: /snapshot salvar|carregar <nome>")),
            }
        }
        "eras" => {
            let anos = num(1)?;
            let r = e.fast_forward(anos, None)?;
            Ok(ok(
                "eras avançadas",
                vec![
                    ("world_years", conv::real(r.estado.anos_mundo)),
                    ("wall_seconds", conv::real(r.segundos_parede)),
                ],
                None,
            ))
        }
        outro => Err(ApiError::invalid(format!(
            "comando '/{outro}' desconhecido (use /tp, /hora, /tempo, /snapshot ou /eras)"
        ))),
    }
}

// ---------------------------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------------------------

#[tonic::async_trait]
impl mb::session_server::Session for Servico {
    async fn list_sessions(
        &self,
        _r: Request<mb::ListSessionsRequest>,
    ) -> Result<Response<mb::ListSessionsResponse>, Status> {
        let a = self.a.clone();
        let (caps, info) = self.ler(move |e| Ok((a.capacidades(e), e.info()))).await?;
        let mut extra = ValueMap::new();
        extra.insert("projeto".into(), Value::Text(info.projeto));
        extra.insert("cena".into(), Value::Text(info.cena));
        extra.insert("modo".into(), Value::Text(info.modo.as_str().into()));
        extra.insert("dim".into(), Value::Text(info.dim.into()));
        resp(mb::ListSessionsResponse {
            sessions: vec![mb::SessionInfo {
                id: ID_SESSAO.into(),
                game: JOGO.into(),
                game_version: info.versao_engine,
                sides: vec![mb::Side::Both as i32],
                capabilities: caps,
                connected_at_ms: self.a.conectada_em_ms,
                protocol_version: Some(mb::ProtocolVersion {
                    major: PROTOCOLO.0,
                    minor: PROTOCOLO.1,
                }),
                instance_id: self.a.instancia.clone(),
                process_id: std::process::id(),
                extra: conv::mapa(&extra),
            }],
        })
    }

    async fn get_capabilities(
        &self,
        r: Request<mb::GetCapabilitiesRequest>,
    ) -> Result<Response<mb::GetCapabilitiesResponse>, Status> {
        sessao(&r.get_ref().session)?;
        let a = self.a.clone();
        let caps = self.ler(move |e| Ok(a.capacidades(e))).await?;
        resp(mb::GetCapabilitiesResponse {
            session: ID_SESSAO.into(),
            capabilities: caps,
        })
    }

    async fn ping(
        &self,
        r: Request<mb::PingRequest>,
    ) -> Result<Response<mb::PingResponse>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let agora_us = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as i64)
            .unwrap_or(0);
        resp(mb::PingResponse {
            client_time_us: r.client_time_us,
            bridge_time_us: agora_us,
            link_rtt_us: 0,
            session: r.session,
            payload: r.payload,
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Player
// ---------------------------------------------------------------------------------------------

#[tonic::async_trait]
impl mb::player_server::Player for Servico {
    async fn get_players(
        &self,
        r: Request<mb::GetPlayersRequest>,
    ) -> Result<Response<mb::GetPlayersResponse>, Status> {
        sessao(&r.get_ref().session)?;
        let players = self
            .ler(|e| {
                let js = conv::jogadores(e);
                let principal = js.first().cloned();
                Ok(js
                    .iter()
                    .filter_map(|id| conv::estado(e, id, principal.as_deref()))
                    .collect())
            })
            .await?;
        resp(mb::GetPlayersResponse { players })
    }

    async fn set_movement(
        &self,
        r: Request<mb::SetMovementRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let a = self.a.clone();
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            a.cancelar_tarefa(e, &id, tarefas::INTERROMPIDA);
            e.set_movement(
                &id,
                r.forward,
                r.strafe,
                r.sprint,
                r.sneak,
                r.duration_ms.max(0) as f32 / 1000.0,
            )?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn look(
        &self,
        r: Request<mb::LookRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        use mb::look_request::Target;
        let alvo = match r.target {
            Some(Target::Rotation(rot)) => LookTarget::Angulos {
                yaw: rot.yaw,
                pitch: rot.pitch,
            },
            Some(Target::Delta(d)) => LookTarget::Delta {
                yaw: d.yaw,
                pitch: d.pitch,
            },
            Some(Target::Position(p)) => LookTarget::Ponto(conv::vec3_de(Some(&p))),
            Some(Target::EntityId(id)) => LookTarget::Entidade(id),
            None => {
                return Err(Status::invalid_argument(
                    "Look sem alvo (rotation, delta, position ou entity_id)",
                ));
            }
        };
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            e.look(&id, alvo)?;
            let (yaw, pitch) = conv::angulos(e, &id);
            Ok(ok(
                "",
                vec![
                    ("yaw", conv::real(yaw as f64)),
                    ("pitch", conv::real(pitch as f64)),
                    ("duration_ms", conv::inteiro(0)),
                ],
                None,
            ))
        })
        .await
        .map(Response::new)
    }

    async fn jump(
        &self,
        r: Request<mb::JumpRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            e.jump(&id)?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn teleport(
        &self,
        r: Request<mb::TeleportRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let a = self.a.clone();
        self.mudar(move |e| {
            let id = if r.entity_id.is_empty() {
                jogador(e, "")?
            } else {
                r.entity_id.clone()
            };
            let p = conv::vec3_de(r.position.as_ref());
            let yaw = (!r.keep_rotation)
                .then(|| r.rotation.as_ref().map(|x| x.yaw))
                .flatten();
            a.cancelar_tarefa(e, &id, tarefas::INTERROMPIDA);
            teleportar(e, &id, p, yaw)?;
            Ok(ok("", vec![], Some(estado(e, &id)?)))
        })
        .await
        .map(Response::new)
    }

    async fn use_item(
        &self,
        r: Request<mb::UseItemRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            let inv = conv::inventario(e, &id, true);
            let mao = if r.hand == "off" {
                inv.off_hand
            } else {
                inv.main_hand
            };
            let item = mao.map(|i| i.id).unwrap_or_default();
            // item com uso (comida, remédio) ou arma: quem sabe o que fazer são as regras do jogo
            let g = &e.world().game;
            if g.uso(&item).is_some() || g.armas.iter().any(|a| a.item.as_ref() == Some(&item)) {
                receitas::usar_item(e, &id, &item)?;
                return Ok(ok(
                    "",
                    vec![("item", conv::texto(&item)), ("target", conv::texto(""))],
                    None,
                ));
            }
            let mut p = ValueMap::new();
            p.insert(
                "mao".into(),
                Value::Text(if r.hand == "off" { "off" } else { "main" }.into()),
            );
            p.insert("item".into(), Value::Text(item.clone()));
            if r.hold_ms > 0 {
                p.insert("segurar_s".into(), Value::Float(r.hold_ms as f64 / 1000.0));
            }
            // o alvo vai na ação: é ele que a simulação executa no próximo passo
            let com = crate::acoes::melhor_interacao(&e.interactions_for(&id)).map(|i| {
                p.insert("interacao".into(), Value::Text(i.id.clone()));
                p.insert("alvo".into(), Value::Text(i.alvo.clone()));
                i.alvo.clone()
            });
            e.send_action(crate::ActionInput {
                entidade: id.clone(),
                acao: "interagir".into(),
                valor: 1.0,
                eixo: glam::Vec2::ZERO,
                params: p,
            })?;
            // usar olhando para um companheiro perto = interagir com ele (companion.interact); se ele tem
            // interação própria, é ela que responde, e não as duas
            let mut alvo = String::new();
            if let Some(c) = na_mira(e, &id, 4.0)?
                && e.entity(&c)
                    .is_ok_and(|v| conv::papel(&v) == Papel::Companheiro)
            {
                let mut d = ValueMap::new();
                d.insert(
                    "hand".into(),
                    Value::Text(if r.hand == "off" { "off" } else { "main" }.into()),
                );
                d.insert("item".into(), Value::Text(item.clone()));
                d.insert("sneaking".into(), Value::Bool(false));
                if com.as_ref() != Some(&c) {
                    e.fire_event("companion.interact", &id, &c, d)?;
                }
                alvo = c;
            }
            Ok(ok(
                "",
                vec![("item", conv::texto(&item)), ("target", conv::texto(&alvo))],
                None,
            ))
        })
        .await
        .map(Response::new)
    }

    async fn attack(
        &self,
        r: Request<mb::AttackRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            let alvo = if r.target_id.is_empty() {
                na_mira(e, &id, 4.0)?
            } else {
                Some(r.target_id.clone())
            };
            let mut p = ValueMap::new();
            if let Some(a) = &alvo {
                p.insert("alvo".into(), Value::Text(a.clone()));
            }
            // aperta e solta: um golpe por chamada, também com arma automática
            for valor in [1.0, 0.0] {
                e.send_action(crate::ActionInput {
                    entidade: id.clone(),
                    acao: "atacar".into(),
                    valor,
                    eixo: glam::Vec2::ZERO,
                    params: p.clone(),
                })?;
            }
            Ok(ok(
                if alvo.is_some() { "" } else { "nada na mira" },
                vec![("target", conv::texto(alvo.as_deref().unwrap_or("")))],
                None,
            ))
        })
        .await
        .map(Response::new)
    }

    async fn chat(
        &self,
        r: Request<mb::ChatRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            if r.message.starts_with('/') {
                return comando_chat(e, &id, &r.message);
            }
            let mut d = ValueMap::new();
            d.insert("text".into(), Value::Text(r.message.clone()));
            d.insert("duration_s".into(), Value::Float(0.0));
            e.fire_event("dialog.line", &id, "", d)?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn get_inventory(
        &self,
        r: Request<mb::GetInventoryRequest>,
    ) -> Result<Response<mb::InventoryState>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.ler(move |e| {
            let id = jogador(e, &r.player_id)?;
            Ok(conv::inventario(e, &id, true))
        })
        .await
        .map(Response::new)
    }

    async fn select_slot(
        &self,
        r: Request<mb::SelectSlotRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        if !(0..conv::SLOTS_BARRA as i32).contains(&r.slot) {
            return Err(Status::invalid_argument(format!(
                "slot {} fora da barra (0 a {})",
                r.slot,
                conv::SLOTS_BARRA - 1
            )));
        }
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            e.select_slot(&id, r.slot)?;
            let item = conv::inventario(e, &id, true)
                .main_hand
                .map(|i| i.id)
                .unwrap_or_default();
            Ok(ok(
                "",
                vec![
                    ("slot", conv::inteiro(r.slot as i64)),
                    ("item", conv::texto(&item)),
                ],
                None,
            ))
        })
        .await
        .map(Response::new)
    }

    async fn swap_hands(
        &self,
        r: Request<mb::SwapHandsRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            let id = jogador(e, &r.player_id)?;
            e.swap_hands(&id)?;
            let inv = conv::inventario(e, &id, true);
            Ok(ok(
                "",
                vec![
                    (
                        "main_hand",
                        conv::texto(&inv.main_hand.map(|i| i.id).unwrap_or_default()),
                    ),
                    (
                        "off_hand",
                        conv::texto(&inv.off_hand.map(|i| i.id).unwrap_or_default()),
                    ),
                ],
                None,
            ))
        })
        .await
        .map(Response::new)
    }

    async fn task(
        &self,
        r: Request<mb::PlayerTaskRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        use mb::player_task_request::Action;
        let r = r.into_inner();
        sessao(&r.session)?;
        let acao = r
            .action
            .ok_or_else(|| Status::invalid_argument("Task sem ação"))?;
        if matches!(acao, Action::Scan(_)) {
            return Err(aposentada("use World.GetBlocks"));
        }
        let fabrica = match &acao {
            Action::Craft(c) => Some((
                Busca::Produzir(obrigatorio(&c.item, "item").map_err(status)?),
                tarefas::quantidade(c.count).map_err(status)?,
                c.station.clone(),
            )),
            Action::Smelt(c) => Some((
                Busca::Consumir(obrigatorio(&c.item, "item").map_err(status)?),
                tarefas::quantidade(c.count).map_err(status)?,
                String::new(),
            )),
            _ => None,
        };
        if let Some((busca, n, estacao)) = fabrica {
            return self
                .fabricar_do_jogador(busca, n, estacao)
                .await
                .map(Response::new);
        }
        let a = self.a.clone();
        self.mudar(move |e| {
            let id = jogador(e, "")?;
            exige_nav(e)?;
            let tarefa = match acao {
                Action::Path(p) => return caminho(e, &id, &p),
                Action::Scan(_) | Action::Craft(_) | Action::Smelt(_) => {
                    return Err(ApiError::internal("esta ação é tratada antes"));
                }
                Action::Place(p) => {
                    let ponto = ponto(p.position.as_ref(), "position")?;
                    return colocar(e, &id, &p.block, ponto, &p.face);
                }
                Action::Stop(_) => {
                    let parou = a.cancelar_tarefa(e, &id, "stopped");
                    a.entrada.soltar_tudo(e)?;
                    e.stop_moving(&id)?;
                    let parou = conv::texto(parou.unwrap_or_default());
                    return Ok(ok("parado", vec![("stopped", parou)], None));
                }
                Action::Walk(w) => {
                    let pontos = w.points.iter().map(|p| conv::vec3_de(Some(p))).collect();
                    let de = materia::posicao(e, &id)?;
                    let v = Tarefa::velocidade_do_jogador(w.sprint);
                    Tarefa::andar(de, pontos, w.arrive_m, v)?
                }
                Action::MineBlock(m) => {
                    let p = ponto(m.position.as_ref(), "position")?;
                    Tarefa::quebrar(e, "mine_block", p, m.collect)?
                }
                Action::Eat(x) => {
                    let busca = Busca::Comer(x.item.clone());
                    match receitas::escolher(e, &id, &busca, "") {
                        Err(Recusa::SemReceita) if !x.item.is_empty() => {
                            return Err(ApiError::invalid(format!(
                                "'{}' não é comida neste jogo",
                                x.item
                            )));
                        }
                        Ok(r) if r.falta.is_empty() => {}
                        Ok(_) | Err(_) => {
                            return Err(ApiError::not_found(
                                "no_food: o jogador não tem comida que possa usar",
                            ));
                        }
                    }
                    Tarefa::fabricar("eat", busca, 1, "")
                }
                Action::Collect(c) => Tarefa::coletar(e, &id, "collect", "", "", c.radius_m)?,
                Action::Activate(x) => {
                    let p = ponto_opcional(x.position.as_ref())?;
                    Tarefa::ativar("activate", &x.entity_id, p, false)
                }
            };
            Ok(aceitar(&a, e, &id, Quem::Jogador, tarefa))
        })
        .await
        .map(Response::new)
    }
}

/// Começa a ação longa e responde "aceito".
fn aceitar(a: &Adaptador, e: &mut Engine, id: &str, quem: Quem, mut t: Tarefa) -> mb::CommandReply {
    let mut dados = vec![
        ("accepted", conv::booleano(true)),
        ("action", conv::texto(t.acao())),
    ];
    dados.extend(t.resposta());
    a.iniciar_tarefa(e, id, quem, t);
    ok("aceito", dados, None)
}

/// As ações longas andam pela extensão `nav`; sem ela a capacidade não é declarada.
fn exige_nav(e: &Engine) -> ApiResult<()> {
    if e.nav_metrics().is_some() {
        Ok(())
    } else {
        Err(ApiError::precondition("navegação desligada nesta sessão"))
    }
}

fn obrigatorio(t: &str, nome: &str) -> ApiResult<String> {
    let t = t.trim();
    if t.is_empty() {
        Err(ApiError::invalid(format!("{nome} vazio")))
    } else {
        Ok(t.to_string())
    }
}

fn ponto_opcional(p: Option<&mb::Vec3>) -> ApiResult<Option<Vec3>> {
    match p.map(|p| conv::vec3_de(Some(p))) {
        Some(p) if !p.is_finite() => Err(ApiError::invalid("posição com valores não finitos")),
        p => Ok(p),
    }
}

fn ponto(p: Option<&mb::Vec3>, nome: &str) -> ApiResult<Vec3> {
    ponto_opcional(p)?.ok_or_else(|| ApiError::invalid(format!("{nome} ausente")))
}

/// `place`: responde quando colocou.
fn colocar(
    e: &mut Engine,
    id: &str,
    bloco: &str,
    p: Vec3,
    face: &str,
) -> ApiResult<mb::CommandReply> {
    let (item, ent) = materia::colocar(e, id, bloco, p, face)?;
    Ok(ok(
        "",
        vec![
            ("block", conv::texto(&item)),
            ("position", conv::valor(&Value::Vec3(p.floor()))),
            ("face", conv::texto(face)),
            ("entity", conv::texto(&ent)),
        ],
        None,
    ))
}

/// `path`: o caminho a pé do jogador até um ponto (sem cavar nem construir). Sem caminho a resposta
/// também é OK, com `reachable = false` e o motivo.
fn caminho(e: &Engine, id: &str, p: &mb::PlayerPath) -> ApiResult<mb::CommandReply> {
    let alvo = ponto(p.target.as_ref(), "target")?;
    if !(p.arrive_m.is_finite() && p.arrive_m >= 0.0) {
        return Err(ApiError::invalid(format!(
            "arrive_m inválido: {}",
            p.arrive_m
        )));
    }
    let de = materia::posicao(e, id)?;
    let achado = match e.path_preview(de, alvo, "humano") {
        Ok(c) => {
            let fim = c.pontos.last().map_or(f32::INFINITY, |f| f.distance(alvo));
            let perto = p.arrive_m > 0.0 && fim as f64 <= p.arrive_m;
            (c.completo || perto).then_some(c)
        }
        Err(ApiError::NotFound(_)) => None,
        Err(x) => return Err(x),
    };
    let (mut pontos, comprimento) = achado
        .as_ref()
        .map_or((Vec::new(), 0.0), |c| (c.pontos.clone(), c.comprimento));
    // sem a posição atual, como a entrada do `walk`
    if pontos.first().is_some_and(|q| q.distance(de) < 0.6) {
        pontos.remove(0);
    }
    let pontos = Value::List(pontos.into_iter().map(Value::Vec3).collect());
    let mut dados = vec![
        ("points", conv::valor(&pontos)),
        ("reachable", conv::booleano(achado.is_some())),
        ("length", conv::real(comprimento as f64)),
        ("needs_build", conv::booleano(false)),
    ];
    if achado.is_none() {
        dados.push(("reason", conv::texto("no_path")));
    }
    Ok(ok("", dados, None))
}

/// `craft` ou `smelt` do jogador em andamento.
struct Pedido {
    id: String,
    producao: Option<tarefas::Producao>,
    falta: std::collections::BTreeMap<String, u32>,
    estacao: String,
    motivo: Option<String>,
}

impl Pedido {
    /// Escolhe a receita. O jogador não anda até a bancada: longe dela, é como não ter.
    fn novo(e: &Engine, busca: &Busca, quantidade: i32, estacao: String) -> ApiResult<Self> {
        let id = jogador(e, "")?;
        exige_nav(e)?;
        let sem_estacao = if matches!(busca, Busca::Consumir(_)) {
            "no_furnace"
        } else {
            "no_station"
        };
        let mut p = Pedido {
            producao: None,
            falta: Default::default(),
            estacao,
            motivo: None,
            id,
        };
        match receitas::escolher(e, &p.id, busca, &p.estacao) {
            Err(Recusa::SemEstacao) => p.motivo = Some(sem_estacao.into()),
            Err(x) => p.motivo = Some(x.motivo()),
            Ok(r) => {
                if r.alvo != p.id {
                    p.estacao = receitas::estacao(e, &r.alvo);
                }
                if !r.falta.is_empty() {
                    p.motivo = Some("missing_materials".into());
                    p.falta = r.falta;
                } else if materia::posicao(e, &p.id)?.distance(r.pos) > r.alcance {
                    p.motivo = Some(sem_estacao.into());
                    p.falta.insert(p.estacao.clone(), 1);
                } else {
                    p.producao = Some(tarefas::Producao::nova(busca, r, quantidade));
                }
            }
        }
        Ok(p)
    }

    /// Avança; `true` = terminou.
    fn avancar(&mut self, e: &mut Engine) -> bool {
        let Some(p) = &mut self.producao else {
            return true;
        };
        match p.avancar(e, &self.id) {
            None => false,
            Some(r) => {
                self.motivo = r.err();
                self.falta = std::mem::take(&mut p.falta);
                true
            }
        }
    }

    /// A resposta é sempre OK; o que deu errado vem em `reason` e `missing`.
    fn resposta(&self) -> mb::CommandReply {
        let vazio = Default::default();
        let feito = self.producao.as_ref().map_or(&vazio, |p| &p.feito);
        let texto: Vec<String> = feito
            .iter()
            .map(|(i, n)| receitas::texto_item(i, *n))
            .collect();
        let mut dados = vec![
            ("success", conv::booleano(self.motivo.is_none())),
            ("crafted", conv::texto(&texto.join(", "))),
            ("count", conv::inteiro(feito.values().sum::<u32>() as i64)),
            ("missing", conv::valor(&receitas::lista_itens(&self.falta))),
        ];
        if !self.estacao.is_empty() {
            dados.push(("station", conv::texto(&self.estacao)));
        }
        if let Some(m) = &self.motivo {
            dados.push(("reason", conv::texto(m)));
        }
        ok("", dados, None)
    }
}

impl Servico {
    /// `craft` e `smelt` do jogador: a resposta sai quando a receita termina (as com tempo levam o
    /// tempo de jogo delas; a que passar do prazo ou pegar a simulação pausada responde `timeout`,
    /// com o que já saiu).
    async fn fabricar_do_jogador(
        &self,
        busca: Busca,
        quantidade: i32,
        estacao: String,
    ) -> Result<mb::CommandReply, Status> {
        let mut p = self
            .ler(move |e| Pedido::novo(e, &busca, quantidade, estacao))
            .await?;
        let duracao = p.producao.as_ref().map_or(0.0, tarefas::Producao::duracao);
        let prazo = std::time::Instant::now()
            + std::time::Duration::from_secs_f64((duracao * 3.0 + 2.0).min(600.0));
        loop {
            let (novo, fim, tocando) = self
                .mudar(move |e| {
                    let fim = p.avancar(e);
                    Ok((p, fim, e.is_playing()))
                })
                .await?;
            p = novo;
            if fim {
                break;
            }
            if !tocando || std::time::Instant::now() >= prazo {
                p.motivo = Some("timeout".into());
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        Ok(p.resposta())
    }
}

// ---------------------------------------------------------------------------------------------
// World
// ---------------------------------------------------------------------------------------------

#[tonic::async_trait]
impl mb::world_server::World for Servico {
    async fn get_world(
        &self,
        r: Request<mb::GetWorldRequest>,
    ) -> Result<Response<mb::WorldState>, Status> {
        sessao(&r.get_ref().session)?;
        self.ler(|e| {
            let w = e.world();
            let acel = w.clock.aceleracao.max(1e-6);
            let dia_ms = 86_400_000.0 / acel;
            let hora = w.clock.hour_of_day();
            let spawn = e
                .entities("spawn", "")
                .into_iter()
                .next()
                .map(|v| v.transform.translation)
                .or_else(|| {
                    conv::jogadores(e)
                        .first()
                        .and_then(|j| w.entity_position(j))
                })
                .unwrap_or(Vec3::ZERO);
            let mut extra = ValueMap::new();
            extra.insert("hora".into(), Value::Float(hora));
            extra.insert("dia_do_ano".into(), Value::Float(w.clock.day_of_year()));
            extra.insert("ano".into(), Value::Int(w.clock.year()));
            extra.insert("relogio".into(), Value::Text(w.clock.label()));
            extra.insert(
                "temperatura".into(),
                Value::Float(w.climate_at(spawn).temperatura as f64),
            );
            let cena = e.scene_path().to_string();
            let projeto = e.project().manifesto.nome.clone();
            Ok(mb::WorldState {
                world: cena.clone(),
                time_of_day_ms: (hora / 24.0 * dia_ms) as i64,
                day_length_ms: dia_ms as i64,
                game_time_ms: (w.sim.time * 1000.0) as i64,
                weather: e.weather().into(),
                spawn: Some(conv::vec3(spawn)),
                worlds: vec![cena.clone()],
                save_id: slug(&format!("{projeto}-{cena}")),
                save_name: w.scene.nome.clone(),
                extra: conv::mapa(&extra),
            })
        })
        .await
        .map(Response::new)
    }

    async fn set_time(
        &self,
        r: Request<mb::SetTimeRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            let acel = e.world().clock.aceleracao.max(1e-6);
            let dia_ms = 86_400_000.0 / acel;
            let hora = (r.time_of_day_ms as f64 / dia_ms * 24.0).rem_euclid(24.0);
            e.set_time_of_day(hora)?;
            Ok(ok("", vec![("hora", conv::real(hora))], None))
        })
        .await
        .map(Response::new)
    }

    async fn set_weather(
        &self,
        r: Request<mb::SetWeatherRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        if !matches!(r.weather.as_str(), "clear" | "rain" | "thunder") {
            return Err(Status::invalid_argument(format!(
                "tempo \"{}\" desconhecido (use clear, rain ou thunder)",
                r.weather
            )));
        }
        self.mudar(move |e| {
            let c = centro(e);
            e.set_weather(&r.weather, c)?;
            Ok(ok("", vec![("weather", conv::texto(&r.weather))], None))
        })
        .await
        .map(Response::new)
    }

    async fn set_block(
        &self,
        r: Request<mb::SetBlockRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let p = conv::vec3_de(r.position.as_ref());
        let material = material_de(&r.block);
        self.mudar(move |e| {
            let v = e.set_block(p, &material)?;
            Ok(ok(
                "",
                vec![
                    ("material", conv::texto(&material)),
                    ("result", conv::valor(&v)),
                ],
                None,
            ))
        })
        .await
        .map(Response::new)
    }

    async fn spawn_entity(
        &self,
        r: Request<mb::SpawnEntityRequest>,
    ) -> Result<Response<mb::EntityState>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let extra = conv::mapa_de(&r.extra);
        let ent = entidade_para(&r.r#type, &r.name, &extra).map_err(status)?;
        let p = conv::vec3_de(r.position.as_ref());
        let yaw = r.rotation.as_ref().map_or(0.0, |x| x.yaw);
        self.mudar(move |e| criar(e, ent, p, yaw))
            .await
            .map(Response::new)
    }

    async fn despawn(
        &self,
        r: Request<mb::DespawnRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            e.despawn(&r.entity_id)?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn set_entity_parameters(
        &self,
        r: Request<mb::SetEntityParametersRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let props = conv::mapa_de(&r.parameters);
        self.mudar(move |e| {
            let id = if r.entity_id.is_empty() {
                jogador(e, "")?
            } else {
                r.entity_id.clone()
            };
            e.set_entity_props(&id, props)?;
            Ok(ok("", vec![], Some(estado(e, &id)?)))
        })
        .await
        .map(Response::new)
    }

    async fn get_blocks(
        &self,
        r: Request<mb::GetBlocksRequest>,
    ) -> Result<Response<mb::BlocksResponse>, Status> {
        sessao(&r.get_ref().session)?;
        // a matéria é contínua: ver `materia`
        Err(sem_suporte(
            "a leitura do mundo em blocos (world.blocks): a matéria é contínua, não em voxels",
        ))
    }

    async fn get_objects(
        &self,
        r: Request<mb::GetObjectsRequest>,
    ) -> Result<Response<mb::ObjectsResponse>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.ler(move |e| objetos::listar(e, &r))
            .await
            .map(Response::new)
    }
}

// ---------------------------------------------------------------------------------------------
// Npc
// ---------------------------------------------------------------------------------------------

#[tonic::async_trait]
impl mb::npc_server::Npc for Servico {
    async fn list_npcs(
        &self,
        r: Request<mb::ListNpcsRequest>,
    ) -> Result<Response<mb::ListNpcsResponse>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let a = self.a.clone();
        let npcs = self
            .ler(move |e| {
                let perto = conv::vec3_de(r.near.as_ref());
                let mut v: Vec<(f32, mb::EntityState)> = conv::com_papel(e, Papel::Npc)
                    .into_iter()
                    .filter_map(|n| {
                        let d = n.transform.translation.distance(perto);
                        if r.radius_m > 0.0 && d as f64 > r.radius_m {
                            return None;
                        }
                        let mut est = conv::estado(e, &n.id, None)?;
                        if r.include_goals {
                            est.goals =
                                conv::metas(e, &n.id, a.tarefas.lock().resumo(&n.id).as_ref());
                        }
                        if !r.r#type.is_empty()
                            && est.r#type != r.r#type
                            && est.r#type != format!("{JOGO}:{}", r.r#type)
                        {
                            return None;
                        }
                        Some((d, est))
                    })
                    .collect();
                if r.radius_m > 0.0 {
                    v.sort_by(|a, b| a.0.total_cmp(&b.0));
                }
                let mut v: Vec<mb::EntityState> = v.into_iter().map(|x| x.1).collect();
                if r.limit > 0 {
                    v.truncate(r.limit as usize);
                }
                Ok(v)
            })
            .await?;
        resp(mb::ListNpcsResponse { npcs })
    }

    async fn get_npc(
        &self,
        r: Request<mb::GetNpcRequest>,
    ) -> Result<Response<mb::EntityState>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let a = self.a.clone();
        self.ler(move |e| {
            com_papel(e, &r.npc_id, Papel::Npc, "um NPC")?;
            let mut est = estado(e, &r.npc_id)?;
            est.goals = conv::metas(e, &r.npc_id, a.tarefas.lock().resumo(&r.npc_id).as_ref());
            Ok(est)
        })
        .await
        .map(Response::new)
    }

    async fn move_to(
        &self,
        r: Request<mb::MoveToRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            com_papel(e, &r.npc_id, Papel::Npc, "um NPC")?;
            let destino = conv::vec3_de(r.position.as_ref());
            e.move_to(
                &r.npc_id,
                destino,
                &MoveOptions {
                    velocidade: velocidade(r.speed),
                    distancia: r.stop_distance_m.max(0.0) as f32,
                    ..MoveOptions::default()
                },
            )?;
            let preview = e
                .world()
                .entity_position(&r.npc_id)
                .and_then(|de| e.path_preview(de, destino, "humano").ok());
            let mut dados = vec![("accepted", conv::booleano(true))];
            if let Some(p) = preview {
                dados.push(("length", conv::real(p.comprimento as f64)));
                dados.push(("reachable", conv::booleano(p.completo)));
            }
            Ok(ok("", dados, None))
        })
        .await
        .map(Response::new)
    }

    async fn follow(
        &self,
        r: Request<mb::FollowRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            com_papel(e, &r.npc_id, Papel::Npc, "um NPC")?;
            if r.stop {
                e.stop_moving(&r.npc_id)?;
                return Ok(ok("parou de seguir", vec![], None));
            }
            let min = if r.min_distance_m > 0.0 {
                r.min_distance_m as f32
            } else {
                2.0
            };
            let max = if r.max_distance_m > r.min_distance_m {
                r.max_distance_m as f32
            } else {
                min + 2.0
            };
            e.follow(
                &r.npc_id,
                &r.target_id,
                &FollowOptions {
                    min,
                    max,
                    velocidade: velocidade(r.speed),
                    ..FollowOptions::default()
                },
            )?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn attack_target(
        &self,
        r: Request<mb::AttackTargetRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            com_papel(e, &r.npc_id, Papel::Npc, "um NPC")?;
            e.set_attack_target(
                &r.npc_id,
                Some(r.target_id.as_str()).filter(|t| !t.is_empty()),
            )?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn look_at(
        &self,
        r: Request<mb::LookAtRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        use mb::look_at_request::Target;
        let alvo = match r.target {
            Some(Target::Position(p)) => LookTarget::Ponto(conv::vec3_de(Some(&p))),
            Some(Target::EntityId(id)) => LookTarget::Entidade(id),
            None => return Err(Status::invalid_argument("LookAt sem alvo")),
        };
        self.mudar(move |e| {
            com_papel(e, &r.npc_id, Papel::Npc, "um NPC")?;
            e.look(&r.npc_id, alvo)?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn play_animation(
        &self,
        r: Request<mb::PlayAnimationRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            com_papel(e, &r.npc_id, Papel::Npc, "um NPC")?;
            animar(e, &r.npc_id, &r.animation, r.r#loop, r.duration_ms)
        })
        .await
        .map(Response::new)
    }

    async fn say(&self, r: Request<mb::SayRequest>) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            com_papel(e, &r.npc_id, Papel::Npc, "um NPC")?;
            falar(e, &r.npc_id, &r.text, r.radius_m)
        })
        .await
        .map(Response::new)
    }
}

fn animar(
    e: &mut Engine,
    id: &str,
    anim: &str,
    repetir: bool,
    duracao_ms: i64,
) -> ApiResult<mb::CommandReply> {
    if anim.trim().is_empty() {
        return Err(ApiError::invalid("animação sem nome"));
    }
    let mut d = ValueMap::new();
    d.insert("clip".into(), Value::Text(anim.to_string()));
    d.insert("loop".into(), Value::Bool(repetir));
    // as que corpos e modelos leem
    d.insert("clipe".into(), Value::Text(anim.to_string()));
    d.insert("repetir".into(), Value::Bool(repetir));
    if duracao_ms > 0 {
        d.insert("duracao_s".into(), Value::Float(duracao_ms as f64 / 1000.0));
    }
    e.fire_event("anim.play", id, id, d)?;
    Ok(ok("", vec![("animation", conv::texto(anim))], None))
}

fn falar(e: &mut Engine, id: &str, texto: &str, raio: f64) -> ApiResult<mb::CommandReply> {
    if texto.trim().is_empty() {
        return Err(ApiError::invalid("fala vazia"));
    }
    let mut d = ValueMap::new();
    d.insert("text".into(), Value::Text(texto.to_string()));
    d.insert("duration_s".into(), Value::Float(0.0));
    if raio > 0.0 {
        d.insert("radius_m".into(), Value::Float(raio));
    }
    e.fire_event("dialog.line", id, "", d)?;
    Ok(ok("", vec![], None))
}

// ---------------------------------------------------------------------------------------------
// Companion
// ---------------------------------------------------------------------------------------------

#[tonic::async_trait]
impl mb::companion_server::Companion for Servico {
    async fn spawn_companion(
        &self,
        r: Request<mb::SpawnCompanionRequest>,
    ) -> Result<Response<mb::EntityState>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let extra = conv::mapa_de(&r.extra);
        self.mudar(move |e| {
            let dono = if r.owner_id.is_empty() {
                jogador(e, "")?
            } else {
                r.owner_id.clone()
            };
            let tipo = if r.variant.starts_with("corpo:") {
                r.variant.clone()
            } else {
                "companheiro".into()
            };
            let nome = if r.name.is_empty() {
                "Companheiro".to_string()
            } else {
                r.name.clone()
            };
            let mut ent = entidade_para(&tipo, &nome, &extra)?;
            if !ent.tags.iter().any(|t| t == "companion") {
                ent.tags.push("companion".into());
            }
            if let EntityKind::Marcador { props, .. } = &mut ent.kind {
                props.insert("dono".into(), Value::Text(dono.clone()));
                if !r.variant.is_empty() {
                    props.insert("variante".into(), Value::Text(r.variant.clone()));
                }
            }
            let p = match r.position.as_ref() {
                Some(p) if p.x != 0.0 || p.y != 0.0 || p.z != 0.0 => conv::vec3_de(Some(p)),
                _ => {
                    let base = e.world().entity_position(&dono).unwrap_or(Vec3::ZERO);
                    let (yaw, _) = conv::angulos(e, &dono);
                    let direita = crate::navegacao::look_rotation(yaw, 0.0) * Vec3::NEG_X;
                    Vec3::new(base.x, base.y, base.z) + direita * 1.5
                }
            };
            let st = criar(e, ent, p, 0.0)?;
            if let Some(id) = st.r#ref.as_ref().map(|x| x.id.clone()) {
                let mut props = ValueMap::new();
                props.insert("dono".into(), Value::Text(dono));
                e.set_entity_props(&id, props)?;
                return estado(e, &id);
            }
            Ok(st)
        })
        .await
        .map(Response::new)
    }

    async fn list_companions(
        &self,
        r: Request<mb::ListCompanionsRequest>,
    ) -> Result<Response<mb::ListCompanionsResponse>, Status> {
        sessao(&r.get_ref().session)?;
        let a = self.a.clone();
        let companions = self
            .ler(move |e| {
                Ok(conv::com_papel(e, Papel::Companheiro)
                    .iter()
                    .filter_map(|v| {
                        let mut est = conv::estado(e, &v.id, None)?;
                        est.goals = conv::metas(e, &v.id, a.tarefas.lock().resumo(&v.id).as_ref());
                        Some(est)
                    })
                    .collect())
            })
            .await?;
        resp(mb::ListCompanionsResponse { companions })
    }

    async fn control_companion(
        &self,
        r: Request<mb::ControlCompanionRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        use mb::control_companion_request::Action;
        let id = r.companion_id.clone();
        let acao = r
            .action
            .ok_or_else(|| Status::invalid_argument("ControlCompanion sem ação"))?;
        match &acao {
            Action::Mine(_) => return Err(aposentada("use break_block")),
            Action::Explore(_) | Action::Obtain(_) | Action::Staircase(_) => {
                return Err(aposentada(DECISAO_DO_HOST));
            }
            Action::UseAbility(_) => return Err(sem_suporte("habilidades (companion.abilities)")),
            Action::Appearance(_) => {
                return Err(sem_suporte("troca de aparência (companion.appearance)"));
            }
            Action::Voice(_) => return Err(sem_suporte("a voz pelo jogo (companion.voice)")),
            Action::Place(p) if p.pick_up_after => {
                return Err(sem_suporte(
                    "place com pick_up_after (recolha com break_block)",
                ));
            }
            _ => {}
        }
        let a = self.a.clone();
        self.mudar(move |e| {
            com_papel(e, &id, Papel::Companheiro, "um companheiro")?;
            let tarefa = match acao {
                Action::PickUp(p) => {
                    exige_nav(e)?;
                    Tarefa::coletar(e, &id, "pick_up", &p.item, &p.entity_id, p.radius_m)?
                }
                Action::BreakBlock(b) => {
                    exige_nav(e)?;
                    // any_tool e allow_building não mudam nada: não há ferramentas nem blocos com dono
                    let p = ponto(b.position.as_ref(), "position")?;
                    Tarefa::quebrar(e, "break_block", p, b.collect)?
                }
                Action::Walk(w) => {
                    exige_nav(e)?;
                    let pontos = w.points.iter().map(|p| conv::vec3_de(Some(p))).collect();
                    Tarefa::andar(materia::posicao(e, &id)?, pontos, w.arrive_m, w.speed)?
                }
                Action::Craft(c) => {
                    exige_nav(e)?;
                    let n = tarefas::quantidade(c.count)?;
                    let busca = Busca::Produzir(obrigatorio(&c.item, "item")?);
                    Tarefa::fabricar("craft", busca, n, &c.station)
                }
                Action::Interact(x) => {
                    exige_nav(e)?;
                    let p = ponto_opcional(x.position.as_ref())?;
                    Tarefa::ativar("interact", &x.entity_id, p, true)
                }
                Action::Place(p) => {
                    let onde = match ponto_opcional(p.position.as_ref())? {
                        Some(q) => q,
                        None => a_frente(e, &id)?,
                    };
                    return colocar(e, &id, &p.block, onde, &p.face);
                }
                Action::Wait(w) => return esperar(&a, e, &id, &w),
                outra => {
                    if matches!(
                        &outra,
                        Action::MoveTo(_) | Action::Follow(_) | Action::Attack(_) | Action::Stop(_)
                    ) {
                        a.cancelar_tarefa(e, &id, tarefas::INTERROMPIDA);
                    }
                    let dono = e
                        .entity(&id)?
                        .props
                        .get("dono")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    return comando_direto(e, &id, dono, outra);
                }
            };
            Ok(aceitar(&a, e, &id, Quem::Companheiro, tarefa))
        })
        .await
        .map(Response::new)
    }

    async fn despawn_companion(
        &self,
        r: Request<mb::DespawnCompanionRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.mudar(move |e| {
            com_papel(e, &r.companion_id, Papel::Companheiro, "um companheiro")?;
            e.despawn(&r.companion_id)?;
            Ok(ok("", vec![], None))
        })
        .await
        .map(Response::new)
    }

    async fn get_companion_inventory(
        &self,
        r: Request<mb::GetCompanionInventoryRequest>,
    ) -> Result<Response<mb::InventoryState>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        self.ler(move |e| {
            com_papel(e, &r.companion_id, Papel::Companheiro, "um companheiro")?;
            Ok(conv::inventario(e, &r.companion_id, false))
        })
        .await
        .map(Response::new)
    }
}

/// Ações do companheiro que respondem na hora.
fn comando_direto(
    e: &mut Engine,
    id: &str,
    dono: Option<String>,
    acao: mb::control_companion_request::Action,
) -> ApiResult<mb::CommandReply> {
    use mb::control_companion_request::Action;
    match acao {
        Action::MoveTo(m) => {
            e.move_to(
                id,
                conv::vec3_de(m.position.as_ref()),
                &MoveOptions {
                    velocidade: velocidade(m.speed),
                    ..MoveOptions::default()
                },
            )?;
            Ok(ok("aceito", vec![("accepted", conv::booleano(true))], None))
        }
        Action::Follow(f) => {
            let alvo = if f.target_id.is_empty() {
                match dono {
                    Some(d) => d,
                    None => jogador(e, "")?,
                }
            } else {
                f.target_id.clone()
            };
            let min = if f.min_distance_m > 0.0 {
                f.min_distance_m as f32
            } else {
                2.0
            };
            let max = if f.max_distance_m > f.min_distance_m {
                f.max_distance_m as f32
            } else {
                min + 2.0
            };
            e.follow(
                id,
                &alvo,
                &FollowOptions {
                    min,
                    max,
                    velocidade: velocidade(f.speed),
                    ..FollowOptions::default()
                },
            )?;
            Ok(ok("seguindo", vec![("target", conv::texto(&alvo))], None))
        }
        Action::Attack(a) => {
            e.set_attack_target(id, Some(a.target_id.as_str()).filter(|t| !t.is_empty()))?;
            Ok(ok("", vec![], None))
        }
        Action::Give(g) => {
            let alvo = if g.target_id.is_empty() {
                match dono {
                    Some(d) => d,
                    None => jogador(e, "")?,
                }
            } else {
                g.target_id.clone()
            };
            let inv = e.inventory(id);
            let pilha = if g.item.is_empty() {
                inv.last().cloned()
            } else {
                inv.iter().find(|p| p.item == g.item).cloned()
            }
            .ok_or_else(|| ApiError::not_found(format!("'{id}' não carrega '{}'", g.item)))?;
            if g.count < 0 {
                return Err(ApiError::invalid(format!("count inválido: {}", g.count)));
            }
            let n = if g.count > 0 {
                (g.count as u32).min(pilha.quantidade)
            } else {
                pilha.quantidade
            };
            // confere o alvo antes de tirar o item
            let pe = materia::posicao(e, &alvo)?;
            e.game_input(game::comandos::dar_item(id, &pilha.item, -(n as i64)))?;
            if g.drop {
                receitas::soltar(e, &pilha.item, n, pe)?;
            } else {
                e.game_input(game::comandos::dar_item(&alvo, &pilha.item, n as i64))?;
            }
            let n = n as i64;
            Ok(ok(
                "",
                vec![
                    ("item", conv::texto(&pilha.item)),
                    ("count", conv::inteiro(n)),
                ],
                None,
            ))
        }
        Action::Say(s) => falar(e, id, &s.text, s.radius_m),
        Action::Stop(_) => {
            e.stop_moving(id)?;
            Ok(ok("parado", vec![], None))
        }
        Action::LookAt(l) => {
            use mb::companion_look_at::Target;
            let alvo = match l.target {
                Some(Target::Position(p)) => LookTarget::Ponto(conv::vec3_de(Some(&p))),
                Some(Target::EntityId(x)) => LookTarget::Entidade(x),
                None => return Err(ApiError::invalid("look_at sem alvo")),
            };
            e.look(id, alvo)?;
            Ok(ok("", vec![], None))
        }
        Action::PlayAnimation(p) => animar(e, id, &p.animation, p.r#loop, p.duration_ms),
        Action::Equip(q) => {
            let inv = e.inventory(id);
            let i = if q.item.is_empty() {
                (!inv.is_empty()).then_some(0)
            } else {
                inv.iter().position(|p| p.item == q.item)
            }
            .ok_or_else(|| ApiError::not_found(format!("'{id}' não carrega '{}'", q.item)))?;
            let slot = if q.slot.is_empty() || q.slot == "auto" {
                "main"
            } else {
                q.slot.as_str()
            };
            match slot {
                "main" => e.select_slot(id, i as i32)?,
                "off" => {
                    let atual = e.locomotion(id).map_or(0, |a| a.slot);
                    e.select_slot(id, i as i32)?;
                    e.swap_hands(id)?;
                    e.select_slot(id, atual)?;
                }
                outro => {
                    return Err(ApiError::invalid(format!(
                        "slot '{outro}' não aceita itens na engine (use auto, main ou off)"
                    )));
                }
            }
            Ok(ok(
                "",
                vec![
                    ("slot", conv::texto(slot)),
                    ("item", conv::texto(&inv[i].item)),
                ],
                None,
            ))
        }
        Action::Rename(n) => {
            let nome = n.name.trim().to_string();
            if nome.chars().count() > 32 {
                return Err(ApiError::invalid("nome com mais de 32 caracteres"));
            }
            e.rename_live(id, &nome)?;
            Ok(ok("", vec![("name", conv::texto(&nome))], None))
        }
        Action::Expression(x) => {
            if !x.face.is_empty() && x.face != "auto" {
                let mut d = ValueMap::new();
                d.insert("expressao".into(), Value::Text(x.face.clone()));
                if x.duration_ms > 0 {
                    d.insert(
                        "duracao_s".into(),
                        Value::Float(x.duration_ms as f64 / 1000.0),
                    );
                }
                e.fire_event("face.expression", id, id, d)?;
            }
            let mut props = ValueMap::new();
            if !x.skin.is_empty() {
                props.insert(
                    "skin".into(),
                    Value::Text(if x.skin == "default" {
                        String::new()
                    } else {
                        x.skin.clone()
                    }),
                );
            }
            if !x.antenna.is_empty() {
                props.insert("antena".into(), Value::Text(x.antenna.clone()));
            }
            if !props.is_empty() {
                e.set_entity_props(id, props)?;
            }
            Ok(ok("", vec![], None))
        }
        Action::PickUp(_)
        | Action::Mine(_)
        | Action::Craft(_)
        | Action::Place(_)
        | Action::Explore(_)
        | Action::Obtain(_)
        | Action::Staircase(_)
        | Action::BreakBlock(_)
        | Action::Walk(_)
        | Action::Wait(_)
        | Action::Interact(_)
        | Action::UseAbility(_)
        | Action::Appearance(_)
        | Action::Voice(_) => Err(ApiError::internal("esta ação é tratada antes")),
    }
}

/// Lugar à frente da entidade, no chão (o `place` sem posição): a célula cujo fundo está mais perto
/// do piso.
fn a_frente(e: &Engine, id: &str) -> ApiResult<Vec3> {
    let (yaw, _) = conv::angulos(e, id);
    let q = materia::posicao(e, id)? + crate::navegacao::look_dir(yaw, 0.0) * 1.8;
    let y =
        materia::chao(e, q).ok_or_else(|| ApiError::invalid("no_support: não há chão à frente"))?;
    Ok(Vec3::new(q.x, y.round() + 0.5, q.z))
}

/// `wait`: fica parado ou passeia no raio, até outra ordem.
fn esperar(
    a: &Adaptador,
    e: &mut Engine,
    id: &str,
    w: &mb::CompanionWait,
) -> ApiResult<mb::CommandReply> {
    if !(w.radius_m.is_finite() && w.radius_m >= 0.0) {
        return Err(ApiError::invalid(format!(
            "radius_m inválido: {}",
            w.radius_m
        )));
    }
    let onde = ponto_opcional(w.position.as_ref())?;
    let modo = if w.sandbox {
        exige_nav(e)?;
        let meio = match onde {
            Some(p) => p,
            None => materia::posicao(e, id)?,
        };
        let raio = if w.radius_m > 0.0 {
            w.radius_m.min(objetos::RAIO_MAX) as f32
        } else {
            6.0
        };
        let t = Tarefa::passear(e, id, meio, raio);
        a.iniciar_tarefa(e, id, Quem::Companheiro, t);
        "sandbox"
    } else {
        a.cancelar_tarefa(e, id, tarefas::INTERROMPIDA);
        e.stop_moving(id)?;
        if let Some(p) = onde {
            e.move_to(id, p, &MoveOptions::default())?;
        }
        "stay"
    };
    Ok(ok("", vec![("mode", conv::texto(modo))], None))
}

// ---------------------------------------------------------------------------------------------
// Perception
// ---------------------------------------------------------------------------------------------

#[tonic::async_trait]
impl mb::perception_server::Perception for Servico {
    async fn get_perception(
        &self,
        r: Request<mb::GetPerceptionRequest>,
    ) -> Result<Response<mb::PerceptionReport>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let a = self.a.clone();
        self.ler(move |e| {
            let id = if r.observer_id.is_empty() {
                jogador(e, "")?
            } else {
                e.entity(&r.observer_id)?;
                r.observer_id.clone()
            };
            let params = a.params(&id);
            conv::perceber(e, &id, &params)
                .ok_or_else(|| ApiError::not_found(format!("'{id}' sem posição para perceber")))
        })
        .await
        .map(Response::new)
    }

    async fn set_perception_params(
        &self,
        r: Request<mb::SetPerceptionParamsRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let novo = r.params.unwrap_or_default();
        if r.observer_id.is_empty() {
            let mut p = self.a.percepcao_padrao.lock();
            *p = conv::juntar_percepcao(&p, &novo);
        } else {
            let id = r.observer_id.clone();
            self.ler(move |e| e.entity(&id).map(|_| ())).await?;
            let atual = self.a.params(&r.observer_id);
            self.a
                .percepcao
                .lock()
                .insert(r.observer_id.clone(), conv::juntar_percepcao(&atual, &novo));
        }
        resp(ok("", vec![], None))
    }
}

// ---------------------------------------------------------------------------------------------
// Input e Media
// ---------------------------------------------------------------------------------------------

#[tonic::async_trait]
impl mb::input_server::Input for Servico {
    async fn send_keys(
        &self,
        r: Request<mb::SendKeysRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let etapas = entrada::teclas(r.get_ref())?;
        entrada::enviar(self.a.clone(), etapas)
            .await
            .map(Response::new)
    }

    async fn send_mouse(
        &self,
        r: Request<mb::SendMouseRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let etapas = entrada::mouse(r.get_ref())?;
        entrada::enviar(self.a.clone(), etapas)
            .await
            .map(Response::new)
    }

    async fn send_gamepad(
        &self,
        r: Request<mb::SendGamepadRequest>,
    ) -> Result<Response<mb::CommandReply>, Status> {
        let etapas = entrada::controle(r.get_ref())?;
        entrada::enviar(self.a.clone(), etapas)
            .await
            .map(Response::new)
    }

    async fn get_input_status(
        &self,
        _r: Request<mb::GetInputStatusRequest>,
    ) -> Result<Response<mb::InputStatus>, Status> {
        let r = self.ler(|e| Ok(entrada::disponivel(e))).await?;
        let pode = r.is_ok();
        resp(mb::InputStatus {
            keyboard: pode,
            mouse: pode,
            gamepad: pode,
            gamepad_reason: r.err().unwrap_or_default().to_string(),
            // o controle é da própria engine: não há driver
            gamepad_driver_version: String::new(),
        })
    }
}

#[tonic::async_trait]
impl mb::media_server::Media for Servico {
    async fn start_screen_capture(
        &self,
        r: Request<mb::StartScreenCaptureRequest>,
    ) -> Result<Response<mb::MediaStatus>, Status> {
        sessao(&r.get_ref().session)?;
        self.a.captura.iniciar(&self.a.h, r.get_ref()).await?;
        resp(self.a.midia())
    }

    async fn stop_screen_capture(
        &self,
        _r: Request<mb::StopScreenCaptureRequest>,
    ) -> Result<Response<mb::MediaStatus>, Status> {
        self.a.captura.parar();
        resp(self.a.midia())
    }

    async fn capture_frame(
        &self,
        r: Request<mb::CaptureFrameRequest>,
    ) -> Result<Response<mb::CaptureFrameResponse>, Status> {
        self.a
            .captura
            .quadro(r.get_ref().timeout_ms)
            .await
            .map(Response::new)
    }

    async fn start_audio_capture(
        &self,
        r: Request<mb::StartAudioCaptureRequest>,
    ) -> Result<Response<mb::MediaStatus>, Status> {
        sessao(&r.get_ref().session)?;
        self.a.audio.iniciar(&self.a.h, r.get_ref())?;
        resp(self.a.midia())
    }

    async fn stop_audio_capture(
        &self,
        _r: Request<mb::StopAudioCaptureRequest>,
    ) -> Result<Response<mb::MediaStatus>, Status> {
        self.a.audio.parar();
        resp(self.a.midia())
    }

    async fn get_media_status(
        &self,
        _r: Request<mb::GetMediaStatusRequest>,
    ) -> Result<Response<mb::MediaStatus>, Status> {
        resp(self.a.midia())
    }

    async fn capture_screenshot(
        &self,
        r: Request<mb::CaptureScreenshotRequest>,
    ) -> Result<Response<mb::Screenshot>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        if r.format == mb::ImageFormat::Jpeg as i32 {
            return Err(sem_suporte("JPEG (só PNG)"));
        }
        let tem = self.ler(|e| Ok(e.has_capture())).await?;
        if !tem {
            return Err(Status::unavailable(
                "esta sessão não tem render para capturar a tela (abra pelo editor ou pelo runtime)",
            ));
        }
        let (png, pasta) = self
            .ler(move |e| {
                let png = e.screenshot(CaptureRequest {
                    camera: String::new(),
                    largura: r.max_width,
                    altura: r.max_height,
                    visualizacao: String::new(),
                })?;
                Ok((png, e.project().raiz.join(".evengia").join("midia")))
            })
            .await?;
        let agora_us = conv::agora_ms() * 1000;
        let mut caminho = String::new();
        if r.save_file {
            let p = pasta.join(format!("print_{agora_us}.png"));
            std::fs::create_dir_all(&pasta)
                .and_then(|_| std::fs::write(&p, &png.bytes))
                .map_err(|e| Status::internal(format!("gravar {}: {e}", p.display())))?;
            caminho = p.display().to_string();
        }
        resp(mb::Screenshot {
            path: caminho,
            size_bytes: png.bytes.len() as u64,
            data: if r.include_data {
                png.bytes
            } else {
                Vec::new()
            },
            width: png.largura,
            height: png.altura,
            format: mb::ImageFormat::Png as i32,
            timestamp_us: agora_us,
        })
    }

    async fn start_audio_clips(
        &self,
        _r: Request<mb::StartAudioClipsRequest>,
    ) -> Result<Response<mb::MediaToolsStatus>, Status> {
        Err(sem_suporte("clipes de áudio"))
    }

    async fn stop_audio_clips(
        &self,
        _r: Request<mb::StopAudioClipsRequest>,
    ) -> Result<Response<mb::MediaToolsStatus>, Status> {
        Err(sem_suporte("clipes de áudio"))
    }

    async fn start_video_clips(
        &self,
        _r: Request<mb::StartVideoClipsRequest>,
    ) -> Result<Response<mb::MediaToolsStatus>, Status> {
        Err(sem_suporte("clipes de vídeo"))
    }

    async fn stop_video_clips(
        &self,
        _r: Request<mb::StopVideoClipsRequest>,
    ) -> Result<Response<mb::MediaToolsStatus>, Status> {
        Err(sem_suporte("clipes de vídeo"))
    }

    async fn save_replay(
        &self,
        _r: Request<mb::SaveReplayRequest>,
    ) -> Result<Response<mb::MediaFile>, Status> {
        Err(sem_suporte(
            "replay de vídeo (para replays da simulação use /snapshot ou a API da engine)",
        ))
    }

    async fn get_media_tools_status(
        &self,
        _r: Request<mb::GetMediaToolsStatusRequest>,
    ) -> Result<Response<mb::MediaToolsStatus>, Status> {
        resp(mb::MediaToolsStatus::default())
    }
}

// ---------------------------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------------------------

/// Filtro de uma assinatura.
#[derive(Clone, Debug)]
struct Filtro {
    tipos: Vec<String>,
    entidades: Vec<String>,
    atualizacoes: bool,
}

impl Filtro {
    fn aceita(&self, ev: &mb::Event) -> bool {
        if ev.r#type == "entity.updated" {
            if !self.atualizacoes {
                return false;
            }
        } else if !self.tipos.is_empty()
            && !self.tipos.iter().any(|t| match t.strip_suffix('*') {
                Some(prefixo) => ev.r#type.starts_with(prefixo),
                None => ev.r#type == *t,
            })
        {
            return false;
        }
        if !self.entidades.is_empty() {
            let ids = [ev.source.as_ref(), ev.target.as_ref()];
            if !ids.iter().flatten().any(|r| self.entidades.contains(&r.id)) {
                return false;
            }
        }
        true
    }
}

/// Fluxo de eventos filtrado (um assinante lento perde eventos antigos).
pub(crate) struct FluxoModBridge {
    inner: BroadcastStream<mb::Event>,
    filtro: Filtro,
    a: Arc<Adaptador>,
}

impl Stream for FluxoModBridge {
    type Item = Result<mb::Event, Status>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            match Pin::new(&mut self.inner).poll_next(cx) {
                Poll::Ready(Some(Ok(ev))) => {
                    if self.filtro.aceita(&ev) {
                        return Poll::Ready(Some(Ok(ev)));
                    }
                }
                Poll::Ready(Some(Err(_atrasado))) => continue,
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl Drop for FluxoModBridge {
    fn drop(&mut self) {
        if self.filtro.atualizacoes {
            self.a.atualizacoes.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

#[tonic::async_trait]
impl mb::events_server::Events for Servico {
    type SubscribeStream = FluxoModBridge;

    async fn subscribe(
        &self,
        r: Request<mb::SubscribeRequest>,
    ) -> Result<Response<Self::SubscribeStream>, Status> {
        let r = r.into_inner();
        sessao(&r.session)?;
        let filtro = Filtro {
            tipos: r
                .types
                .into_iter()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
            entidades: r.entity_ids,
            atualizacoes: r.include_entity_updates,
        };
        if filtro.atualizacoes {
            self.a.atualizacoes.fetch_add(1, Ordering::Relaxed);
        }
        tracing::info!(
            "ModBridge: assinatura de eventos (tipos {:?}, entity.updated {})",
            filtro.tipos,
            filtro.atualizacoes
        );
        resp(FluxoModBridge {
            inner: BroadcastStream::new(self.a.eventos.subscribe()),
            filtro,
            a: self.a.clone(),
        })
    }
}
