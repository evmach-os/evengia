//! Mini-linguagem de condições e ligações da UI (a linguagem completa de condições é do `game`).
//!
//! - Condição: `var.vida < 30`, `var.chaves >= 2 e nao var.porta_aberta`,
//!   `dialogo.ativo || interacao.disponivel`, `var.dificuldade == 'dificil'`.
//! - Operadores: `||`/`ou`, `&&`/`e`, `!`/`nao`, `== != < <= > >=`, `+ - * /`, parênteses.
//! - Literais: números, textos entre aspas simples ou duplas, `verdadeiro`/`falso`
//!   (`true`/`false`).
//! - Caminhos: `var.<nome>`, `objetivo.titulo`, `objetivo.descricao`, `objetivo.progresso`,
//!   `objetivo.ativo`, `objetivos.quantidade`, `interacao.disponivel`, `interacao.texto`,
//!   `dialogo.ativo`, `dialogo.falante`, `dialogo.texto`, `volume.<canal>`, `qualidade`,
//!   `resolucao.largura`, `resolucao.altura`, `inventario.<entidade>.<item>` (quantidade),
//!   `inventario.<entidade>.quantidade`; e, conforme o widget, `valor`, `maximo`, `binding`,
//!   `texto`, `item.nome`, `item.quantidade`.
//! - Jogo: `combate.*`, `necessidades.<id>.*`, `corrida.*`, `minimapa.*`, `receitas.*`,
//!   `construcoes.*`, `loja.*`, `resultado.*`, `placar.quantidade`, `saves.quantidade`; opções:
//!   `video.*` e `entrada.*` (os campos de cada raiz estão em [`campos`]).
//! - Interface: `ui.<nome>` (estado local, como a aba aberta), `tela.<id>` (a tela existe) e
//!   `tema.<nome>` (textos do tema; a variável de jogo `ui_<nome>` prevalece).
//! - Modelo de texto: `"Vida: ${var.vida:.0}/${var.vida_max}"`; formatos `.N` (casas
//!   decimais), `0N` (zeros à esquerda), `%` (fração em porcentagem), `t` (tempo `m:ss`) e `tc`
//!   (tempo com centésimos); `$$` escreve `$`.
//!
//! Caminho ausente: comparações dão falso, aritmética usa 0 e o texto fica vazio.

use std::fmt::Write as _;
use world::Value;

/// Raízes de caminho aceitas.
pub const RAIZES: &[&str] = &[
    "var",
    "objetivo",
    "objetivos",
    "interacao",
    "dialogo",
    "volume",
    "qualidade",
    "resolucao",
    "inventario",
    "item",
    "valor",
    "maximo",
    "binding",
    "texto",
    "tela",
    "ui",
    "tema",
    "combate",
    "necessidades",
    "corrida",
    "minimapa",
    "receitas",
    "construcoes",
    "loja",
    "resultado",
    "placar",
    "saves",
    "video",
    "entrada",
];

/// Campos das raízes de campos fixos (`None` = os nomes dependem do jogo).
pub fn campos(raiz: &str) -> Option<&'static [&'static str]> {
    Some(match raiz {
        "combate" => &[
            "ativo",
            "vida",
            "vida_max",
            "fracao",
            "arma",
            "arma_nome",
            "tem_arma",
            "usa_municao",
            "pente",
            "reserva",
            "reserva_infinita",
            "recarregando",
            "recarga",
            "invulneravel",
            "armas",
        ],
        "corrida" => &[
            "ativa",
            "id",
            "voltas",
            "contagem",
            "largou",
            "tempo",
            "corredores",
            "posicao",
            "volta",
            "melhor_volta",
            "chegada",
            "terminou",
        ],
        "minimapa" => &["ativo", "marcas", "alcance", "guinada"],
        "receitas" | "construcoes" => &["quantidade", "disponiveis"],
        "loja" => &["ativa", "id", "nome", "saldo", "ofertas"],
        "resultado" => &[
            "ativo",
            "venceu",
            "motivo",
            "tempo",
            "mortes",
            "tem_proxima",
        ],
        "placar" | "saves" => &["quantidade"],
        "video" => &["placa", "placas", "escala", "tela_cheia", "sincronia"],
        "entrada" => &["sensibilidade", "inverter_y"],
        _ => return None,
    })
}

