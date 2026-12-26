//! Análise estática de uma fase ([`analyze`]): sem rodar a simulação, descobre o que é
//! logicamente alcançável a partir das regras declaradas.
//!
//! - **Referências quebradas** e erros de sintaxe (com a coluna), via a validação das regras.
//! - **Falta de vitória ou derrota** (a construção assistida exige ao menos uma de cada,
//!   alcançável).
//! - **Ciclos de dependência** entre objetivos (por `depende_de` e por condições de conclusão
//!   que exigem outro objetivo concluído), com o caminho exato (`a → b → a`).
//! - **Objetivos bloqueados**: ponto fixo sobre os fatos que as regras conseguem produzir
//!   (objetivos concluídos, itens dados, variáveis escritas, diálogos e roteiros iniciados,
//!   estados de máquina alcançados). Um objetivo é alcançável se as dependências são e se a
//!   condição de conclusão pode ficar verdadeira (ou se algum efeito alcançável o conclui).
//! - **Condições impossíveis**: avaliação abstrata (pode ser verdadeira / pode ser falsa) com
//!   intervalos para números (`time() < 0`, `random() > 1`), variáveis que nunca mudam,
//!   itens nunca dados e contradições numa conjunção (`var("a") > 5 and var("a") < 3`,
//!   `objective("x") == "done" and objective("x") == "failed"`).
//!
//! O espaço (posições, gatilhos) e a física são considerados capazes de tudo: a análise é
//! lógica. Variáveis lidas e nunca escritas pelas regras ficam com o valor inicial (um script
//! poderia mudá-las; isso vira aviso).

use crate::cond::{self, Expr, ExprKind, Func, OpBinario, OpUnario};
use crate::rules::{AcaoRoteiro, Dialogo, Effect, Final, GameRules, Objetivo, validate_rules};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use world::{EntityKind, PrefabLibrary, Scene, Value, ValueMap, World, resolve_scene};

/// Gravidade de um problema.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gravidade {
    /// Impede a fase de funcionar (ou de ser aceita pela construção assistida).
    Erro,
    /// Merece atenção.
    Aviso,
}

/// Problema encontrado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problema {
    /// Gravidade.
    pub gravidade: Gravidade,
    /// Código estável (`ciclo-objetivos`, `objetivo-inalcancavel`, `sem-vitoria`...).
    pub codigo: &'static str,
    /// Onde (`objetivos[1] 'abrir'.depende_de`, `vitoria[0] 'fuga'.condicoes[0]`).
    pub local: String,
    /// Mensagem.
    pub mensagem: String,
    /// Coluna dentro da condição, quando é numa condição.
    pub coluna: Option<u32>,
}

impl fmt::Display for Problema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let g = match self.gravidade {
            Gravidade::Erro => "erro",
            Gravidade::Aviso => "aviso",
        };
        write!(f, "{g}[{}] {}", self.codigo, self.local)?;
        if let Some(c) = self.coluna {
            write!(f, " (coluna {c})")?;
        }
        write!(f, ": {}", self.mensagem)
    }
}

/// Resultado da análise.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnaliseFase {
    /// Problemas, erros primeiro.
    pub problemas: Vec<Problema>,
    /// Objetivos alcançáveis, na ordem em que ficam concluídos.
    pub ordem_objetivos: Vec<String>,
    /// Objetivos que não podem ser concluídos, com o motivo.
    pub objetivos_bloqueados: Vec<(String, String)>,
    /// Ciclos de dependência entre objetivos.
    pub ciclos: Vec<Vec<String>>,
    /// Alguma condição de vitória é alcançável.
    pub vitoria_alcancavel: bool,
    /// Alguma condição de derrota é alcançável.
    pub derrota_alcancavel: bool,
    /// Ids das condições de vitória alcançáveis.
    pub vitorias: Vec<String>,
    /// Ids das condições de derrota alcançáveis.
    pub derrotas: Vec<String>,
    /// Cena só de simulação: sem objetivos, vitória nem derrota (não há partida a analisar; a
    /// falta de vitória e derrota não é problema).
    pub simulacao: bool,
}

/// A seção de jogo não declara partida (nenhum objetivo, vitória ou derrota): cena de simulação.
pub fn eh_simulacao(regras: &GameRules) -> bool {
    regras.objetivos.is_empty() && regras.vitoria.is_empty() && regras.derrota.is_empty()
}

impl AnaliseFase {
    /// Sem erros.
    pub fn ok(&self) -> bool {
        !self
            .problemas
            .iter()
            .any(|p| p.gravidade == Gravidade::Erro)
    }

    /// Erros.
    pub fn erros(&self) -> impl Iterator<Item = &Problema> {
        self.problemas
            .iter()
            .filter(|p| p.gravidade == Gravidade::Erro)
    }

    /// Avisos.
    pub fn avisos(&self) -> impl Iterator<Item = &Problema> {
        self.problemas
            .iter()
            .filter(|p| p.gravidade == Gravidade::Aviso)
    }

    /// Relatório em texto.
    pub fn relatorio(&self) -> String {
        let mut s = String::new();
        if self.simulacao {
            s.push_str("cena de simulação (sem objetivos, vitória nem derrota): não há partida\n");
            for p in &self.problemas {
                s.push_str(&format!("  {p}\n"));
            }
            return s;
        }
        s.push_str(&format!(
            "vitória alcançável: {} {:?}; derrota alcançável: {} {:?}\n",
            if self.vitoria_alcancavel {
                "sim"
            } else {
                "NÃO"
            },
            self.vitorias,
            if self.derrota_alcancavel {
                "sim"
            } else {
                "NÃO"
            },
            self.derrotas
        ));
        s.push_str(&format!(
            "ordem dos objetivos: {}\n",
            self.ordem_objetivos.join(" → ")
        ));
        for p in &self.problemas {
            s.push_str(&format!("  {p}\n"));
        }
        s
    }
}

/// O que se sabe além das regras: entidades da cena e variáveis iniciais.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContextoAnalise {
    /// Ids de entidade (para conferir referências; `None` = não confere).
    pub entidades: Option<BTreeSet<String>>,
    /// Variáveis iniciais da cena.
    pub variaveis: ValueMap,
}

/// Analisa só as regras.
pub fn analyze(regras: &GameRules) -> AnaliseFase {
    analyze_with(regras, &ContextoAnalise::default())
}

