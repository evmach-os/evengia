//! Diagnósticos com arquivo, linha e coluna (validador de cena, prefab e projeto).
//!
//! O formato de exibição segue o dos compiladores: `arquivo:linha:coluna: erro[codigo]: mensagem`,
//! e os campos espelham a mensagem `Diagnostic` do `proto/evengia/v1/engine.proto`.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Gravidade de um diagnóstico.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Severity {
    /// Impede carregar ou rodar.
    Erro,
    /// Funciona, mas provavelmente não é o que se queria.
    Aviso,
}

impl Severity {
    /// Nome estável ("error" | "warning"), igual ao do proto.
    pub fn as_proto(self) -> &'static str {
        match self {
            Severity::Erro => "error",
            Severity::Aviso => "warning",
        }
    }
}

/// Diagnóstico de arquivo.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Arquivo (relativo ao projeto quando possível).
    pub arquivo: String,
    /// Linha, a partir de 1 (0 = arquivo inteiro).
    pub linha: u32,
    /// Coluna, a partir de 1 (0 = linha inteira).
    pub coluna: u32,
    /// Gravidade.
    pub severidade: Severity,
    /// Código estável (ex.: `id-duplicado`, `caminho-inexistente`).
    pub codigo: String,
    /// Mensagem.
    pub mensagem: String,
}

impl Diagnostic {
    /// Novo erro.
    pub fn erro(arquivo: &str, pos: (u32, u32), codigo: &str, mensagem: impl Into<String>) -> Self {
        Self {
            arquivo: arquivo.to_string(),
            linha: pos.0,
            coluna: pos.1,
            severidade: Severity::Erro,
            codigo: codigo.to_string(),
            mensagem: mensagem.into(),
        }
    }

    /// Novo aviso.
    pub fn aviso(
        arquivo: &str,
        pos: (u32, u32),
        codigo: &str,
        mensagem: impl Into<String>,
    ) -> Self {
        Self {
            severidade: Severity::Aviso,
            ..Self::erro(arquivo, pos, codigo, mensagem)
        }
    }

    /// É erro (não aviso).
    pub fn is_error(&self) -> bool {
        self.severidade == Severity::Erro
    }

    /// Diagnóstico a partir de um erro de leitura RON.
    pub fn from_ron(arquivo: &str, e: &ron::error::SpannedError) -> Self {
        Self::erro(
            arquivo,
            (e.span.start.line as u32, e.span.start.col as u32),
            "ron-invalido",
            e.code.to_string(),
        )
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sev = match self.severidade {
            Severity::Erro => "erro",
            Severity::Aviso => "aviso",
        };
        write!(
            f,
            "{}:{}:{}: {}[{}]: {}",
            self.arquivo, self.linha, self.coluna, sev, self.codigo, self.mensagem
        )
    }
}

/// Há algum erro na lista.
pub fn has_errors(diags: &[Diagnostic]) -> bool {
    diags.iter().any(Diagnostic::is_error)
}

/// Localiza trechos no texto-fonte para dar linha e coluna a diagnósticos semânticos (que vêm
/// depois da leitura, quando o RON já virou estrutura).
#[derive(Clone, Debug)]
pub struct SourceLocator<'a> {
    texto: &'a str,
}

impl<'a> SourceLocator<'a> {
    /// Novo localizador sobre o texto.
    pub fn new(texto: &'a str) -> Self {
        Self { texto }
    }

    /// Linha e coluna (a partir de 1) de um deslocamento em bytes.
    pub fn line_col(&self, offset: usize) -> (u32, u32) {
        let offset = offset.min(self.texto.len());
        let antes = &self.texto[..offset];
        let linha = antes.matches('\n').count() as u32 + 1;
        let inicio_linha = antes.rfind('\n').map_or(0, |i| i + 1);
        let coluna = self.texto[inicio_linha..offset].chars().count() as u32 + 1;
        (linha, coluna)
    }

    /// Posição da `n`-ésima (a partir de 0) ocorrência de `campo: "valor"` (espaços livres).
    pub fn field_value(&self, campo: &str, valor: &str, n: usize) -> Option<(u32, u32)> {
        let alvo = format!("\"{}\"", escape(valor));
        let mut achados = 0;
        let mut desde = 0;
        while let Some(i) = self.texto[desde..].find(campo) {
            let ini = desde + i;
            desde = ini + campo.len();
            let antes_ok = ini == 0
                || !self.texto[..ini]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !antes_ok {
                continue;
            }
            let resto = self.texto[desde..].trim_start();
            let Some(resto) = resto.strip_prefix(':') else {
                continue;
            };
            let resto_trim = resto.trim_start();
            let resto_trim = resto_trim
                .strip_prefix("Some(")
                .unwrap_or(resto_trim)
                .trim_start();
            if resto_trim.starts_with(&alvo) {
                if achados == n {
                    let pos = self.texto.len() - resto_trim.len();
                    return Some(self.line_col(pos));
                }
                achados += 1;
            }
        }
        None
    }

    /// Posição da primeira ocorrência de um texto entre aspas.
    pub fn string(&self, valor: &str) -> Option<(u32, u32)> {
        let alvo = format!("\"{}\"", escape(valor));
        self.texto.find(&alvo).map(|i| self.line_col(i))
    }

    /// Posição da primeira ocorrência de `campo:`.
    pub fn field(&self, campo: &str) -> Option<(u32, u32)> {
        let mut desde = 0;
        while let Some(i) = self.texto[desde..].find(campo) {
            let ini = desde + i;
            desde = ini + campo.len();
            if self.texto[desde..].trim_start().starts_with(':') {
                return Some(self.line_col(ini));
            }
        }
        None
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}
