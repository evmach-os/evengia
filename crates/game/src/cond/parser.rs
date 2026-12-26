//! Análise sintática (descida recursiva com precedência) e checagem de nomes, aridade e tipos.
//!
//! Precedência, da mais fraca à mais forte: `or` → `and` → `not` → comparações (não
//! encadeiam) → `+ -` → `* / %` → `-` unário → `.x/.y/.z`, chamadas, literais e parênteses.

use super::CondError;
use super::ast::{Eixo, Expr, ExprKind, OpBinario, OpUnario, Span};
use super::func::{Func, ParamKind, Tipo, sugestao};
use super::lexer::{Tok, Token, tokenize};
use world::Value;

struct Parser<'a> {
    texto: &'a str,
    toks: Vec<Token>,
    i: usize,
}

impl<'a> Parser<'a> {
    fn atual(&self) -> &Token {
        &self.toks[self.i.min(self.toks.len() - 1)]
    }

    fn avancar(&mut self) -> Token {
        let t = self.atual().clone();
        if self.i < self.toks.len() - 1 {
            self.i += 1;
        }
        t
    }

    fn erro(&self, span: Span, msg: impl Into<String>) -> CondError {
        CondError {
            mensagem: msg.into(),
            coluna: span.inicio,
            fim: span.fim.max(span.inicio + 1),
            expressao: self.texto.to_string(),
        }
    }

    fn span_tok(t: &Token) -> Span {
        Span {
            inicio: t.col,
            fim: t.fim,
        }
    }

    fn esperar(&mut self, tok: Tok, contexto: &str) -> Result<Token, CondError> {
        let t = self.atual().clone();
        if t.tok == tok {
            Ok(self.avancar())
        } else {
            Err(self.erro(
                Self::span_tok(&t),
                format!(
                    "esperado {} {contexto}, encontrado {}",
                    tok.describe(),
                    t.tok.describe()
                ),
            ))
        }
    }

    fn ou(&mut self) -> Result<Expr, CondError> {
        let mut a = self.e()?;
        while self.atual().tok == Tok::Or {
            self.avancar();
            let b = self.e()?;
            a = binario(OpBinario::Ou, a, b);
        }
        Ok(a)
    }

    fn e(&mut self) -> Result<Expr, CondError> {
        let mut a = self.nao()?;
        while self.atual().tok == Tok::And {
            self.avancar();
            let b = self.nao()?;
            a = binario(OpBinario::E, a, b);
        }
        Ok(a)
    }

    fn nao(&mut self) -> Result<Expr, CondError> {
        if self.atual().tok == Tok::Not {
            let t = self.avancar();
            let arg = self.nao()?;
            let span = Self::span_tok(&t).unir(arg.span);
            return Ok(Expr {
                kind: ExprKind::Unario {
                    op: OpUnario::Not,
                    arg: Box::new(arg),
                },
                span,
            });
        }
        self.comparacao()
    }

    fn op_comparacao(tok: &Tok) -> Option<OpBinario> {
        Some(match tok {
            Tok::Eq => OpBinario::Igual,
            Tok::Ne => OpBinario::Diferente,
            Tok::Lt => OpBinario::Menor,
            Tok::Le => OpBinario::MenorIgual,
            Tok::Gt => OpBinario::Maior,
            Tok::Ge => OpBinario::MaiorIgual,
            _ => return None,
        })
    }

    fn comparacao(&mut self) -> Result<Expr, CondError> {
        let a = self.soma()?;
        if let Some(op) = Self::op_comparacao(&self.atual().tok) {
            self.avancar();
            let b = self.soma()?;
            if Self::op_comparacao(&self.atual().tok).is_some() {
                let t = self.atual().clone();
                return Err(self.erro(
                    Self::span_tok(&t),
                    "comparações não encadeiam: use 'and' (ex.: a < b and b < c)",
                ));
            }
            return Ok(binario(op, a, b));
        }
        Ok(a)
    }

    fn soma(&mut self) -> Result<Expr, CondError> {
        let mut a = self.produto()?;
        loop {
            let op = match self.atual().tok {
                Tok::Plus => OpBinario::Soma,
                Tok::Minus => OpBinario::Sub,
                _ => break,
            };
            self.avancar();
            let b = self.produto()?;
            a = binario(op, a, b);
        }
        Ok(a)
    }

    fn produto(&mut self) -> Result<Expr, CondError> {
        let mut a = self.unario()?;
        loop {
            let op = match self.atual().tok {
                Tok::Star => OpBinario::Mul,
                Tok::Slash => OpBinario::Div,
                Tok::Percent => OpBinario::Resto,
                _ => break,
            };
            self.avancar();
            let b = self.unario()?;
            a = binario(op, a, b);
        }
        Ok(a)
    }

