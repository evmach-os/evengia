//! Ações do jogador, câmera, interação e eventos do mundo.

use super::{Adiado, App, FalaAtual};
use crate::entrada::QuadroEntrada;
use crate::leitura::Retorno;
use crate::saves::Pedido;
use crate::sobreposicao::Nivel;
use crate::visao::ControleCamera;
use api::acoes::{AoInteragir, ao_interagir};
use game::{ActionMap, InputState, TipoAcao, ValorAcao};
use glam::{Quat, Vec2, Vec3};
use runtime::acoes::{mudou, segue_apertada};
use runtime::controle::CameraNaTela;
use ui::Value;
use world::camera::CameraMode;
use world::{InputEvent, ValueMap};

/// Quadros sem o mouse girar a câmera depois de um menu ou de a janela voltar ao foco.
const QUADROS_SEM_MOUSE: u64 = 2;

/// Mudança do olhar que vale mandar ao jogo, graus.
const MIRA_MIN_GRAUS: f32 = 0.05;

/// Ângulo entre -180 e 180 graus.
fn volta(g: f32) -> f32 {
    (g + 180.0).rem_euclid(360.0) - 180.0
}

/// Direção do olhar (`yaw` 0 = +Z, crescendo para a direita; `pitch` positivo = para baixo), a
/// convenção da ação `olhar`.
fn direcao(yaw: f32, pitch: f32) -> Vec3 {
    Quat::from_rotation_y(-yaw.to_radians()) * Quat::from_rotation_x(pitch.to_radians()) * Vec3::Z
}

/// `yaw` e `pitch` de uma direção.
fn angulos(d: Vec3) -> (f32, f32) {
    (
        (-d.x).atan2(d.z).to_degrees(),
        (-d.y).clamp(-1.0, 1.0).asin().to_degrees(),
    )
}

impl App {
    fn eh_veiculo(&self, id: &str) -> bool {
        let q = &self.publicado.par.atual;
        q.entidade(id)
            .and_then(|(e, _)| e.modelo.as_ref())
            .is_some_and(|m| m.veiculo.is_some())
    }

    /// Para onde o jogador olha: a câmera de terceira pessoa ou de órbita ou, em primeira pessoa,
    /// a soma do giro do mouse (a câmera segue a cabeça, que chega um pouco depois). `None` =
    /// a câmera não é a dos olhos do jogador (fixa, trilho, 2D).
    fn atualizar_mira(&mut self, giro: Vec2, vale: bool) -> Option<(f32, f32)> {
        let da_camera = angulos(self.frente_da_camera());
        let agora = self.publicado.par.atual.tempo_s;
        let mira = match &self.visao.modo {
            _ if !vale || self.jogo.dim_2d => None,
            Some(CameraMode::Head { .. }) => {
                let (yaw, pitch) = self
                    .mira_salva
                    .take_if(|(_, quando)| agora + 1e-6 >= *quando)
                    .map(|(mira, _)| mira)
                    .or(self.mira)
                    .unwrap_or(da_camera);
                Some((volta(yaw + giro.x), (pitch - giro.y).clamp(-89.0, 89.0)))
            }
            Some(CameraMode::ThirdPerson { .. } | CameraMode::Orbit { .. }) => Some(da_camera),
            _ => None,
        };
        self.mira = mira;
        if mira.is_none() {
            self.mira_enviada = None;
        }
        mira
    }

    /// Para onde a câmera olha: o giro próprio da terceira pessoa (sem a transição entre
    /// câmeras) ou a pose.
    fn frente_da_camera(&self) -> Vec3 {
        self.visao
            .orbita
            .unwrap_or_else(|| self.visao.pose.forward())
    }

    /// A câmera do último quadro, para o canal de controle.
    pub(super) fn camera_na_tela(&self) -> Option<CameraNaTela> {
        self.visao.modo.as_ref()?;
        let (guinada, arfagem) = angulos(self.visao.pose.forward());
        Some(CameraNaTela {
            guinada,
            arfagem,
            posicao: self.visao.pose.position.into(),
        })
    }

    /// De onde sai o raio da mira: a câmera, adiantada até a altura do jogador para não acertar
    /// o que está entre os dois.
    fn origem_da_mira(&self, jogador: &str, dir: Vec3) -> Vec3 {
        let olho = self.visao.pose.position;
        let ate = self
            .publicado
            .par
            .atual
            .posicao(jogador)
            .map_or(0.0, |p| (p - olho).dot(dir).max(0.0));
        olho + dir * ate
    }

