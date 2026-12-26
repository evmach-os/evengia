//! Mapeamento de controles: ações nomeadas (`andar`, `pular`, `interagir`, `mirar`...) ligadas a
//! teclas, botões e eixos de teclado, mouse e controle, configuráveis pelo jogador e por fase.
//!
//! - **Ações** ([`ActionDef`]): nome, tipo ([`TipoAcao`]: botão, eixo 1D ou eixo 2D),
//!   descrição, contexto (`jogo`, `menu`...) e ligações ([`Binding`]).
//! - **Mapa** ([`ActionMap`]): ações globais do projeto (`<projeto>/controles.ron`, ou o
//!   [conjunto padrão](ActionMap::padrao)), extras da fase (seção de jogo da cena:
//!   `acoes_extras`, sem mexer nas globais) e as escolhas do jogador
//!   (`%APPDATA%/Evengia/<projeto>/controles.ron`, só as ligações trocadas).
//! - **Remapeamento** ([`ActionMap::remap`]): troca uma ligação e avisa na hora se a mesma
//!   entrada já está em outra ação do mesmo contexto ([`ConflitoDeTecla`]).
//! - **Partes de eixo** ([`ParteDeEixo`]): cada direção de um eixo 2D com ligação `Composto2D`
//!   é remapeável pelo nome `<acao>_frente`, `<acao>_tras`, `<acao>_esquerda` e
//!   `<acao>_direita` (no mapa padrão: `andar_frente`... — a tecla "cima" do WASD de `andar`).
//!   A parte não é uma ação a mais: não gera valores nem eventos (só `andar` gera); ler,
//!   remapear, trocar, desligar ou restaurar a parte mexe na tecla daquela direção dentro do
//!   `Composto2D` da ação (o arquivo do jogador guarda a ligação de `andar`). Uma ação de verdade
//!   com o mesmo nome tem precedência.
//! - **Estado** ([`InputState`]): entrada bruta independente de biblioteca ([`RawInput`]: teclas,
//!   botões e eixos por nome) → valores de ação por quadro → `world::InputEvent::Acao` para a
//!   entidade controlada. Agentes de IA e scripts mandam as mesmas ações nomeadas
//!   ([`ActionMap::acao_para`]).
//!
//! Nomes de entrada (sem acento, minúsculos; apelidos em inglês são aceitos):
//! teclas `a`..`z`, `0`..`9`, `f1`..`f12`, `espaco`, `enter`, `esc`, `tab`, `retrocesso`,
//! `shift`/`shift_esq`/`shift_dir`, `ctrl`/`ctrl_esq`/`ctrl_dir`, `alt`/`alt_esq`/`alt_dir`,
//! `seta_cima`, `seta_baixo`, `seta_esquerda`, `seta_direita`; mouse `esquerdo`, `direito`,
//! `meio`, `x1`, `x2`; controle (botões) `sul`, `leste`, `oeste`, `norte`, `lb`, `rb`, `lt`,
//! `rt`, `l3`, `r3`, `select`, `start`, `guia`, `dpad_cima`, `dpad_baixo`, `dpad_esquerda`,
//! `dpad_direita`; controle (eixos) `lx`, `ly`, `rx`, `ry`, `lt`, `rt`.

use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use world::{InputEvent, ValueMap};

/// Versão do formato dos arquivos de controles.
pub const CONTROLES_VERSAO: u32 = 1;

/// Nome do arquivo de controles (no projeto e na pasta do jogador).
pub const ARQUIVO_CONTROLES: &str = "controles.ron";

fn um() -> f32 {
    1.0
}

fn eh_um(x: &f32) -> bool {
    *x == 1.0
}

fn zona_padrao() -> f32 {
    0.15
}

fn eh_zona_padrao(x: &f32) -> bool {
    *x == 0.15
}

fn eh_falso(b: &bool) -> bool {
    !*b
}

fn contexto_jogo() -> String {
    "jogo".into()
}

fn eh_jogo(s: &String) -> bool {
    s == "jogo"
}

/// Tipo de ação.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoAcao {
    /// Botão (0 ou 1).
    Botao,
    /// Eixo de uma dimensão (-1..1).
    Eixo1D,
    /// Eixo de duas dimensões.
    Eixo2D,
}

/// Modificador de teclado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Modificador {
    /// Ctrl (qualquer lado).
    Ctrl,
    /// Shift (qualquer lado).
    Shift,
    /// Alt (qualquer lado).
    Alt,
}

/// Eixo do mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EixoMouse {
    /// Movimento horizontal no quadro.
    X,
    /// Movimento vertical no quadro.
    Y,
    /// Roda.
    Roda,
}

/// Ligação entre uma entrada física e uma ação.
///
/// ```ron
/// Tecla(tecla: "espaco")
/// Tecla(tecla: "s", mods: [Ctrl])
/// BotaoMouse(botao: "direito")
/// Mouse2D(escala: 0.1)
/// BotaoControle(botao: "sul")
/// EixoControle(eixo: "rt", zona_morta: 0.2)
/// Stick2D(x: "lx", y: "ly")
/// Composto2D(cima: "w", baixo: "s", esquerda: "a", direita: "d")
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Binding {
    /// Tecla (com modificadores exigidos).
    Tecla {
        /// Tecla.
        tecla: String,
        /// Modificadores exigidos.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mods: Vec<Modificador>,
        /// Valor quando pressionada (eixos: -1 ou 1).
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        escala: f32,
    },
    /// Botão do mouse.
    BotaoMouse {
        /// Botão.
        botao: String,
        /// Modificadores exigidos.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        mods: Vec<Modificador>,
    },
    /// Eixo do mouse (movimento no quadro × escala).
    EixoMouse {
        /// Eixo.
        eixo: EixoMouse,
        /// Escala.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        escala: f32,
    },
    /// Movimento do mouse como eixo 2D (olhar).
    Mouse2D {
        /// Escala.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        escala: f32,
        /// Inverte o vertical.
        #[serde(default, skip_serializing_if = "eh_falso")]
        inverter_y: bool,
    },
    /// Botão do controle.
    BotaoControle {
        /// Botão.
        botao: String,
    },
    /// Eixo do controle (gatilho ou um eixo de alavanca).
    EixoControle {
        /// Eixo.
        eixo: String,
        /// Escala.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        escala: f32,
        /// Zona morta, 0..1.
        #[serde(default = "zona_padrao", skip_serializing_if = "eh_zona_padrao")]
        zona_morta: f32,
        /// Inverte.
        #[serde(default, skip_serializing_if = "eh_falso")]
        invertido: bool,
    },
    /// Alavanca do controle como eixo 2D (zona morta radial).
    Stick2D {
        /// Eixo horizontal.
        x: String,
        /// Eixo vertical.
        y: String,
        /// Zona morta radial.
        #[serde(default = "zona_padrao", skip_serializing_if = "eh_zona_padrao")]
        zona_morta: f32,
        /// Escala.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        escala: f32,
        /// Inverte o vertical.
        #[serde(default, skip_serializing_if = "eh_falso")]
        inverter_y: bool,
    },
    /// Duas teclas como eixo 1D.
    Composto1D {
        /// Tecla do lado negativo.
        negativo: String,
        /// Tecla do lado positivo.
        positivo: String,
    },
    /// Quatro teclas como eixo 2D (WASD, setas).
    Composto2D {
        /// Para cima/frente.
        cima: String,
        /// Para baixo/trás.
        baixo: String,
        /// Esquerda.
        esquerda: String,
        /// Direita.
        direita: String,
    },
}

