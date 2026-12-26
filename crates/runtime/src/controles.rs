//! Controles do jogador sobre o `game::input`: mapa de ações (globais do projeto + extras da
//! fase + escolhas do jogador), remapeamento com aviso de conflito na hora, persistência em
//! `%APPDATA%/Evengia/<projeto>/controles.ron` e o [`ControlsBackend`] que a interface usa no
//! menu de opções.
//!
//! Direções de um eixo composto (`andar_frente`, `andar_tras`, `andar_esquerda`,
//! `andar_direita`) são as partes remapeáveis do eixo no próprio mapa
//! (`game::input::ParteDeEixo`): remapear `andar_frente` troca a tecla "cima" do `Composto2D`
//! de `andar`, sem criar uma ação a mais.
//!
//! Remapeamento: ao confirmar um seletor de controle, a próxima tecla, botão ou eixo vira a
//! ligação. Se a entrada já está em outra ação do mesmo contexto, nada muda e o conflito é
//! avisado; apertar a mesma entrada de novo confirma a troca (a outra ação perde a entrada);
//! Esc/B cancela.

use crate::entrada::Novas;
use game::input::{EntradaFisica, Modificador, normalizar};
use game::{ActionDef, ActionMap, Binding, ConflitoDeTecla, ErroControles, RawInput, TipoAcao};
use std::path::{Path, PathBuf};
use ui::{Conflito, ControlsBackend, Dispositivo};

/// Captura em andamento.
#[derive(Clone, Debug)]
struct Captura {
    acao: String,
    indice: u32,
    desde: u64,
    pendente: Option<(Binding, ConflitoDeTecla)>,
    modificador: Option<String>,
}

/// Resultado de um quadro de captura.
#[derive(Clone, Debug, PartialEq)]
pub enum ResultadoCaptura {
    /// Nada aconteceu (ainda esperando).
    Nada,
    /// Ligação aplicada (mensagem para o jogador).
    Aplicada(String),
    /// Conflito avisado; a captura continua (mensagem).
    Conflito(String),
    /// Entrada recusada; a captura continua (mensagem).
    Recusada(String),
}

/// Controles do jogador.
#[derive(Debug)]
pub struct Controles {
    /// Mapa de ações efetivo.
    pub mapa: ActionMap,
    arquivo: Option<PathBuf>,
    captura: Option<Captura>,
    /// Dispositivo usado por último (decide o binding mostrado no HUD).
    pub dispositivo: Dispositivo,
    /// Quadro atual (a captura ignora a entrada do quadro em que começou).
    pub quadro: u64,
}

fn eh_modificador(t: &str) -> bool {
    matches!(
        t,
        "shift"
            | "shift_esq"
            | "shift_dir"
            | "ctrl"
            | "ctrl_esq"
            | "ctrl_dir"
            | "alt"
            | "alt_esq"
            | "alt_dir"
    )
}

/// Nome legível de uma tecla, botão ou eixo (como aparece nos menus).
pub fn nome_legivel(n: &str) -> String {
    let n = normalizar(n);
    let fixo = match n.as_str() {
        "espaco" => "Espaço",
        "enter" => "Enter",
        "esc" => "Esc",
        "tab" => "Tab",
        "retrocesso" => "Backspace",
        "shift" | "shift_esq" => "Shift",
        "shift_dir" => "Shift dir.",
        "ctrl" | "ctrl_esq" => "Ctrl",
        "ctrl_dir" => "Ctrl dir.",
        "alt" | "alt_esq" => "Alt",
        "alt_dir" => "AltGr",
        "seta_cima" => "Seta cima",
        "seta_baixo" => "Seta baixo",
        "seta_esquerda" => "Seta esq.",
        "seta_direita" => "Seta dir.",
        "esquerdo" => "Mouse esq.",
        "direito" => "Mouse dir.",
        "meio" => "Mouse meio",
        "x1" => "Mouse 4",
        "x2" => "Mouse 5",
        "sul" => "A",
        "leste" => "B",
        "oeste" => "X",
        "norte" => "Y",
        "lb" => "LB",
        "rb" => "RB",
        "lt" => "LT",
        "rt" => "RT",
        "l3" => "L3",
        "r3" => "R3",
        "start" => "Start",
        "select" => "Select",
        "guia" => "Guia",
        "dpad_cima" => "D-pad cima",
        "dpad_baixo" => "D-pad baixo",
        "dpad_esquerda" => "D-pad esq.",
        "dpad_direita" => "D-pad dir.",
        "lx" | "ly" => "Analógico esq.",
        "rx" | "ry" => "Analógico dir.",
        _ => "",
    };
    if !fixo.is_empty() {
        return fixo.to_string();
    }
    n.to_uppercase()
}

