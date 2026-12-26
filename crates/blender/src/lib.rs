//! Ligação com o Blender: localizar, abrir oculto ou visível, comandar pelo add-on próprio
//! (`tools/evengia-blender`, GPL, processo separado) e receber modelos.
//!
//! ```no_run
//! # fn main() -> Result<(), blender::ErroBlender> {
//! let b = blender::compartilhado(std::path::Path::new("meu-projeto"))?;
//! let r = b.executar("malha.criar", serde_json::json!({"tipo": "cubo", "nome": "Caixa"}))?;
//! println!("{r}");
//! # Ok(()) }
//! ```
//!
//! Contrato: docs/CONTRACTS.md. As operações e os argumentos estão em
//! `tools/evengia-blender/operacoes.json`, lido por [`catalogo`].
#![warn(missing_docs)]

mod erro;
mod instalacao;
mod protocolo;
mod sessao;

pub use erro::ErroBlender;
pub use instalacao::{
    Instalacao, VAR_ADDON, VAR_EXECUTAVEL, VERSAO_MINIMA, localizar, localizar_addon,
    localizar_todas,
};
pub use protocolo::{LINHA_MAX, PROTOCOLO};
pub use sessao::{Blender, Estado, EstadoTarefa, Evento, Modo, Opcoes};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// Operação que roda Python livre; exige [`Opcoes::permitir_python`].
pub const OP_PYTHON: &str = "python.executar";

/// Argumento de uma operação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Argumento {
    /// `texto`, `numero`, `inteiro`, `logico`, `vetor3`, `cor`, `lista` ou `objeto`.
    pub tipo: String,
    /// O que é.
    pub descricao: String,
    /// Sem ele a operação é recusada.
    #[serde(default)]
    pub obrigatorio: bool,
    /// Valor quando falta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padrao: Option<serde_json::Value>,
    /// Valores aceitos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opcoes: Vec<String>,
}

/// Operação do add-on, para montar ferramentas e telas.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DescricaoOperacao {
    /// Nome (`malha.booleana`).
    pub nome: String,
    /// O que faz.
    pub descricao: String,
    /// Argumentos por nome.
    #[serde(default)]
    pub argumentos: BTreeMap<String, Argumento>,
}

/// Operações do add-on, sem abrir o Blender.
pub fn catalogo(addon: Option<&Path>) -> Result<Vec<DescricaoOperacao>, ErroBlender> {
    let p = localizar_addon(addon)?.join("operacoes.json");
    let bytes =
        std::fs::read(&p).map_err(|e| ErroBlender::es(format!("ler {}", p.display()), e))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| ErroBlender::Protocolo(format!("{}: {e}", p.display())))
}

/// Receitas de peças do add-on (`receitas.json`): nomes, palavras e medidas de cada uma, sem abrir o
/// Blender. Quem as monta é a operação `peca.montar`.
pub fn receitas(addon: Option<&Path>) -> Result<serde_json::Value, ErroBlender> {
    let p = localizar_addon(addon)?.join("receitas.json");
    let bytes =
        std::fs::read(&p).map_err(|e| ErroBlender::es(format!("ler {}", p.display()), e))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| ErroBlender::Protocolo(format!("{}: {e}", p.display())))
}

/// Sessão do projeto `raiz`, a mesma para todo o processo (importador, MCP e editor). Só abre o
/// Blender na primeira operação.
pub fn compartilhado(raiz: &Path) -> Result<Arc<Blender>, ErroBlender> {
    static SESSOES: Mutex<BTreeMap<PathBuf, Arc<Blender>>> = Mutex::new(BTreeMap::new());
    let raiz = std::path::absolute(raiz).map_err(|e| ErroBlender::es("pasta do projeto", e))?;
    let mut s = SESSOES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(b) = s.get(&raiz) {
        return Ok(b.clone());
    }
    let b = Arc::new(Blender::novo(Opcoes::do_projeto(&raiz))?);
    s.insert(raiz, b.clone());
    Ok(b)
}
