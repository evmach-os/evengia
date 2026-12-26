//! Linguagem de condições (docs/CONTRACTS.md §9): expressões em texto sobre o estado do mundo,
//! usadas em gatilhos, objetivos, vitória/derrota, roteiros, máquinas, diálogos, interações,
//! música e pela `api` (`Game.Evaluate`).
//!
//! ```text
//! alive("npc1") and not dead("lobo")
//! pos("player").y > 3
//! distance("player", "porta") < 2
//! inside("player", "chegada")
//! var("chaves") >= 2 and has("player", "chave")
//! material_in("agua", "zona1") > 20          // kg
//! temperature_in("forja") > 300               // °C
//! water_depth("vale") > 0.2                   // m
//! time() > 60 or objective("resgate") == "done"
//! count_alive("inimigo") == 0
//! random() < 0.25                             // sorteio determinístico
//! ```
//!
//! - Literais: números (`3`, `2.5`, `1e3`), textos (`"x"` ou `'x'`), `true`, `false`.
//! - Operadores, do mais fraco ao mais forte: `or`/`||`, `and`/`&&`, `not`/`!`, comparações
//!   (`== != < <= > >=`, sem encadear), `+ -`, `* / %`, `-` unário, `.x/.y/.z` de vetores.
//!   `+` com texto concatena. Divisão entre inteiros dá real.
//! - Funções: ver [`FUNCOES`] (nome, parâmetros, tipo e descrição de cada uma).
//! - Nomes de entidade aceitam `@ator`, `@alvo`, `@jogador` e `/id` (global, em prefabs).
//! - Erros (sintaxe, função desconhecida, aridade, tipos incompatíveis, e na avaliação: entidade
//!   ou região que não existe, divisão por zero) vêm com a coluna: [`CondError`].

mod ast;
mod eval;
mod func;
mod lexer;
mod parser;

pub use ast::{Eixo, Expr, ExprKind, OpBinario, OpUnario, Span};
pub use eval::{EvalCtx, iguais, resolver_nome, tipo_casa};
pub use func::{Assinatura, FUNCOES, Func, ParamKind, Tipo};

use crate::rules::GameRules;
use world::{Value, World};

/// Erro numa condição, com a posição (colunas contadas em caracteres, a partir de 1).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("coluna {coluna}: {mensagem}")]
pub struct CondError {
    /// Mensagem.
    pub mensagem: String,
    /// Primeira coluna do trecho com problema.
    pub coluna: u32,
    /// Coluna logo depois do trecho.
    pub fim: u32,
    /// Expressão inteira.
    pub expressao: String,
}

impl CondError {
    /// A expressão com o trecho sublinhado e a mensagem:
    ///
    /// ```text
    /// alve("npc1") and x
    /// ^^^^ função desconhecida 'alve' (você quis dizer 'alive'?)
    /// ```
    pub fn apontar(&self) -> String {
        let ini = self.coluna.saturating_sub(1) as usize;
        let n = (self.fim.saturating_sub(self.coluna)).max(1) as usize;
        let largura = self.expressao.chars().count();
        let n = n.min(largura.saturating_sub(ini).max(1));
        format!(
            "{}\n{}{} {}",
            self.expressao,
            " ".repeat(ini),
            "^".repeat(n),
            self.mensagem
        )
    }
}

/// Condição compilada (texto, árvore e tipo do resultado).
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    /// Texto de origem.
    pub fonte: String,
    /// Árvore.
    pub expr: Expr,
    /// Tipo do resultado.
    pub tipo: Tipo,
}

impl Condition {
    /// Avalia.
    pub fn eval(&self, ctx: &EvalCtx<'_>) -> Result<Value, CondError> {
        eval::avaliar(&self.expr, &self.fonte, ctx)
    }

    /// Avalia como verdadeiro/falso (pela "verdade" do valor).
    pub fn eval_bool(&self, ctx: &EvalCtx<'_>) -> Result<bool, CondError> {
        Ok(self.eval(ctx)?.truthy())
    }
}

/// Analisa sem checar tipos (usado ao renomear ids).
pub(crate) fn parse(texto: &str) -> Result<Expr, CondError> {
    parser::parse(texto)
}

/// Compila: análise léxica e sintática, checagem de nomes, aridade e tipos.
pub fn compile(texto: &str) -> Result<Condition, CondError> {
    let expr = parser::parse(texto)?;
    let tipo = parser::check(&expr, texto)?;
    Ok(Condition {
        fonte: texto.to_string(),
        expr,
        tipo,
    })
}

/// Só confere a expressão (o mesmo que [`compile`], sem guardar a árvore).
pub fn check(texto: &str) -> Result<(), CondError> {
    compile(texto).map(|_| ())
}

/// Compila e avalia sobre o mundo (com o estado do jogo da extensão `jogo`, se houver).
pub fn evaluate(world: &World<GameRules>, texto: &str) -> Result<Value, CondError> {
    let c = compile(texto)?;
    c.eval(&EvalCtx::new(world))
}

/// Compila e avalia como verdadeiro/falso.
pub fn evaluate_bool(world: &World<GameRules>, texto: &str) -> Result<bool, CondError> {
    Ok(evaluate(world, texto)?.truthy())
}

/// Reescreve a expressão em forma canônica (espaços, aspas duplas, parênteses mínimos).
pub fn normalize(texto: &str) -> Result<String, CondError> {
    Ok(parser::parse(texto)?.to_string())
}