fn mods_texto(m: &[Modificador]) -> String {
    m.iter()
        .map(|x| match x {
            Modificador::Ctrl => "Ctrl+",
            Modificador::Shift => "Shift+",
            Modificador::Alt => "Alt+",
        })
        .collect()
}

/// Texto curto de uma ligação (`"E"`, `"Espaço"`, `"W/A/S/D"`, `"Ctrl+S"`, `"X"`).
pub fn texto_binding(b: &Binding) -> String {
    match b {
        Binding::Tecla { tecla, mods, .. } => {
            format!("{}{}", mods_texto(mods), nome_legivel(tecla))
        }
        Binding::BotaoMouse { botao, mods } => {
            format!("{}{}", mods_texto(mods), nome_legivel(botao))
        }
        Binding::EixoMouse { eixo, .. } => match eixo {
            game::input::EixoMouse::X => "Mouse (horizontal)".into(),
            game::input::EixoMouse::Y => "Mouse (vertical)".into(),
            game::input::EixoMouse::Roda => "Roda do mouse".into(),
        },
        Binding::Mouse2D { .. } => "Mouse".into(),
        Binding::BotaoControle { botao } => nome_legivel(botao),
        Binding::EixoControle { eixo, .. } => nome_legivel(eixo),
        Binding::Stick2D { x, .. } => nome_legivel(x),
        Binding::Composto1D { negativo, positivo } => {
            format!("{}/{}", nome_legivel(negativo), nome_legivel(positivo))
        }
        Binding::Composto2D {
            cima,
            baixo,
            esquerda,
            direita,
        } => {
            let curto = [cima, esquerda, baixo, direita]
                .iter()
                .all(|t| t.chars().count() == 1);
            if curto {
                format!(
                    "{}/{}/{}/{}",
                    cima.to_uppercase(),
                    esquerda.to_uppercase(),
                    baixo.to_uppercase(),
                    direita.to_uppercase()
                )
            } else if cima.starts_with("seta") {
                "Setas".into()
            } else {
                format!(
                    "{}/{}/{}/{}",
                    nome_legivel(cima),
                    nome_legivel(esquerda),
                    nome_legivel(baixo),
                    nome_legivel(direita)
                )
            }
        }
    }
}

/// A ligação é de controle (botão, eixo, alavanca).
pub fn eh_de_controle(b: &Binding) -> bool {
    matches!(
        b,
        Binding::BotaoControle { .. } | Binding::EixoControle { .. } | Binding::Stick2D { .. }
    )
}

/// Texto de uma ligação para os menus (`None` = direção de eixo desligada).
fn texto_visivel(b: &Binding) -> Option<String> {
    match b {
        Binding::Tecla { tecla, .. } if tecla.is_empty() => None,
        outro => Some(texto_binding(outro)),
    }
}