/// Erro de leitura de expressão ou modelo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErroExpr {
    /// Posição (em caracteres) dentro do texto.
    pub posicao: usize,
    /// Mensagem.
    pub mensagem: String,
}

impl std::fmt::Display for ErroExpr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (caractere {})", self.mensagem, self.posicao + 1)
    }
}

/// Operador unário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpUn {
    /// `-x`.
    Neg,
    /// `!x` / `nao x`.
    Nao,
}

/// Operador binário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpBin {
    /// `||` / `ou`.
    Ou,
    /// `&&` / `e`.
    E,
    /// `==`.
    Igual,
    /// `!=`.
    Diferente,
    /// `<`.
    Menor,
    /// `<=`.
    MenorIgual,
    /// `>`.
    Maior,
    /// `>=`.
    MaiorIgual,
    /// `+`.
    Soma,
    /// `-`.
    Sub,
    /// `*`.
    Mul,
    /// `/`.
    Div,
}

/// Expressão.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    /// Literal.
    Lit(Value),
    /// Caminho (`var.vida`) e a posição onde começa.
    Caminho(Vec<String>, usize),
    /// Operação unária.
    Unario(OpUn, Box<Expr>),
    /// Operação binária.
    Binario(OpBin, Box<Expr>, Box<Expr>),
}

/// De onde vêm os valores dos caminhos.
pub trait Contexto {
    /// Valor do caminho (`None` = ausente).
    fn resolver(&self, caminho: &[String]) -> Option<Value>;
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64, bool),
    Str(String),
    Ident(String),
    Ponto,
    Op(&'static str),
    AbreP,
    FechaP,
}

fn tokenizar(s: &str) -> Result<Vec<(Tok, usize)>, ErroExpr> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    let erro = |p: usize, m: &str| ErroExpr {
        posicao: p,
        mensagem: m.to_string(),
    };
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let ini = i;
        if c.is_ascii_digit() {
            let mut t = String::new();
            let mut real = false;
            while i < cs.len()
                && (cs[i].is_ascii_digit()
                    || (cs[i] == '.' && !real && i + 1 < cs.len() && cs[i + 1].is_ascii_digit()))
            {
                if cs[i] == '.' {
                    real = true;
                }
                t.push(cs[i]);
                i += 1;
            }
            let v: f64 = t.parse().map_err(|_| erro(ini, "número inválido"))?;
            out.push((Tok::Num(v, real), ini));
            continue;
        }
        if c == '\'' || c == '"' {
            let q = c;
            i += 1;
            let mut t = String::new();
            while i < cs.len() && cs[i] != q {
                t.push(cs[i]);
                i += 1;
            }
            if i >= cs.len() {
                return Err(erro(ini, "texto sem aspas de fechamento"));
            }
            i += 1;
            out.push((Tok::Str(t), ini));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let mut t = String::new();
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                t.push(cs[i]);
                i += 1;
            }
            out.push((Tok::Ident(t), ini));
            continue;
        }
        let dois: String = cs[i..(i + 2).min(cs.len())].iter().collect();
        let op2 = ["<=", ">=", "==", "!=", "&&", "||"]
            .into_iter()
            .find(|o| *o == dois);
        if let Some(o) = op2 {
            out.push((Tok::Op(o), ini));
            i += 2;
            continue;
        }
        let t = match c {
            '.' => Tok::Ponto,
            '(' => Tok::AbreP,
            ')' => Tok::FechaP,
            '<' => Tok::Op("<"),
            '>' => Tok::Op(">"),
            '!' => Tok::Op("!"),
            '+' => Tok::Op("+"),
            '-' => Tok::Op("-"),
            '*' => Tok::Op("*"),
            '/' => Tok::Op("/"),
            '=' => return Err(erro(ini, "use '==' para comparar")),
            _ => return Err(erro(ini, &format!("caractere inesperado '{c}'"))),
        };
        out.push((t, ini));
        i += 1;
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    k: usize,
    fim: usize,
}