    fn unario(&mut self) -> Result<Expr, CondError> {
        if self.atual().tok == Tok::Minus {
            let t = self.avancar();
            let arg = self.unario()?;
            let span = Self::span_tok(&t).unir(arg.span);
            if let ExprKind::Lit(v) = &arg.kind {
                match v {
                    Value::Int(i) => {
                        return Ok(Expr {
                            kind: ExprKind::Lit(Value::Int(-i)),
                            span,
                        });
                    }
                    Value::Float(x) => {
                        return Ok(Expr {
                            kind: ExprKind::Lit(Value::Float(-x)),
                            span,
                        });
                    }
                    _ => {}
                }
            }
            return Ok(Expr {
                kind: ExprKind::Unario {
                    op: OpUnario::Neg,
                    arg: Box::new(arg),
                },
                span,
            });
        }
        self.posfixo()
    }

    fn posfixo(&mut self) -> Result<Expr, CondError> {
        let mut e = self.primario()?;
        while self.atual().tok == Tok::Dot {
            self.avancar();
            let t = self.avancar();
            let eixo = match &t.tok {
                Tok::Ident(s) if s == "x" => Eixo::X,
                Tok::Ident(s) if s == "y" => Eixo::Y,
                Tok::Ident(s) if s == "z" => Eixo::Z,
                Tok::Ident(s) => {
                    return Err(self.erro(
                        Self::span_tok(&t),
                        format!("campo '{s}' não existe: vetores têm .x, .y e .z"),
                    ));
                }
                outro => {
                    return Err(self.erro(
                        Self::span_tok(&t),
                        format!(
                            "esperado x, y ou z depois do ponto, encontrado {}",
                            outro.describe()
                        ),
                    ));
                }
            };
            let span = e.span.unir(Self::span_tok(&t));
            e = Expr {
                kind: ExprKind::Campo {
                    base: Box::new(e),
                    eixo,
                },
                span,
            };
        }
        Ok(e)
    }

    fn primario(&mut self) -> Result<Expr, CondError> {
        let t = self.avancar();
        let span = Self::span_tok(&t);
        match t.tok {
            Tok::Num(n, inteiro) => Ok(Expr {
                kind: ExprKind::Lit(if inteiro && n.abs() < 9.0e15 {
                    Value::Int(n as i64)
                } else {
                    Value::Float(n)
                }),
                span,
            }),
            Tok::Str(s) => Ok(Expr {
                kind: ExprKind::Lit(Value::Text(s)),
                span,
            }),
            Tok::True => Ok(Expr {
                kind: ExprKind::Lit(Value::Bool(true)),
                span,
            }),
            Tok::False => Ok(Expr {
                kind: ExprKind::Lit(Value::Bool(false)),
                span,
            }),
            Tok::LParen => {
                let mut e = self.ou()?;
                let fecha = self.esperar(Tok::RParen, "para fechar o parêntese")?;
                e.span = span.unir(Self::span_tok(&fecha));
                Ok(e)
            }
            Tok::Ident(nome) => {
                if self.atual().tok != Tok::LParen {
                    let dica = match sugestao(&nome) {
                        Some(s) => format!(" (você quis dizer '{s}'?)"),
                        None => format!(" (para uma variável de jogo use var(\"{nome}\"))"),
                    };
                    return Err(self.erro(span, format!("nome solto '{nome}'{dica}")));
                }
                let Some(func) = Func::pelo_nome(&nome) else {
                    let dica = sugestao(&nome)
                        .map(|s| format!(" (você quis dizer '{s}'?)"))
                        .unwrap_or_default();
                    return Err(self.erro(span, format!("função desconhecida '{nome}'{dica}")));
                };
                self.avancar();
                let mut args = Vec::new();
                if self.atual().tok != Tok::RParen {
                    loop {
                        args.push(self.ou()?);
                        if self.atual().tok == Tok::Comma {
                            self.avancar();
                            continue;
                        }
                        break;
                    }
                }
                let fecha =
                    self.esperar(Tok::RParen, &format!("para fechar a chamada de '{nome}'"))?;
                let call_span = span.unir(Self::span_tok(&fecha));
                let ass = func.assinatura();
                if args.len() < ass.min_args() || args.len() > ass.params.len() {
                    let esperado = if ass.opcionais == 0 {
                        format!("{}", ass.params.len())
                    } else {
                        format!("{} a {}", ass.min_args(), ass.params.len())
                    };
                    return Err(self.erro(
                        call_span,
                        format!(
                            "'{nome}' recebe {esperado} argumento(s), recebeu {} — uso: {}",
                            args.len(),
                            ass.uso()
                        ),
                    ));
                }
                Ok(Expr {
                    kind: ExprKind::Chamada { func, args },
                    span: call_span,
                })
            }
            Tok::Eof => Err(self.erro(span, "expressão incompleta: falta um valor no fim")),
            outro => Err(self.erro(
                span,
                format!("esperado um valor, encontrado {}", outro.describe()),
            )),
        }
    }
}