impl Binding {
    /// Tecla simples.
    pub fn tecla(t: &str) -> Self {
        Binding::Tecla {
            tecla: normalizar(t),
            mods: Vec::new(),
            escala: 1.0,
        }
    }

    /// Botão do controle.
    pub fn botao(b: &str) -> Self {
        Binding::BotaoControle {
            botao: normalizar(b),
        }
    }

    /// Botão do mouse.
    pub fn mouse(b: &str) -> Self {
        Binding::BotaoMouse {
            botao: normalizar(b),
            mods: Vec::new(),
        }
    }

    /// WASD (ou outras quatro teclas).
    pub fn composto(cima: &str, baixo: &str, esquerda: &str, direita: &str) -> Self {
        Binding::Composto2D {
            cima: normalizar(cima),
            baixo: normalizar(baixo),
            esquerda: normalizar(esquerda),
            direita: normalizar(direita),
        }
    }

    /// Serve para o tipo de ação.
    pub fn compativel(&self, tipo: TipoAcao) -> bool {
        match self {
            Binding::Tecla { .. }
            | Binding::BotaoMouse { .. }
            | Binding::BotaoControle { .. }
            | Binding::EixoControle { .. } => tipo != TipoAcao::Eixo2D,
            Binding::EixoMouse { .. } | Binding::Composto1D { .. } => tipo == TipoAcao::Eixo1D,
            Binding::Mouse2D { .. } | Binding::Stick2D { .. } | Binding::Composto2D { .. } => {
                tipo == TipoAcao::Eixo2D
            }
        }
    }

    /// Entradas físicas usadas (para conflitos).
    pub fn entradas(&self) -> Vec<EntradaFisica> {
        let mut mods_vazios = Vec::new();
        let tecla = |t: &str, mods: &mut Vec<Modificador>| {
            let mut m = std::mem::take(mods);
            m.sort();
            m.dedup();
            EntradaFisica::Tecla {
                tecla: normalizar(t),
                mods: m,
            }
        };
        match self {
            Binding::Tecla { tecla: t, mods, .. } => vec![tecla(t, &mut mods.clone())],
            Binding::BotaoMouse { botao, mods } => {
                let mut m = mods.clone();
                m.sort();
                m.dedup();
                vec![EntradaFisica::BotaoMouse {
                    botao: normalizar(botao),
                    mods: m,
                }]
            }
            Binding::EixoMouse { eixo, .. } => vec![EntradaFisica::EixoMouse(*eixo)],
            Binding::Mouse2D { .. } => vec![
                EntradaFisica::EixoMouse(EixoMouse::X),
                EntradaFisica::EixoMouse(EixoMouse::Y),
            ],
            Binding::BotaoControle { botao } => {
                vec![EntradaFisica::BotaoControle(normalizar(botao))]
            }
            Binding::EixoControle { eixo, .. } => {
                vec![EntradaFisica::EixoControle(normalizar(eixo))]
            }
            Binding::Stick2D { x, y, .. } => vec![
                EntradaFisica::EixoControle(normalizar(x)),
                EntradaFisica::EixoControle(normalizar(y)),
            ],
            Binding::Composto1D { negativo, positivo } => vec![
                tecla(negativo, &mut mods_vazios),
                tecla(positivo, &mut mods_vazios),
            ],
            Binding::Composto2D {
                cima,
                baixo,
                esquerda,
                direita,
            } => [cima, baixo, esquerda, direita]
                .into_iter()
                .filter(|t| !t.is_empty())
                .map(|t| tecla(t, &mut mods_vazios))
                .collect(),
        }
    }

    /// Tecla de uma direção de um `Composto2D` (`None` em outras ligações; vazia = desligada).
    pub fn componente(&self, d: DirecaoEixo) -> Option<&str> {
        match self {
            Binding::Composto2D {
                cima,
                baixo,
                esquerda,
                direita,
            } => Some(match d {
                DirecaoEixo::Frente => cima,
                DirecaoEixo::Tras => baixo,
                DirecaoEixo::Esquerda => esquerda,
                DirecaoEixo::Direita => direita,
            }),
            _ => None,
        }
    }

    /// O mesmo `Composto2D` com outra tecla numa direção (vazia = desligada); `None` em outras
    /// ligações.
    pub fn com_componente(&self, d: DirecaoEixo, tecla: &str) -> Option<Binding> {
        let mut b = self.clone();
        if let Binding::Composto2D {
            cima,
            baixo,
            esquerda,
            direita,
        } = &mut b
        {
            let alvo = match d {
                DirecaoEixo::Frente => cima,
                DirecaoEixo::Tras => baixo,
                DirecaoEixo::Esquerda => esquerda,
                DirecaoEixo::Direita => direita,
            };
            *alvo = if tecla.is_empty() {
                String::new()
            } else {
                normalizar(tecla)
            };
            Some(b)
        } else {
            None
        }
    }

    /// Valor (eixo 1D ou botão) com a entrada do quadro.
    fn valor(&self, raw: &RawInput) -> f32 {
        match self {
            Binding::Tecla {
                tecla,
                mods,
                escala,
            } => {
                if raw.tecla(tecla) && mods.iter().all(|m| raw.modificador(*m)) {
                    *escala
                } else {
                    0.0
                }
            }
            Binding::BotaoMouse { botao, mods } => {
                if raw.botao_mouse(botao) && mods.iter().all(|m| raw.modificador(*m)) {
                    1.0
                } else {
                    0.0
                }
            }
            Binding::EixoMouse { eixo, escala } => {
                (match eixo {
                    EixoMouse::X => raw.mouse_delta.x,
                    EixoMouse::Y => raw.mouse_delta.y,
                    EixoMouse::Roda => raw.roda,
                }) * escala
            }
            Binding::BotaoControle { botao } => {
                if raw.botao_controle(botao) {
                    1.0
                } else {
                    0.0
                }
            }
            Binding::EixoControle {
                eixo,
                escala,
                zona_morta,
                invertido,
            } => {
                let v = zona_morta_1d(raw.eixo_controle(eixo), *zona_morta) * escala;
                if *invertido { -v } else { v }
            }
            Binding::Composto1D { negativo, positivo } => {
                f32::from(u8::from(raw.tecla(positivo))) - f32::from(u8::from(raw.tecla(negativo)))
            }
            Binding::Mouse2D { .. } | Binding::Stick2D { .. } | Binding::Composto2D { .. } => {
                self.eixo2d(raw).length()
            }
        }
    }

    /// Valor 2D.
    fn eixo2d(&self, raw: &RawInput) -> Vec2 {
        match self {
            Binding::Mouse2D { escala, inverter_y } => {
                let mut v = raw.mouse_delta * *escala;
                if *inverter_y {
                    v.y = -v.y;
                }
                v
            }
            Binding::Stick2D {
                x,
                y,
                zona_morta,
                escala,
                inverter_y,
            } => {
                let mut v = Vec2::new(raw.eixo_controle(x), raw.eixo_controle(y));
                if *inverter_y {
                    v.y = -v.y;
                }
                let l = v.length();
                if l <= *zona_morta {
                    return Vec2::ZERO;
                }
                let l2 = ((l - zona_morta) / (1.0 - zona_morta).max(1e-6)).min(1.0);
                v / l * l2 * *escala
            }
            Binding::Composto2D {
                cima,
                baixo,
                esquerda,
                direita,
            } => {
                let b = |t: &str| f32::from(u8::from(raw.tecla(t)));
                let v = Vec2::new(b(direita) - b(esquerda), b(cima) - b(baixo));
                if v.length_squared() > 1.0 {
                    v.normalize()
                } else {
                    v
                }
            }
            outro => Vec2::new(outro.valor(raw), 0.0),
        }
    }

