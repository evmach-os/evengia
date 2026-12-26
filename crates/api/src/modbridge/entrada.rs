//! `Input.*` do ModBridge dentro da engine: um teclado, um mouse e um controle virtuais que passam
//! pelo mapa de controles do projeto (`game::input`, com o remapeamento do jogador e as ações da
//! fase) e viram ações nomeadas do protagonista, gravadas no replay.
//!
//! Não é entrada do sistema operacional: só chegam ao jogo as ações do contexto `jogo`. Digitar
//! texto, mover o ponteiro na tela, focar janelas e navegar menus dependem da janela e são recusados
//! ou não têm efeito (a resposta lista as ações que mudaram). O tempo de segurar é o da simulação, e
//! uma tecla fica apertada por ao menos um passo.

use super::conv;
use super::proto as mb;
use super::servicos::na_mira;
use crate::engine::{ActionInput, Engine, LookTarget};
use crate::error::{ApiError, ApiResult};
use crate::handle::EngineHandle;
use game::input::normalizar;
use game::{ActionMap, InputState, RawInput};
use glam::Vec2;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tonic::Status;
use world::{Value, ValueMap};

/// Toque sem tempo pedido, ms.
const TOQUE_MS: i64 = 30;
/// Maior tempo de segurar, ms.
const SEGURAR_MAX_MS: i64 = 60_000;
/// Graus por unidade do mouse e graus por segundo da alavanca no máximo (os do runtime).
const GRAUS_MOUSE: f32 = 2.0;
const GRAUS_S_ALAVANCA: f32 = 150.0;

/// Estado dos dispositivos virtuais.
#[derive(Debug, Default)]
struct Estado {
    raw: RawInput,
    mapeamento: InputState,
    mapa: Option<(PathBuf, String, ActionMap)>,
    /// Giro pedido pela alavanca (−1..1), aplicado enquanto ela estiver fora do centro.
    alavanca: Vec2,
    /// Tempo simulado do último giro da alavanca.
    girou_em: f64,
}

/// Dispositivos virtuais do adaptador.
#[derive(Debug, Default)]
pub(crate) struct Entrada {
    estado: Mutex<Estado>,
    /// Uma sequência de entradas por vez.
    vez: tokio::sync::Mutex<()>,
}

/// Uma mudança nos dispositivos.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Mudanca {
    /// Tecla (nome canônico), apertada ou solta.
    Tecla(String, bool),
    /// Botão do mouse.
    Mouse(&'static str, bool),
    /// Deslocamento do mouse, px (y para baixo, como na tela).
    Mover(f32, f32),
    /// Cliques da roda (+ = para cima).
    Roda(f32),
    /// Estado inteiro do controle.
    Controle(Vec<&'static str>, BTreeMap<&'static str, f32>),
}

/// Etapa de uma sequência.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Etapa {
    /// Muda o dispositivo.
    Mudar(Mudanca),
    /// Espera (tempo de simulação, ms) e ao menos um passo.
    Esperar(i64),
}

/// Nome canônico de uma tecla (o do `game::input`), aceitando os nomes de tecla virtual do Windows.
pub(crate) fn tecla(nome: &str) -> Result<String, Status> {
    let n = nome.trim().to_lowercase();
    let n = n.strip_prefix("vk_").unwrap_or(&n);
    let canonico = match n {
        "back" => "retrocesso".into(),
        "lcontrol" => "ctrl_esq".into(),
        "rcontrol" => "ctrl_dir".into(),
        "lmenu" => "alt_esq".into(),
        "rmenu" => "alt_dir".into(),
        "menu" => "alt".into(),
        "del" => "delete".into(),
        "ins" => "insert".into(),
        "prior" | "page_up" => "pageup".into(),
        "next" | "page_down" => "pagedown".into(),
        "capital" | "caps_lock" => "capslock".into(),
        outro => normalizar(outro),
    };
    let funcao = canonico
        .strip_prefix('f')
        .and_then(|x| x.parse::<u32>().ok())
        .is_some_and(|x| (1..=24).contains(&x));
    let unica = canonico.chars().count() == 1;
    let conhecida = matches!(
        canonico.as_str(),
        "espaco"
            | "enter"
            | "esc"
            | "tab"
            | "retrocesso"
            | "shift"
            | "shift_esq"
            | "shift_dir"
            | "ctrl"
            | "ctrl_esq"
            | "ctrl_dir"
            | "alt"
            | "alt_esq"
            | "alt_dir"
            | "seta_cima"
            | "seta_baixo"
            | "seta_esquerda"
            | "seta_direita"
            | "delete"
            | "insert"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "capslock"
    );
    if funcao || unica || conhecida {
        Ok(canonico)
    } else {
        Err(Status::invalid_argument(format!(
            "tecla \"{nome}\" desconhecida"
        )))
    }
}

