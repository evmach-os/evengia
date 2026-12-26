//! Árvore sintática da linguagem de condições, impressão de volta para texto e visita aos nomes
//! citados (para checar referências e renomear ids de prefab).

use super::func::{Func, ParamKind};
use std::fmt;
use world::Value;

/// Trecho do texto (colunas em caracteres, a partir de 1; `fim` exclusivo).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    /// Primeira coluna.
    pub inicio: u32,
    /// Coluna logo depois do fim.
    pub fim: u32,
}

impl Span {
    /// Junta dois trechos.
    pub fn unir(self, outro: Span) -> Span {
        Span {
            inicio: self.inicio.min(outro.inicio),
            fim: self.fim.max(outro.fim),
        }
    }
}

/// Componente de vetor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eixo {
    /// `.x`
    X,
    /// `.y`
    Y,
    /// `.z`
    Z,
}

/// Operador unário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpUnario {
    /// `-x`
    Neg,
    /// `not x`
    Not,
}

/// Operador binário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpBinario {
    /// `or`
    Ou,
    /// `and`
    E,
    /// `==`
    Igual,
    /// `!=`
    Diferente,
    /// `<`
    Menor,
    /// `<=`
    MenorIgual,
    /// `>`
    Maior,
    /// `>=`
    MaiorIgual,
    /// `+`
    Soma,
    /// `-`
    Sub,
    /// `*`
    Mul,
    /// `/`
    Div,
    /// `%`
    Resto,
}

impl OpBinario {
    /// Símbolo na linguagem.
    pub fn simbolo(self) -> &'static str {
        match self {
            OpBinario::Ou => "or",
            OpBinario::E => "and",
            OpBinario::Igual => "==",
            OpBinario::Diferente => "!=",
            OpBinario::Menor => "<",
            OpBinario::MenorIgual => "<=",
            OpBinario::Maior => ">",
            OpBinario::MaiorIgual => ">=",
            OpBinario::Soma => "+",
            OpBinario::Sub => "-",
            OpBinario::Mul => "*",
            OpBinario::Div => "/",
            OpBinario::Resto => "%",
        }
    }

    /// Precedência (maior liga mais forte).
    pub fn precedencia(self) -> u8 {
        match self {
            OpBinario::Ou => 1,
            OpBinario::E => 2,
            OpBinario::Igual
            | OpBinario::Diferente
            | OpBinario::Menor
            | OpBinario::MenorIgual
            | OpBinario::Maior
            | OpBinario::MaiorIgual => 4,
            OpBinario::Soma | OpBinario::Sub => 5,
            OpBinario::Mul | OpBinario::Div | OpBinario::Resto => 6,
        }
    }

    /// É comparação.
    pub fn eh_comparacao(self) -> bool {
        self.precedencia() == 4
    }
}

/// Nó da árvore.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    /// Conteúdo.
    pub kind: ExprKind,
    /// Trecho do texto de origem.
    pub span: Span,
}

/// Conteúdo de um nó.
#[derive(Clone, Debug, PartialEq)]
pub enum ExprKind {
    /// Literal (booleano, número ou texto).
    Lit(Value),
    /// Chamada de função embutida.
    Chamada {
        /// Função.
        func: Func,
        /// Argumentos.
        args: Vec<Expr>,
    },
    /// Componente de vetor (`pos("p").y`).
    Campo {
        /// Vetor.
        base: Box<Expr>,
        /// Componente.
        eixo: Eixo,
    },
    /// Operação unária.
    Unario {
        /// Operador.
        op: OpUnario,
        /// Operando.
        arg: Box<Expr>,
    },
    /// Operação binária.
    Binario {
        /// Operador.
        op: OpBinario,
        /// Esquerda.
        a: Box<Expr>,
        /// Direita.
        b: Box<Expr>,
    },
}

impl Expr {
    fn precedencia(&self) -> u8 {
        match &self.kind {
            ExprKind::Binario { op, .. } => op.precedencia(),
            ExprKind::Unario {
                op: OpUnario::Not, ..
            } => 3,
            ExprKind::Unario {
                op: OpUnario::Neg, ..
            } => 7,
            ExprKind::Lit(Value::Int(i)) if *i < 0 => 7,
            ExprKind::Lit(Value::Float(f)) if *f < 0.0 => 7,
            _ => 8,
        }
    }

