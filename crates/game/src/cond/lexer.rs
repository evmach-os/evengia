//! Análise léxica da linguagem de condições: texto → fichas com coluna.

use super::CondError;

/// Ficha léxica.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tok {
    /// Número (valor, é inteiro).
    Num(f64, bool),
    /// Texto entre aspas.
    Str(String),
    /// Identificador (nome de função).
    Ident(String),
    /// `true`.
    True,
    /// `false`.
    False,
    /// `and` / `&&`.
    And,
    /// `or` / `||`.
    Or,
    /// `not` / `!`.
    Not,
    /// `(`.
    LParen,
    /// `)`.
    RParen,
    /// `,`.
    Comma,
    /// `.`.
    Dot,
    /// `+`.
    Plus,
    /// `-`.
    Minus,
    /// `*`.
    Star,
    /// `/`.
    Slash,
    /// `%`.
    Percent,
    /// `==`.
    Eq,
    /// `!=`.
    Ne,
    /// `<`.
    Lt,
    /// `<=`.
    Le,
    /// `>`.
    Gt,
    /// `>=`.
    Ge,
    /// Fim do texto.
    Eof,
}

impl Tok {
    /// Descrição para mensagens de erro.
    pub(crate) fn describe(&self) -> String {
        match self {
            Tok::Num(n, inteiro) => {
                if *inteiro {
                    format!("número {}", *n as i64)
                } else {
                    format!("número {n}")
                }
            }
            Tok::Str(s) => format!("texto \"{s}\""),
            Tok::Ident(s) => format!("nome '{s}'"),
            Tok::True => "'true'".into(),
            Tok::False => "'false'".into(),
            Tok::And => "'and'".into(),
            Tok::Or => "'or'".into(),
            Tok::Not => "'not'".into(),
            Tok::LParen => "'('".into(),
            Tok::RParen => "')'".into(),
            Tok::Comma => "','".into(),
            Tok::Dot => "'.'".into(),
            Tok::Plus => "'+'".into(),
            Tok::Minus => "'-'".into(),
            Tok::Star => "'*'".into(),
            Tok::Slash => "'/'".into(),
            Tok::Percent => "'%'".into(),
            Tok::Eq => "'=='".into(),
            Tok::Ne => "'!='".into(),
            Tok::Lt => "'<'".into(),
            Tok::Le => "'<='".into(),
            Tok::Gt => "'>'".into(),
            Tok::Ge => "'>='".into(),
            Tok::Eof => "fim da expressão".into(),
        }
    }
}

/// Ficha com posição (colunas contadas em caracteres, a partir de 1; `fim` é exclusivo).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Token {
    pub tok: Tok,
    pub col: u32,
    pub fim: u32,
}

fn erro(texto: &str, col: usize, fim: usize, msg: impl Into<String>) -> CondError {
    CondError {
        mensagem: msg.into(),
        coluna: col as u32 + 1,
        fim: (fim.max(col + 1)) as u32 + 1,
        expressao: texto.to_string(),
    }
}

