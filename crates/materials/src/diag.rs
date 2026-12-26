//! Diagnósticos de validação (arquivo, linha, coluna, gravidade, mensagem).
//!
//! Usados pelo validador de esquema (`evengia validate`), pela carga das pastas e pela recarga a
//! quente: um arquivo com erro gera diagnósticos e não derruba o que já estava carregado.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::{Path, PathBuf};

/// Gravidade de um diagnóstico.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum Severity {
    /// Informação (ex.: arquivo migrado de uma versão antiga).
    Info,
    /// Aviso: o arquivo carrega, mas provavelmente há um engano.
    Warning,
    /// Erro: o arquivo não carrega.
    #[default]
    Error,
}

impl Severity {
    /// Nome em português (`erro`, `aviso`, `info`).
    pub fn label(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "aviso",
            Severity::Error => "erro",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Um problema encontrado num arquivo de dados.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Arquivo.
    pub path: PathBuf,
    /// Linha (começa em 1; 0 = sem posição).
    pub line: usize,
    /// Coluna (começa em 1; 0 = sem posição).
    pub column: usize,
    /// Gravidade.
    pub severity: Severity,
    /// Mensagem em português.
    pub message: String,
    /// O problema é este campo, que a engine não conhece.
    #[serde(default)]
    pub unknown_field: Option<String>,
}

impl Diagnostic {
    /// Novo diagnóstico.
    pub fn new(
        path: impl Into<PathBuf>,
        line: usize,
        column: usize,
        severity: Severity,
        message: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            line,
            column,
            severity,
            message: message.into(),
            unknown_field: None,
        }
    }

    /// É um erro (impede a carga).
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}: {}",
            self.path.display(),
            self.line,
            self.column,
            self.severity,
            self.message
        )
    }
}

/// Há algum erro na lista.
pub fn has_errors(diags: &[Diagnostic]) -> bool {
    diags.iter().any(Diagnostic::is_error)
}

/// Converte um erro do `ron` (com posição) num diagnóstico em português.
pub fn from_ron_error(path: &Path, err: &ron::error::SpannedError) -> Diagnostic {
    Diagnostic::new(
        path,
        err.span.start.line,
        err.span.start.col,
        Severity::Error,
        translate_ron_error(&err.code),
    )
}

/// Tradução das mensagens mais comuns do `ron` para português.
pub fn translate_ron_error(code: &ron::Error) -> String {
    use ron::Error as E;
    let outer = |o: &Option<String>| match o {
        Some(s) => format!(" em `{s}`"),
        None => String::new(),
    };
    match code {
        E::Eof => "fim inesperado do arquivo".to_string(),
        E::ExpectedArray => "esperava `[`".to_string(),
        E::ExpectedArrayEnd => "esperava `]`".to_string(),
        E::ExpectedBoolean => "esperava `true` ou `false`".to_string(),
        E::ExpectedComma => "esperava vírgula".to_string(),
        E::ExpectedFloat => "esperava um número decimal".to_string(),
        E::ExpectedInteger => "esperava um número inteiro".to_string(),
        E::ExpectedOption => "esperava `Some(...)` ou `None`".to_string(),
        E::ExpectedOptionEnd => "esperava `)` fechando o `Some`".to_string(),
        E::ExpectedMap => "esperava `{`".to_string(),
        E::ExpectedMapColon => "esperava `:`".to_string(),
        E::ExpectedMapEnd => "esperava `}`".to_string(),
        E::ExpectedDifferentStructName { expected, found } => {
            format!("nome de estrutura errado: esperava `{expected}`, encontrou `{found}`")
        }
        E::ExpectedStructLike => "esperava uma estrutura `(...)`".to_string(),
        E::ExpectedNamedStructLike(name) => format!("esperava a estrutura `{name}(...)`"),
        E::ExpectedStructLikeEnd => "esperava `)` fechando a estrutura".to_string(),
        E::ExpectedUnit => "esperava `()`".to_string(),
        E::ExpectedString => "esperava um texto entre aspas".to_string(),
        E::ExpectedStringEnd => "texto sem aspas de fechamento".to_string(),
        E::ExpectedIdentifier => "esperava um identificador".to_string(),
        E::IntegerOutOfBounds => "número inteiro fora da faixa".to_string(),
        E::UnclosedBlockComment => "comentário de bloco sem `*/`".to_string(),
        E::UnexpectedChar(c) => format!("caractere inesperado `{c}`"),
        E::TrailingCharacters => "texto sobrando depois do fim do valor".to_string(),
        E::InvalidValueForType { expected, found } => {
            format!("valor inválido: esperava {expected}, encontrou {found}")
        }
        E::ExpectedDifferentLength { expected, found } => {
            format!("tamanho errado: esperava {expected}, encontrou {found} elementos")
        }
        E::NoSuchEnumVariant {
            expected,
            found,
            outer: o,
        } => format!(
            "variante desconhecida `{found}`{}; opções: {}",
            outer(o),
            expected.join(", ")
        ),
        E::NoSuchStructField {
            expected,
            found,
            outer: o,
        } => format!(
            "campo desconhecido `{found}`{}; campos válidos: {}",
            outer(o),
            expected.join(", ")
        ),
        E::MissingStructField { field, outer: o } => {
            format!("campo obrigatório `{field}` ausente{}", outer(o))
        }
        E::DuplicateStructField { field, outer: o } => {
            format!("campo `{field}` repetido{}", outer(o))
        }
        E::Message(m) => format!("valor inválido: {m}"),
        other => format!("erro de RON: {other}"),
    }
}

