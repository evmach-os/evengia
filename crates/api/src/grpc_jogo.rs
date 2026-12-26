//! Serviços de `proto/evengia/v1/gameplay.proto`: entrada, som, interface e regras de jogo (física e
//! animação ficam em [`crate::hibrido`]).
//!
//! Tudo o que muda o jogo vira comando do crate `game` (`jogo.*`), aplicado como entrada: fica no
//! replay e vale no próximo passo.

use crate::convert::{map_from_proto, value_to_proto, vec3_from_proto};
use crate::engine::Engine;
use crate::error::{ApiError, ApiResult};
use crate::grpc::{Servico, ok};
use crate::proto;
use game::{Effect, GameRuntime, JogoNoMundo, comandos};
use tonic::{Request, Response, Status};
use world::InputEvent;

/// `-1` = não se aplica.
fn ou_menos_um(v: Option<u32>) -> i32 {
    v.map_or(-1, |x| x.min(i32::MAX as u32) as i32)
}

fn runtime(e: &Engine) -> ApiResult<&GameRuntime> {
    e.world()
        .game_runtime()
        .ok_or_else(|| ApiError::precondition("esta sessão não tem regras de jogo"))
}

fn efeitos(e: &mut Engine, lista: &[Effect], ator: &str, alvo: &str) -> ApiResult<()> {
    let entrada = comandos::efeitos(lista, ator, alvo).map_err(ApiError::invalid)?;
    e.game_input(entrada)
}

fn obrigatorio(v: &str, nome: &str) -> ApiResult<()> {
    if v.trim().is_empty() {
        Err(ApiError::invalid(format!("falta '{nome}'")))
    } else {
        Ok(())
    }
}

/// Multiplicador: 0 (campo ausente no proto) vale 1.
fn fator(v: f32, nome: &str) -> ApiResult<f32> {
    match v {
        0.0 => Ok(1.0),
        v if v.is_finite() && v > 0.0 => Ok(v),
        v => Err(ApiError::invalid(format!("{nome} {v} inválido"))),
    }
}

impl Servico {
    fn ponte(&self) -> Result<std::sync::Arc<dyn crate::PonteJogo>, Status> {
        self.h
            .ponte()
            .ok_or_else(|| Status::failed_precondition("não há janela de jogo aberta nesta sessão"))
    }
}

#[tonic::async_trait]
impl proto::input_server::Input for Servico {
    async fn get_state(
        &self,
        r: Request<proto::InputRequest>,
    ) -> Result<Response<proto::InputState>, Status> {
        let j = r.into_inner().player;
        ok(self
            .ponte()?
            .entrada(j)
            .ok_or_else(|| Status::not_found(format!("jogador {j} não existe")))?)
    }

    async fn get_bindings(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::BindingList>, Status> {
        ok(self.ponte()?.mapeamentos())
    }
}

#[tonic::async_trait]
impl proto::audio_server::Audio for Servico {
    async fn play(
        &self,
        r: Request<proto::PlaySoundRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        self.mudar(move |e| {
            obrigatorio(&r.sound, "sound")?;
            let som = Effect::TocarSom {
                som: r.sound,
                entidade: r.entity,
                ponto: r.position.as_ref().map(|p| vec3_from_proto(Some(p))),
                volume: fator(r.volume, "volume")?,
                tom: fator(r.pitch, "pitch")?,
            };
            efeitos(e, &[som], "", "")
        })
        .await?;
        ok(proto::Empty {})
    }

    async fn stop(
        &self,
        r: Request<proto::StopSoundRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        self.mudar(move |e| {
            obrigatorio(&r.sound, "sound")?;
            let para = Effect::PararSom {
                som: r.sound,
                entidade: r.entity,
            };
            efeitos(e, &[para], "", "")
        })
        .await?;
        ok(proto::Empty {})
    }

    async fn set_music(
        &self,
        r: Request<proto::SetMusicRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let estado = r.into_inner().state;
        let musica = Effect::Musica {
            estado: (!estado.trim().is_empty()).then_some(estado),
        };
        self.mudar(move |e| efeitos(e, &[musica], "", "")).await?;
        ok(proto::Empty {})
    }
}

#[tonic::async_trait]
impl proto::ui_server::Ui for Servico {
    async fn show(&self, r: Request<proto::UiRequest>) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        self.mudar(move |e| {
            obrigatorio(&r.screen, "screen")?;
            let mostra = Effect::MostrarTela {
                tela: r.screen,
                dados: map_from_proto(&r.data),
            };
            efeitos(e, &[mostra], "", "")
        })
        .await?;
        ok(proto::Empty {})
    }

    async fn hide(&self, r: Request<proto::UiRequest>) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        self.mudar(move |e| {
            obrigatorio(&r.screen, "screen")?;
            efeitos(e, &[Effect::EsconderTela { tela: r.screen }], "", "")
        })
        .await?;
        ok(proto::Empty {})
    }

    async fn get_screens(
        &self,
        _r: Request<proto::Empty>,
    ) -> Result<Response<proto::UiScreens>, Status> {
        ok(self.ponte()?.telas())
    }
}