    /// Visita os textos literais passados a parâmetros que nomeiam algo (entidade, região,
    /// objetivo...), permitindo trocá-los.
    pub fn visit_names_mut(&mut self, f: &mut dyn FnMut(ParamKind, &mut String)) {
        match &mut self.kind {
            ExprKind::Lit(_) => {}
            ExprKind::Chamada { func, args } => {
                let params = func.assinatura().params;
                for (i, a) in args.iter_mut().enumerate() {
                    let kind = params.get(i).map(|k| match k {
                        ParamKind::EntidadeOuVetor => ParamKind::Entidade,
                        outro => *outro,
                    });
                    if let (Some(k), ExprKind::Lit(Value::Text(s))) = (kind, &mut a.kind) {
                        f(k, s);
                        continue;
                    }
                    a.visit_names_mut(f);
                }
            }
            ExprKind::Campo { base, .. } => base.visit_names_mut(f),
            ExprKind::Unario { arg, .. } => arg.visit_names_mut(f),
            ExprKind::Binario { a, b, .. } => {
                a.visit_names_mut(f);
                b.visit_names_mut(f);
            }
        }
    }

    /// Visita os nomes citados (sem alterar).
    pub fn visit_names(&self, f: &mut dyn FnMut(ParamKind, &str, Span)) {
        match &self.kind {
            ExprKind::Lit(_) => {}
            ExprKind::Chamada { func, args } => {
                let params = func.assinatura().params;
                for (i, a) in args.iter().enumerate() {
                    if let (Some(kind), ExprKind::Lit(Value::Text(s))) = (params.get(i), &a.kind) {
                        let k = match kind {
                            ParamKind::EntidadeOuVetor => ParamKind::Entidade,
                            outro => *outro,
                        };
                        f(k, s, a.span);
                    } else {
                        a.visit_names(f);
                    }
                }
            }
            ExprKind::Campo { base, .. } => base.visit_names(f),
            ExprKind::Unario { arg, .. } => arg.visit_names(f),
            ExprKind::Binario { a, b, .. } => {
                a.visit_names(f);
                b.visit_names(f);
            }
        }
    }

    /// Chama `f` em todos os nós (pré-ordem).
    pub fn walk(&self, f: &mut dyn FnMut(&Expr)) {
        f(self);
        match &self.kind {
            ExprKind::Lit(_) => {}
            ExprKind::Chamada { args, .. } => args.iter().for_each(|a| a.walk(f)),
            ExprKind::Campo { base, .. } => base.walk(f),
            ExprKind::Unario { arg, .. } => arg.walk(f),
            ExprKind::Binario { a, b, .. } => {
                a.walk(f);
                b.walk(f);
            }
        }
    }
}

fn escrever_texto(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    f.write_str("\"")?;
    for c in s.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\t' => f.write_str("\\t")?,
            '\r' => f.write_str("\\r")?,
            outro => write!(f, "{outro}")?,
        }
    }
    f.write_str("\"")
}

fn escrever_filho(f: &mut fmt::Formatter<'_>, e: &Expr, minimo: u8) -> fmt::Result {
    if e.precedencia() < minimo {
        write!(f, "({e})")
    } else {
        write!(f, "{e}")
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            ExprKind::Lit(v) => match v {
                Value::Bool(b) => write!(f, "{b}"),
                Value::Int(i) => write!(f, "{i}"),
                Value::Float(x) => {
                    let s = format!("{x:?}");
                    f.write_str(&s)
                }
                Value::Text(s) => escrever_texto(f, s),
                Value::Vec3(v) => write!(f, "vec({:?}, {:?}, {:?})", v.x, v.y, v.z),
                outro => write!(f, "{outro}"),
            },
            ExprKind::Chamada { func, args } => {
                write!(f, "{}(", func.nome())?;
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    write!(f, "{a}")?;
                }
                f.write_str(")")
            }
            ExprKind::Campo { base, eixo } => {
                escrever_filho(f, base, 8)?;
                f.write_str(match eixo {
                    Eixo::X => ".x",
                    Eixo::Y => ".y",
                    Eixo::Z => ".z",
                })
            }
            ExprKind::Unario { op, arg } => match op {
                OpUnario::Not => {
                    f.write_str("not ")?;
                    escrever_filho(f, arg, 3)
                }
                OpUnario::Neg => {
                    f.write_str("-")?;
                    escrever_filho(f, arg, 7)
                }
            },
            ExprKind::Binario { op, a, b } => {
                let p = op.precedencia();
                let (min_a, min_b) = if op.eh_comparacao() {
                    (p + 1, p + 1)
                } else {
                    (p, p + 1)
                };
                escrever_filho(f, a, min_a)?;
                write!(f, " {} ", op.simbolo())?;
                escrever_filho(f, b, min_b)
            }
        }
    }
}