fn botao_mouse(nome: &str) -> Result<&'static str, Status> {
    Ok(match nome.trim().to_lowercase().as_str() {
        "" | "left" => "esquerdo",
        "right" => "direito",
        "middle" => "meio",
        "x1" => "x1",
        "x2" => "x2",
        _ => {
            return Err(Status::invalid_argument(format!(
                "botão de mouse \"{nome}\" desconhecido (left, right, middle, x1, x2)"
            )));
        }
    })
}

fn botao_controle(nome: &str) -> Result<&'static str, Status> {
    Ok(match nome.trim().to_uppercase().as_str() {
        "A" => "sul",
        "B" => "leste",
        "X" => "oeste",
        "Y" => "norte",
        "LB" => "lb",
        "RB" => "rb",
        "BACK" => "select",
        "START" => "start",
        "GUIDE" => "guia",
        "LS" => "l3",
        "RS" => "r3",
        "DPAD_UP" => "dpad_cima",
        "DPAD_DOWN" => "dpad_baixo",
        "DPAD_LEFT" => "dpad_esquerda",
        "DPAD_RIGHT" => "dpad_direita",
        _ => {
            return Err(Status::invalid_argument(format!(
                "botão de controle \"{nome}\" desconhecido"
            )));
        }
    })
}

fn segurar(ms: i64, padrao: i64) -> Result<i64, Status> {
    match ms {
        0 => Ok(padrao),
        1..=SEGURAR_MAX_MS => Ok(ms),
        _ => Err(Status::invalid_argument(format!(
            "tempo de segurar {ms} ms fora de 0 a {SEGURAR_MAX_MS}"
        ))),
    }
}

fn sem_janela(janela: &str) -> Result<(), Status> {
    if janela.is_empty() {
        Ok(())
    } else {
        Err(Status::unimplemented(
            "a entrada vai direto para a engine: não há janela para focar (deixe focus_window vazio)",
        ))
    }
}

/// Sequência de `SendKeys`.
pub(crate) fn teclas(r: &mb::SendKeysRequest) -> Result<Vec<Etapa>, Status> {
    sem_janela(&r.focus_window)?;
    if !r.text.is_empty() {
        return Err(Status::unimplemented(
            "digitar texto precisa da interface do jogo, que o adaptador não alcança",
        ));
    }
    let intervalo = segurar(r.interval_ms, 0)?;
    let mut v = Vec::new();
    for (i, a) in r.actions.iter().enumerate() {
        if i > 0 && intervalo > 0 {
            v.push(Etapa::Esperar(intervalo));
        }
        let t = tecla(&a.key)?;
        match mb::KeyActionType::try_from(a.r#type) {
            Ok(mb::KeyActionType::Tap) => {
                v.push(Etapa::Mudar(Mudanca::Tecla(t.clone(), true)));
                v.push(Etapa::Esperar(segurar(a.hold_ms, TOQUE_MS)?));
                v.push(Etapa::Mudar(Mudanca::Tecla(t, false)));
            }
            Ok(mb::KeyActionType::Press) => v.push(Etapa::Mudar(Mudanca::Tecla(t, true))),
            Ok(mb::KeyActionType::Release) => v.push(Etapa::Mudar(Mudanca::Tecla(t, false))),
            Err(_) => return Err(Status::invalid_argument("tipo de ação de tecla inválido")),
        }
    }
    Ok(v)
}