/// Posição (linha, coluna, começando em 1) de um índice de byte no texto.
pub fn position_of(text: &str, byte: usize) -> (usize, usize) {
    let byte = byte.min(text.len());
    let mut line = 1;
    let mut col = 1;
    for (i, ch) in text.char_indices() {
        if i >= byte {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Acha a primeira ocorrência do campo `name:` (fora de comentários e textos) e devolve
/// (linha, coluna). Se `after` for dado, procura só depois do primeiro campo com esse nome
/// (ex.: `physics` para achar `density` dentro de `physics: (...)`).
pub fn locate_field(text: &str, name: &str, after: Option<&str>) -> Option<(usize, usize)> {
    let fields = scan_fields(text);
    let start = match after {
        Some(a) => fields.iter().find(|f| f.0 == a).map(|f| f.1).unwrap_or(0),
        None => 0,
    };
    fields
        .iter()
        .find(|f| f.0 == name && f.1 >= start)
        .map(|f| position_of(text, f.1))
}

/// Como [`locate_field`], mas tenta vários nomes e cai em (1, 1) se nenhum aparecer.
pub fn locate_any(text: &str, names: &[&str], after: Option<&str>) -> (usize, usize) {
    for n in names {
        if let Some(p) = locate_field(text, n, after) {
            return p;
        }
    }
    (1, 1)
}

/// Lista (nome, byte, profundidade de parênteses) de todo identificador seguido de `:` fora de
/// comentários e textos.
pub(crate) fn scan_fields(text: &str) -> Vec<(String, usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut depth = 0usize;
    while i < b.len() {
        let c = b[i];
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if c == b'"' {
            i += 1;
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        if c == b'(' || c == b'[' || c == b'{' {
            depth += 1;
            i += 1;
            continue;
        }
        if c == b')' || c == b']' || c == b'}' {
            depth = depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let mut j = i;
            while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
                j += 1;
            }
            if j < b.len() && b[j] == b':' {
                out.push((text[s..i].to_string(), s, depth));
            }
            continue;
        }
        i += 1;
    }
    out
}

/// Lê o campo inteiro `version` no primeiro nível da estrutura (profundidade 1).
/// Devolve `None` se não houver (arquivos antigos, v0).
pub fn probe_version(text: &str) -> Option<u32> {
    let fields = scan_fields(text);
    let f = fields.iter().find(|f| f.0 == "version" && f.2 == 1)?;
    let rest = &text[f.1 + "version".len()..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Nome da estrutura de topo (`Material(`, `RuleSet(`...), pulando comentários e atributos
/// `#![...]`. `None` se o arquivo começa com uma estrutura anônima `(`.
pub fn top_struct_name(text: &str) -> Option<String> {
    let mut rest = text;
    loop {
        let t = rest.trim_start();
        if let Some(r) = t.strip_prefix("//") {
            rest = r.split_once('\n').map(|x| x.1).unwrap_or("");
        } else if let Some(r) = t.strip_prefix("/*") {
            rest = r.split_once("*/").map(|x| x.1).unwrap_or("");
        } else if let Some(r) = t.strip_prefix("#!") {
            rest = r.split_once(']').map(|x| x.1).unwrap_or("");
        } else {
            rest = t;
            break;
        }
    }
    let ident: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.is_empty() { None } else { Some(ident) }
}

/// Campos do primeiro nível da estrutura de topo.
pub fn top_fields(text: &str) -> Vec<String> {
    scan_fields(text)
        .into_iter()
        .filter(|f| f.2 == 1)
        .map(|f| f.0)
        .collect()
}
