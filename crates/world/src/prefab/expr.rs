//! Linguagem mínima das condições de prefab (`quando`).
//!
//! ```text
//! quebrada == true
//! not quebrada
//! material == 'pedra' or material == "tijolo"
//! andares >= 2 and (era != 'antiga')
//! ```
//!
//! - Identificadores são parâmetros da instância (com ponto para entrar em mapas: `cor.r`).
//! - Literais: `true`, `false`, números, textos entre aspas simples ou duplas.
//! - Operadores: `==`, `!=`, `<`, `<=`, `>`, `>=`, `and`/`&&`, `or`/`||`, `not`/`!`, parênteses.
//! - Um identificador sozinho vale pela sua "verdade" (booleano, número diferente de zero,
//!   texto não vazio).

use crate::value::{Value, ValueMap};

/// Expressão já analisada.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// Literal.
    Lit(Value),
    /// Parâmetro.
    Param(String),
    /// Negação.
    Not(Box<Expr>),
    /// E lógico.
    And(Box<Expr>, Box<Expr>),
    /// Ou lógico.
    Or(Box<Expr>, Box<Expr>),
    /// Comparação.
    Cmp(Box<Expr>, CmpOp, Box<Expr>),
}

/// Operador de comparação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Ident(String),
    Num(f64),
    Str(String),
    Op(&'static str),
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '(' {
            out.push(Tok::LParen);
            i += 1;
            continue;
        }
        if c == ')' {
            out.push(Tok::RParen);
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            let mut t = String::new();
            i += 1;
            loop {
                match cs.get(i) {
                    None => return Err("texto sem aspas de fechamento".into()),
                    Some(&q) if q == c => {
                        i += 1;
                        break;
                    }
                    Some('\\') => {
                        if let Some(&n) = cs.get(i + 1) {
                            t.push(n);
                        }
                        i += 2;
                    }
                    Some(&x) => {
                        t.push(x);
                        i += 1;
                    }
                }
            }
            out.push(Tok::Str(t));
            continue;
        }
        let dois: String = cs[i..(i + 2).min(cs.len())].iter().collect();
        let op2 = match dois.as_str() {
            "==" => Some("=="),
            "!=" => Some("!="),
            "<=" => Some("<="),
            ">=" => Some(">="),
            "&&" => Some("and"),
            "||" => Some("or"),
            _ => None,
        };
        if let Some(op) = op2 {
            out.push(Tok::Op(op));
            i += 2;
            continue;
        }
        match c {
            '<' => {
                out.push(Tok::Op("<"));
                i += 1;
                continue;
            }
            '>' => {
                out.push(Tok::Op(">"));
                i += 1;
                continue;
            }
            '!' => {
                out.push(Tok::Op("not"));
                i += 1;
                continue;
            }
            _ => {}
        }
        if c.is_ascii_digit()
            || ((c == '-' || c == '.') && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit()))
        {
            let ini = i;
            i += 1;
            while i < cs.len()
                && (cs[i].is_ascii_digit() || cs[i] == '.' || cs[i] == 'e' || cs[i] == 'E')
            {
                i += 1;
            }
            let txt: String = cs[ini..i].iter().collect();
            let n = txt
                .parse::<f64>()
                .map_err(|_| format!("número inválido '{txt}'"))?;
            out.push(Tok::Num(n));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let ini = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_' || cs[i] == '.') {
                i += 1;
            }
            let w: String = cs[ini..i].iter().collect();
            match w.as_str() {
                "and" => out.push(Tok::Op("and")),
                "or" => out.push(Tok::Op("or")),
                "not" => out.push(Tok::Op("not")),
                _ => out.push(Tok::Ident(w)),
            }
            continue;
        }
        return Err(format!("caractere inesperado '{c}'"));
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i)
    }
    fn eat_op(&mut self, op: &str) -> bool {
        if matches!(self.peek(), Some(Tok::Op(o)) if *o == op) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn or(&mut self) -> Result<Expr, String> {
        let mut e = self.and()?;
        while self.eat_op("or") {
            e = Expr::Or(Box::new(e), Box::new(self.and()?));
        }
        Ok(e)
    }
    fn and(&mut self) -> Result<Expr, String> {
        let mut e = self.not()?;
        while self.eat_op("and") {
            e = Expr::And(Box::new(e), Box::new(self.not()?));
        }
        Ok(e)
    }
    fn not(&mut self) -> Result<Expr, String> {
        if self.eat_op("not") {
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Expr, String> {
        let a = self.primary()?;
        let op = match self.peek() {
            Some(Tok::Op("==")) => CmpOp::Eq,
            Some(Tok::Op("!=")) => CmpOp::Ne,
            Some(Tok::Op("<")) => CmpOp::Lt,
            Some(Tok::Op("<=")) => CmpOp::Le,
            Some(Tok::Op(">")) => CmpOp::Gt,
            Some(Tok::Op(">=")) => CmpOp::Ge,
            _ => return Ok(a),
        };
        self.i += 1;
        let b = self.primary()?;
        Ok(Expr::Cmp(Box::new(a), op, Box::new(b)))
    }
    fn primary(&mut self) -> Result<Expr, String> {
        let t = self.peek().cloned();
        self.i += 1;
        match t {
            Some(Tok::LParen) => {
                let e = self.or()?;
                if self.peek() != Some(&Tok::RParen) {
                    return Err("falta ')'".into());
                }
                self.i += 1;
                Ok(e)
            }
            Some(Tok::Num(n)) => Ok(Expr::Lit(if n.fract() == 0.0 && n.abs() < 9.0e15 {
                Value::Int(n as i64)
            } else {
                Value::Float(n)
            })),
            Some(Tok::Str(s)) => Ok(Expr::Lit(Value::Text(s))),
            Some(Tok::Ident(w)) => Ok(match w.as_str() {
                "true" | "verdadeiro" => Expr::Lit(Value::Bool(true)),
                "false" | "falso" => Expr::Lit(Value::Bool(false)),
                _ => Expr::Param(w),
            }),
            Some(Tok::Op(o)) => Err(format!("operador '{o}' fora de lugar")),
            Some(Tok::RParen) => Err("')' fora de lugar".into()),
            None => Err("expressão incompleta".into()),
        }
    }
}

/// Analisa uma condição.
pub fn parse(texto: &str) -> Result<Expr, String> {
    let toks = tokenize(texto)?;
    if toks.is_empty() {
        return Err("condição vazia".into());
    }
    let mut p = Parser { toks, i: 0 };
    let e = p.or()?;
    if p.i < p.toks.len() {
        return Err(format!(
            "sobrou texto depois da expressão (posição {})",
            p.i
        ));
    }
    Ok(e)
}

fn compare(a: &Value, op: CmpOp, b: &Value) -> Result<bool, String> {
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64())
        && !matches!(a, Value::Bool(_))
        && !matches!(b, Value::Bool(_))
    {
        return Ok(match op {
            CmpOp::Eq => x == y,
            CmpOp::Ne => x != y,
            CmpOp::Lt => x < y,
            CmpOp::Le => x <= y,
            CmpOp::Gt => x > y,
            CmpOp::Ge => x >= y,
        });
    }
    match op {
        CmpOp::Eq => Ok(a == b),
        CmpOp::Ne => Ok(a != b),
        _ => match (a, b) {
            (Value::Text(x), Value::Text(y)) => Ok(match op {
                CmpOp::Lt => x < y,
                CmpOp::Le => x <= y,
                CmpOp::Gt => x > y,
                _ => x >= y,
            }),
            _ => Err(format!(
                "não dá para ordenar {} com {}",
                a.type_name(),
                b.type_name()
            )),
        },
    }
}

impl Expr {
    /// Valor da expressão com os parâmetros dados.
    pub fn eval(&self, params: &ValueMap) -> Result<Value, String> {
        Ok(match self {
            Expr::Lit(v) => v.clone(),
            Expr::Param(nome) => {
                let mut it = nome.split('.');
                let raiz = it.next().unwrap_or_default();
                let v = params
                    .get(raiz)
                    .ok_or_else(|| format!("parâmetro desconhecido '{raiz}'"))?;
                let resto: Vec<&str> = it.collect();
                if resto.is_empty() {
                    v.clone()
                } else {
                    v.get_path(&resto.join("."))
                        .ok_or_else(|| format!("'{nome}' não existe"))?
                }
            }
            Expr::Not(e) => Value::Bool(!e.eval(params)?.truthy()),
            Expr::And(a, b) => Value::Bool(a.eval(params)?.truthy() && b.eval(params)?.truthy()),
            Expr::Or(a, b) => Value::Bool(a.eval(params)?.truthy() || b.eval(params)?.truthy()),
            Expr::Cmp(a, op, b) => Value::Bool(compare(&a.eval(params)?, *op, &b.eval(params)?)?),
        })
    }

    /// Verdade da expressão.
    pub fn eval_bool(&self, params: &ValueMap) -> Result<bool, String> {
        Ok(self.eval(params)?.truthy())
    }
}

/// Analisa e avalia de uma vez.
pub fn eval_condition(texto: &str, params: &ValueMap) -> Result<bool, String> {
    parse(texto)?.eval_bool(params)
}