/// Sequência de `SendMouse`.
pub(crate) fn mouse(r: &mb::SendMouseRequest) -> Result<Vec<Etapa>, Status> {
    use mb::MouseActionType as T;
    sem_janela(&r.focus_window)?;
    let intervalo = segurar(r.interval_ms, 0)?;
    let mut v = Vec::new();
    for (i, a) in r.actions.iter().enumerate() {
        if i > 0 && intervalo > 0 {
            v.push(Etapa::Esperar(intervalo));
        }
        match T::try_from(a.r#type) {
            Ok(T::MoveRelative) => {
                v.push(Etapa::Mudar(Mudanca::Mover(a.x as f32, a.y as f32)));
            }
            Ok(T::MoveAbsolute) => {
                return Err(Status::unimplemented(
                    "o adaptador não tem ponteiro na tela: use MOVE_RELATIVE (gira o olhar)",
                ));
            }
            Ok(T::ButtonTap) => {
                let b = botao_mouse(&a.button)?;
                v.push(Etapa::Mudar(Mudanca::Mouse(b, true)));
                v.push(Etapa::Esperar(segurar(a.hold_ms, TOQUE_MS)?));
                v.push(Etapa::Mudar(Mudanca::Mouse(b, false)));
            }
            Ok(T::ButtonPress) => {
                v.push(Etapa::Mudar(Mudanca::Mouse(botao_mouse(&a.button)?, true)));
            }
            Ok(T::ButtonRelease) => {
                v.push(Etapa::Mudar(Mudanca::Mouse(botao_mouse(&a.button)?, false)));
            }
            Ok(T::Wheel) => v.push(Etapa::Mudar(Mudanca::Roda(a.wheel as f32))),
            Err(_) => return Err(Status::invalid_argument("tipo de ação de mouse inválido")),
        }
    }
    Ok(v)
}

/// Sequência de `SendGamepad`.
pub(crate) fn controle(r: &mb::SendGamepadRequest) -> Result<Vec<Etapa>, Status> {
    if r.pad_index != 0 {
        return Err(Status::invalid_argument(
            "a engine lê um controle só (pad_index 0)",
        ));
    }
    let s = r.state.clone().unwrap_or_default();
    let botoes = s
        .buttons
        .iter()
        .map(|b| botao_controle(b))
        .collect::<Result<Vec<_>, _>>()?;
    let mut eixos = BTreeMap::new();
    for (nome, v, min) in [
        ("lx", s.left_x, -1.0),
        ("ly", s.left_y, -1.0),
        ("rx", s.right_x, -1.0),
        ("ry", s.right_y, -1.0),
        ("lt", s.left_trigger, 0.0),
        ("rt", s.right_trigger, 0.0),
    ] {
        if !v.is_finite() {
            return Err(Status::invalid_argument(format!("eixo {nome} não finito")));
        }
        eixos.insert(nome, v.clamp(min, 1.0));
    }
    let mut v = vec![Etapa::Mudar(Mudanca::Controle(botoes, eixos))];
    let ms = segurar(r.hold_ms, 0)?;
    if ms > 0 {
        v.push(Etapa::Esperar(ms));
        if r.release_after {
            v.push(Etapa::Mudar(Mudanca::Controle(Vec::new(), BTreeMap::new())));
        }
    }
    Ok(v)
}

/// O protagonista e a navegação existem (sem eles a entrada não chega a lugar nenhum).
pub(crate) fn disponivel(e: &Engine) -> Result<(), &'static str> {
    if conv::jogadores(e).is_empty() {
        Err("a cena não tem jogador para receber a entrada")
    } else if e.nav_metrics().is_none() {
        Err("a locomoção (extensão nav) está desligada nesta sessão")
    } else {
        Ok(())
    }
}

impl Estado {
    /// Mapa de controles da cena aberta (o mesmo do runtime: projeto, jogador e fase).
    fn atualizar_mapa(&mut self, e: &Engine) -> ApiResult<()> {
        let raiz = e.project().raiz.clone();
        let cena = e.scene_path().to_string();
        if self
            .mapa
            .as_ref()
            .is_some_and(|(r, c, _)| *r == raiz && *c == cena)
        {
            return Ok(());
        }
        let mut mapa = ActionMap::load_project(&raiz)
            .map_err(|x| ApiError::precondition(format!("controles do projeto: {x}")))?;
        match mapa.load_player(None) {
            Ok(avisos) => {
                for a in avisos {
                    tracing::warn!("ModBridge: controles do jogador: {a}");
                }
            }
            Err(x) => tracing::warn!("ModBridge: controles do jogador: {x}"),
        }
        for a in mapa.set_phase_actions(&e.world().game.acoes_extras) {
            tracing::warn!("ModBridge: controles da fase: {a}");
        }
        self.mapa = Some((raiz, cena, mapa));
        Ok(())
    }