    /// Comandos do veículo tirados de `andar` e `pular`, quando o projeto não tem as ações
    /// próprias (essas já seguem como as outras).
    fn guiar(&mut self, jogador: &str, andar: Vec2, freio: f32, entradas: &mut Vec<InputEvent>) {
        for (acao, valor) in [
            ("acelerar", andar.y),
            ("virar", andar.x),
            ("freio_mao", freio),
        ] {
            if self.controles.existe(acao) || !mudou(self.enviados.get(acao), (valor, Vec2::ZERO)) {
                continue;
            }
            self.enviados.insert(acao.into(), (valor, Vec2::ZERO));
            entradas.push(InputEvent::Acao {
                entidade: jogador.to_string(),
                acao: acao.into(),
                valor,
                eixo: Vec2::ZERO,
                params: ValueMap::new(),
            });
        }
    }

    /// Giro do olhar em graus: o mouse vale por quadro, alavanca e teclas valem por segundo.
    pub(super) fn olhar(&self, q: &QuadroEntrada, dt: f32) -> Vec2 {
        let Some(def) = self.controles.mapa.action("olhar") else {
            return Vec2::ZERO;
        };
        let mapa = ActionMap::from_actions("", vec![def]);
        let avaliar = |raw: &game::RawInput| -> Vec2 {
            let mut st = InputState::new();
            st.update(&mapa, raw, "*")
                .first()
                .map_or(Vec2::ZERO, |v| v.eixo)
        };
        let mut so_mouse = game::RawInput::new();
        // ao voltar de um menu, o cursor pula para o centro: esse movimento não é do jogador
        if self.quadro > self.mouse_apos {
            so_mouse.mouse_delta = q.raw.mouse_delta;
        }
        let mut sem_mouse = q.raw.clone();
        sem_mouse.mouse_delta = Vec2::ZERO;
        let sens = self.opcoes.numero("sensibilidade", 1.0).clamp(0.05, 10.0);
        let mut g = avaliar(&so_mouse) * 2.0 * sens
            + (avaliar(&sem_mouse) + self.olhar_pedido) * 150.0 * dt * sens;
        if self.opcoes.bool("inverter_y", false) {
            g.y = -g.y;
        }
        g
    }

    pub(super) fn eixo_relativo_a_camera(&self, eixo: Vec2) -> Vec2 {
        if self.jogo.dim_2d || self.jogo.jogador_com_corpo || eixo == Vec2::ZERO {
            return eixo;
        }
        let segue = matches!(
            self.visao.modo,
            Some(CameraMode::ThirdPerson { .. })
                | Some(CameraMode::Orbit { .. })
                | Some(CameraMode::FixedLookAt { .. })
                | Some(CameraMode::Free { .. })
        );
        if !segue {
            return eixo;
        }
        let f = self.frente_da_camera();
        let frente = Vec2::new(f.x, f.z).normalize_or_zero();
        if frente == Vec2::ZERO {
            return eixo;
        }
        let direita = Vec2::new(-frente.y, frente.x);
        // mundo: x, z → eixo do MovimentoSimples: (x, -z)
        let m = direita * eixo.x + frente * eixo.y;
        Vec2::new(m.x, -m.y)
    }