impl Parser {
    fn pos(&self) -> usize {
        self.toks.get(self.k).map_or(self.fim, |t| t.1)
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.k).map(|t| &t.0)
    }

    fn erro(&self, m: &str) -> ErroExpr {
        ErroExpr {
            posicao: self.pos(),
            mensagem: m.to_string(),
        }
    }

    fn eh_op(&self, ops: &[&str]) -> Option<&'static str> {
        match self.peek() {
            Some(Tok::Op(o)) if ops.contains(o) => Some(o),
            Some(Tok::Ident(w)) => {
                let alias = match w.as_str() {
                    "ou" => "||",
                    "e" => "&&",
                    "nao" | "não" => "!",
                    _ => return None,
                };
                ops.contains(&alias).then_some(alias)
            }
            _ => None,
        }
    }

    fn ou(&mut self) -> Result<Expr, ErroExpr> {
        let mut a = self.e()?;
        while self.eh_op(&["||"]).is_some() {
            self.k += 1;
            let b = self.e()?;
            a = Expr::Binario(OpBin::Ou, Box::new(a), Box::new(b));
        }
        Ok(a)
    }

    fn e(&mut self) -> Result<Expr, ErroExpr> {
        let mut a = self.nao()?;
        while self.eh_op(&["&&"]).is_some() {
            self.k += 1;
            let b = self.nao()?;
            a = Expr::Binario(OpBin::E, Box::new(a), Box::new(b));
        }
        Ok(a)
    }

    fn nao(&mut self) -> Result<Expr, ErroExpr> {
        if self.eh_op(&["!"]).is_some() {
            self.k += 1;
            let a = self.nao()?;
            return Ok(Expr::Unario(OpUn::Nao, Box::new(a)));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<Expr, ErroExpr> {
        let a = self.soma()?;
        if let Some(o) = self.eh_op(&["<", "<=", ">", ">=", "==", "!="]) {
            self.k += 1;
            let b = self.soma()?;
            let op = match o {
                "<" => OpBin::Menor,
                "<=" => OpBin::MenorIgual,
                ">" => OpBin::Maior,
                ">=" => OpBin::MaiorIgual,
                "==" => OpBin::Igual,
                _ => OpBin::Diferente,
            };
            return Ok(Expr::Binario(op, Box::new(a), Box::new(b)));
        }
        Ok(a)
    }

    fn soma(&mut self) -> Result<Expr, ErroExpr> {
        let mut a = self.prod()?;
        while let Some(o) = self.eh_op(&["+", "-"]) {
            self.k += 1;
            let b = self.prod()?;
            let op = if o == "+" { OpBin::Soma } else { OpBin::Sub };
            a = Expr::Binario(op, Box::new(a), Box::new(b));
        }
        Ok(a)
    }

    fn prod(&mut self) -> Result<Expr, ErroExpr> {
        let mut a = self.unario()?;
        while let Some(o) = self.eh_op(&["*", "/"]) {
            self.k += 1;
            let b = self.unario()?;
            let op = if o == "*" { OpBin::Mul } else { OpBin::Div };
            a = Expr::Binario(op, Box::new(a), Box::new(b));
        }
        Ok(a)
    }

    fn unario(&mut self) -> Result<Expr, ErroExpr> {
        if self.eh_op(&["-"]).is_some() {
            self.k += 1;
            let a = self.unario()?;
            return Ok(Expr::Unario(OpUn::Neg, Box::new(a)));
        }
        self.atomo()
    }

    fn atomo(&mut self) -> Result<Expr, ErroExpr> {
        let pos = self.pos();
        let Some(t) = self.peek().cloned() else {
            return Err(self.erro("expressão incompleta"));
        };
        self.k += 1;
        match t {
            Tok::Num(v, real) => Ok(Expr::Lit(if real || v.fract() != 0.0 {
                Value::Float(v)
            } else {
                Value::Int(v as i64)
            })),
            Tok::Str(s) => Ok(Expr::Lit(Value::Text(s))),
            Tok::AbreP => {
                let e = self.ou()?;
                if self.peek() != Some(&Tok::FechaP) {
                    return Err(self.erro("falta ')'"));
                }
                self.k += 1;
                Ok(e)
            }
            Tok::Ident(w) => match w.as_str() {
                "verdadeiro" | "true" => Ok(Expr::Lit(Value::Bool(true))),
                "falso" | "false" => Ok(Expr::Lit(Value::Bool(false))),
                _ => {
                    let mut segs = vec![w];
                    while self.peek() == Some(&Tok::Ponto) {
                        self.k += 1;
                        match self.peek().cloned() {
                            Some(Tok::Ident(s)) => segs.push(s),
                            Some(Tok::Num(v, false)) => segs.push(format!("{}", v as i64)),
                            _ => return Err(self.erro("esperado um nome depois de '.'")),
                        }
                        self.k += 1;
                    }
                    Ok(Expr::Caminho(segs, pos))
                }
            },
            _ => {
                self.k -= 1;
                Err(self.erro("esperado valor, caminho ou '('"))
            }
        }
    }
}

/// Lê uma expressão.
pub fn parse(texto: &str) -> Result<Expr, ErroExpr> {
    let toks = tokenizar(texto)?;
    let fim = texto.chars().count();
    let mut p = Parser { toks, k: 0, fim };
    let e = p.ou()?;
    if p.k < p.toks.len() {
        return Err(p.erro("sobrou texto depois da expressão"));
    }
    Ok(e)
}

fn num(v: &Option<Value>) -> f64 {
    v.as_ref().and_then(Value::as_f64).unwrap_or(0.0)
}

fn verdade(v: &Option<Value>) -> bool {
    v.as_ref().is_some_and(Value::truthy)
}

fn comparar(a: &Option<Value>, b: &Option<Value>) -> Option<std::cmp::Ordering> {
    let (a, b) = (a.as_ref()?, b.as_ref()?);
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) if !matches!(a, Value::Text(_)) && !matches!(b, Value::Text(_)) => {
            x.partial_cmp(&y)
        }
        _ => Some(texto_de(a).cmp(&texto_de(b))),
    }
}