    fn mudar(&mut self, m: &Mudanca) {
        let alternar = |s: &mut std::collections::BTreeSet<String>, n: &str, on: bool| {
            if on {
                s.insert(n.to_string());
            } else {
                s.remove(n);
            }
        };
        match m {
            Mudanca::Tecla(t, on) => alternar(&mut self.raw.teclas, t, *on),
            Mudanca::Mouse(b, on) => alternar(&mut self.raw.mouse_botoes, b, *on),
            Mudanca::Mover(x, y) => self.raw.mouse_delta = Vec2::new(*x, -*y),
            Mudanca::Roda(n) => self.raw.roda = *n,
            Mudanca::Controle(botoes, eixos) => {
                self.raw.controle_botoes = botoes.iter().map(|b| b.to_string()).collect();
                self.raw.controle_eixos = eixos.iter().map(|(k, v)| (k.to_string(), *v)).collect();
            }
        }
    }

    /// Leva o estado dos dispositivos às ações do protagonista. Devolve as que mudaram.
    fn aplicar(&mut self, e: &mut Engine) -> ApiResult<Vec<String>> {
        disponivel(e).map_err(ApiError::precondition)?;
        self.atualizar_mapa(e)?;
        let id = conv::jogadores(e)
            .into_iter()
            .next()
            .ok_or_else(|| ApiError::not_found("a cena não tem jogador"))?;
        let Some((_, _, mapa)) = &self.mapa else {
            return Err(ApiError::internal("mapa de controles ausente"));
        };
        // o olhar separa mouse (deslocamento) de alavanca (velocidade)
        let mut so_mouse = RawInput::new();
        so_mouse.mouse_delta = self.raw.mouse_delta;
        let olhar = |raw: &RawInput| {
            InputState::new()
                .update(mapa, raw, "jogo")
                .into_iter()
                .find(|v| v.acao == "olhar")
                .map_or(Vec2::ZERO, |v| v.eixo)
        };
        let giro = olhar(&so_mouse) * GRAUS_MOUSE;
        let mut sem_mouse = self.raw.clone();
        sem_mouse.mouse_delta = Vec2::ZERO;
        let alavanca = olhar(&sem_mouse);

        let eventos = self.mapeamento.events(mapa, &self.raw, "jogo", &id);
        let valores = InputState::new().update(mapa, &self.raw, "jogo");
        let ligada = |nome: &str| valores.iter().any(|v| v.acao == nome && v.valor > 0.5);
        let mut mudou = Vec::new();
        let mut locomover = false;
        for ev in eventos {
            let world::InputEvent::Acao {
                entidade,
                acao,
                valor,
                eixo,
                ..
            } = ev
            else {
                continue;
            };
            mudou.push(acao.clone());
            match acao.as_str() {
                "olhar" => {}
                "andar" => locomover = true,
                _ => {
                    locomover |= matches!(acao.as_str(), "correr" | "agachar");
                    let mut params = ValueMap::new();
                    if acao == "atacar"
                        && let Some(alvo) = na_mira(e, &id, 4.0)?
                    {
                        params.insert("alvo".into(), Value::Text(alvo));
                    }
                    e.send_action(ActionInput {
                        entidade,
                        acao,
                        valor,
                        eixo,
                        params,
                    })?;
                }
            }
        }
        if locomover {
            let eixo = valores
                .iter()
                .find(|v| v.acao == "andar")
                .map_or(Vec2::ZERO, |v| v.eixo);
            e.set_movement(
                &id,
                eixo.y,
                eixo.x,
                ligada("correr"),
                ligada("agachar"),
                0.0,
            )?;
        }
        if giro != Vec2::ZERO {
            e.look(
                &id,
                LookTarget::Delta {
                    yaw: giro.x,
                    pitch: -giro.y,
                },
            )?;
        }
        if self.alavanca == Vec2::ZERO {
            self.girou_em = e.world().sim.time;
        }
        self.alavanca = alavanca;
        if self.raw.mouse_delta != Vec2::ZERO || self.raw.roda != 0.0 {
            // o deslocamento e a roda valem uma vez só
            self.raw.mouse_delta = Vec2::ZERO;
            self.raw.roda = 0.0;
            for ev in self.mapeamento.events(mapa, &self.raw, "jogo", &id) {
                if let world::InputEvent::Acao {
                    acao, valor, eixo, ..
                } = ev
                    && acao != "olhar"
                {
                    e.send_action(ActionInput {
                        entidade: id.clone(),
                        acao,
                        valor,
                        eixo,
                        params: ValueMap::new(),
                    })?;
                }
            }
        }
        Ok(mudou)
    }

