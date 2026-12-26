//! `ui`: interface do jogo descrita em arquivos `*.ui.ron` — HUD, menus, inventário, pausa,
//! opções e telas de resultado montados sem código, ligados às variáveis de jogo.
//!
//! - [`format`]: o formato versionado (`UiDocumento`, `Tela`, `Widget`, `Tema`); unidades
//!   virtuais na referência 1920 × 1080.
//! - [`validate`]: leitura com migração e validação com diagnósticos `arquivo:linha:coluna`.
//! - [`expr`]: mini-linguagem de visibilidade (`"var.vida < 30"`) e modelos de texto
//!   (`"Vida: ${var.vida:.0}"`).
//! - [`data`]: [`UiData`] (o que a UI lê do jogo), [`UiCommand`] (o que ela emite) e
//!   [`ControlsBackend`] (remapeamento de controles, implementado com o `game`).
//! - [`layout`]: medição e posicionamento; escala uniforme pela menor razão e área segura.
//! - [`runtime`]: [`UiRuntime`] — pilha de telas, foco espacial, navegação só por teclado ou só
//!   por controle (e ponteiro opcional), ações, recarga a quente da pasta `ui/`.
//! - [`draw`]: [`UiDrawList`] genérica (retângulos, textos, imagens) para qualquer backend.
//! - [`egui_backend`]: pinta o layout calculado com o egui e renderiza fora da tela (PNG).

#![warn(missing_docs)]

pub mod data;
pub mod draw;
pub mod egui_backend;
pub mod expr;
pub mod format;
pub mod input;
pub mod layout;
pub mod runtime;
pub mod text;
pub mod theme;
pub mod validate;
pub mod visoes;

pub use data::{
    ComandoJogo, Conflito, ControlsBackend, Dialogo, Interacao, ItemInventario, Objetivo,
    UiCommand, UiDadosMemoria, UiData,
};
pub use draw::{AlinhamentoVertical, UiDrawCmd, UiDrawList};
pub use format::{
    Acao, CanalVolume, REF_ALTURA, REF_LARGURA, Tela, TipoTela, UI_FORMAT_VERSION, UiDocumento,
    Widget,
};
pub use input::{BotaoControle, Dispositivo, Ponteiro, TeclaUi, UiInput};
pub use layout::{Caixa, Comportamento, Conteudo, LayoutTela, MarcaTela, Retangulo, UiLayout};
pub use runtime::{Recarga, ResultadoRecarga, TelaAtiva, UiError, UiRuntime};
pub use text::{MedidorAproximado, MedidorEgui, MedidorTexto, tamanho_que_cabe};
pub use theme::{Cor, EstiloResolvido, TemaResolvido};
pub use validate::{ContextoValidacao, validar_pasta, validar_texto};
pub use visoes::{
    CombateUi, ConstrucaoUi, CorredorUi, CorridaUi, LinhaPlacar, LojaUi, MarcaMapa, MinimapaUi,
    NecessidadeUi, OfertaUi, PlacaVideoUi, ReceitaUi, ResultadoUi, SaveUi, TipoMarca,
};
pub use world::{Diagnostic, Severity, Value};
