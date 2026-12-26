//! Desfazer por turno: volta cena e arquivos ao que eram antes de um pedido do usuário.

use api::EngineHandle;
use serde::{Deserialize, Serialize};
use world::Author;

/// Ponto no histórico: as primeiras edições que vierem depois.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marca {
    /// Última edição de cena antes do ponto.
    pub cena: Option<u64>,
    /// Última edição de arquivos antes do ponto.
    pub arquivos: Option<u64>,
}

/// Quem sabe voltar a um ponto. Pode bloquear.
pub trait Desfazivel: Send + Sync {
    /// O ponto de agora.
    fn marca(&self) -> Marca;

    /// Desfaz tudo o que o agente fez depois da marca; devolve quantas edições. Para com erro ao
    /// achar uma mudança que não é dele, sem apagá-la.
    fn desfazer_ate(&self, marca: Marca) -> Result<usize, String>;
}

/// O desfazer do projeto aberto: histórico da cena e de arquivos, na ordem em que aconteceram.
pub struct DesfazerEngine {
    engine: EngineHandle,
    arquivos: mcp::Desfazer,
    autor: String,
}

impl DesfazerEngine {
    /// `autor` é o nome dado ao [`mcp::Catalogo`] do agente.
    pub fn novo(engine: EngineHandle, arquivos: mcp::Desfazer, autor: &str) -> Self {
        Self {
            engine,
            arquivos,
            autor: autor.into(),
        }
    }
}

impl Desfazivel for DesfazerEngine {
    fn marca(&self) -> Marca {
        Marca {
            cena: self
                .engine
                .with(|e| e.history().entradas.last().map(|h| h.indice)),
            arquivos: self.arquivos.listar().last().map(|a| a.indice),
        }
    }

    fn desfazer_ate(&self, marca: Marca) -> Result<usize, String> {
        let mut n = 0;
        loop {
            let cena = self.engine.with(|e| e.history().clone());
            if let Some(a) = self.arquivos.ultimo(&cena) {
                if marca.arquivos.is_some_and(|m| a.indice <= m) {
                    return Ok(n);
                }
                if a.autor != self.autor {
                    return Err(format!(
                        "{n} edição(ões) desfeita(s); parei em \"{}\", feita por {}",
                        a.descricao, a.autor
                    ));
                }
                self.arquivos
                    .desfazer(false)
                    .map_err(|e| format!("{n} edição(ões) desfeita(s); parei: {e}"))?;
            } else {
                let Some(h) = cena.entradas.iter().rfind(|h| !h.desfeita) else {
                    return Ok(n);
                };
                if marca.cena.is_some_and(|m| h.indice <= m) {
                    return Ok(n);
                }
                if !matches!(h.autor, Author::Claude | Author::AiBuilder) {
                    return Err(format!(
                        "{n} edição(ões) desfeita(s); parei em \"{}\", que não foi feita pelo agente",
                        h.descricao
                    ));
                }
                self.engine
                    .with_mut(|e| e.undo().map(|_| ()))
                    .map_err(|e| format!("{n} edição(ões) desfeita(s); parei: {e}"))?;
            }
            n += 1;
        }
    }
}