    pub(super) fn rotear_jogo(
        &mut self,
        valores: &[ValorAcao],
        q: &QuadroEntrada,
        bloqueia: bool,
        atalhos: bool,
        dt: f32,
    ) -> ControleCamera {
        let mut cam = ControleCamera::default();
        let em_jogo = self.jogo_iniciado && !self.carregando();
        let bloqueia = bloqueia || !em_jogo || self.controles.em_captura();
        // pausa, inventário e interagir valem também com a caixa de diálogo em foco
        let atalhos = atalhos && em_jogo && !self.controles.em_captura();
        let jogador = self.jogo.jogador.clone();
        let mut entradas: Vec<InputEvent> = Vec::new();
        let mut pausar = std::mem::take(&mut self.pedir_pausa) && em_jogo;
        let (mut inventario, mut interagir) = (false, false);
        let mut andar = Vec2::ZERO;
        let mut subir = 0.0f32;
        let mut rapido = false;
        // as entradas do canal de controle e dos roteiros não têm cursor para pular
        let mouse_real = !self.comandado && !self.automatico;
        if mouse_real && (bloqueia || !self.entrada.janela_focada()) {
            self.mouse_apos = self.quadro + QUADROS_SEM_MOUSE;
        }
        let olhar = if bloqueia {
            Vec2::ZERO
        } else {
            self.olhar(q, dt)
        };
        let veiculo = jogador.as_deref().is_some_and(|j| self.eh_veiculo(j));
        let mira = self.atualizar_mira(olhar, em_jogo && jogador.is_some() && !veiculo);
        if let (Some((yaw, pitch)), Some(j)) = (mira, &jogador)
            && !bloqueia
            && self.mira_enviada.is_none_or(|(y, p)| {
                volta(yaw - y).abs() > MIRA_MIN_GRAUS || (pitch - p).abs() > MIRA_MIN_GRAUS
            })
        {
            self.mira_enviada = mira;
            entradas.push(InputEvent::Acao {
                entidade: j.clone(),
                acao: "olhar".into(),
                valor: 1.0,
                eixo: olhar,
                params: [
                    ("yaw".to_string(), Value::Float(yaw.into())),
                    ("pitch".to_string(), Value::Float(pitch.into())),
                ]
                .into_iter()
                .collect(),
            });
        }
        for v in valores {
            if self.controles.contexto(&v.acao).as_deref() != Some("jogo") {
                continue;
            }
            // a tecla que fechou uma tela ou fala não vira ação do jogo, e o que foi apertado durante uma
            // carga também não: só valem de novo depois de soltas
            let da_tela = bloqueia
                && (v.pressionou && v.tipo == TipoAcao::Botao
                    || self.carregando() && v.ativo && v.acao != "olhar");
            if da_tela {
                self.presas.insert(v.acao.clone());
            } else if !v.ativo {
                self.presas.remove(&v.acao);
            }
            let presa = !bloqueia && self.presas.contains(&v.acao);
            let (mut valor, mut eixo) = if bloqueia || presa {
                (0.0, Vec2::ZERO)
            } else {
                (api::acoes::valor_da_acao(&v.acao, v.valor), v.eixo)
            };
            // durante um diálogo, a tecla é dele
            if v.acao == "interagir" && self.jogo.dialogo.is_some() {
                valor = 0.0;
            }
            if atalhos && v.pressionou {
                match v.acao.as_str() {
                    "pausa" => pausar = true,
                    "inventario" => inventario = true,
                    "interagir" => interagir = true,
                    _ => {}
                }
            }
            match v.acao.as_str() {
                "andar" => {
                    andar = eixo;
                    eixo = self.eixo_relativo_a_camera(eixo);
                }
                "pular" => subir += valor,
                "agachar" => subir -= valor,
                "correr" => rapido = valor > 0.5,
                _ => {}
            }
            let Some(j) = &jogador else {
                continue;
            };
            let mut params = ValueMap::new();
            match (v.acao.as_str(), mira) {
                // vai à parte, com a direção da câmera
                ("olhar", Some(_)) => continue,
                ("atacar", Some((yaw, pitch))) => {
                    let dir = direcao(yaw, pitch);
                    params.insert("direcao".into(), Value::Vec3(dir));
                    let origem = self.origem_da_mira(j, dir);
                    params.insert("origem".into(), Value::Vec3(origem));
                }
                ("interagir", _) if valor >= 0.5 => {
                    if let AoInteragir::Acao(p) = ao_interagir(None, self.jogo.interacao.as_ref()) {
                        params = p;
                    }
                }
                _ => {}
            }
            if mudou(self.enviados.get(&v.acao), (valor, eixo)) {
                self.enviados.insert(v.acao.clone(), (valor, eixo));
                if params.contains_key("interacao") {
                    self.apertos_interagir += 1;
                }
                entradas.push(InputEvent::Acao {
                    entidade: j.clone(),
                    acao: v.acao.clone(),
                    valor,
                    eixo,
                    params,
                });
            }
        }
        if let Some(j) = &jogador {
            if veiculo && !bloqueia {
                self.guiar(j, andar, subir.max(0.0), &mut entradas);
            } else if veiculo {
                self.guiar(j, Vec2::ZERO, 0.0, &mut entradas);
            }
        }
        // As ações vão para a fila da engine (sem esperar o passo em andamento) e valem no
        // começo do próximo passo (latência de no máximo um passo, medida nas métricas).
        for x in entradas {
            self.handle.queue_input(x);
        }
        if !bloqueia {
            cam.olhar = olhar;
            if jogador.is_none() {
                cam.voo = Some(Vec3::new(andar.x, subir.clamp(-1.0, 1.0), andar.y));
                cam.rapido = rapido;
            }
        }
        if pausar
            && let Some(p) = self.telas.pausa.clone()
            && self.ui.abrir(&p).is_ok()
        {
            self.som.interface("confirmar");
        }
        if inventario
            && let Some(i) = self.telas.inventario.clone()
            && self.ui.abrir(&i).is_ok()
        {
            self.som.interface("confirmar");
        }
        // fora do diálogo, a ação já foi para a simulação com o alvo da tela: aqui nada mais a fazer
        if interagir
            && let Some(d) = self.jogo.dialogo.clone()
            && let AoInteragir::Comando(c) = ao_interagir(Some(&d), None)
        {
            self.handle.queue_input(c);
        }
        cam
    }