    fn ocioso(&self) -> bool {
        self.raw == RawInput::new()
            || (self.raw.teclas.is_empty()
                && self.raw.mouse_botoes.is_empty()
                && self.raw.controle_botoes.is_empty()
                && self.raw.controle_eixos.values().all(|v| *v == 0.0))
    }
}

impl Entrada {
    /// A alavanca direita está fora do centro (a ponte precisa chamar [`Entrada::girar`]).
    pub(crate) fn girando(&self) -> bool {
        self.estado.lock().alavanca != Vec2::ZERO
    }

    /// Gira o olhar pela alavanca, pelo tempo simulado desde a última vez.
    pub(crate) fn girar(&self, e: &mut Engine) -> ApiResult<()> {
        let mut s = self.estado.lock();
        let agora = e.world().sim.time;
        let dt = (agora - s.girou_em).clamp(0.0, 0.5) as f32;
        s.girou_em = agora;
        let g = s.alavanca * GRAUS_S_ALAVANCA * dt;
        if g == Vec2::ZERO {
            return Ok(());
        }
        let Some(id) = conv::jogadores(e).into_iter().next() else {
            return Ok(());
        };
        e.look(
            &id,
            LookTarget::Delta {
                yaw: g.x,
                pitch: -g.y,
            },
        )
    }

    /// Solta tudo. Devolve se havia algo apertado.
    pub(crate) fn soltar_tudo(&self, e: &mut Engine) -> ApiResult<bool> {
        let mut s = self.estado.lock();
        if s.ocioso() {
            return Ok(false);
        }
        s.raw = RawInput::new();
        s.aplicar(e).map(|_| true)
    }

    /// Há algo apertado.
    pub(crate) fn apertada(&self) -> bool {
        !self.estado.lock().ocioso()
    }
}

/// Executa uma sequência (uma por vez) e devolve as ações que mudaram, sem repetir.
async fn executar(a: Arc<super::Adaptador>, etapas: Vec<Etapa>) -> Result<Vec<String>, Status> {
    let _vez = a.entrada.vez.lock().await;
    let (pode, tocando) =
        a.h.call(|e| (disponivel(e), e.is_playing()))
            .await
            .map_err(super::status)?;
    pode.map_err(Status::failed_precondition)?;
    if !tocando {
        return Err(Status::failed_precondition(
            "a simulação está pausada: a entrada só vale com ela tocando",
        ));
    }
    let mut acoes: Vec<String> = Vec::new();
    let mut parou = false;
    for etapa in etapas {
        match etapa {
            Etapa::Mudar(m) => {
                let a2 = a.clone();
                let novas =
                    a.h.call_mut(move |e| {
                        let mut s = a2.entrada.estado.lock();
                        s.mudar(&m);
                        s.aplicar(e)
                    })
                    .await
                    .map_err(super::status)?
                    .map_err(super::status)?;
                for n in novas {
                    if !acoes.contains(&n) {
                        acoes.push(n);
                    }
                }
            }
            // pausada no meio: não espera, mas segue para soltar o que apertou
            Etapa::Esperar(ms) if !parou => parou = !esperar(&a.h, ms).await?,
            Etapa::Esperar(_) => {}
        }
    }
    if parou {
        return Err(Status::failed_precondition(
            "a simulação foi pausada no meio da entrada; as teclas foram soltas",
        ));
    }
    Ok(acoes)
}

/// Espera `ms` de simulação e ao menos um passo. `false` = a simulação foi pausada.
async fn esperar(h: &EngineHandle, ms: i64) -> Result<bool, Status> {
    let ler = |e: &Engine| (e.world().sim.step_index, e.world().sim.time, e.is_playing());
    let (passo0, t0, _) = h.call(ler).await.map_err(super::status)?;
    let fim = t0 + ms as f64 / 1000.0;
    loop {
        let (passo, t, tocando) = h.call(ler).await.map_err(super::status)?;
        // passo menor = o mundo voltou no tempo: a espera perdeu o sentido
        if passo < passo0 || (passo > passo0 && t >= fim) {
            return Ok(true);
        }
        if !tocando {
            return Ok(false);
        }
        let falta = (fim - t).clamp(0.002, 0.02);
        tokio::time::sleep(Duration::from_secs_f64(falta)).await;
    }
}