/// Quebra o texto em fichas. A última é sempre [`Tok::Eof`].
pub(crate) fn tokenize(texto: &str) -> Result<Vec<Token>, CondError> {
    let cs: Vec<char> = texto.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    let push = |out: &mut Vec<Token>, tok: Tok, a: usize, b: usize| {
        out.push(Token {
            tok,
            col: a as u32 + 1,
            fim: b as u32 + 1,
        });
    };
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let ini = i;
        if c.is_ascii_digit() || (c == '.' && cs.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let mut inteiro = true;
            while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '_') {
                i += 1;
            }
            if i < cs.len() && cs[i] == '.' && cs.get(i + 1).is_some_and(char::is_ascii_digit) {
                inteiro = false;
                i += 1;
                while i < cs.len() && (cs[i].is_ascii_digit() || cs[i] == '_') {
                    i += 1;
                }
            }
            if i < cs.len() && (cs[i] == 'e' || cs[i] == 'E') {
                let mut j = i + 1;
                if j < cs.len() && (cs[j] == '+' || cs[j] == '-') {
                    j += 1;
                }
                if j < cs.len() && cs[j].is_ascii_digit() {
                    inteiro = false;
                    i = j;
                    while i < cs.len() && cs[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let s: String = cs[ini..i].iter().filter(|c| **c != '_').collect();
            let n: f64 = s
                .parse()
                .map_err(|_| erro(texto, ini, i, format!("número inválido '{s}'")))?;
            if i < cs.len() && (cs[i].is_alphabetic() || cs[i] == '_') {
                return Err(erro(
                    texto,
                    ini,
                    i + 1,
                    "número colado num nome (falta um operador ou espaço?)",
                ));
            }
            push(&mut out, Tok::Num(n, inteiro), ini, i);
            continue;
        }
        if c == '"' || c == '\'' {
            let aspa = c;
            i += 1;
            let mut s = String::new();
            let mut fechou = false;
            while i < cs.len() {
                let d = cs[i];
                if d == '\\' {
                    let Some(&e) = cs.get(i + 1) else {
                        break;
                    };
                    s.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        outro => outro,
                    });
                    i += 2;
                    continue;
                }
                if d == aspa {
                    fechou = true;
                    i += 1;
                    break;
                }
                s.push(d);
                i += 1;
            }
            if !fechou {
                return Err(erro(
                    texto,
                    ini,
                    cs.len(),
                    format!("texto sem a aspa de fechamento ({aspa})"),
                ));
            }
            push(&mut out, Tok::Str(s), ini, i);
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            let s: String = cs[ini..i].iter().collect();
            let tok = match s.as_str() {
                "and" => Tok::And,
                "or" => Tok::Or,
                "not" => Tok::Not,
                "true" => Tok::True,
                "false" => Tok::False,
                _ => Tok::Ident(s),
            };
            push(&mut out, tok, ini, i);
            continue;
        }
        let prox = cs.get(i + 1).copied();
        let (tok, n) = match (c, prox) {
            ('=', Some('=')) => (Tok::Eq, 2),
            ('!', Some('=')) => (Tok::Ne, 2),
            ('<', Some('=')) => (Tok::Le, 2),
            ('>', Some('=')) => (Tok::Ge, 2),
            ('&', Some('&')) => (Tok::And, 2),
            ('|', Some('|')) => (Tok::Or, 2),
            ('<', _) => (Tok::Lt, 1),
            ('>', _) => (Tok::Gt, 1),
            ('!', _) => (Tok::Not, 1),
            ('(', _) => (Tok::LParen, 1),
            (')', _) => (Tok::RParen, 1),
            (',', _) => (Tok::Comma, 1),
            ('.', _) => (Tok::Dot, 1),
            ('+', _) => (Tok::Plus, 1),
            ('-', _) => (Tok::Minus, 1),
            ('*', _) => (Tok::Star, 1),
            ('/', _) => (Tok::Slash, 1),
            ('%', _) => (Tok::Percent, 1),
            ('=', _) => {
                return Err(erro(
                    texto,
                    ini,
                    ini + 1,
                    "'=' sozinho não existe: para comparar use '=='",
                ));
            }
            ('&', _) => {
                return Err(erro(texto, ini, ini + 1, "use 'and' (ou '&&')"));
            }
            ('|', _) => {
                return Err(erro(texto, ini, ini + 1, "use 'or' (ou '||')"));
            }
            (outro, _) => {
                return Err(erro(
                    texto,
                    ini,
                    ini + 1,
                    format!("caractere inesperado '{outro}'"),
                ));
            }
        };
        i += n;
        push(&mut out, tok, ini, i);
    }
    out.push(Token {
        tok: Tok::Eof,
        col: cs.len() as u32 + 1,
        fim: cs.len() as u32 + 2,
    });
    Ok(out)
}