    /// Abre a tela de fim da partida, se há uma.
    pub(super) fn abrir_resultado(&mut self, venceu: bool, tela: Option<String>) {
        let padrao = if venceu {
            self.telas.vitoria.clone()
        } else {
            self.telas.derrota.clone()
        };
        let alvo = tela.filter(|t| self.ui.tela(t).is_some()).or(padrao);
        match alvo {
            Some(t) => {
                if !self.ui.pilha().contains(&t)
                    && let Err(e) = self.ui.abrir(&t)
                {
                    tracing::warn!("tela de resultado '{t}': {e}");
                }
                self.tela_de_fim = Some(t);
            }
            None => {
                self.sobre.avisar(
                    if venceu { Nivel::Sucesso } else { Nivel::Erro },
                    if venceu { "Vitória!" } else { "Derrota" },
                );
                if venceu && let Some(p) = self.proxima_fase.clone() {
                    self.adiar(Adiado::ProximaFase(p));
                }
            }
        }
    }

    pub(super) fn processar_eventos(&mut self) {
        let eventos = self.eventos.drain();
        let houve = !eventos.is_empty();
        for ev in eventos {
            if render::combate::Combate::interessa(&ev.tipo) {
                self.extrator.receber(crate::combate::acontecimento(&ev));
            }
            let texto = |k: &str| ev.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            match ev.tipo.as_str() {
                "ui.show" => {
                    let t = texto("tela");
                    self.ocultas.remove(&t);
                    if let Some(l) = ev.get("loja").and_then(Value::as_str) {
                        self.loja = Some(l.to_string());
                        self.vitrines_em = None;
                    }
                    if self.ui.tela(&t).is_some() {
                        if let Err(e) = self.ui.abrir(&t) {
                            tracing::warn!("ui.show '{t}': {e}");
                        }
                    } else {
                        tracing::warn!("ui.show: a tela '{t}' não existe");
                    }
                }
                "ui.hide" => {
                    let t = texto("tela");
                    if self.telas.jogo.contains(&t) {
                        self.ocultas.insert(t.clone());
                    }
                    let pilha: Vec<String> =
                        self.ui.pilha().into_iter().filter(|x| *x != t).collect();
                    let ids: Vec<&str> = pilha.iter().map(String::as_str).collect();
                    if let Err(e) = self.ui.substituir_pilha(&ids) {
                        tracing::warn!("ui.hide '{t}': {e}");
                    }
                }
                "game.won" | "game.lost" => {
                    let venceu = ev.tipo == "game.won";
                    let p = texto("proxima");
                    if !p.is_empty() {
                        self.proxima_fase = Some(p);
                    }
                    let tela = Some(texto("tela")).filter(|t| !t.is_empty());
                    self.abrir_resultado(venceu, tela);
                }
                "scene.load" => {
                    let c = texto("cena");
                    if !c.is_empty() {
                        self.proxima_fase = Some(c);
                    }
                }
                "dialog.line" => self.nova_fala(&ev),
                "dialog.end" => self.fala = None,
                "checkpoint" => {
                    if self.jogo_iniciado {
                        let id = texto("id");
                        self.camera_checkpoint = self.camera_do_jogador().map(|c| (id, c));
                        let tela = self.na_tela();
                        let mut pedido = self.saves.pedir("auto").map(|p| p.com_tela(tela));
                        self.comandos.pedir(move |e| {
                            if let Ok(p) = &mut pedido {
                                p.capturar(e);
                            }
                            Retorno::depois(move || match pedido.and_then(Pedido::gravar) {
                                Ok(None) => Retorno::default(),
                                Ok(Some(_)) => Retorno {
                                    aviso: Some((Nivel::Sucesso, "Checkpoint (jogo salvo)".into())),
                                    salvou: true,
                                    ..Retorno::default()
                                },
                                Err(x) => {
                                    tracing::warn!("salvamento automático: {x}");
                                    Retorno::default()
                                }
                            })
                        });
                    }
                }
                "respawn" => {
                    self.fala = None;
                    self.conferir_volta = super::fluxo::QUADROS_DA_VOLTA;
                    // o mundo voltou com as teclas de quando o checkpoint foi gravado
                    self.enviados.retain(|acao, e| segue_apertada(acao, *e));
                    // sem checkpoint, ele nasce de novo, com a câmera atrás
                    let usado = texto("checkpoint");
                    if let Some((_, c)) = self
                        .camera_checkpoint
                        .clone()
                        .filter(|(id, _)| *id == usado)
                    {
                        self.retomar_camera(c, ev.tempo_s);
                    }
                }
                "objective.activated" => {
                    let t = texto("titulo");
                    if !t.is_empty() {
                        self.sobre
                            .avisar(Nivel::Info, format!("Novo objetivo: {t}"));
                    }
                }
                "objective.done" => {
                    let t = texto("titulo");
                    self.sobre
                        .avisar(Nivel::Sucesso, format!("Objetivo concluído: {t}"));
                    self.som.interface("confirmar");
                }
                "objective.failed" => {
                    let t = texto("titulo");
                    self.sobre
                        .avisar(Nivel::Erro, format!("Objetivo falhou: {t}"));
                }
                // quantas vezes o jogador interagiu: quem testa confere que cada aperto vale por um
                "interaction" if Some(&ev.origem) == self.jogo.jogador.as_ref() => {
                    self.interacoes_feitas += 1;
                }
                "inventory.changed" => {
                    self.inventarios_extras.insert(ev.origem.clone());
                    let delta = ev.get("delta").and_then(Value::as_i64).unwrap_or(0);
                    if Some(&ev.origem) == self.jogo.jogador.as_ref() && delta > 0 {
                        self.sobre
                            .avisar(Nivel::Sucesso, format!("+{delta} {}", texto("item")));
                    }
                }
                _ => {}
            }
        }
        // com a tela de fim aberta, o último objetivo e o resto não repetem o que ela diz
        let no_fim = |t: &String| self.ui.pilha().contains(t);
        if houve && self.tela_de_fim.as_ref().is_some_and(no_fim) {
            self.sobre.limpar_avisos();
        }
    }