    /// Descrição legível ("W/A/S/D", "Ctrl+S", "Controle: sul").
    pub fn descricao(&self) -> String {
        self.entradas()
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

/// Direção de um eixo 2D composto (`Composto2D`): a parte remapeável da ação.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DirecaoEixo {
    /// Para frente/cima (`cima` do `Composto2D`).
    Frente,
    /// Para trás/baixo (`baixo`).
    Tras,
    /// Para a esquerda.
    Esquerda,
    /// Para a direita.
    Direita,
}

impl DirecaoEixo {
    /// As quatro direções, na ordem de exibição.
    pub const TODAS: [DirecaoEixo; 4] = [
        DirecaoEixo::Frente,
        DirecaoEixo::Tras,
        DirecaoEixo::Esquerda,
        DirecaoEixo::Direita,
    ];

    /// Sufixo do nome da parte (`frente`, `tras`, `esquerda`, `direita`).
    pub fn sufixo(self) -> &'static str {
        match self {
            DirecaoEixo::Frente => "frente",
            DirecaoEixo::Tras => "tras",
            DirecaoEixo::Esquerda => "esquerda",
            DirecaoEixo::Direita => "direita",
        }
    }

    /// Texto para exibir (`para frente`...).
    pub fn rotulo(self) -> &'static str {
        match self {
            DirecaoEixo::Frente => "para frente",
            DirecaoEixo::Tras => "para trás",
            DirecaoEixo::Esquerda => "para a esquerda",
            DirecaoEixo::Direita => "para a direita",
        }
    }

    /// Direção pelo sufixo (aceita também `cima` e `baixo`).
    pub fn do_sufixo(s: &str) -> Option<Self> {
        match s {
            "frente" | "cima" => Some(DirecaoEixo::Frente),
            "tras" | "baixo" => Some(DirecaoEixo::Tras),
            "esquerda" => Some(DirecaoEixo::Esquerda),
            "direita" => Some(DirecaoEixo::Direita),
            _ => None,
        }
    }
}

/// Parte remapeável de um eixo 2D composto: `andar_frente` = a tecla "cima" do `Composto2D` de
/// `andar` (ver o módulo).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ParteDeEixo {
    /// Ação do eixo (`andar`).
    pub acao: String,
    /// Direção.
    pub direcao: DirecaoEixo,
}

impl ParteDeEixo {
    /// Nome da parte (`andar_frente`).
    pub fn nome(&self) -> String {
        format!("{}_{}", self.acao, self.direcao.sufixo())
    }
}

fn zona_morta_1d(v: f32, zona: f32) -> f32 {
    let a = v.abs();
    if a <= zona {
        0.0
    } else {
        v.signum() * ((a - zona) / (1.0 - zona).max(1e-6)).min(1.0)
    }
}

/// Entrada física (o que conflita).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EntradaFisica {
    /// Tecla com modificadores.
    Tecla {
        /// Tecla.
        tecla: String,
        /// Modificadores.
        mods: Vec<Modificador>,
    },
    /// Botão do mouse com modificadores.
    BotaoMouse {
        /// Botão.
        botao: String,
        /// Modificadores.
        mods: Vec<Modificador>,
    },
    /// Eixo do mouse.
    EixoMouse(EixoMouse),
    /// Botão do controle.
    BotaoControle(String),
    /// Eixo do controle.
    EixoControle(String),
}

impl fmt::Display for EntradaFisica {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mods = |m: &[Modificador]| -> String {
            m.iter()
                .map(|x| match x {
                    Modificador::Ctrl => "Ctrl+",
                    Modificador::Shift => "Shift+",
                    Modificador::Alt => "Alt+",
                })
                .collect()
        };
        match self {
            EntradaFisica::Tecla { tecla, mods: m } => {
                write!(f, "tecla {}{}", mods(m), tecla.to_uppercase())
            }
            EntradaFisica::BotaoMouse { botao, mods: m } => {
                write!(f, "{}mouse {botao}", mods(m))
            }
            EntradaFisica::EixoMouse(e) => write!(
                f,
                "mouse {}",
                match e {
                    EixoMouse::X => "horizontal",
                    EixoMouse::Y => "vertical",
                    EixoMouse::Roda => "roda",
                }
            ),
            EntradaFisica::BotaoControle(b) => write!(f, "controle {b}"),
            EntradaFisica::EixoControle(e) => write!(f, "controle eixo {e}"),
        }
    }
}

/// Definição de ação nomeada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionDef {
    /// Nome estável (`andar`, `pular`...).
    pub nome: String,
    /// Tipo.
    pub tipo: TipoAcao,
    /// Descrição (menu de opções).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub descricao: String,
    /// Contexto (conflitos só valem dentro do mesmo contexto): `jogo`, `menu`...
    #[serde(default = "contexto_jogo", skip_serializing_if = "eh_jogo")]
    pub contexto: String,
    /// Ligações.
    #[serde(default)]
    pub ligacoes: Vec<Binding>,
}

impl ActionDef {
    /// Ação nova no contexto `jogo`.
    pub fn new(nome: &str, tipo: TipoAcao, descricao: &str, ligacoes: Vec<Binding>) -> Self {
        Self {
            nome: nome.to_string(),
            tipo,
            descricao: descricao.to_string(),
            contexto: contexto_jogo(),
            ligacoes,
        }
    }

    /// No contexto dado.
    pub fn no_contexto(mut self, contexto: &str) -> Self {
        self.contexto = contexto.to_string();
        self
    }
}

/// Conflito de entrada: a mesma entrada em duas ações do mesmo contexto.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "{entrada} já está em '{outra_acao}' (contexto '{contexto}'); não dá para usar em '{acao}'"
)]
pub struct ConflitoDeTecla {
    /// Ação sendo remapeada.
    pub acao: String,
    /// Ação que já usa a entrada.
    pub outra_acao: String,
    /// Contexto.
    pub contexto: String,
    /// Entrada (legível).
    pub entrada: String,
}

/// Erro de controles.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ErroControles {
    /// Conflito de entrada no remapeamento.
    #[error("conflito: {0}")]
    Conflito(#[from] ConflitoDeTecla),
    /// Ação desconhecida.
    #[error("ação '{0}' não existe")]
    AcaoDesconhecida(String),
    /// Índice de ligação inválido.
    #[error("a ação '{acao}' tem {total} ligação(ões); índice {indice} inválido")]
    IndiceInvalido {
        /// Ação.
        acao: String,
        /// Índice pedido.
        indice: usize,
        /// Quantas há.
        total: usize,
    },
    /// Ligação não serve para o tipo da ação.
    #[error("a ligação {ligacao} não serve para a ação '{acao}' ({tipo:?})")]
    TipoIncompativel {
        /// Ação.
        acao: String,
        /// Tipo da ação.
        tipo: TipoAcao,
        /// Ligação.
        ligacao: String,
    },
    /// Ação extra da fase com o nome de uma global.
    #[error("a fase declara a ação '{0}', que já é global (as globais não mudam por fase)")]
    NomeGlobal(String),
    /// Erro de arquivo.
    #[error("{caminho}: {mensagem}")]
    Arquivo {
        /// Caminho.
        caminho: String,
        /// Mensagem.
        mensagem: String,
    },
    /// Versão do arquivo desconhecida.
    #[error(
        "{caminho}: versão {versao} do arquivo de controles não suportada (máximo {max})",
        max = CONTROLES_VERSAO
    )]
    Versao {
        /// Caminho.
        caminho: String,
        /// Versão.
        versao: u32,
    },
    /// Não há pasta de configuração do usuário.
    #[error("pasta de configuração do usuário (%APPDATA%) não encontrada")]
    SemPastaDoUsuario,
}