#[tonic::async_trait]
impl proto::gameplay_server::Gameplay for Servico {
    async fn get_combat(
        &self,
        r: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::CombatState>, Status> {
        let id = r.into_inner().id;
        let c = self
            .ler(move |e| {
                runtime(e)?
                    .combat_view(e.world(), &id)
                    .ok_or_else(|| ApiError::not_found(format!("entidade '{id}' não existe")))
            })
            .await?;
        ok(proto::CombatState {
            entity: c.entidade,
            health: c.vida,
            max_health: c.vida_max,
            weapon: c.arma,
            weapon_name: c.arma_nome,
            magazine: ou_menos_um(c.pente),
            reserve: ou_menos_um(c.reserva),
            reload: c.recarga.unwrap_or(-1.0),
            invulnerable: c.invulneravel,
            weapons: c.armas,
        })
    }

    async fn get_needs(
        &self,
        r: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::NeedList>, Status> {
        let id = r.into_inner().id;
        let v = self
            .ler(move |e| Ok(runtime(e)?.needs_view(e.world(), &id)))
            .await?;
        ok(proto::NeedList {
            needs: v
                .into_iter()
                .map(|n| proto::Need {
                    id: n.id,
                    name: n.nome,
                    value: n.valor,
                    max: n.maximo,
                })
                .collect(),
        })
    }

    async fn get_recipes(
        &self,
        r: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::RecipeList>, Status> {
        let id = r.into_inner().id;
        let v = self
            .ler(move |e| Ok(runtime(e)?.recipes_view(e.world(), &id)))
            .await?;
        ok(proto::RecipeList {
            recipes: v
                .into_iter()
                .map(|x| proto::Recipe {
                    id: x.id,
                    name: x.nome,
                    available: x.disponivel,
                    reason: x.motivo.unwrap_or_default(),
                })
                .collect(),
        })
    }

    async fn get_shop(
        &self,
        r: Request<proto::ShopRequest>,
    ) -> Result<Response<proto::Shop>, Status> {
        let r = r.into_inner();
        let l = self
            .ler(move |e| {
                runtime(e)?
                    .shop_view(e.world(), &r.shop, &r.buyer)
                    .ok_or_else(|| ApiError::not_found(format!("loja '{}' não existe", r.shop)))
            })
            .await?;
        ok(proto::Shop {
            id: l.id,
            name: l.nome,
            balance: l.saldo,
            offers: l
                .ofertas
                .into_iter()
                .map(|o| proto::Offer {
                    item: o.item,
                    name: o.nome,
                    buy: ou_menos_um(o.compra),
                    sell: ou_menos_um(o.venda),
                    stock: ou_menos_um(o.estoque),
                })
                .collect(),
        })
    }

    async fn get_race(
        &self,
        r: Request<proto::RaceRequest>,
    ) -> Result<Response<proto::Race>, Status> {
        let id = r.into_inner().race;
        let c = self
            .ler(move |e| {
                runtime(e)?
                    .race_view(e.world(), &id)
                    .ok_or_else(|| ApiError::not_found(format!("corrida '{id}' não existe")))
            })
            .await?;
        ok(proto::Race {
            id: c.id,
            laps: c.voltas,
            countdown_s: c.contagem_s,
            time_s: c.tempo_s,
            racers: c
                .corredores
                .into_iter()
                .map(|x| proto::Racer {
                    entity: x.entidade,
                    place: x.posicao,
                    lap: x.volta,
                    next_point: x.proximo_ponto,
                    best_lap_s: x.melhor_volta_s.unwrap_or(-1.0),
                    finish_s: x.chegada_s.unwrap_or(-1.0),
                })
                .collect(),
        })
    }

    async fn get_inventory(
        &self,
        r: Request<proto::EntityRequest>,
    ) -> Result<Response<proto::Inventory>, Status> {
        let id = r.into_inner().id;
        let v = self.ler(move |e| Ok(e.inventory(&id))).await?;
        ok(proto::Inventory {
            items: v
                .into_iter()
                .map(|p| proto::ItemStack {
                    item: p.item,
                    count: p.quantidade,
                })
                .collect(),
        })
    }

    async fn run_effects(
        &self,
        r: Request<proto::EffectsRequest>,
    ) -> Result<Response<proto::Empty>, Status> {
        let r = r.into_inner();
        self.mudar(move |e| {
            let lista: Vec<Effect> = serde_json::from_str(&r.json)
                .map_err(|x| ApiError::invalid(format!("efeitos inválidos: {x}")))?;
            efeitos(e, &lista, &r.actor, &r.target)
        })
        .await?;
        ok(proto::Empty {})
    }

    async fn command(
        &self,
        r: Request<proto::CommandRequest>,
    ) -> Result<Response<proto::CommandReply>, Status> {
        let r = r.into_inner();
        let entrada = InputEvent::Jogo {
            tipo: r.command,
            origem: r.source,
            alvo: r.target,
            dados: map_from_proto(&r.data),
        };
        // recusa das regras é resposta, não falha da chamada
        let resposta = self.mudar(move |e| e.comando_de_jogo(entrada)).await?;
        ok(match resposta {
            Ok(v) => proto::CommandReply {
                ok: true,
                error: String::new(),
                value: Some(value_to_proto(&v)),
            },
            Err(x) => proto::CommandReply {
                ok: false,
                error: x.to_string(),
                value: None,
            },
        })
    }
}