/// Analisa a cena como o mundo a roda: a seção de jogo da cena junto com a dos prefabs que ela
/// usa (expandidos por uma biblioteca só com os prefabs em memória). Quando a cena usa prefabs
/// de arquivo, prefira [`analyze_scene_in`] com a biblioteca do projeto: sem ela, as regras
/// desses prefabs ficam de fora.
pub fn analyze_scene(cena: &Scene<GameRules>) -> AnaliseFase {
    let mut lib = PrefabLibrary::<GameRules>::new(None);
    analyze_scene_in(cena, &mut lib)
}

/// Analisa a cena com a biblioteca de prefabs dada (a do projeto: `Project::prefab_library`):
/// prefabs expandidos com a seção de jogo deles e regiões montadas (as mesmas regras que o
/// mundo combina ao montar), entidades de topo e de dentro das instâncias, variáveis iniciais
/// combinadas. Se os prefabs não resolverem, analisa só a seção da cena e avisa
/// (`prefabs-nao-resolvem`).
pub fn analyze_scene_in(
    cena: &Scene<GameRules>,
    lib: &mut PrefabLibrary<GameRules>,
) -> AnaliseFase {
    let usa_prefabs = !cena.referencias.is_empty()
        || cena
            .entidades
            .iter()
            .any(|e| matches!(e.kind, EntityKind::Prefab { .. }));
    let resolvida = if usa_prefabs {
        Some(resolve_scene(cena, lib))
    } else {
        None
    };
    match resolvida {
        Some(Ok(res)) => {
            let mut ids: BTreeSet<String> = res.entidades.iter().map(|e| e.id.clone()).collect();
            ids.extend(res.grupos.keys().cloned());
            ids.extend(cena.entity_ids());
            let mut variaveis = res.variaveis;
            for (k, v) in &cena.variaveis {
                variaveis.entry(k.clone()).or_insert_with(|| v.clone());
            }
            analyze_with(
                &res.game,
                &ContextoAnalise {
                    entidades: Some(ids),
                    variaveis,
                },
            )
        }
        outro => {
            let mut a = analyze_with(
                &cena.game,
                &ContextoAnalise {
                    entidades: Some(cena.entity_ids()),
                    variaveis: cena.variaveis.clone(),
                },
            );
            if let Some(Err(e)) = outro {
                a.problemas.push(Problema {
                    gravidade: Gravidade::Aviso,
                    codigo: "prefabs-nao-resolvem",
                    local: "entidades".into(),
                    mensagem: format!(
                        "os prefabs da cena não resolvem ({e}); só a seção de jogo da própria cena foi analisada"
                    ),
                    coluna: None,
                });
            }
            a
        }
    }
}

/// Analisa o mundo montado (regras combinadas com prefabs e regiões; entidades vivas, as da
/// cena autoral e as escondidas pelo jogo; variáveis atuais).
pub fn analyze_world(w: &World<GameRules>) -> AnaliseFase {
    let mut entidades: BTreeSet<String> = w.entities.keys().cloned().collect();
    entidades.extend(w.scene.entity_ids());
    if let Some(rt) = w.extension::<crate::GameRuntime>() {
        entidades.extend(rt.estado.escondidas.keys().cloned());
    }
    analyze_with(
        &w.game,
        &ContextoAnalise {
            entidades: Some(entidades),
            variaveis: w.vars.as_map().clone(),
        },
    )
}

// ---------------------------------------------------------------------------------------------
// Fatos e avaliação abstrata
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
struct Fatos {
    feitos: Vec<String>,
    ativaveis: BTreeSet<String>,
    falhaveis: BTreeSet<String>,
    concluiveis: BTreeSet<String>,
    itens: BTreeSet<String>,
    vars: BTreeSet<String>,
    dialogos: BTreeSet<String>,
    roteiros: BTreeSet<String>,
    estados: BTreeSet<(String, String)>,
    nos: BTreeSet<(String, String)>,
    vitorias: BTreeSet<String>,
    derrotas: BTreeSet<String>,
}

impl Fatos {
    fn feito(&self, id: &str) -> bool {
        self.feitos.iter().any(|x| x == id)
    }
}

type Faixa = (f64, f64);

const INF: f64 = f64::INFINITY;

fn limpo(s: &str) -> &str {
    s.strip_prefix('/').unwrap_or(s)
}

fn lit_texto(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Lit(Value::Text(s)) => Some(s),
        _ => None,
    }
}

fn lit_num(e: &Expr) -> Option<f64> {
    match &e.kind {
        ExprKind::Lit(v) => v.as_f64(),
        _ => None,
    }
}

fn eh_lit(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Lit(_))
}

fn achatar_e<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
    match &e.kind {
        ExprKind::Binario {
            op: OpBinario::E,
            a,
            b,
        } => {
            achatar_e(a, out);
            achatar_e(b, out);
        }
        _ => out.push(e),
    }
}

fn espelhar(op: OpBinario) -> OpBinario {
    match op {
        OpBinario::Menor => OpBinario::Maior,
        OpBinario::MenorIgual => OpBinario::MaiorIgual,
        OpBinario::Maior => OpBinario::Menor,
        OpBinario::MaiorIgual => OpBinario::MenorIgual,
        outro => outro,
    }
}

/// Restrição `atomo op literal` como intervalo.
fn restricao(op: OpBinario, v: f64) -> Option<Faixa> {
    const E: f64 = 1e-9;
    Some(match op {
        OpBinario::Igual => (v, v),
        OpBinario::Menor => (-INF, v - E),
        OpBinario::MenorIgual => (-INF, v),
        OpBinario::Maior => (v + E, INF),
        OpBinario::MaiorIgual => (v, INF),
        _ => return None,
    })
}

struct Analisador<'a> {
    r: &'a GameRules,
    iniciais: ValueMap,
    inv_inicial: BTreeMap<String, u32>,
}