/// Arquivo de controles do projeto (`<projeto>/controles.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArquivoControles {
    /// Versão do formato.
    #[serde(default)]
    pub version: u32,
    /// Ações globais.
    pub acoes: Vec<ActionDef>,
}

/// Escolhas do jogador (`%APPDATA%/Evengia/<projeto>/controles.ron`): só as ações remapeadas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArquivoJogador {
    /// Versão do formato.
    #[serde(default)]
    pub version: u32,
    /// Projeto.
    #[serde(default)]
    pub projeto: String,
    /// Ligações por ação.
    #[serde(default)]
    pub ligacoes: BTreeMap<String, Vec<Binding>>,
}

/// Migra o arquivo do projeto para a versão atual (versão ausente = 1).
pub fn migrar_controles(
    mut a: ArquivoControles,
    caminho: &str,
) -> Result<ArquivoControles, ErroControles> {
    if a.version > CONTROLES_VERSAO {
        return Err(ErroControles::Versao {
            caminho: caminho.to_string(),
            versao: a.version,
        });
    }
    a.version = CONTROLES_VERSAO;
    Ok(a)
}

/// Migra o arquivo do jogador para a versão atual.
pub fn migrar_jogador(
    mut a: ArquivoJogador,
    caminho: &str,
) -> Result<ArquivoJogador, ErroControles> {
    if a.version > CONTROLES_VERSAO {
        return Err(ErroControles::Versao {
            caminho: caminho.to_string(),
            versao: a.version,
        });
    }
    a.version = CONTROLES_VERSAO;
    Ok(a)
}

/// Nome canônico de entrada: minúsculo, sem acento, `_` no lugar de espaço e hífen, apelidos
/// em inglês traduzidos.
pub fn normalizar(nome: &str) -> String {
    let base: String = nome
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' | 'ü' => 'u',
            'ç' => 'c',
            ' ' | '-' => '_',
            outro => outro,
        })
        .collect();
    let apelido = match base.as_str() {
        "space" | "spacebar" => "espaco",
        "return" | "enter_key" => "enter",
        "escape" => "esc",
        "backspace" => "retrocesso",
        "lshift" | "left_shift" | "shiftleft" | "shift_left" => "shift_esq",
        "rshift" | "right_shift" | "shiftright" | "shift_right" => "shift_dir",
        "lctrl" | "left_ctrl" | "controlleft" | "ctrl_left" | "left_control" => "ctrl_esq",
        "rctrl" | "right_ctrl" | "controlright" | "ctrl_right" | "right_control" => "ctrl_dir",
        "control" => "ctrl",
        "lalt" | "left_alt" | "altleft" => "alt_esq",
        "ralt" | "right_alt" | "altright" | "altgr" => "alt_dir",
        "up" | "arrowup" | "arrow_up" => "seta_cima",
        "down" | "arrowdown" | "arrow_down" => "seta_baixo",
        "left" | "arrowleft" | "arrow_left" => "seta_esquerda",
        "right" | "arrowright" | "arrow_right" => "seta_direita",
        "mouse_left" | "lmb" => "esquerdo",
        "mouse_right" | "rmb" => "direito",
        "middle" | "mouse_middle" | "mmb" => "meio",
        "south" | "cross" => "sul",
        "east" | "circle" => "leste",
        "west" | "square" => "oeste",
        "north" | "triangle" => "norte",
        "back" | "share" => "select",
        "options" | "menu" => "start",
        "guide" | "home_button" => "guia",
        "leftstick" | "left_stick" => "l3",
        "rightstick" | "right_stick" => "r3",
        "dpad_up" => "dpad_cima",
        "dpad_down" => "dpad_baixo",
        "dpad_left" => "dpad_esquerda",
        "dpad_right" => "dpad_direita",
        "leftx" | "left_x" => "lx",
        "lefty" | "left_y" => "ly",
        "rightx" | "right_x" => "rx",
        "righty" | "right_y" => "ry",
        "lefttrigger" | "left_trigger" | "l2" => "lt",
        "righttrigger" | "right_trigger" | "r2" => "rt",
        "leftbumper" | "left_bumper" | "l1" => "lb",
        "rightbumper" | "right_bumper" | "r1" => "rb",
        _ => return base,
    };
    apelido.to_string()
}

/// Entrada bruta de um quadro, por nome (independente de biblioteca de janela/controle).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawInput {
    /// Teclas pressionadas.
    pub teclas: BTreeSet<String>,
    /// Botões do mouse pressionados.
    pub mouse_botoes: BTreeSet<String>,
    /// Movimento do mouse no quadro (pixels × sensibilidade; +y = para cima).
    pub mouse_delta: Vec2,
    /// Roda no quadro.
    pub roda: f32,
    /// Botões do controle pressionados.
    pub controle_botoes: BTreeSet<String>,
    /// Eixos do controle (-1..1; gatilhos 0..1).
    pub controle_eixos: BTreeMap<String, f32>,
}

impl RawInput {
    /// Vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// Com teclas pressionadas.
    pub fn com_teclas(mut self, teclas: &[&str]) -> Self {
        self.teclas.extend(teclas.iter().map(|t| normalizar(t)));
        self
    }

    /// Pressiona uma tecla.
    pub fn pressionar(&mut self, tecla: &str) {
        self.teclas.insert(normalizar(tecla));
    }

    /// Solta uma tecla.
    pub fn soltar(&mut self, tecla: &str) {
        self.teclas.remove(&normalizar(tecla));
    }

    /// Define um eixo do controle.
    pub fn eixo(&mut self, eixo: &str, v: f32) {
        self.controle_eixos
            .insert(normalizar(eixo), v.clamp(-1.0, 1.0));
    }

    fn tecla(&self, t: &str) -> bool {
        let n = normalizar(t);
        match n.as_str() {
            "shift" | "ctrl" | "alt" => {
                self.teclas.contains(&n)
                    || self.teclas.contains(&format!("{n}_esq"))
                    || self.teclas.contains(&format!("{n}_dir"))
            }
            _ => self.teclas.contains(&n) || self.teclas.iter().any(|x| normalizar(x) == n),
        }
    }

    fn modificador(&self, m: Modificador) -> bool {
        self.tecla(match m {
            Modificador::Ctrl => "ctrl",
            Modificador::Shift => "shift",
            Modificador::Alt => "alt",
        })
    }

    fn botao_mouse(&self, b: &str) -> bool {
        let n = normalizar(b);
        self.mouse_botoes.iter().any(|x| normalizar(x) == n)
    }

    fn botao_controle(&self, b: &str) -> bool {
        let n = normalizar(b);
        self.controle_botoes.iter().any(|x| normalizar(x) == n)
            || (matches!(n.as_str(), "lt" | "rt") && self.eixo_controle(&n) > 0.5)
    }

    fn eixo_controle(&self, e: &str) -> f32 {
        let n = normalizar(e);
        self.controle_eixos
            .iter()
            .find(|(k, _)| normalizar(k) == n)
            .map_or(0.0, |(_, v)| *v)
    }
}

/// Mapa de ações: globais + extras da fase + escolhas do jogador.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionMap {
    /// Nome do projeto (pasta das escolhas do jogador).
    pub projeto: String,
    globais: Vec<ActionDef>,
    fase: Vec<ActionDef>,
    jogador: BTreeMap<String, Vec<Binding>>,
}

fn acao(nome: &str, tipo: TipoAcao, desc: &str, ligacoes: Vec<Binding>) -> ActionDef {
    ActionDef::new(nome, tipo, desc, ligacoes)
}