fn binario(op: OpBinario, a: Expr, b: Expr) -> Expr {
    let span = a.span.unir(b.span);
    Expr {
        kind: ExprKind::Binario {
            op,
            a: Box::new(a),
            b: Box::new(b),
        },
        span,
    }
}

/// Analisa o texto (sem checar tipos).
pub(crate) fn parse(texto: &str) -> Result<Expr, CondError> {
    if texto.trim().is_empty() {
        return Err(CondError {
            mensagem: "condição vazia".into(),
            coluna: 1,
            fim: 2,
            expressao: texto.to_string(),
        });
    }
    let toks = tokenize(texto)?;
    let mut p = Parser { texto, toks, i: 0 };
    let e = p.ou()?;
    let t = p.atual().clone();
    if t.tok != Tok::Eof {
        let dica = match t.tok {
            Tok::RParen => " (parêntese fechando sem abrir)",
            Tok::Ident(_) | Tok::Str(_) | Tok::Num(..) => " (falta 'and', 'or' ou um operador?)",
            _ => "",
        };
        return Err(p.erro(
            Parser::span_tok(&t),
            format!("{} inesperado{dica}", t.tok.describe()),
        ));
    }
    Ok(e)
}

fn tipo_literal(v: &Value) -> Tipo {
    match v {
        Value::Bool(_) => Tipo::Bool,
        Value::Int(_) | Value::Float(_) => Tipo::Num,
        Value::Text(_) => Tipo::Texto,
        Value::Vec3(_) => Tipo::Vetor,
        _ => Tipo::Qualquer,
    }
}

fn compat(esperado: Tipo, real: Tipo) -> bool {
    esperado == Tipo::Qualquer || real == Tipo::Qualquer || esperado == real
}