    fn nova_fala(&mut self, ev: &api::EngineEvent) {
        let texto = |k: &str| ev.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let falante = ev.origem.clone();
        let fala = Some(texto("text"))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| texto("texto"));
        let duracao = ev
            .get("duration_s")
            .and_then(Value::as_f64)
            .filter(|d| *d > 0.0)
            .unwrap_or(2.0 + fala.chars().count() as f64 * 0.06);
        let nome = self.publicado.nome(&falante);
        self.fala = Some(FalaAtual {
            falante,
            nome,
            texto: fala,
            inicio: ev.tempo_s,
            duracao,
        });
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mira_segue_a_convencao_da_acao_olhar() {
        // olhando para +Z, a direita é -X
        assert!((direcao(0.0, 0.0) - Vec3::Z).length() < 1e-5);
        assert!((direcao(90.0, 0.0) - Vec3::NEG_X).length() < 1e-5);
        assert!(direcao(0.0, 30.0).y < 0.0);
        for (y, p) in [(0.0, 0.0), (135.0, -40.0), (-170.0, 60.0)] {
            let (y2, p2) = angulos(direcao(y, p));
            assert!((y - y2).abs() < 1e-2 && (p - p2).abs() < 1e-2);
        }
        assert!((volta(179.0 - -179.0) + 2.0).abs() < 1e-4);
    }
}