impl Analisador<'_> {
    fn objetivo(&self, id: &str) -> Option<&Objetivo> {
        self.r.objetivo(limpo(id))
    }

    fn valor_inicial(&self, nome: &str) -> Value {
        self.iniciais.get(nome).cloned().unwrap_or(Value::Int(0))
    }

    /// Faixa possível de uma expressão numérica.
    fn faixa(&self, f: &Fatos, e: &Expr) -> Faixa {
        match &e.kind {
            ExprKind::Lit(v) => match v.as_f64() {
                Some(x) => (x, x),
                None => (-INF, INF),
            },
            ExprKind::Chamada { func, args } => match func {
                Func::Time
                | Func::Step
                | Func::Distance
                | Func::CountAlive
                | Func::CountIn
                | Func::Occupants
                | Func::ParticlesIn
                | Func::MaterialIn
                | Func::BurningIn
                | Func::Health
                | Func::WaterDepth
                | Func::Sqrt
                | Func::Abs
                | Func::Deaths => (0.0, INF),
                Func::Random => (0.0, 1.0 - 1e-12),
                Func::MoistureIn | Func::DanoDe | Func::Sujeira | Func::Molhado => (0.0, 1.0),
                Func::Hour => (0.0, 24.0),
                Func::TemperatureIn => (-273.15, INF),
                Func::Quantity => {
                    let item = args.get(1).and_then(lit_texto).unwrap_or("");
                    let ini = self.inv_inicial.get(item).copied().unwrap_or(0) as f64;
                    if f.itens.contains(item) || lit_texto(&args[1]).is_none() {
                        (0.0, INF)
                    } else {
                        (0.0, ini)
                    }
                }
                Func::Var => match args.first().and_then(lit_texto) {
                    Some(n) if !f.vars.contains(n) => {
                        let v = if self.iniciais.contains_key(n) {
                            self.valor_inicial(n)
                        } else {
                            match args.get(1) {
                                Some(p) => match &p.kind {
                                    ExprKind::Lit(v) => v.clone(),
                                    _ => return (-INF, INF),
                                },
                                None => Value::Int(0),
                            }
                        };
                        match v.as_f64() {
                            Some(x) => (x, x),
                            None => (-INF, INF),
                        }
                    }
                    _ => (-INF, INF),
                },
                Func::Min | Func::Max | Func::Clamp | Func::Floor | Func::Ceil | Func::Round => {
                    (-INF, INF)
                }
                _ => (-INF, INF),
            },
            ExprKind::Unario {
                op: OpUnario::Neg,
                arg,
            } => {
                let (a, b) = self.faixa(f, arg);
                (-b, -a)
            }
            ExprKind::Binario { op, a, b } => {
                let (a0, a1) = self.faixa(f, a);
                let (b0, b1) = self.faixa(f, b);
                match op {
                    OpBinario::Soma => (a0 + b0, a1 + b1),
                    OpBinario::Sub => (a0 - b1, a1 - b0),
                    OpBinario::Mul => {
                        let c = [a0 * b0, a0 * b1, a1 * b0, a1 * b1];
                        if c.iter().any(|x| x.is_nan()) {
                            (-INF, INF)
                        } else {
                            (
                                c.iter().copied().fold(INF, f64::min),
                                c.iter().copied().fold(-INF, f64::max),
                            )
                        }
                    }
                    _ => (-INF, INF),
                }
            }
            _ => (-INF, INF),
        }
    }

    /// Valor de texto/bool constante de uma expressão, se ela nunca muda.
    fn constante(&self, f: &Fatos, e: &Expr) -> Option<Value> {
        match &e.kind {
            ExprKind::Lit(v) => Some(v.clone()),
            ExprKind::Chamada {
                func: Func::Var,
                args,
            } => {
                let n = lit_texto(&args[0])?;
                if f.vars.contains(n) {
                    return None;
                }
                if self.iniciais.contains_key(n) {
                    return Some(self.valor_inicial(n));
                }
                match args.get(1) {
                    Some(p) => match &p.kind {
                        ExprKind::Lit(v) => Some(v.clone()),
                        _ => None,
                    },
                    None => Some(Value::Int(0)),
                }
            }
            _ => None,
        }
    }

    /// (pode ser verdadeira, pode ser falsa).
    fn abs(&self, f: &Fatos, e: &Expr) -> (bool, bool) {
        match &e.kind {
            ExprKind::Lit(v) => (v.truthy(), !v.truthy()),
            ExprKind::Unario {
                op: OpUnario::Not,
                arg,
            } => {
                let (v, fl) = self.abs(f, arg);
                (fl, v)
            }
            ExprKind::Binario {
                op: OpBinario::E, ..
            } => {
                let mut folhas = Vec::new();
                achatar_e(e, &mut folhas);
                let mut v = true;
                let mut fl = false;
                for x in &folhas {
                    let (a, b) = self.abs(f, x);
                    v &= a;
                    fl |= b;
                }
                if v && self.contradicao(f, &folhas).is_some() {
                    v = false;
                }
                (v, fl)
            }
            ExprKind::Binario {
                op: OpBinario::Ou,
                a,
                b,
            } => {
                let (av, af) = self.abs(f, a);
                let (bv, bf) = self.abs(f, b);
                (av || bv, af && bf)
            }
            ExprKind::Binario { op, a, b }
                if matches!(op, OpBinario::Igual | OpBinario::Diferente) =>
            {
                let (v, fl) = self.igualdade(f, a, b);
                if *op == OpBinario::Igual {
                    (v, fl)
                } else {
                    (fl, v)
                }
            }
            ExprKind::Binario { op, a, b } if op.eh_comparacao() => {
                let (a0, a1) = self.faixa(f, a);
                let (b0, b1) = self.faixa(f, b);
                match op {
                    OpBinario::Menor => (a0 < b1, a1 >= b0),
                    OpBinario::MenorIgual => (a0 <= b1, a1 > b0),
                    OpBinario::Maior => (a1 > b0, a0 <= b1),
                    OpBinario::MaiorIgual => (a1 >= b0, a0 < b1),
                    _ => (true, true),
                }
            }
            ExprKind::Chamada { func, args } => match func {
                Func::ObjectivesDone => {
                    let todos = self
                        .r
                        .objetivos
                        .iter()
                        .filter(|o| !o.opcional)
                        .all(|o| f.feito(&o.id));
                    (todos, true)
                }
                Func::Has => {
                    let item = args.get(1).and_then(lit_texto);
                    match item {
                        Some(i) => {
                            let n = args.get(2).and_then(lit_num).unwrap_or(1.0);
                            let ini = self.inv_inicial.get(i).copied().unwrap_or(0) as f64;
                            (f.itens.contains(i) || ini >= n, true)
                        }
                        None => (true, true),
                    }
                }
                Func::Var => match self.constante(f, e) {
                    Some(v) => (v.truthy(), !v.truthy()),
                    None => (true, true),
                },
                _ => (true, true),
            },
            _ => (true, true),
        }
    }

    fn igualdade(&self, f: &Fatos, a: &Expr, b: &Expr) -> (bool, bool) {
        let (atomo, lit) = if eh_lit(b) { (a, b) } else { (b, a) };
        if let (ExprKind::Chamada { func, args }, Some(t)) = (&atomo.kind, lit_texto(lit)) {
            match func {
                Func::Objective => {
                    let Some(id) = args.first().and_then(lit_texto).map(limpo) else {
                        return (true, true);
                    };
                    let Some(o) = self.objetivo(id) else {
                        return (false, true);
                    };
                    return match t {
                        "done" => (f.feito(id), true),
                        "failed" => (f.falhaveis.contains(id), true),
                        "active" => (f.ativaveis.contains(id), true),
                        "locked" => (!o.depende_de.is_empty(), true),
                        _ => (false, true),
                    };
                }
                Func::State => {
                    let Some(m) = args.first().and_then(lit_texto).map(limpo) else {
                        return (true, true);
                    };
                    let possivel = f.estados.contains(&(m.to_string(), t.to_string()));
                    let so_um = f.estados.iter().filter(|(x, _)| x == m).count() <= 1;
                    return (possivel, !(possivel && so_um));
                }
                Func::Dialog => {
                    return (t.is_empty() || f.dialogos.contains(t), true);
                }
                _ => {}
            }
        }
        if let (Some(x), Some(y)) = (self.constante(f, a), self.constante(f, b)) {
            let eq = cond::iguais(&x, &y);
            return (eq, !eq);
        }
        let (a0, a1) = self.faixa(f, a);
        let (b0, b1) = self.faixa(f, b);
        let numericos = a0 > -INF || a1 < INF || b0 > -INF || b1 < INF;
        if numericos {
            let cruza = a0 <= b1 && b0 <= a1;
            let mesmo_ponto = a0 == a1 && b0 == b1 && a0 == b0;
            return (cruza, !mesmo_ponto);
        }
        (true, true)
    }

    /// Contradição numa conjunção: restrições incompatíveis sobre o mesmo átomo.
    fn contradicao(&self, f: &Fatos, folhas: &[&Expr]) -> Option<String> {
        let mut faixas: BTreeMap<String, Faixa> = BTreeMap::new();
        let mut iguais: BTreeMap<String, String> = BTreeMap::new();
        let mut diferentes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for x in folhas {
            let ExprKind::Binario { op, a, b } = &x.kind else {
                continue;
            };
            if !op.eh_comparacao() {
                continue;
            }
            let (atomo, lit, op) = if eh_lit(b) && !eh_lit(a) {
                (a, b, *op)
            } else if eh_lit(a) && !eh_lit(b) {
                (b, a, espelhar(*op))
            } else {
                continue;
            };
            let chave = atomo.to_string();
            if let Some(t) = lit_texto(lit) {
                match op {
                    OpBinario::Igual => {
                        if let Some(outro) = iguais.get(&chave)
                            && outro != t
                        {
                            return Some(format!("{chave} não pode ser \"{outro}\" e \"{t}\""));
                        }
                        if diferentes.get(&chave).is_some_and(|d| d.contains(t)) {
                            return Some(format!("{chave} == \"{t}\" e != \"{t}\""));
                        }
                        iguais.insert(chave, t.to_string());
                    }
                    OpBinario::Diferente => {
                        if iguais.get(&chave).is_some_and(|i| i == t) {
                            return Some(format!("{chave} == \"{t}\" e != \"{t}\""));
                        }
                        diferentes.entry(chave).or_default().insert(t.to_string());
                    }
                    _ => {}
                }
                continue;
            }
            let Some(v) = lit_num(lit) else {
                continue;
            };
            let Some((lo, hi)) = restricao(op, v) else {
                continue;
            };
            let base = faixas
                .get(&chave)
                .copied()
                .unwrap_or_else(|| self.faixa(f, atomo));
            let nova = (base.0.max(lo), base.1.min(hi));
            if nova.0 > nova.1 {
                return Some(format!(
                    "as restrições sobre {chave} não têm valor em comum"
                ));
            }
            faixas.insert(chave, nova);
        }
        None
    }

    fn pode(&self, f: &Fatos, texto: &str) -> (bool, bool) {
        match cond::compile(texto) {
            Ok(c) => self.abs(f, &c.expr),
            Err(_) => (false, true),
        }
    }

    fn pode_opt(&self, f: &Fatos, texto: Option<&String>) -> bool {
        texto.is_none_or(|t| self.pode(f, t).0)
    }

    /// Por que a condição não pode ficar verdadeira (com a coluna do trecho).
    fn explicar(&self, f: &Fatos, texto: &str) -> (String, Option<u32>) {
        let c = match cond::compile(texto) {
            Ok(c) => c,
            Err(e) => return (format!("condição inválida: {e}"), Some(e.coluna)),
        };
        let mut folhas = Vec::new();
        achatar_e(&c.expr, &mut folhas);
        for x in &folhas {
            if self.abs(f, x).0 {
                continue;
            }
            return (self.descrever(f, x), Some(x.span.inicio));
        }
        if let Some(m) = self.contradicao(f, &folhas) {
            return (format!("condições contraditórias: {m}"), Some(1));
        }
        (format!("'{texto}' nunca é verdadeira"), Some(1))
    }

    fn faixa_texto(&self, f: &Fatos, e: &Expr) -> String {
        let (a, b) = self.faixa(f, e);
        let n = |v: f64| {
            if v == INF {
                "∞".to_string()
            } else if v == -INF {
                "-∞".to_string()
            } else {
                format!("{}", (v * 1e6).round() / 1e6)
            }
        };
        if a == b {
            format!("{e} vale sempre {}", n(a))
        } else {
            format!("{e} fica em [{}, {}]", n(a), n(b))
        }
    }

    fn descrever(&self, f: &Fatos, x: &Expr) -> String {
        if let ExprKind::Binario {
            op: OpBinario::Ou,
            a,
            b,
        } = &x.kind
        {
            return format!("{}; e {}", self.descrever(f, a), self.descrever(f, b));
        }
        let mut var_parada: Option<String> = None;
        let mut objetivo: Option<(String, String)> = None;
        let mut item: Option<String> = None;
        x.walk(&mut |n| {
            if let ExprKind::Chamada { func, args } = &n.kind {
                match func {
                    Func::Var => {
                        if let Some(v) = args.first().and_then(lit_texto)
                            && !f.vars.contains(v)
                        {
                            var_parada.get_or_insert(v.to_string());
                        }
                    }
                    Func::Has | Func::Quantity => {
                        if let Some(i) = args.get(1).and_then(lit_texto)
                            && !f.itens.contains(i)
                        {
                            item.get_or_insert(i.to_string());
                        }
                    }
                    Func::Objective => {
                        if let Some(o) = args.first().and_then(lit_texto) {
                            objetivo.get_or_insert((o.to_string(), String::new()));
                        }
                    }
                    _ => {}
                }
            }
        });
        if let ExprKind::Binario { a, b, .. } = &x.kind
            && let Some((o, _)) = &objetivo
        {
            let t = lit_texto(a).or_else(|| lit_texto(b)).unwrap_or("");
            let o = limpo(o);
            if self.objetivo(o).is_none() {
                return format!("o objetivo '{o}' não existe");
            }
            return match t {
                "done" => format!("o objetivo '{o}' nunca é concluído"),
                "failed" => format!("o objetivo '{o}' nunca falha"),
                "active" => format!("o objetivo '{o}' nunca fica ativo"),
                outro => format!("objetivos não têm a situação \"{outro}\""),
            };
        }
        if let ExprKind::Chamada {
            func: Func::ObjectivesDone,
            ..
        } = &x.kind
        {
            let faltam: Vec<&str> = self
                .r
                .objetivos
                .iter()
                .filter(|o| !o.opcional && !f.feito(&o.id))
                .map(|o| o.id.as_str())
                .collect();
            return format!(
                "nem todos os objetivos obrigatórios podem ser concluídos (faltam: {})",
                faltam.join(", ")
            );
        }
        if let Some(i) = item {
            return format!(
                "'{x}' exige o item '{i}', que nunca é dado (nenhum DarItem nem inventário inicial)"
            );
        }
        if let Some(v) = var_parada {
            return format!(
                "'{x}' depende da variável '{v}', que nenhuma regra muda (fica em {}); só um script poderia",
                self.valor_inicial(&v)
            );
        }
        if let ExprKind::Binario { a, b, .. } = &x.kind {
            for lado in [a, b] {
                if let ExprKind::Chamada {
                    func: Func::State,
                    args,
                } = &lado.kind
                {
                    let m = args.first().and_then(lit_texto).unwrap_or("");
                    let e = lit_texto(a).or_else(|| lit_texto(b)).unwrap_or("");
                    return format!("a máquina '{m}' nunca chega ao estado '{e}'");
                }
            }
        }
        if let ExprKind::Binario { op, a, b } = &x.kind
            && op.eh_comparacao()
        {
            let lados: Vec<String> = [a, b]
                .iter()
                .filter(|l| !eh_lit(l))
                .map(|l| self.faixa_texto(f, l))
                .collect();
            if !lados.is_empty() {
                return format!("'{x}' nunca é verdadeira: {}", lados.join(" e "));
            }
        }
        format!("'{x}' nunca é verdadeira")
    }

    // ---- ponto fixo ------------------------------------------------------------------------

    fn aplicar(&self, f: &mut Fatos, efeitos: &[Effect]) {
        for e in efeitos {
            match e {
                Effect::ConcluirObjetivo { id } => {
                    f.concluiveis.insert(limpo(id).to_string());
                }
                Effect::FalharObjetivo { id } => {
                    f.falhaveis.insert(limpo(id).to_string());
                }
                Effect::DarItem { item, .. } => {
                    f.itens.insert(item.clone());
                }
                Effect::DefinirVar { nome, .. }
                | Effect::SomarVar { nome, .. }
                | Effect::ApagarVar { nome } => {
                    f.vars.insert(nome.clone());
                }
                Effect::IniciarDialogo { id } => {
                    f.dialogos.insert(limpo(id).to_string());
                }
                Effect::IniciarRoteiro { id } => {
                    f.roteiros.insert(limpo(id).to_string());
                }
                Effect::IrPara { maquina, estado } => {
                    f.estados
                        .insert((limpo(maquina).to_string(), estado.clone()));
                }
                Effect::Vencer { saida, .. } => {
                    f.vitorias.insert("efeito".into());
                    self.aplicar(f, &saida.efeitos);
                }
                Effect::Perder { saida, .. } => {
                    f.derrotas.insert("efeito".into());
                    self.aplicar(f, &saida.efeitos);
                }
                Effect::Se {
                    condicao,
                    entao,
                    senao,
                } => {
                    let (v, fl) = self.pode(f, condicao);
                    if v {
                        self.aplicar(f, entao);
                    }
                    if fl {
                        self.aplicar(f, senao);
                    }
                }
                _ => {}
            }
        }
    }

    fn final_possivel(&self, f: &Fatos, fi: &Final) -> bool {
        if fi.condicoes.is_empty() {
            return false;
        }
        if fi.qualquer {
            fi.condicoes.iter().any(|c| self.pode(f, c).0)
        } else {
            let texto = fi
                .condicoes
                .iter()
                .map(|c| format!("({c})"))
                .collect::<Vec<_>>()
                .join(" and ");
            fi.condicoes.iter().all(|c| self.pode(f, c).0) && self.pode(f, &texto).0
        }
    }

    fn dialogo(&self, f: &mut Fatos, d: &Dialogo) {
        let Some(inicio) = d.no_inicial() else {
            return;
        };
        let mut pilha = vec![inicio.to_string()];
        let mut vistos = BTreeSet::new();
        while let Some(id) = pilha.pop() {
            if !vistos.insert(id.clone()) {
                continue;
            }
            let Some(n) = d.no(&id) else {
                continue;
            };
            f.nos.insert((d.id.clone(), id.clone()));
            let (pode_v, pode_f) = match &n.condicao {
                Some(c) => self.pode(f, c),
                None => (true, false),
            };
            if pode_f && let Some(p) = &n.proximo {
                pilha.push(p.clone());
            }
            if !pode_v {
                continue;
            }
            self.aplicar(f, &n.efeitos);
            let mut alguma = false;
            for o in &n.opcoes {
                if self.pode_opt(f, o.condicao.as_ref()) {
                    alguma = true;
                    self.aplicar(f, &o.efeitos);
                    if let Some(p) = &o.proximo {
                        pilha.push(p.clone());
                    }
                }
            }
            if (n.opcoes.is_empty() || !alguma)
                && let Some(p) = &n.proximo
            {
                pilha.push(p.clone());
            }
        }
        self.aplicar(f, &d.ao_terminar);
    }

    fn rodada(&self, f: &mut Fatos) {
        let r = self.r;
        for g in &r.gatilhos {
            if !self.pode_opt(f, g.se.as_ref()) {
                continue;
            }
            self.aplicar(f, &g.ao_entrar);
            self.aplicar(f, &g.ao_sair);
            if let Some(p) = &g.ao_permanecer {
                self.aplicar(f, &p.efeitos);
            }
            if g.condicao.as_ref().is_some_and(|c| self.pode(f, c).0) {
                self.aplicar(f, &g.ao_condicao);
            }
        }
        for c in &r.checkpoints {
            if self.pode_opt(f, c.condicao.as_ref()) {
                self.aplicar(f, &c.efeitos);
            }
        }
        for s in &r.spawns {
            if self.pode_opt(f, s.condicao.as_ref()) {
                self.aplicar(f, &s.ao_spawnar);
            }
        }
        for o in &r.objetivos {
            let deps_ok = o.depende_de.iter().all(|d| f.feito(limpo(d)));
            if deps_ok {
                f.ativaveis.insert(o.id.clone());
                self.aplicar(f, &o.ao_ativar);
                let conclui = f.concluiveis.contains(&o.id)
                    || o.concluir.as_ref().is_some_and(|c| self.pode(f, c).0);
                if conclui && !f.feito(&o.id) {
                    f.feitos.push(o.id.clone());
                }
                if o.falhar.as_ref().is_some_and(|c| self.pode(f, c).0) {
                    f.falhaveis.insert(o.id.clone());
                }
            }
            if o.depende_de.iter().any(|d| f.falhaveis.contains(limpo(d))) {
                f.falhaveis.insert(o.id.clone());
            }
            if f.feito(&o.id) {
                self.aplicar(f, &o.ao_concluir);
            }
            if f.falhaveis.contains(&o.id) {
                self.aplicar(f, &o.ao_falhar);
            }
        }
        for (vitoria, lista) in [(true, &r.vitoria), (false, &r.derrota)] {
            for fi in lista {
                if !self.final_possivel(f, fi) {
                    continue;
                }
                if vitoria {
                    f.vitorias.insert(fi.id.clone());
                } else {
                    f.derrotas.insert(fi.id.clone());
                }
                if let Some(d) = &fi.saida.dialogo {
                    f.dialogos.insert(limpo(d).to_string());
                }
                if let Some(ro) = &fi.saida.roteiro {
                    f.roteiros.insert(limpo(ro).to_string());
                }
                self.aplicar(f, &fi.saida.efeitos);
            }
        }
        for ro in &r.roteiros {
            if ro
                .iniciar_quando
                .as_ref()
                .is_some_and(|c| self.pode(f, c).0)
            {
                f.roteiros.insert(ro.id.clone());
            }
            if !f.roteiros.contains(&ro.id) {
                continue;
            }
            let mut chaves: Vec<(f32, &AcaoRoteiro)> = ro
                .faixas
                .iter()
                .flat_map(|fx| fx.chaves.iter().map(|c| (c.t, &c.acao)))
                .collect();
            chaves.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut chegou_ao_fim = true;
            for (_, a) in chaves {
                match a {
                    AcaoRoteiro::Esperar { condicao, limite_s } => {
                        if limite_s.is_none() && !self.pode(f, condicao).0 {
                            chegou_ao_fim = false;
                            break;
                        }
                    }
                    AcaoRoteiro::Variavel { nome, .. } => {
                        f.vars.insert(nome.clone());
                    }
                    AcaoRoteiro::Efeitos { efeitos } => self.aplicar(f, efeitos),
                    _ => {}
                }
            }
            if chegou_ao_fim {
                self.aplicar(f, &ro.ao_terminar);
            }
        }
        for m in &r.maquinas {
            f.estados.insert((m.id.clone(), m.inicial.clone()));
            for e in &m.estados {
                if !f.estados.contains(&(m.id.clone(), e.id.clone())) {
                    continue;
                }
                self.aplicar(f, &e.ao_entrar);
                for t in &e.transicoes {
                    if t.condicao.is_none() && t.evento.is_none() && t.apos_s.is_none() {
                        continue;
                    }
                    if !self.pode_opt(f, t.condicao.as_ref()) {
                        continue;
                    }
                    self.aplicar(f, &e.ao_sair);
                    self.aplicar(f, &t.efeitos);
                    f.estados.insert((m.id.clone(), t.para.clone()));
                }
            }
        }
        for it in &r.interacoes {
            if self.pode_opt(f, it.condicao.as_ref()) {
                self.aplicar(f, &it.efeitos);
            }
        }
        for d in &r.dialogos {
            if f.dialogos.contains(&d.id) {
                self.dialogo(f, d);
            }
        }
        for rg in &r.regras {
            if self.pode_opt(f, rg.quando.as_ref()) {
                self.aplicar(f, &rg.efeitos);
            }
        }
        // combate, sensores, corridas e o resto da jogabilidade: tudo pode acontecer
        self.aplicar(f, &crate::rules::refs::efeitos_de_jogabilidade(r));
        for c in &r.coletaveis {
            f.itens.extend(c.da.iter().map(|p| p.item.clone()));
        }
        for c in &r.combatentes {
            f.itens.extend(c.saque.iter().map(|p| p.item.clone()));
        }
        for x in &r.receitas {
            let tem = x
                .gasta
                .iter()
                .all(|p| f.itens.contains(&p.item) || self.inv_inicial.contains_key(&p.item));
            if tem && self.pode_opt(f, x.condicao.as_ref()) {
                f.itens.extend(x.produz.iter().map(|p| p.item.clone()));
            }
        }
        for l in &r.lojas {
            for o in &l.ofertas {
                if o.compra.is_some() {
                    f.itens.insert(o.item.clone());
                }
                if o.venda.is_some() {
                    f.itens.insert(l.moeda.clone());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Ciclos
// ---------------------------------------------------------------------------------------------

/// Objetivos exigidos concluídos por uma condição (átomos `objective("x") == "done"` na
/// conjunção do topo).
fn exigidos(texto: &str) -> Vec<String> {
    let Ok(c) = cond::compile(texto) else {
        return Vec::new();
    };
    let mut folhas = Vec::new();
    achatar_e(&c.expr, &mut folhas);
    let mut out = Vec::new();
    for x in folhas {
        if let ExprKind::Binario {
            op: OpBinario::Igual,
            a,
            b,
        } = &x.kind
        {
            let (atomo, lit) = if eh_lit(b) { (a, b) } else { (b, a) };
            if lit_texto(lit) == Some("done")
                && let ExprKind::Chamada {
                    func: Func::Objective,
                    args,
                } = &atomo.kind
                && let Some(id) = args.first().and_then(lit_texto)
            {
                out.push(limpo(id).to_string());
            }
        }
        if let ExprKind::Chamada {
            func: Func::ObjectivesDone,
            ..
        } = &x.kind
        {
            out.push("*".into());
        }
    }
    out
}

fn ciclos(r: &GameRules) -> Vec<Vec<String>> {
    let mut grafo: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for o in &r.objetivos {
        let mut arestas: Vec<String> = o.depende_de.iter().map(|d| limpo(d).to_string()).collect();
        if let Some(c) = &o.concluir {
            for x in exigidos(c) {
                if x == "*" {
                    arestas.extend(
                        r.objetivos
                            .iter()
                            .filter(|y| !y.opcional && y.id != o.id)
                            .map(|y| y.id.clone()),
                    );
                } else {
                    arestas.push(x);
                }
            }
        }
        arestas.sort();
        arestas.dedup();
        grafo.insert(o.id.clone(), arestas);
    }
    fn dfs(
        n: &str,
        g: &BTreeMap<String, Vec<String>>,
        cor: &mut BTreeMap<String, u8>,
        pilha: &mut Vec<String>,
        out: &mut BTreeSet<Vec<String>>,
    ) {
        cor.insert(n.to_string(), 1);
        pilha.push(n.to_string());
        for m in g.get(n).into_iter().flatten() {
            match cor.get(m).copied().unwrap_or(0) {
                0 if g.contains_key(m) => dfs(m, g, cor, pilha, out),
                1 => {
                    if let Some(i) = pilha.iter().position(|x| x == m) {
                        let mut ciclo: Vec<String> = pilha[i..].to_vec();
                        let menor = ciclo
                            .iter()
                            .enumerate()
                            .min_by(|a, b| a.1.cmp(b.1))
                            .map_or(0, |(k, _)| k);
                        ciclo.rotate_left(menor);
                        out.insert(ciclo);
                    }
                }
                _ => {}
            }
        }
        pilha.pop();
        cor.insert(n.to_string(), 2);
    }
    let mut cor = BTreeMap::new();
    let mut out = BTreeSet::new();
    for n in grafo.keys() {
        if cor.get(n).copied().unwrap_or(0) == 0 {
            dfs(n, &grafo, &mut cor, &mut Vec::new(), &mut out);
        }
    }
    out.into_iter().collect()
}

// ---------------------------------------------------------------------------------------------
// Análise
// ---------------------------------------------------------------------------------------------

/// Analisa as regras com o contexto dado.
pub fn analyze_with(regras: &GameRules, ctx: &ContextoAnalise) -> AnaliseFase {
    let mut out = AnaliseFase::default();
    let mut problemas: Vec<Problema> = Vec::new();
    let mut p = |gravidade, codigo, local: String, mensagem: String, coluna| {
        problemas.push(Problema {
            gravidade,
            codigo,
            local,
            mensagem,
            coluna,
        })
    };
    for v in validate_rules(regras, ctx.entidades.as_ref()) {
        let codigo = if v.coluna.is_some() {
            "condicao"
        } else {
            "referencia"
        };
        p(Gravidade::Erro, codigo, v.local, v.mensagem, v.coluna);
    }
    // Sem objetivos, vitória nem derrota é cena de simulação (vale, sandbox, laboratório): a
    // falta de fim de partida não é problema; o relatório só informa.
    out.simulacao = eh_simulacao(regras);
    if !out.simulacao && regras.vitoria.is_empty() {
        p(
            Gravidade::Erro,
            "sem-vitoria",
            "vitoria".into(),
            "a fase tem objetivos ou derrota, mas não declara condição de vitória".into(),
            None,
        );
    }
    if !out.simulacao && regras.derrota.is_empty() {
        p(
            Gravidade::Erro,
            "sem-derrota",
            "derrota".into(),
            "a fase tem objetivos ou vitória, mas não declara condição de derrota".into(),
            None,
        );
    }

    let ciclos = ciclos(regras);
    let campo_da_aresta = |de: &str, para: &str| -> &'static str {
        let direta = regras
            .objetivo(de)
            .is_some_and(|o| o.depende_de.iter().any(|d| limpo(d) == para));
        if direta { "depende_de" } else { "concluir" }
    };
    for c in &ciclos {
        let i = regras
            .objetivos
            .iter()
            .position(|o| o.id == c[0])
            .unwrap_or(0);
        let mut caminho = c.clone();
        caminho.push(c[0].clone());
        let por_condicao = caminho
            .windows(2)
            .any(|par| campo_da_aresta(&par[0], &par[1]) == "concluir");
        p(
            Gravidade::Erro,
            "ciclo-objetivos",
            format!(
                "objetivos[{i}] '{}'.{}",
                c[0],
                campo_da_aresta(&caminho[0], &caminho[1])
            ),
            format!(
                "dependência circular: {}{}",
                caminho.join(" → "),
                if por_condicao {
                    " (passa por condição de conclusão que exige outro objetivo)"
                } else {
                    ""
                }
            ),
            None,
        );
    }

    let mut iniciais = ctx.variaveis.clone();
    for (k, v) in &regras.variaveis {
        iniciais.entry(k.clone()).or_insert_with(|| v.clone());
    }
    let mut inv_inicial: BTreeMap<String, u32> = BTreeMap::new();
    for pilhas in regras.inventarios.values() {
        let mut por_item: BTreeMap<&str, u32> = BTreeMap::new();
        for x in pilhas {
            *por_item.entry(&x.item).or_default() += x.quantidade;
        }
        for (i, q) in por_item {
            let e = inv_inicial.entry(i.to_string()).or_default();
            *e = (*e).max(q);
        }
    }
    let an = Analisador {
        r: regras,
        iniciais,
        inv_inicial,
    };
    let mut f = Fatos::default();
    for _ in 0..256 {
        let antes = f.clone();
        an.rodada(&mut f);
        if f == antes {
            break;
        }
    }

    out.ordem_objetivos = f.feitos.clone();
    out.vitorias = f.vitorias.iter().cloned().collect();
    out.derrotas = f.derrotas.iter().cloned().collect();
    out.vitoria_alcancavel = !f.vitorias.is_empty();
    out.derrota_alcancavel = !f.derrotas.is_empty();
    out.ciclos = ciclos.clone();

    let mut efeitos_concluir: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (local, e) in crate::rules::refs::efeitos_com_local(regras) {
        if let Effect::ConcluirObjetivo { id } = e {
            efeitos_concluir
                .entry(limpo(&id).to_string())
                .or_default()
                .push(local);
        }
    }
    let em_ciclo: BTreeMap<&str, &Vec<String>> = ciclos
        .iter()
        .flat_map(|c| c.iter().map(move |x| (x.as_str(), c)))
        .collect();

    let mut bloqueados: Vec<(String, String)> = Vec::new();
    for (i, o) in regras.objetivos.iter().enumerate() {
        if f.feito(&o.id) {
            continue;
        }
        let local = format!("objetivos[{i}] '{}'", o.id);
        let mut coluna = None;
        let mut campo = "depende_de";
        let motivo = if let Some(c) = em_ciclo.get(o.id.as_str()) {
            let mut caminho = (*c).clone();
            caminho.push(c[0].clone());
            if let Some(k) = caminho.iter().position(|x| *x == o.id) {
                campo = campo_da_aresta(&caminho[k], &caminho[k + 1]);
            }
            format!("faz parte do ciclo {}", caminho.join(" → "))
        } else if let Some(d) = o
            .depende_de
            .iter()
            .map(|d| limpo(d))
            .find(|d| regras.objetivo(d).is_none())
        {
            format!("depende de '{d}', que não existe")
        } else if let Some(d) = o.depende_de.iter().map(|d| limpo(d)).find(|d| !f.feito(d)) {
            format!("depende de '{d}', que nunca é concluído")
        } else {
            match &o.concluir {
                None => {
                    campo = "concluir";
                    match efeitos_concluir.get(&o.id) {
                        None => "sem como completar: não tem 'concluir' e nenhum efeito ConcluirObjetivo o conclui".to_string(),
                        Some(locais) => format!(
                            "só se conclui por efeito, e os efeitos que o concluem nunca rodam: {}",
                            locais.join(", ")
                        ),
                    }
                }
                Some(c) => {
                    campo = "concluir";
                    let (m, col) = an.explicar(&f, c);
                    coluna = col;
                    format!("a condição de conclusão nunca fica verdadeira: {m}")
                }
            }
        };
        let gravidade = if o.opcional {
            Gravidade::Aviso
        } else {
            Gravidade::Erro
        };
        p(
            gravidade,
            "objetivo-inalcancavel",
            format!("{local}.{campo}"),
            motivo.clone(),
            coluna,
        );
        bloqueados.push((o.id.clone(), motivo));
    }
    out.objetivos_bloqueados = bloqueados;

    for (vitoria, lista) in [(true, &regras.vitoria), (false, &regras.derrota)] {
        let nome = if vitoria { "vitoria" } else { "derrota" };
        let alcancaveis = if vitoria { &f.vitorias } else { &f.derrotas };
        for (i, fi) in lista.iter().enumerate() {
            if alcancaveis.contains(&fi.id) || fi.condicoes.is_empty() {
                continue;
            }
            let mut achou = false;
            for (k, c) in fi.condicoes.iter().enumerate() {
                if an.pode(&f, c).0 {
                    continue;
                }
                achou = true;
                let (m, col) = an.explicar(&f, c);
                p(
                    Gravidade::Aviso,
                    if vitoria {
                        "vitoria-inalcancavel"
                    } else {
                        "derrota-inalcancavel"
                    },
                    format!("{nome}[{i}] '{}'.condicoes[{k}]", fi.id),
                    m,
                    col,
                );
            }
            if !achou {
                p(
                    Gravidade::Aviso,
                    if vitoria {
                        "vitoria-inalcancavel"
                    } else {
                        "derrota-inalcancavel"
                    },
                    format!("{nome}[{i}] '{}'.condicoes", fi.id),
                    "as condições não podem valer ao mesmo tempo".into(),
                    None,
                );
            }
        }
        if !lista.is_empty() && alcancaveis.is_empty() {
            p(
                Gravidade::Erro,
                if vitoria {
                    "vitoria-inalcancavel"
                } else {
                    "derrota-inalcancavel"
                },
                nome.into(),
                format!(
                    "nenhuma condição de {} é alcançável",
                    if vitoria { "vitória" } else { "derrota" }
                ),
                None,
            );
        }
    }

    for (i, d) in regras.dialogos.iter().enumerate() {
        if !f.dialogos.contains(&d.id) {
            p(
                Gravidade::Aviso,
                "dialogo-sem-inicio",
                format!("dialogos[{i}] '{}'", d.id),
                "nenhuma regra alcançável inicia este diálogo (só um script poderia)".into(),
                None,
            );
            continue;
        }
        for n in &d.nos {
            if !f.nos.contains(&(d.id.clone(), n.id.clone())) {
                p(
                    Gravidade::Aviso,
                    "no-inalcancavel",
                    format!("dialogos[{i}] '{}'.nos '{}'", d.id, n.id),
                    "nó de diálogo que nunca é alcançado".into(),
                    None,
                );
            }
        }
    }
    for (i, m) in regras.maquinas.iter().enumerate() {
        for e in &m.estados {
            if !f.estados.contains(&(m.id.clone(), e.id.clone())) {
                p(
                    Gravidade::Aviso,
                    "estado-inalcancavel",
                    format!("maquinas[{i}] '{}'.estados '{}'", m.id, e.id),
                    "estado que nenhuma transição alcançável leva".into(),
                    None,
                );
            }
        }
    }
    for (i, ro) in regras.roteiros.iter().enumerate() {
        if !f.roteiros.contains(&ro.id) {
            p(
                Gravidade::Aviso,
                "roteiro-sem-inicio",
                format!("roteiros[{i}] '{}'", ro.id),
                "nenhuma regra alcançável toca este roteiro (só um script poderia)".into(),
                None,
            );
        }
    }

    let mut lidas: BTreeMap<String, String> = BTreeMap::new();
    let mut itens_lidos: BTreeMap<String, String> = BTreeMap::new();
    for (local, texto) in regras.conditions() {
        if let Ok(c) = cond::compile(&texto) {
            c.expr.visit_names(&mut |k, nome, _| match k {
                cond::ParamKind::Variavel => {
                    lidas.entry(nome.to_string()).or_insert(local.clone());
                }
                cond::ParamKind::Item => {
                    itens_lidos.entry(nome.to_string()).or_insert(local.clone());
                }
                _ => {}
            });
        }
    }
    for (v, local) in lidas {
        if !f.vars.contains(&v) && !an.iniciais.contains_key(&v) && v != "mortes" {
            p(
                Gravidade::Aviso,
                "variavel-nunca-definida",
                local,
                format!(
                    "a variável '{v}' é lida mas nenhuma regra a define nem tem valor inicial (vale 0)"
                ),
                None,
            );
        }
    }
    for (it, local) in itens_lidos {
        if !f.itens.contains(&it) && !an.inv_inicial.contains_key(&it) {
            p(
                Gravidade::Aviso,
                "item-nunca-dado",
                local,
                format!("o item '{it}' é exigido mas nenhuma regra o dá"),
                None,
            );
        }
    }

    problemas.sort_by_key(|a| a.gravidade);
    out.problemas = problemas;
    out
}
