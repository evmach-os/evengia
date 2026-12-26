//! `cli`: o executável `evengia` (projeto novo, abrir, validar, rodar em headless, empacotar,
//! exportar o jogo, teste automático de fases, benchmark, eras, geração de mundo, servidor gRPC, servidor MCP e montagem da instalação) e o
//! executável `evengia-mcp` (servidor MCP do Claude Code).
//!
//! A lógica do MCP mora no crate `mcp`; aqui ficam o que precisa de tudo junto: o capturador de
//! tela por render headless ([`captura::CapturaRender`], implementa `api::FrameCapture`) e os
//! subcomandos.

pub mod captura;
pub mod comandos;
pub mod logs;
pub mod servidor_mcp;