impl ActionMap {
    /// Conjunto padrão da engine (teclado + mouse e controle para as mesmas ações). O eixo
    /// `andar` (WASD + alavanca esquerda) tem as partes remapeáveis `andar_frente`,
    /// `andar_tras`, `andar_esquerda` e `andar_direita` (ver [`ParteDeEixo`]).
    pub fn padrao() -> Self {
        use TipoAcao::*;
        let eixo_gatilho = |e: &str| Binding::EixoControle {
            eixo: e.into(),
            escala: 1.0,
            zona_morta: 0.15,
            invertido: false,
        };
        let globais = vec![
            acao(
                "andar",
                Eixo2D,
                "Andar (frente/trás, lados)",
                vec![
                    Binding::composto("w", "s", "a", "d"),
                    Binding::Stick2D {
                        x: "lx".into(),
                        y: "ly".into(),
                        zona_morta: 0.15,
                        escala: 1.0,
                        inverter_y: false,
                    },
                ],
            ),
            acao(
                "olhar",
                Eixo2D,
                "Olhar em volta",
                vec![
                    Binding::Mouse2D {
                        escala: 0.1,
                        inverter_y: false,
                    },
                    Binding::Stick2D {
                        x: "rx".into(),
                        y: "ry".into(),
                        zona_morta: 0.15,
                        escala: 1.0,
                        inverter_y: false,
                    },
                ],
            ),
            acao(
                "pular",
                Botao,
                "Pular",
                vec![Binding::tecla("espaco"), Binding::botao("sul")],
            ),
            acao(
                "interagir",
                Botao,
                "Interagir (pegar, falar, usar)",
                vec![Binding::tecla("e"), Binding::botao("oeste")],
            ),
            acao(
                "mirar",
                Botao,
                "Mirar",
                vec![Binding::mouse("direito"), eixo_gatilho("lt")],
            ),
            acao(
                "atacar",
                Botao,
                "Atacar",
                vec![Binding::mouse("esquerdo"), eixo_gatilho("rt")],
            ),
            acao(
                "correr",
                Botao,
                "Correr",
                vec![Binding::tecla("shift_esq"), Binding::botao("l3")],
            ),
            acao(
                "agachar",
                Botao,
                "Agachar",
                vec![Binding::tecla("ctrl_esq"), Binding::botao("leste")],
            ),
            acao(
                "pausa",
                Botao,
                "Pausar o jogo",
                vec![Binding::tecla("esc"), Binding::botao("start")],
            ),
            acao(
                "inventario",
                Botao,
                "Abrir o inventário",
                vec![Binding::tecla("i"), Binding::botao("select")],
            ),
            acao(
                "confirmar",
                Botao,
                "Confirmar (menus)",
                vec![
                    Binding::tecla("enter"),
                    Binding::tecla("espaco"),
                    Binding::botao("sul"),
                ],
            )
            .no_contexto("menu"),
            acao(
                "voltar",
                Botao,
                "Voltar (menus)",
                vec![
                    Binding::tecla("esc"),
                    Binding::tecla("retrocesso"),
                    Binding::botao("leste"),
                ],
            )
            .no_contexto("menu"),
            acao(
                "navegar_cima",
                Botao,
                "Navegar para cima (menus)",
                vec![Binding::tecla("seta_cima"), Binding::botao("dpad_cima")],
            )
            .no_contexto("menu"),
            acao(
                "navegar_baixo",
                Botao,
                "Navegar para baixo (menus)",
                vec![Binding::tecla("seta_baixo"), Binding::botao("dpad_baixo")],
            )
            .no_contexto("menu"),
            acao(
                "navegar_esquerda",
                Botao,
                "Navegar para a esquerda (menus)",
                vec![
                    Binding::tecla("seta_esquerda"),
                    Binding::botao("dpad_esquerda"),
                ],
            )
            .no_contexto("menu"),
            acao(
                "navegar_direita",
                Botao,
                "Navegar para a direita (menus)",
                vec![
                    Binding::tecla("seta_direita"),
                    Binding::botao("dpad_direita"),
                ],
            )
            .no_contexto("menu"),
        ];
        Self {
            projeto: String::new(),
            globais,
            fase: Vec::new(),
            jogador: BTreeMap::new(),
        }
    }

    /// Mapa a partir de ações globais.
    pub fn from_actions(projeto: &str, acoes: Vec<ActionDef>) -> Self {
        Self {
            projeto: projeto.to_string(),
            globais: acoes,
            fase: Vec::new(),
            jogador: BTreeMap::new(),
        }
    }

    /// Lê o texto de `controles.ron` do projeto.
    pub fn from_ron_str(projeto: &str, texto: &str, arquivo: &str) -> Result<Self, ErroControles> {
        let a: ArquivoControles =
            world::format::ron_options()
                .from_str(texto)
                .map_err(|e| ErroControles::Arquivo {
                    caminho: arquivo.to_string(),
                    mensagem: format!("RON inválido: {e}"),
                })?;
        let a = migrar_controles(a, arquivo)?;
        Ok(Self::from_actions(projeto, a.acoes))
    }