impl Controles {
    /// Lê as ações globais do projeto (`<raiz>/controles.ron` ou o conjunto padrão) e as
    /// escolhas do jogador (`<dados>/controles.ron`; sem `dados`, `%APPDATA%`). Devolve os avisos.
    pub fn carregar(raiz: &Path, dados_jogador: Option<&Path>) -> (Self, Vec<String>) {
        let mut avisos = Vec::new();
        let mut mapa = match ActionMap::load_project(raiz) {
            Ok(m) => m,
            Err(e) => {
                avisos.push(format!(
                    "controles do projeto: {e}; usando o conjunto padrão"
                ));
                let mut m = ActionMap::padrao();
                m.projeto = raiz
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "projeto".into());
                m
            }
        };
        let arquivo = match dados_jogador {
            Some(p) => Some(p.join(game::input::ARQUIVO_CONTROLES)),
            None => ActionMap::player_path(&mapa.projeto),
        };
        match &arquivo {
            Some(a) => match mapa.load_player(Some(a)) {
                Ok(v) => avisos.extend(v.into_iter().map(|x| format!("controles do jogador: {x}"))),
                Err(e) => avisos.push(format!("controles do jogador: {e}")),
            },
            None => {
                avisos.push("sem pasta do usuário: os controles remapeados não serão salvos".into())
            }
        }
        (
            Self {
                mapa,
                arquivo,
                captura: None,
                dispositivo: Dispositivo::Teclado,
                quadro: 0,
            },
            avisos,
        )
    }

    /// Arquivo das escolhas do jogador.
    pub fn arquivo(&self) -> Option<&Path> {
        self.arquivo.as_deref()
    }

    /// Grava as escolhas do jogador.
    pub fn salvar(&self) -> Result<PathBuf, String> {
        let a = self
            .arquivo
            .as_deref()
            .ok_or_else(|| "sem pasta do usuário para salvar os controles".to_string())?;
        self.mapa.save_player(Some(a)).map_err(|e| e.to_string())
    }

    /// Troca as ações extras da fase; devolve os avisos.
    pub fn definir_fase(&mut self, extras: &[ActionDef]) -> Vec<String> {
        self.mapa
            .set_phase_actions(extras)
            .into_iter()
            .map(|e| e.to_string())
            .collect()
    }

    /// Contexto de uma ação (`jogo`, `menu`...).
    pub fn contexto(&self, acao: &str) -> Option<String> {
        self.mapa.action(acao).map(|a| a.contexto)
    }

    /// A ação existe no mapa (ações de verdade; as partes de eixo não contam).
    pub fn existe(&self, acao: &str) -> bool {
        self.mapa.action(acao).is_some() && self.mapa.axis_part(acao).is_none()
    }

    /// Texto do binding para exibir no HUD: com controle, o primeiro de controle; senão, o
    /// primeiro de teclado e mouse (o do índice pedido se for o caso). Partes de eixo
    /// (`andar_frente`) mostram a tecla da direção.
    pub fn binding_para_mostrar(&self, acao: &str, indice: u32) -> Option<String> {
        let ligs = self.mapa.bindings(acao);
        if self.mapa.axis_part(acao).is_some() {
            return ligs.get(indice as usize).and_then(texto_visivel);
        }
        if ligs.is_empty() {
            return None;
        }
        if indice == 0 {
            let controle = self.dispositivo == Dispositivo::Controle;
            if let Some(b) = ligs.iter().find(|b| eh_de_controle(b) == controle) {
                return Some(texto_binding(b));
            }
        }
        ligs.get(indice as usize).map(texto_binding)
    }

    /// Começa a captura (quadro atual: a entrada que confirmou não conta).
    pub fn iniciar(&mut self, acao: &str, indice: u32, quadro: u64) {
        self.captura = Some(Captura {
            acao: acao.to_string(),
            indice,
            desde: quadro,
            pendente: None,
            modificador: None,
        });
    }

    /// Há captura em andamento.
    pub fn em_captura(&self) -> bool {
        self.captura.is_some()
    }

    /// Ligação a partir do que começou neste quadro (para o tipo da ação).
    fn ligacao_nova(
        &self,
        tipo: TipoAcao,
        c: &mut Captura,
        novas: &Novas,
        raw: &RawInput,
    ) -> Option<Result<Binding, String>> {
        let mods_atuais: Vec<Modificador> = [
            (Modificador::Ctrl, "ctrl"),
            (Modificador::Shift, "shift"),
            (Modificador::Alt, "alt"),
        ]
        .into_iter()
        .filter(|(_, n)| {
            raw.teclas
                .iter()
                .any(|t| t == n || t.starts_with(&format!("{n}_")))
        })
        .map(|(m, _)| m)
        .collect();
        // tecla comum (com os modificadores apertados)
        if let Some(t) = novas.teclas.iter().find(|t| !eh_modificador(t)) {
            c.modificador = None;
            return Some(if tipo == TipoAcao::Eixo2D {
                Err(format!(
                    "\"{}\" é um eixo: remapeie cada direção ({0}_frente, {0}_tras, {0}_esquerda, {0}_direita)",
                    c.acao
                ))
            } else {
                Ok(Binding::Tecla {
                    tecla: t.clone(),
                    mods: mods_atuais,
                    escala: 1.0,
                })
            });
        }
        // modificador sozinho: vale quando é solto sem outra tecla
        if let Some(t) = novas.teclas.iter().find(|t| eh_modificador(t)) {
            c.modificador = Some(t.clone());
        }
        if let Some(m) = c.modificador.clone()
            && novas.teclas_soltas.contains(&m)
        {
            c.modificador = None;
            return Some(if tipo == TipoAcao::Eixo2D {
                Err(format!("\"{}\" é um eixo: use uma alavanca", c.acao))
            } else {
                Ok(Binding::tecla(&m))
            });
        }
        if let Some(b) = novas.mouse.first() {
            return Some(if tipo == TipoAcao::Eixo2D {
                Err(format!(
                    "\"{}\" é um eixo: botão do mouse não serve",
                    c.acao
                ))
            } else {
                Ok(Binding::BotaoMouse {
                    botao: b.clone(),
                    mods: mods_atuais,
                })
            });
        }
        if let Some(b) = novas.botoes.first() {
            return Some(if tipo == TipoAcao::Eixo2D {
                Err(format!("\"{}\" é um eixo: use uma alavanca", c.acao))
            } else {
                Ok(Binding::botao(b))
            });
        }
        if let Some((e, _)) = novas.eixos.first() {
            let alavanca = |x: &str, y: &str| Binding::Stick2D {
                x: x.into(),
                y: y.into(),
                zona_morta: 0.15,
                escala: 1.0,
                inverter_y: false,
            };
            return Some(match (tipo, e.as_str()) {
                (TipoAcao::Eixo2D, "lx" | "ly") => Ok(alavanca("lx", "ly")),
                (TipoAcao::Eixo2D, "rx" | "ry") => Ok(alavanca("rx", "ry")),
                (TipoAcao::Eixo2D, _) => Err("gatilho não serve para um eixo 2D".into()),
                (_, e) => Ok(Binding::EixoControle {
                    eixo: e.to_string(),
                    escala: 1.0,
                    zona_morta: 0.15,
                    invertido: false,
                }),
            });
        }
        None
    }

    /// Um quadro da captura: lê a entrada nova e aplica (ou avisa o conflito).
    pub fn processar_captura(
        &mut self,
        quadro: u64,
        novas: &Novas,
        raw: &RawInput,
    ) -> ResultadoCaptura {
        let Some(mut c) = self.captura.take() else {
            return ResultadoCaptura::Nada;
        };
        if quadro <= c.desde {
            self.captura = Some(c);
            return ResultadoCaptura::Nada;
        }
        let parte = self.mapa.axis_part(&c.acao);
        let tipo = match self.mapa.action(&c.acao) {
            Some(a) => a.tipo,
            None => {
                return ResultadoCaptura::Recusada(format!("a ação \"{}\" não existe", c.acao));
            }
        };
        let Some(nova) = self.ligacao_nova(tipo, &mut c, novas, raw) else {
            self.captura = Some(c);
            return ResultadoCaptura::Nada;
        };
        let nova = match nova {
            Ok(b) => b,
            Err(m) => {
                self.captura = Some(c);
                return ResultadoCaptura::Recusada(m);
            }
        };
        // direção de eixo (parte do `Composto2D`): só tecla simples, trocada dentro do composto
        // pelo próprio mapa
        if parte.is_some() {
            let simples = matches!(&nova, Binding::Tecla { mods, .. } if mods.is_empty());
            if !simples {
                self.captura = Some(c);
                return ResultadoCaptura::Recusada(
                    "as direções do teclado aceitam só teclas, sem modificadores".into(),
                );
            }
        }
        let (alvo, indice) = (c.acao.clone(), c.indice as usize);
        let texto = texto_binding(&nova);
        // segunda vez com a mesma entrada em conflito = trocar
        let confirmar_troca = c.pendente.as_ref().is_some_and(|(b, _)| *b == nova);
        if confirmar_troca {
            return match self.mapa.remap_swap(&alvo, indice, nova.clone()) {
                Ok(perdeu) => {
                    let msg = match perdeu {
                        Some(o) => format!("{}: {texto} (\"{o}\" ficou sem essa entrada)", c.acao),
                        None => format!("{}: {texto}", c.acao),
                    };
                    ResultadoCaptura::Aplicada(msg)
                }
                Err(e) => ResultadoCaptura::Recusada(e.to_string()),
            };
        }
        match self.mapa.remap(&alvo, indice, nova.clone()) {
            Ok(()) => ResultadoCaptura::Aplicada(format!("{}: {texto}", c.acao)),
            Err(ErroControles::Conflito(cf)) => {
                let msg = format!(
                    "{texto} já está em \"{}\". Aperte de novo para trocar ou Esc para cancelar.",
                    cf.outra_acao
                );
                c.pendente = Some((nova, cf));
                self.captura = Some(c);
                ResultadoCaptura::Conflito(msg)
            }
            Err(e) => {
                self.captura = Some(c);
                ResultadoCaptura::Recusada(e.to_string())
            }
        }
    }

    /// Índice da ligação de `acao` que usa a entrada (texto do `EntradaFisica`).
    fn indice_da_entrada(&self, acao: &str, entrada: &str) -> u32 {
        self.mapa
            .bindings(acao)
            .iter()
            .position(|b| b.entradas().iter().any(|e| e.to_string() == entrada))
            .unwrap_or(0) as u32
    }

    fn entradas_do_binding(&self, acao: &str, indice: u32) -> Vec<EntradaFisica> {
        self.mapa
            .bindings(acao)
            .get(indice as usize)
            .map(Binding::entradas)
            .unwrap_or_default()
    }
}