impl Expr {
    /// Avalia (`None` = ausente).
    pub fn avaliar(&self, ctx: &dyn Contexto) -> Option<Value> {
        match self {
            Expr::Lit(v) => Some(v.clone()),
            Expr::Caminho(c, _) => ctx.resolver(c),
            Expr::Unario(OpUn::Nao, a) => Some(Value::Bool(!verdade(&a.avaliar(ctx)))),
            Expr::Unario(OpUn::Neg, a) => match a.avaliar(ctx) {
                Some(Value::Int(i)) => Some(Value::Int(-i)),
                v => Some(Value::Float(-num(&v))),
            },
            Expr::Binario(op, a, b) => {
                let va = a.avaliar(ctx);
                match op {
                    OpBin::Ou => {
                        if verdade(&va) {
                            return Some(Value::Bool(true));
                        }
                        Some(Value::Bool(verdade(&b.avaliar(ctx))))
                    }
                    OpBin::E => {
                        if !verdade(&va) {
                            return Some(Value::Bool(false));
                        }
                        Some(Value::Bool(verdade(&b.avaliar(ctx))))
                    }
                    _ => {
                        let vb = b.avaliar(ctx);
                        use std::cmp::Ordering::*;
                        let r = match op {
                            OpBin::Igual => match comparar(&va, &vb) {
                                Some(o) => o == Equal,
                                None => va.is_none() && vb.is_none(),
                            },
                            OpBin::Diferente => match comparar(&va, &vb) {
                                Some(o) => o != Equal,
                                None => va.is_some() != vb.is_some(),
                            },
                            OpBin::Menor => comparar(&va, &vb) == Some(Less),
                            OpBin::MenorIgual => matches!(comparar(&va, &vb), Some(Less | Equal)),
                            OpBin::Maior => comparar(&va, &vb) == Some(Greater),
                            OpBin::MaiorIgual => {
                                matches!(comparar(&va, &vb), Some(Greater | Equal))
                            }
                            _ => {
                                let inteiros = matches!(va, Some(Value::Int(_)) | None)
                                    && matches!(vb, Some(Value::Int(_)) | None);
                                let (x, y) = (num(&va), num(&vb));
                                let v = match op {
                                    OpBin::Soma => x + y,
                                    OpBin::Sub => x - y,
                                    OpBin::Mul => x * y,
                                    _ => {
                                        if y == 0.0 {
                                            0.0
                                        } else {
                                            x / y
                                        }
                                    }
                                };
                                if inteiros && *op != OpBin::Div {
                                    return Some(Value::Int(v as i64));
                                }
                                return Some(Value::Float(v));
                            }
                        };
                        Some(Value::Bool(r))
                    }
                }
            }
        }
    }

    /// Avalia como condição.
    pub fn verdadeira(&self, ctx: &dyn Contexto) -> bool {
        verdade(&self.avaliar(ctx))
    }