    /// Ações globais do projeto (`<raiz>/controles.ron`); sem o arquivo, o conjunto padrão.
    /// O nome do projeto é o da pasta.
    pub fn load_project(raiz: &Path) -> Result<Self, ErroControles> {
        let projeto = raiz
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "projeto".into());
        let caminho = raiz.join(ARQUIVO_CONTROLES);
        if !caminho.exists() {
            let mut m = Self::padrao();
            m.projeto = projeto;
            return Ok(m);
        }
        let texto = std::fs::read_to_string(&caminho).map_err(|e| ErroControles::Arquivo {
            caminho: caminho.display().to_string(),
            mensagem: e.to_string(),
        })?;
        Self::from_ron_str(&projeto, &texto, &caminho.display().to_string())
    }

    /// Texto RON das ações globais (para `controles.ron` do projeto).
    pub fn to_project_ron(&self) -> Result<String, ErroControles> {
        world::format::to_ron_pretty(&ArquivoControles {
            version: CONTROLES_VERSAO,
            acoes: self.globais.clone(),
        })
        .map_err(|e| ErroControles::Arquivo {
            caminho: ARQUIVO_CONTROLES.into(),
            mensagem: e.to_string(),
        })
    }

    /// Grava as ações globais em `<raiz>/controles.ron`.
    pub fn save_project(&self, raiz: &Path) -> Result<PathBuf, ErroControles> {
        let caminho = raiz.join(ARQUIVO_CONTROLES);
        let texto = self.to_project_ron()?;
        world::format::write_text(&caminho, &texto).map_err(|e| ErroControles::Arquivo {
            caminho: caminho.display().to_string(),
            mensagem: e.to_string(),
        })?;
        Ok(caminho)
    }

    /// Caminho padrão das escolhas do jogador: `%APPDATA%/Evengia/<projeto>/controles.ron` (ver [`pastas`]).
    pub fn player_path(projeto: &str) -> Option<PathBuf> {
        let nome: String = projeto
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let nome = if nome.trim().is_empty() || nome.starts_with('.') {
            "projeto".to_string()
        } else {
            nome
        };
        pastas::dados().map(|d| d.join(nome).join(ARQUIVO_CONTROLES))
    }

    /// Grava as escolhas do jogador (no caminho dado ou no padrão) e devolve o caminho.
    pub fn save_player(&self, caminho: Option<&Path>) -> Result<PathBuf, ErroControles> {
        let caminho = match caminho {
            Some(c) => c.to_path_buf(),
            None => Self::player_path(&self.projeto).ok_or(ErroControles::SemPastaDoUsuario)?,
        };
        let a = ArquivoJogador {
            version: CONTROLES_VERSAO,
            projeto: self.projeto.clone(),
            ligacoes: self.jogador.clone(),
        };
        let texto = world::format::to_ron_pretty(&a).map_err(|e| ErroControles::Arquivo {
            caminho: caminho.display().to_string(),
            mensagem: e.to_string(),
        })?;
        world::format::write_text(&caminho, &texto).map_err(|e| ErroControles::Arquivo {
            caminho: caminho.display().to_string(),
            mensagem: e.to_string(),
        })?;
        Ok(caminho)
    }

    /// Lê as escolhas do jogador (sem arquivo: nada muda). Ligações de ações que não existem
    /// mais ou de tipo errado são ignoradas e devolvidas como avisos.
    pub fn load_player(&mut self, caminho: Option<&Path>) -> Result<Vec<String>, ErroControles> {
        let caminho = match caminho {
            Some(c) => c.to_path_buf(),
            None => Self::player_path(&self.projeto).ok_or(ErroControles::SemPastaDoUsuario)?,
        };
        if !caminho.exists() {
            return Ok(Vec::new());
        }
        let nome = caminho.display().to_string();
        let texto = std::fs::read_to_string(&caminho).map_err(|e| ErroControles::Arquivo {
            caminho: nome.clone(),
            mensagem: e.to_string(),
        })?;
        let a: ArquivoJogador =
            world::format::ron_options()
                .from_str(&texto)
                .map_err(|e| ErroControles::Arquivo {
                    caminho: nome.clone(),
                    mensagem: format!("RON inválido: {e}"),
                })?;
        let a = migrar_jogador(a, &nome)?;
        let mut avisos = Vec::new();
        for (acao, ligs) in a.ligacoes {
            match self.definicao(&acao) {
                None => avisos.push(format!("ação '{acao}' não existe mais; escolha ignorada")),
                Some(d) => {
                    let (boas, ruins): (Vec<_>, Vec<_>) =
                        ligs.into_iter().partition(|b| b.compativel(d.tipo));
                    for r in ruins {
                        avisos.push(format!(
                            "ligação {} não serve para '{acao}'; ignorada",
                            r.descricao()
                        ));
                    }
                    self.jogador.insert(acao, boas);
                }
            }
        }
        for c in self.conflicts() {
            avisos.push(c.to_string());
        }
        Ok(avisos)
    }

    /// Define as ações extras da fase (substitui as da fase anterior). Nomes que já são globais
    /// são recusados; conflitos com as globais viram avisos.
    pub fn set_phase_actions(&mut self, extras: &[ActionDef]) -> Vec<ErroControles> {
        let mut avisos = Vec::new();
        self.fase.clear();
        for a in extras {
            if self.globais.iter().any(|g| g.nome == a.nome) {
                avisos.push(ErroControles::NomeGlobal(a.nome.clone()));
                continue;
            }
            if self.fase.iter().any(|f| f.nome == a.nome) {
                continue;
            }
            self.fase.push(a.clone());
        }
        let nomes: BTreeSet<String> = self.fase.iter().map(|a| a.nome.clone()).collect();
        for c in self.conflicts() {
            if nomes.contains(&c.acao) || nomes.contains(&c.outra_acao) {
                avisos.push(ErroControles::Conflito(c));
            }
        }
        avisos
    }

    /// Tira as ações da fase.
    pub fn clear_phase_actions(&mut self) {
        self.fase.clear();
    }

    /// Ações extras da fase.
    pub fn phase_actions(&self) -> &[ActionDef] {
        &self.fase
    }

    /// Ações globais (sem as escolhas do jogador).
    pub fn global_actions(&self) -> &[ActionDef] {
        &self.globais
    }

    fn definicao(&self, nome: &str) -> Option<&ActionDef> {
        self.globais
            .iter()
            .chain(self.fase.iter())
            .find(|a| a.nome == nome)
    }

    /// Ação efetiva (com as ligações do jogador). Para uma [parte de eixo](ParteDeEixo)
    /// (`andar_frente`), uma ação de botão só para leitura: a tecla da direção em cada
    /// `Composto2D` da ação, no contexto dela (não entra em [`ActionMap::actions`]).
    pub fn action(&self, nome: &str) -> Option<ActionDef> {
        if let Some(d) = self.definicao(nome) {
            let mut a = d.clone();
            if let Some(l) = self.jogador.get(nome) {
                a.ligacoes = l.clone();
            }
            return Some(a);
        }
        let parte = self.axis_part(nome)?;
        let base = self.action(&parte.acao)?;
        Some(ActionDef {
            nome: nome.to_string(),
            tipo: TipoAcao::Botao,
            descricao: format!("{} ({})", base.descricao, parte.direcao.rotulo()),
            contexto: base.contexto,
            ligacoes: self
                .compostos(&parte.acao)
                .into_iter()
                .map(|(_, b)| Binding::Tecla {
                    tecla: b.componente(parte.direcao).unwrap_or_default().to_string(),
                    mods: Vec::new(),
                    escala: 1.0,
                })
                .collect(),
        })
    }

    /// Parte de eixo por trás do nome (`andar_frente` → `andar`, frente): quando o mapa não tem
    /// uma ação com esse nome e a ação base é um eixo 2D com uma ligação `Composto2D`.
    pub fn axis_part(&self, nome: &str) -> Option<ParteDeEixo> {
        if self.definicao(nome).is_some() {
            return None;
        }
        let (base, suf) = nome.rsplit_once('_')?;
        let direcao = DirecaoEixo::do_sufixo(suf)?;
        let a = self.action(base)?;
        (a.tipo == TipoAcao::Eixo2D
            && a.ligacoes
                .iter()
                .any(|b| matches!(b, Binding::Composto2D { .. })))
        .then(|| ParteDeEixo {
            acao: base.to_string(),
            direcao,
        })
    }

    /// Partes de eixo do mapa: as quatro direções de cada eixo 2D com `Composto2D`, na ordem
    /// das ações.
    pub fn axis_parts(&self) -> Vec<ParteDeEixo> {
        self.actions()
            .into_iter()
            .filter(|a| {
                a.tipo == TipoAcao::Eixo2D
                    && a.ligacoes
                        .iter()
                        .any(|b| matches!(b, Binding::Composto2D { .. }))
            })
            .flat_map(|a| {
                DirecaoEixo::TODAS
                    .into_iter()
                    .map(move |direcao| ParteDeEixo {
                        acao: a.nome.clone(),
                        direcao,
                    })
            })
            .filter(|p| self.definicao(&p.nome()).is_none())
            .collect()
    }

    /// Ligações `Composto2D` efetivas da ação (índice real na ação, ligação).
    fn compostos(&self, acao: &str) -> Vec<(usize, Binding)> {
        self.bindings(acao)
            .into_iter()
            .enumerate()
            .filter(|(_, b)| matches!(b, Binding::Composto2D { .. }))
            .collect()
    }

    /// Nome de quem usa a entrada `e` na ligação `l` da ação: a parte de eixo quando `l` é um
    /// `Composto2D` (`andar_frente`), senão a ação.
    fn dono_da_entrada(&self, acao: &str, l: &Binding, e: &EntradaFisica) -> String {
        if let EntradaFisica::Tecla { tecla, .. } = e
            && let Some(d) = DirecaoEixo::TODAS
                .into_iter()
                .find(|d| l.componente(*d) == Some(tecla.as_str()))
        {
            let parte = ParteDeEixo {
                acao: acao.to_string(),
                direcao: d,
            };
            if self.axis_part(&parte.nome()).is_some() {
                return parte.nome();
            }
        }
        acao.to_string()
    }

    /// Ligação nova de uma parte de eixo: tecla simples (sem modificadores) ou vazia.
    fn tecla_da_parte(nome: &str, novo: &Binding) -> Result<String, ErroControles> {
        match novo {
            Binding::Tecla { tecla, mods, .. } if mods.is_empty() => Ok(normalizar(tecla)),
            outro => Err(ErroControles::TipoIncompativel {
                acao: nome.to_string(),
                tipo: TipoAcao::Botao,
                ligacao: format!("{} (as direções aceitam só teclas)", outro.descricao()),
            }),
        }
    }

    /// Troca a tecla da direção no `Composto2D` número `indice` da ação (sem conferir).
    fn definir_parte(
        &mut self,
        parte: &ParteDeEixo,
        indice: usize,
        tecla: &str,
    ) -> Result<(), ErroControles> {
        let compostos = self.compostos(&parte.acao);
        let (real, b) =
            compostos
                .get(indice)
                .cloned()
                .ok_or_else(|| ErroControles::IndiceInvalido {
                    acao: parte.nome(),
                    indice,
                    total: compostos.len(),
                })?;
        let mut ligs = self.bindings(&parte.acao);
        if let Some(novo) = b.com_componente(parte.direcao, tecla) {
            ligs[real] = novo;
        }
        self.jogador.insert(parte.acao.clone(), ligs);
        Ok(())
    }

    /// Todas as ações efetivas (globais e da fase).
    pub fn actions(&self) -> Vec<ActionDef> {
        self.globais
            .iter()
            .chain(self.fase.iter())
            .filter_map(|a| self.action(&a.nome))
            .collect()
    }

    /// Ligações efetivas de uma ação.
    pub fn bindings(&self, nome: &str) -> Vec<Binding> {
        self.action(nome).map(|a| a.ligacoes).unwrap_or_default()
    }

    /// Conflito que a ligação causaria na ação (sem aplicar). Para uma parte de eixo, a
    /// própria direção não conta e as outras direções do mesmo eixo contam (com o nome da
    /// parte: `andar_tras`).
    pub fn check_binding(&self, acao: &str, b: &Binding) -> Option<ConflitoDeTecla> {
        let def = self.action(acao)?;
        let parte = self.axis_part(acao);
        let novas = b.entradas();
        for outra in self.actions() {
            if outra.contexto != def.contexto {
                continue;
            }
            if parte.is_none() && outra.nome == acao {
                continue;
            }
            for l in &outra.ligacoes {
                for e in l.entradas() {
                    if !novas.contains(&e) {
                        continue;
                    }
                    let dono = self.dono_da_entrada(&outra.nome, l, &e);
                    if dono == acao {
                        continue;
                    }
                    return Some(ConflitoDeTecla {
                        acao: acao.to_string(),
                        outra_acao: dono,
                        contexto: def.contexto.clone(),
                        entrada: e.to_string(),
                    });
                }
            }
        }
        None
    }

    /// Remapeia: troca a ligação `indice` da ação (ou acrescenta, com `indice` = quantidade
    /// atual). Recusa com [`ErroControles::Conflito`] se a entrada já está em outra ação do
    /// mesmo contexto; nada muda nesse caso.
    ///
    /// Numa parte de eixo (`andar_frente`), `indice` conta os `Composto2D` da ação e `novo`
    /// precisa ser uma tecla sem modificadores: troca a tecla daquela direção.
    pub fn remap(&mut self, acao: &str, indice: usize, novo: Binding) -> Result<(), ErroControles> {
        if let Some(parte) = self.axis_part(acao) {
            let tecla = Self::tecla_da_parte(acao, &novo)?;
            if let Some(c) = self.check_binding(acao, &novo) {
                return Err(ErroControles::Conflito(c));
            }
            return self.definir_parte(&parte, indice, &tecla);
        }
        let def = self
            .action(acao)
            .ok_or_else(|| ErroControles::AcaoDesconhecida(acao.to_string()))?;
        if !novo.compativel(def.tipo) {
            return Err(ErroControles::TipoIncompativel {
                acao: acao.to_string(),
                tipo: def.tipo,
                ligacao: novo.descricao(),
            });
        }
        if indice > def.ligacoes.len() {
            return Err(ErroControles::IndiceInvalido {
                acao: acao.to_string(),
                indice,
                total: def.ligacoes.len(),
            });
        }
        if let Some(c) = self.check_binding(acao, &novo) {
            return Err(ErroControles::Conflito(c));
        }
        let mut ligs = def.ligacoes;
        if indice == ligs.len() {
            ligs.push(novo);
        } else {
            ligs[indice] = novo;
        }
        self.jogador.insert(acao.to_string(), ligs);
        Ok(())
    }

    /// Remapeia trocando de lugar: se a entrada estava em outra ação do mesmo contexto, sai de
    /// lá. Devolve a ação que perdeu a ligação.
    pub fn remap_swap(
        &mut self,
        acao: &str,
        indice: usize,
        novo: Binding,
    ) -> Result<Option<String>, ErroControles> {
        match self.remap(acao, indice, novo.clone()) {
            Ok(()) => Ok(None),
            Err(ErroControles::Conflito(c)) => {
                if let Some(outra) = self.axis_part(&c.outra_acao) {
                    // a outra é uma direção de eixo: fica com a tecla que esta tinha (troca)
                    let antiga = match self.bindings(acao).get(indice) {
                        Some(Binding::Tecla { tecla, mods, .. }) if mods.is_empty() => {
                            tecla.clone()
                        }
                        _ => String::new(),
                    };
                    let entradas = novo.entradas();
                    let k = self
                        .compostos(&outra.acao)
                        .iter()
                        .position(|(_, b)| {
                            b.componente(outra.direcao).is_some_and(|t| {
                                Binding::tecla(t)
                                    .entradas()
                                    .iter()
                                    .any(|e| entradas.contains(e))
                            })
                        })
                        .unwrap_or(0);
                    self.definir_parte(&outra, k, "")?;
                    self.remap(acao, indice, novo)?;
                    if !antiga.is_empty()
                        && self
                            .check_binding(&c.outra_acao, &Binding::tecla(&antiga))
                            .is_none()
                    {
                        self.definir_parte(&outra, k, &antiga)?;
                    }
                    return Ok(Some(c.outra_acao));
                }
                let entradas = novo.entradas();
                let mut ligs = self.bindings(&c.outra_acao);
                ligs.retain(|l| !l.entradas().iter().any(|e| entradas.contains(e)));
                self.jogador.insert(c.outra_acao.clone(), ligs);
                self.remap(acao, indice, novo)?;
                Ok(Some(c.outra_acao))
            }
            Err(e) => Err(e),
        }
    }

    /// Tira a ligação `indice` da ação.
    pub fn unbind(&mut self, acao: &str, indice: usize) -> Result<Binding, ErroControles> {
        if let Some(parte) = self.axis_part(acao) {
            let antes = self.bindings(acao).get(indice).cloned().ok_or_else(|| {
                ErroControles::IndiceInvalido {
                    acao: acao.to_string(),
                    indice,
                    total: self.compostos(&parte.acao).len(),
                }
            })?;
            self.definir_parte(&parte, indice, "")?;
            return Ok(antes);
        }
        let mut ligs = self
            .action(acao)
            .ok_or_else(|| ErroControles::AcaoDesconhecida(acao.to_string()))?
            .ligacoes;
        if indice >= ligs.len() {
            return Err(ErroControles::IndiceInvalido {
                acao: acao.to_string(),
                indice,
                total: ligs.len(),
            });
        }
        let b = ligs.remove(indice);
        self.jogador.insert(acao.to_string(), ligs);
        Ok(b)
    }

    /// Volta uma ação (ou todas, sem nome) às ligações do projeto/fase. Numa parte de eixo,
    /// só a tecla daquela direção volta à do projeto.
    pub fn reset(&mut self, acao: Option<&str>) {
        match acao {
            Some(a) => {
                if let Some(parte) = self.axis_part(a) {
                    let projeto: Vec<Binding> = self
                        .definicao(&parte.acao)
                        .map(|d| d.ligacoes.clone())
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|b| matches!(b, Binding::Composto2D { .. }))
                        .collect();
                    for (k, b) in projeto.iter().enumerate() {
                        let t = b.componente(parte.direcao).unwrap_or_default().to_string();
                        let _ = self.definir_parte(&parte, k, &t);
                    }
                    if self.jogador.get(&parte.acao).is_some_and(|l| {
                        self.definicao(&parte.acao)
                            .is_some_and(|d| d.ligacoes == *l)
                    }) {
                        self.jogador.remove(&parte.acao);
                    }
                    return;
                }
                self.jogador.remove(a);
            }
            None => self.jogador.clear(),
        }
    }

    /// Ações com escolhas do jogador.
    pub fn player_choices(&self) -> &BTreeMap<String, Vec<Binding>> {
        &self.jogador
    }

    /// Todos os conflitos atuais.
    pub fn conflicts(&self) -> Vec<ConflitoDeTecla> {
        let acoes = self.actions();
        let mut out = Vec::new();
        let mut vistos: BTreeMap<(String, EntradaFisica), String> = BTreeMap::new();
        for a in &acoes {
            for l in &a.ligacoes {
                for e in l.entradas() {
                    let chave = (a.contexto.clone(), e.clone());
                    let dono = self.dono_da_entrada(&a.nome, l, &e);
                    match vistos.get(&chave) {
                        Some(outra) if outra != &dono => out.push(ConflitoDeTecla {
                            acao: dono,
                            outra_acao: outra.clone(),
                            contexto: a.contexto.clone(),
                            entrada: e.to_string(),
                        }),
                        Some(_) => {}
                        None => {
                            vistos.insert(chave, dono);
                        }
                    }
                }
            }
        }
        out
    }

    /// Entrada para uma entidade a partir de uma ação nomeada (agentes de IA, scripts, testes):
    /// confere o nome e limita o valor ao tipo da ação.
    pub fn acao_para(
        &self,
        entidade: &str,
        acao: &str,
        valor: f32,
        eixo: Vec2,
    ) -> Result<InputEvent, ErroControles> {
        // só ações de verdade (as partes de eixo não são mandadas ao mundo)
        let def = self
            .definicao(acao)
            .ok_or_else(|| ErroControles::AcaoDesconhecida(acao.to_string()))?;
        let (valor, eixo) = match def.tipo {
            TipoAcao::Botao => (if valor >= 0.5 { 1.0 } else { 0.0 }, Vec2::ZERO),
            TipoAcao::Eixo1D => (valor.clamp(-1.0, 1.0), Vec2::ZERO),
            TipoAcao::Eixo2D => {
                let e = eixo.clamp_length_max(1.0);
                (e.length(), e)
            }
        };
        Ok(InputEvent::Acao {
            entidade: entidade.to_string(),
            acao: acao.to_string(),
            valor,
            eixo,
            params: ValueMap::new(),
        })
    }
}

