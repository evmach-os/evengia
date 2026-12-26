//! Agente que cria jogos completos: conversa, ferramentas, orçamento, histórico e autoteste.
//!
//! - [`Estudio`]: o que a interface usa. Roda num runtime próprio; a tela lê a [`Visao`] e nunca
//!   espera rede;
//! - [`Agente`]: o laço (conversar, usar ferramentas, ver, corrigir), com pausa, cancelamento, limite
//!   de voltas sem progresso, compactação e retomada;
//! - [`Ferramentas`]: as ferramentas do MCP no próprio processo, com as mesmas permissões;
//! - [`FiscalProjeto`]: aceite do usuário, memória da placa e, na conversa, reserva no livro de gastos do
//!   projeto ([`mcp::Consentimento`]), que fica fora da pasta dele e nenhuma ferramenta muda;
//! - [`verificar`]: o critério de pronto, medido rodando o jogo, e não declarado pelo modelo.
//!
//! O que vem de arquivos, assets, logs e web entra na conversa marcado como dado.
//!
//! Contrato: docs/CONTRACTS.md.

#![warn(missing_docs)]

mod agente;
mod brilho;
mod citacoes;
mod contexto;
mod decisao;
mod desfazer;
mod efeitos;
mod ferramentas;
mod fiscal;
mod guiado;
mod internas;
mod jogo;
mod memoria;
mod partidas;
mod plano;
mod prompts;
mod provedor;
mod registro;
mod servico;
mod teclas;
mod verificacao;
mod visao;

pub use agente::{Agente, Config, ControleTurno, FimTurno, Modo, Partes};
pub use desfazer::{DesfazerEngine, Desfazivel, Marca};
pub use ferramentas::{Ferramentas, Saida};
pub use fiscal::{FiscalProjeto, Perguntar, fiscal_do_projeto};
pub use jogo::JogoPelasFerramentas;
pub use plano::{EstadoEtapa, Etapa, Plano};
pub use prompts::{generos, montar as montar_prompt};
pub use provedor::provedores;
pub use registro::{EstadoSessao, Missao, Registro, ResumoSessao, Turno};
pub use servico::{EstadoIa, Estudio, Ligacao};
pub use verificacao::{Criterio, Relatorio, verificar};
pub use visao::{EstadoItem, Item, Pergunta, Situacao, Tela, TipoItem, Visao};