/// Executa a sequência numa tarefa própria: se o cliente cair no meio, as teclas ainda são soltas.
pub(crate) async fn enviar(
    a: Arc<super::Adaptador>,
    etapas: Vec<Etapa>,
) -> Result<mb::CommandReply, Status> {
    let acoes = tokio::spawn(executar(a, etapas))
        .await
        .map_err(|x| Status::internal(format!("entrada interrompida: {x}")))??;
    let lista = Value::List(acoes.iter().map(|x| Value::Text(x.clone())).collect());
    Ok(mb::CommandReply {
        code: mb::ResultCode::Ok as i32,
        message: if acoes.is_empty() {
            "nenhuma ação do jogo ligada a essa entrada mudou".into()
        } else {
            String::new()
        },
        data: [("actions".to_string(), conv::valor(&lista))].into(),
        entity: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acao(key: &str, tipo: mb::KeyActionType, hold_ms: i64) -> mb::KeyAction {
        mb::KeyAction {
            key: key.into(),
            r#type: tipo as i32,
            hold_ms,
        }
    }

    #[test]
    fn nomes_de_tecla_virtual() {
        for (de, para) in [
            ("W", "w"),
            ("SPACE", "espaco"),
            ("LSHIFT", "shift_esq"),
            ("ESCAPE", "esc"),
            ("F3", "f3"),
            ("ENTER", "enter"),
            ("VK_LCONTROL", "ctrl_esq"),
            ("BACK", "retrocesso"),
            ("UP", "seta_cima"),
        ] {
            assert_eq!(tecla(de).unwrap(), para, "{de}");
        }
        assert_eq!(
            tecla("TURBO").unwrap_err().code(),
            tonic::Code::InvalidArgument
        );
    }

    #[test]
    fn toque_aperta_espera_e_solta() {
        let r = mb::SendKeysRequest {
            actions: vec![
                acao("W", mb::KeyActionType::Tap, 500),
                acao("E", mb::KeyActionType::Tap, 0),
            ],
            interval_ms: 100,
            ..Default::default()
        };
        let t = |k: &str, on| Etapa::Mudar(Mudanca::Tecla(k.into(), on));
        assert_eq!(
            teclas(&r).unwrap(),
            vec![
                t("w", true),
                Etapa::Esperar(500),
                t("w", false),
                Etapa::Esperar(100),
                t("e", true),
                Etapa::Esperar(TOQUE_MS),
                t("e", false),
            ]
        );
    }

    #[test]
    fn recusa_o_que_depende_da_janela() {
        let texto = mb::SendKeysRequest {
            text: "oi".into(),
            ..Default::default()
        };
        assert_eq!(
            teclas(&texto).unwrap_err().code(),
            tonic::Code::Unimplemented
        );
        let foco = mb::SendMouseRequest {
            focus_window: "Bloco".into(),
            ..Default::default()
        };
        assert_eq!(mouse(&foco).unwrap_err().code(), tonic::Code::Unimplemented);
    }

    #[test]
    fn controle_solta_no_fim_so_quando_pedido() {
        let mut r = mb::SendGamepadRequest {
            state: Some(mb::GamepadState {
                buttons: vec!["A".into()],
                left_y: 2.0,
                ..Default::default()
            }),
            hold_ms: 200,
            ..Default::default()
        };
        let v = controle(&r).unwrap();
        assert_eq!(v.len(), 2);
        let Etapa::Mudar(Mudanca::Controle(b, e)) = &v[0] else {
            panic!("esperava o estado do controle");
        };
        assert_eq!(b, &["sul"]);
        assert_eq!(e["ly"], 1.0);
        r.release_after = true;
        assert_eq!(controle(&r).unwrap().len(), 3);
        r.pad_index = 1;
        assert!(controle(&r).is_err());
    }

    #[test]
    fn o_mapa_padrao_liga_teclas_e_controle_as_acoes() {
        let mapa = ActionMap::padrao();
        let mut s = Estado::default();
        s.mudar(&Mudanca::Tecla("w".into(), true));
        s.mudar(&Mudanca::Mouse("esquerdo", true));
        let v = InputState::new().update(&mapa, &s.raw, "jogo");
        let valor = |n: &str| v.iter().find(|x| x.acao == n).map(|x| (x.valor, x.eixo));
        assert_eq!(valor("andar"), Some((1.0, Vec2::Y)));
        assert_eq!(valor("atacar").map(|x| x.0), Some(1.0));
        s.mudar(&Mudanca::Tecla("w".into(), false));
        s.mudar(&Mudanca::Mouse("esquerdo", false));
        assert!(s.ocioso());
    }
}