/// Checa tipos estaticamente e devolve o tipo do resultado.
pub(crate) fn check(e: &Expr, texto: &str) -> Result<Tipo, CondError> {
    let erro = |span: Span, msg: String| CondError {
        mensagem: msg,
        coluna: span.inicio,
        fim: span.fim.max(span.inicio + 1),
        expressao: texto.to_string(),
    };
    match &e.kind {
        ExprKind::Lit(v) => Ok(tipo_literal(v)),
        ExprKind::Chamada { func, args } => {
            let ass = func.assinatura();
            for (i, a) in args.iter().enumerate() {
                let t = check(a, texto)?;
                let p = ass.params[i];
                let ok = match p {
                    ParamKind::EntidadeOuVetor => {
                        matches!(t, Tipo::Texto | Tipo::Vetor | Tipo::Qualquer)
                    }
                    outro => compat(outro.tipo(), t),
                };
                if !ok {
                    return Err(erro(
                        a.span,
                        format!(
                            "argumento {} de '{}' deve ser {} ({}), mas é {}",
                            i + 1,
                            ass.nome,
                            p.tipo().nome(),
                            p.nome(),
                            t.nome()
                        ),
                    ));
                }
                if let ExprKind::Lit(Value::Text(s)) = &a.kind
                    && s.trim().is_empty()
                    && !matches!(p, ParamKind::Texto | ParamKind::Valor)
                {
                    return Err(erro(
                        a.span,
                        format!(
                            "argumento {} de '{}' ({}) está vazio",
                            i + 1,
                            ass.nome,
                            p.nome()
                        ),
                    ));
                }
            }
            Ok(ass.retorno)
        }
        ExprKind::Campo { base, .. } => {
            let t = check(base, texto)?;
            if !compat(Tipo::Vetor, t) {
                return Err(erro(
                    e.span,
                    format!("'.x/.y/.z' só vale para vetores, mas aqui há {}", t.nome()),
                ));
            }
            Ok(Tipo::Num)
        }
        ExprKind::Unario { op, arg } => {
            let t = check(arg, texto)?;
            match op {
                OpUnario::Not => Ok(Tipo::Bool),
                OpUnario::Neg => match t {
                    Tipo::Num | Tipo::Vetor | Tipo::Qualquer => Ok(t),
                    outro => Err(erro(
                        e.span,
                        format!("'-' não se aplica a {}", outro.nome()),
                    )),
                },
            }
        }
        ExprKind::Binario { op, a, b } => {
            let ta = check(a, texto)?;
            let tb = check(b, texto)?;
            match op {
                OpBinario::E | OpBinario::Ou => Ok(Tipo::Bool),
                OpBinario::Igual | OpBinario::Diferente => {
                    let numeros = matches!(ta, Tipo::Num) && matches!(tb, Tipo::Num);
                    if ta != Tipo::Qualquer && tb != Tipo::Qualquer && ta != tb && !numeros {
                        return Err(erro(
                            e.span,
                            format!(
                                "comparação entre {} e {} nunca é verdadeira",
                                ta.nome(),
                                tb.nome()
                            ),
                        ));
                    }
                    Ok(Tipo::Bool)
                }
                OpBinario::Menor
                | OpBinario::MenorIgual
                | OpBinario::Maior
                | OpBinario::MaiorIgual => {
                    let ok = matches!(
                        (ta, tb),
                        (Tipo::Num, Tipo::Num)
                            | (Tipo::Texto, Tipo::Texto)
                            | (Tipo::Qualquer, Tipo::Num | Tipo::Texto | Tipo::Qualquer)
                            | (Tipo::Num | Tipo::Texto, Tipo::Qualquer)
                    );
                    if !ok {
                        return Err(erro(
                            e.span,
                            format!(
                                "'{}' compara números (ou textos), não {} com {}",
                                op.simbolo(),
                                ta.nome(),
                                tb.nome()
                            ),
                        ));
                    }
                    Ok(Tipo::Bool)
                }
                OpBinario::Soma => match (ta, tb) {
                    (Tipo::Texto, _) | (_, Tipo::Texto) => Ok(Tipo::Texto),
                    (Tipo::Num, Tipo::Num) => Ok(Tipo::Num),
                    (Tipo::Vetor, Tipo::Vetor) => Ok(Tipo::Vetor),
                    (Tipo::Qualquer, t) | (t, Tipo::Qualquer) if t != Tipo::Bool => Ok(t),
                    _ => Err(erro(
                        e.span,
                        format!("não dá para somar {} com {}", ta.nome(), tb.nome()),
                    )),
                },
                OpBinario::Sub => match (ta, tb) {
                    (Tipo::Num, Tipo::Num) => Ok(Tipo::Num),
                    (Tipo::Vetor, Tipo::Vetor) => Ok(Tipo::Vetor),
                    (Tipo::Qualquer, t) | (t, Tipo::Qualquer)
                        if matches!(t, Tipo::Num | Tipo::Vetor | Tipo::Qualquer) =>
                    {
                        Ok(t)
                    }
                    _ => Err(erro(
                        e.span,
                        format!("não dá para subtrair {} de {}", tb.nome(), ta.nome()),
                    )),
                },
                OpBinario::Mul => match (ta, tb) {
                    (Tipo::Num, Tipo::Num) => Ok(Tipo::Num),
                    (Tipo::Vetor, Tipo::Num) | (Tipo::Num, Tipo::Vetor) => Ok(Tipo::Vetor),
                    (Tipo::Qualquer, t) | (t, Tipo::Qualquer)
                        if matches!(t, Tipo::Num | Tipo::Vetor | Tipo::Qualquer) =>
                    {
                        Ok(if t == Tipo::Vetor {
                            Tipo::Vetor
                        } else {
                            Tipo::Qualquer
                        })
                    }
                    _ => Err(erro(
                        e.span,
                        format!("não dá para multiplicar {} por {}", ta.nome(), tb.nome()),
                    )),
                },
                OpBinario::Div | OpBinario::Resto => match (ta, tb) {
                    (Tipo::Num, Tipo::Num) => Ok(Tipo::Num),
                    (Tipo::Vetor, Tipo::Num) if *op == OpBinario::Div => Ok(Tipo::Vetor),
                    (Tipo::Qualquer, Tipo::Num | Tipo::Qualquer) | (Tipo::Num, Tipo::Qualquer) => {
                        Ok(Tipo::Qualquer)
                    }
                    _ => Err(erro(
                        e.span,
                        format!(
                            "'{}' não se aplica a {} e {}",
                            op.simbolo(),
                            ta.nome(),
                            tb.nome()
                        ),
                    )),
                },
            }
        }
    }
}