    /// Avalia como número (ausente = 0).
    pub fn numero(&self, ctx: &dyn Contexto) -> f64 {
        num(&self.avaliar(ctx))
    }

    /// Caminhos usados (com a posição de cada um).
    pub fn caminhos(&self) -> Vec<(&[String], usize)> {
        let mut out = Vec::new();
        fn rec<'a>(e: &'a Expr, out: &mut Vec<(&'a [String], usize)>) {
            match e {
                Expr::Lit(_) => {}
                Expr::Caminho(c, p) => out.push((c.as_slice(), *p)),
                Expr::Unario(_, a) => rec(a, out),
                Expr::Binario(_, a, b) => {
                    rec(a, out);
                    rec(b, out);
                }
            }
        }
        rec(self, &mut out);
        out
    }
}

/// Texto de um valor para exibir.
pub fn texto_de(v: &Value) -> String {
    match v {
        Value::Text(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{}", *f as i64)
            } else {
                let s = format!("{f:.2}");
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            }
        }
        Value::Bool(b) => if *b { "sim" } else { "não" }.to_string(),
        Value::Vec3(v) => format!("({:.1}, {:.1}, {:.1})", v.x, v.y, v.z),
        Value::List(l) => l.iter().map(texto_de).collect::<Vec<_>>().join(", "),
        Value::Map(_) => v.to_ron(),
    }
}

/// Formato de uma ligação num modelo de texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Formato {
    /// Natural.
    Padrao,
    /// Casas decimais fixas.
    Decimais(u8),
    /// Inteiro com zeros à esquerda até N dígitos.
    Zeros(u8),
    /// Fração como porcentagem inteira.
    Porcento,
    /// Segundos como `m:ss`; com `true`, `m:ss,cc`.
    Tempo(bool),
}

