//! O que só quem tem a janela do jogo sabe: entrada bruta do jogador e telas abertas. O runtime e o
//! editor preenchem a [`PonteJogo`]; sem ela (headless), as chamadas respondem
//! `FAILED_PRECONDITION`. O resto da jogabilidade (som, telas, regras) passa pelo mundo, como
//! entrada gravada no replay, e não precisa de ponte.

use crate::proto;

/// Lado da janela. Chamado de threads do servidor: não espere o quadro nem a engine.
pub trait PonteJogo: Send + Sync {
    /// Teclado, mouse, controle e ações mapeadas do último quadro. `None` = jogador inexistente.
    fn entrada(&self, jogador: u32) -> Option<proto::InputState>;
    /// Ações e as teclas de cada uma.
    fn mapeamentos(&self) -> proto::BindingList;
    /// Telas abertas e as que o projeto tem.
    fn telas(&self) -> proto::UiScreens;
}