/// Valor de uma ação num quadro.
#[derive(Clone, Debug, PartialEq)]
pub struct ValorAcao {
    /// Ação.
    pub acao: String,
    /// Tipo.
    pub tipo: TipoAcao,
    /// Botão (0/1) ou eixo 1D; em eixo 2D, o comprimento.
    pub valor: f32,
    /// Eixo 2D.
    pub eixo: Vec2,
    /// Ativa (botão pressionado ou eixo fora do zero).
    pub ativo: bool,
    /// Foi pressionada neste quadro.
    pub pressionou: bool,
    /// Foi solta neste quadro.
    pub soltou: bool,
}

/// Estado do mapeamento entre quadros (para saber o que mudou).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputState {
    anteriores: BTreeMap<String, (f32, Vec2)>,
}

impl InputState {
    /// Sem histórico.
    pub fn new() -> Self {
        Self::default()
    }

    /// Valores das ações do contexto (`"*"` = todos) neste quadro.
    pub fn update(&mut self, mapa: &ActionMap, raw: &RawInput, contexto: &str) -> Vec<ValorAcao> {
        let mut out = Vec::new();
        for a in mapa.actions() {
            if contexto != "*" && a.contexto != contexto {
                continue;
            }
            let (valor, eixo) = match a.tipo {
                TipoAcao::Botao => {
                    let v = a
                        .ligacoes
                        .iter()
                        .map(|b| b.valor(raw).abs())
                        .fold(0.0, f32::max);
                    (if v >= 0.5 { 1.0 } else { 0.0 }, Vec2::ZERO)
                }
                TipoAcao::Eixo1D => {
                    let v = a
                        .ligacoes
                        .iter()
                        .map(|b| b.valor(raw))
                        .fold(0.0f32, |m, x| if x.abs() > m.abs() { x } else { m });
                    let mouse = a
                        .ligacoes
                        .iter()
                        .any(|b| matches!(b, Binding::EixoMouse { .. }));
                    (if mouse { v } else { v.clamp(-1.0, 1.0) }, Vec2::ZERO)
                }
                TipoAcao::Eixo2D => {
                    let v = a
                        .ligacoes
                        .iter()
                        .map(|b| b.eixo2d(raw))
                        .fold(Vec2::ZERO, |m, x| {
                            if x.length_squared() > m.length_squared() {
                                x
                            } else {
                                m
                            }
                        });
                    (v.length(), v)
                }
            };
            let (antes, _) = self
                .anteriores
                .get(&a.nome)
                .copied()
                .unwrap_or((0.0, Vec2::ZERO));
            let ativo = valor.abs() > 1e-4;
            let estava = antes.abs() > 1e-4;
            out.push(ValorAcao {
                acao: a.nome.clone(),
                tipo: a.tipo,
                valor,
                eixo,
                ativo,
                pressionou: ativo && !estava,
                soltou: !ativo && estava,
            });
        }
        for v in &out {
            self.anteriores.insert(v.acao.clone(), (v.valor, v.eixo));
        }
        out
    }

    /// Entradas `InputEvent::Acao` para a entidade, só das ações que mudaram neste quadro (o
    /// mundo guarda o último valor de cada ação).
    pub fn events(
        &mut self,
        mapa: &ActionMap,
        raw: &RawInput,
        contexto: &str,
        entidade: &str,
    ) -> Vec<InputEvent> {
        let antes = self.anteriores.clone();
        self.update(mapa, raw, contexto)
            .into_iter()
            .filter(|v| {
                let (va, ea) = antes.get(&v.acao).copied().unwrap_or((0.0, Vec2::ZERO));
                (v.valor - va).abs() > 1e-4 || (v.eixo - ea).length() > 1e-4
            })
            .map(|v| InputEvent::Acao {
                entidade: entidade.to_string(),
                acao: v.acao,
                valor: v.valor,
                eixo: v.eixo,
                params: ValueMap::new(),
            })
            .collect()
    }

    /// Esquece o histórico (troca de contexto, perda de foco).
    pub fn reset(&mut self) {
        self.anteriores.clear();
    }
}