impl ControlsBackend for Controles {
    fn acoes(&self) -> Vec<String> {
        // as ações e as partes de eixo (`andar_frente`...), que também se remapeiam
        self.mapa
            .actions()
            .into_iter()
            .map(|a| a.nome)
            .chain(self.mapa.axis_parts().iter().map(|p| p.nome()))
            .collect()
    }

    fn binding_texto(&self, acao: &str, indice: u32) -> Option<String> {
        self.mapa
            .bindings(acao)
            .get(indice as usize)
            .and_then(texto_visivel)
    }

    fn iniciar_captura(&mut self, acao: &str, indice: u32) {
        let q = self.quadro;
        self.iniciar(acao, indice, q);
    }

    fn capturando(&self) -> Option<(String, u32)> {
        self.captura.as_ref().map(|c| (c.acao.clone(), c.indice))
    }

    fn cancelar_captura(&mut self) {
        self.captura = None;
    }

    fn conflitos(&self, acao: &str, indice: u32) -> Vec<Conflito> {
        if let Some(c) = &self.captura
            && c.acao == acao
            && c.indice == indice
            && let Some((b, cf)) = &c.pendente
        {
            return vec![Conflito {
                acao: cf.outra_acao.clone(),
                indice: self.indice_da_entrada(&cf.outra_acao, &cf.entrada),
                binding: texto_binding(b),
            }];
        }
        let alvo = acao;
        let minhas: Vec<String> = self
            .entradas_do_binding(acao, indice)
            .iter()
            .map(|e| e.to_string())
            .collect();
        if minhas.is_empty() {
            return Vec::new();
        }
        self.mapa
            .conflicts()
            .into_iter()
            .filter(|c| (c.acao == alvo || c.outra_acao == alvo) && minhas.contains(&c.entrada))
            .map(|c| {
                let outra = if c.acao == alvo { c.outra_acao } else { c.acao };
                Conflito {
                    indice: self.indice_da_entrada(&outra, &c.entrada),
                    acao: outra,
                    binding: c.entrada,
                }
            })
            .collect()
    }

    fn restaurar_padrao(&mut self) {
        self.captura = None;
        self.mapa.reset(None);
    }
}