impl Formato {
    fn aplicar(self, v: &Option<Value>, out: &mut String) {
        let Some(v) = v else {
            return;
        };
        match self {
            Formato::Padrao => out.push_str(&texto_de(v)),
            Formato::Decimais(n) => {
                let _ = write!(out, "{:.*}", n as usize, v.as_f64().unwrap_or(0.0));
            }
            Formato::Zeros(n) => {
                let _ = write!(
                    out,
                    "{:0width$}",
                    v.as_f64().unwrap_or(0.0).round() as i64,
                    width = n as usize
                );
            }
            Formato::Tempo(centesimos) => out.push_str(&crate::visoes::texto_tempo(
                v.as_f64().unwrap_or(0.0),
                centesimos,
            )),
            Formato::Porcento => {
                let _ = write!(
                    out,
                    "{}%",
                    (v.as_f64().unwrap_or(0.0) * 100.0).round() as i64
                );
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Parte {
    Literal(String),
    Ligacao(Expr, Formato),
}

/// Modelo de texto com ligações `${...}`.
#[derive(Clone, Debug, PartialEq)]
pub struct Modelo {
    partes: Vec<Parte>,
}

impl Modelo {
    /// Lê um modelo.
    pub fn parse(s: &str) -> Result<Modelo, ErroExpr> {
        let cs: Vec<char> = s.chars().collect();
        let mut partes = Vec::new();
        let mut lit = String::new();
        let mut i = 0;
        while i < cs.len() {
            if cs[i] == '$' && i + 1 < cs.len() && cs[i + 1] == '$' {
                lit.push('$');
                i += 2;
                continue;
            }
            if cs[i] == '$' && i + 1 < cs.len() && cs[i + 1] == '{' {
                let ini = i + 2;
                let Some(rel) = cs[ini..].iter().position(|c| *c == '}') else {
                    return Err(ErroExpr {
                        posicao: i,
                        mensagem: "ligação '${' sem '}'".into(),
                    });
                };
                let dentro: String = cs[ini..ini + rel].iter().collect();
                let (expr_s, fmt_s) = match dentro.find(':') {
                    Some(k) => (&dentro[..k], Some(&dentro[k + 1..])),
                    None => (dentro.as_str(), None),
                };
                let expr = parse(expr_s).map_err(|e| ErroExpr {
                    posicao: ini + e.posicao,
                    mensagem: e.mensagem,
                })?;
                let fmt = match fmt_s.map(str::trim) {
                    None | Some("") => Formato::Padrao,
                    Some("%") => Formato::Porcento,
                    Some("t") => Formato::Tempo(false),
                    Some("tc") => Formato::Tempo(true),
                    Some(f) if f.starts_with('.') => {
                        Formato::Decimais(f[1..].parse().map_err(|_| ErroExpr {
                            posicao: ini,
                            mensagem: format!("formato '{f}' inválido (use .N, 0N, %, t ou tc)"),
                        })?)
                    }
                    Some(f) if f.starts_with('0') && f.len() > 1 => {
                        Formato::Zeros(f[1..].parse().map_err(|_| ErroExpr {
                            posicao: ini,
                            mensagem: format!("formato '{f}' inválido (use .N, 0N, %, t ou tc)"),
                        })?)
                    }
                    Some(f) => {
                        return Err(ErroExpr {
                            posicao: ini,
                            mensagem: format!("formato '{f}' inválido (use .N, 0N, %, t ou tc)"),
                        });
                    }
                };
                if !lit.is_empty() {
                    partes.push(Parte::Literal(std::mem::take(&mut lit)));
                }
                partes.push(Parte::Ligacao(expr, fmt));
                i = ini + rel + 1;
                continue;
            }
            lit.push(cs[i]);
            i += 1;
        }
        if !lit.is_empty() {
            partes.push(Parte::Literal(lit));
        }
        Ok(Modelo { partes })
    }

    /// Modelo só de texto fixo.
    pub fn fixo(s: &str) -> Modelo {
        Modelo {
            partes: vec![Parte::Literal(s.to_string())],
        }
    }

    /// Só texto fixo (sem ligações).
    pub fn literal(&self) -> bool {
        self.partes.iter().all(|p| matches!(p, Parte::Literal(_)))
    }

    /// Monta o texto.
    pub fn render(&self, ctx: &dyn Contexto) -> String {
        let mut out = String::new();
        for p in &self.partes {
            match p {
                Parte::Literal(s) => out.push_str(s),
                Parte::Ligacao(e, f) => f.aplicar(&e.avaliar(ctx), &mut out),
            }
        }
        out
    }

    /// Expressões usadas.
    pub fn expressoes(&self) -> Vec<&Expr> {
        self.partes
            .iter()
            .filter_map(|p| match p {
                Parte::Ligacao(e, _) => Some(e),
                Parte::Literal(_) => None,
            })
            .collect()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    struct Ctx;
    impl Contexto for Ctx {
        fn resolver(&self, c: &[String]) -> Option<Value> {
            match c.join(".").as_str() {
                "corrida.tempo" => Some(Value::Float(75.25)),
                "video.escala" => Some(Value::Float(0.75)),
                _ => None,
            }
        }
    }

    #[test]
    fn formatos_de_tempo_e_porcentagem() {
        let r = |s: &str| Modelo::parse(s).map(|m| m.render(&Ctx));
        assert_eq!(r("${corrida.tempo:t}"), Ok("1:15".to_string()));
        assert_eq!(r("${corrida.tempo:tc}"), Ok("1:15,25".to_string()));
        assert_eq!(r("${video.escala:%}"), Ok("75%".to_string()));
        // ausente fica vazio, sem inventar 0:00
        assert_eq!(r("[${corrida.melhor_volta:tc}]"), Ok("[]".to_string()));
        assert!(Modelo::parse("${corrida.tempo:x}").is_err());
    }

    #[test]
    fn comparacao_com_ausente_e_falsa() {
        let v = |s: &str| parse(s).map(|e| e.verdadeira(&Ctx));
        assert_eq!(v("var.vida >= 0"), Ok(false));
        assert_eq!(v("resultado.motivo > ''"), Ok(false));
        assert_eq!(v("corrida.tempo >= 0"), Ok(true));
    }

    #[test]
    fn toda_raiz_com_campos_e_aceita() {
        for r in [
            "combate",
            "corrida",
            "minimapa",
            "receitas",
            "construcoes",
            "loja",
            "resultado",
            "placar",
            "saves",
            "video",
            "entrada",
        ] {
            assert!(RAIZES.contains(&r), "{r}");
            assert!(campos(r).is_some_and(|c| !c.is_empty()), "{r}");
        }
        assert!(campos("necessidades").is_none());
    }
}
