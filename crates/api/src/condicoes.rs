//! Condições de jogo sobre o quadro publicado, sem esperar a engine.
//!
//! A linguagem é a de `game::cond`, e quem calcula operadores e funções puras é o próprio avaliador
//! dela: aqui só se trocam as funções que leem o mundo pelo valor que está no quadro. O que não está
//! nele (eventos do passo, sorteio, massa de material, profundidade de líquido, região de entidade
//! sem partículas) dá [`Resposta::Desconhecido`], nunca um palpite. `and` e `or` seguem a lógica de
//! três valores: `falso and desconhecido` é falso.
//!
//! O estado das regras (objetivos, inventários, máquinas) no quadro é refeito a cada acontecimento e
//! conferido de tempos em tempos (ver [`crate::QuadroJogo`]); entidades, partículas, variáveis,
//! relógio e combate são do passo publicado.

use crate::quadro::QuadroJogo;
use game::cond::{
    self, CondError, Condition, EvalCtx, Expr, ExprKind, Func, OpBinario, Span, resolver_nome,
};
use game::regiao::Regiao;
use game::{GameRules, StatusObjetivo};
use glam::Vec3;
use sim_core::{Aabb, ParticleFlags};
use std::collections::BTreeMap;
use world::quadro::QuadroMundo;
use world::{EntityKind, Scene, Value, World, WorldOptions};

/// Resultado de uma condição sobre o quadro.
#[derive(Clone, Debug, PartialEq)]
pub enum Resposta {
    /// O mesmo valor que `Engine::evaluate` daria naquele passo.
    Valor(Value),
    /// Depende de algo que não está no quadro (o texto diz o quê): pergunte à engine.
    Desconhecido(String),
}

impl Resposta {
    /// Verdadeiro ou falso; `None` = desconhecido.
    pub fn verdade(&self) -> Option<bool> {
        match self {
            Resposta::Valor(v) => Some(v.truthy()),
            Resposta::Desconhecido(_) => None,
        }
    }
}

/// Avalia condições sobre quadros. Guarda as expressões já compiladas.
pub struct AvaliadorQuadro {
    compiladas: BTreeMap<String, Condition>,
    /// Mundo sem nada, que o avaliador do `game` exige; só as funções puras chegam nele.
    vazio: World<GameRules>,
}

impl std::fmt::Debug for AvaliadorQuadro {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvaliadorQuadro")
            .field("compiladas", &self.compiladas.len())
            .finish()
    }
}

/// Expressões guardadas, no máximo.
const COMPILADAS_MAX: usize = 512;

impl AvaliadorQuadro {
    /// Avaliador novo.
    pub fn new() -> world::WorldResult<Self> {
        let opcoes = WorldOptions {
            padrao: world::DefaultExtensions::none(),
            materiais: Some(Default::default()),
            ..WorldOptions::default()
        };
        Ok(Self {
            compiladas: BTreeMap::new(),
            vazio: World::from_scene(Scene::new("", sim_core::Dim::D3), opcoes)?,
        })
    }

    /// Avalia a expressão sobre o quadro. Erros de escrita, de tipo e de nome que não existe são os
    /// mesmos da engine.
    pub fn avaliar(&mut self, q: &QuadroMundo, texto: &str) -> Result<Resposta, CondError> {
        if !self.compiladas.contains_key(texto) {
            if self.compiladas.len() >= COMPILADAS_MAX {
                self.compiladas.clear();
            }
            self.compiladas
                .insert(texto.to_string(), cond::compile(texto)?);
        }
        let c = &self.compiladas[texto];
        Leitura {
            q,
            jogo: QuadroJogo::de(q),
            fonte: texto,
            vazio: &self.vazio,
        }
        .resolver(&c.expr)
    }
}

struct Leitura<'a> {
    q: &'a QuadroMundo,
    jogo: Option<&'a QuadroJogo>,
    fonte: &'a str,
    vazio: &'a World<GameRules>,
}

type R<T> = Result<Result<T, String>, CondError>;

/// Sai da função com o motivo se o valor é desconhecido.
macro_rules! sabido {
    ($e:expr) => {
        match $e? {
            Ok(v) => v,
            Err(m) => return Ok(Err(m)),
        }
    };
}

fn falta<T>(o_que: &str) -> R<T> {
    Ok(Err(format!("{o_que} não está no quadro")))
}

impl Leitura<'_> {
    fn erro(&self, span: Span, mensagem: String) -> CondError {
        CondError {
            mensagem,
            coluna: span.inicio,
            fim: span.fim.max(span.inicio + 1),
            expressao: self.fonte.to_string(),
        }
    }

    fn resolver(&self, e: &Expr) -> Result<Resposta, CondError> {
        Ok(match self.valor(e)? {
            Ok(v) => Resposta::Valor(v),
            Err(m) => Resposta::Desconhecido(m),
        })
    }

    /// Calcula um nó cujos filhos já são literais, pelo avaliador do `game`.
    fn puro(&self, e: &Expr, kind: ExprKind) -> R<Value> {
        let c = Condition {
            fonte: self.fonte.to_string(),
            expr: Expr { kind, span: e.span },
            tipo: cond::Tipo::Qualquer,
        };
        c.eval(&EvalCtx::new(self.vazio)).map(Ok)
    }

    fn lit(&self, e: &Expr) -> R<Expr> {
        let v = sabido!(self.valor(e));
        Ok(Ok(Expr {
            kind: ExprKind::Lit(v),
            span: e.span,
        }))
    }

    fn valor(&self, e: &Expr) -> R<Value> {
        match &e.kind {
            ExprKind::Lit(v) => Ok(Ok(v.clone())),
            ExprKind::Campo { base, eixo } => {
                let base = Box::new(sabido!(self.lit(base)));
                self.puro(e, ExprKind::Campo { base, eixo: *eixo })
            }
            ExprKind::Unario { op, arg } => {
                let arg = Box::new(sabido!(self.lit(arg)));
                self.puro(e, ExprKind::Unario { op: *op, arg })
            }
            ExprKind::Binario {
                op: op @ (OpBinario::E | OpBinario::Ou),
                a,
                b,
            } => {
                // o valor que decide sozinho: falso no `and`, verdadeiro no `or`
                let decide = *op == OpBinario::Ou;
                let va = self.valor(a)?.map(|v| v.truthy());
                if va == Ok(decide) {
                    return Ok(Ok(Value::Bool(decide)));
                }
                let vb = match (self.valor(b), &va) {
                    (Ok(v), _) => v.map(|v| v.truthy()),
                    // a engine talvez nem chegasse a este lado
                    (Err(_), Err(m)) => return Ok(Err(m.clone())),
                    (Err(x), Ok(_)) => return Err(x),
                };
                Ok(match (va, vb) {
                    (_, Ok(v)) if v == decide => Ok(Value::Bool(decide)),
                    (Err(m), _) | (_, Err(m)) => Err(m),
                    _ => Ok(Value::Bool(!decide)),
                })
            }
            ExprKind::Binario { op, a, b } => {
                let a = Box::new(sabido!(self.lit(a)));
                let b = Box::new(sabido!(self.lit(b)));
                self.puro(e, ExprKind::Binario { op: *op, a, b })
            }
            ExprKind::Chamada { func, args } => self.chamada(e, *func, args),
        }
    }

    fn texto(&self, e: &Expr) -> R<String> {
        match sabido!(self.valor(e)) {
            Value::Text(s) => Ok(Ok(s)),
            v => Err(self.erro(
                e.span,
                format!("esperado texto, encontrado {}", v.type_name()),
            )),
        }
    }

    fn sem_barra(&self, e: &Expr) -> R<String> {
        let s = sabido!(self.texto(e));
        Ok(Ok(s.strip_prefix('/').unwrap_or(&s).to_string()))
    }

    fn nome(&self, s: &str) -> String {
        resolver_nome(s, None, None, || {
            self.jogo.and_then(|j| j.jogador_das_regras.clone())
        })
    }

    fn entidade(&self, e: &Expr) -> R<String> {
        let s = sabido!(self.texto(e));
        Ok(Ok(self.nome(&s)))
    }

    fn posicao(&self, e: &Expr) -> R<Vec3> {
        match sabido!(self.valor(e)) {
            Value::Vec3(v) => Ok(Ok(v)),
            Value::Text(s) => {
                let id = self.nome(&s);
                self.q
                    .posicao(&id)
                    .map(Ok)
                    .ok_or_else(|| self.erro(e.span, format!("entidade '{id}' não existe")))
            }
            v => Err(self.erro(
                e.span,
                format!("esperado entidade ou vetor, encontrado {}", v.type_name()),
            )),
        }
    }

    fn regiao(&self, e: &Expr) -> R<Regiao> {
        let s = sabido!(self.texto(e));
        let id = self.nome(&s);
        let Some(j) = self.jogo else {
            return falta("o estado do jogo");
        };
        if let Some(r) = j.regioes.get(&id) {
            let v = match &r.seguir {
                Some(seguida) => match self.q.posicao(seguida) {
                    Some(p) => r.volume.translated(p),
                    None => return Err(self.regiao_inexistente(e, &id)),
                },
                None => r.volume.clone(),
            };
            return Ok(Ok(Regiao::Volume(v)));
        }
        let Some((x, _)) = self.q.entidade(&id) else {
            return Err(self.regiao_inexistente(e, &id));
        };
        let especial = matches!(
            x.def.as_ref().map(|d| &d.kind),
            Some(EntityKind::PinturaMaterial { .. } | EntityKind::Marcador { .. })
        );
        let p = &self.q.particulas;
        let mut b = Aabb::EMPTY;
        if !especial {
            for i in self.q.particulas_de(&id) {
                let r = Vec3::splat(p.raio[i as usize]);
                b.grow(p.pos[i as usize] - r);
                b.grow(p.pos[i as usize] + r);
            }
        }
        if b.min.x > b.max.x {
            return falta(&format!("a região da entidade '{id}'"));
        }
        Ok(Ok(Regiao::Caixa(b)))
    }

    fn regiao_inexistente(&self, e: &Expr, id: &str) -> CondError {
        self.erro(
            e.span,
            format!("região '{id}' não existe (gatilho, checkpoint ou entidade com volume)"),
        )
    }

    /// Partículas dentro da região do argumento.
    fn particulas(&self, e: &Expr) -> R<(Regiao, Vec<usize>)> {
        let r = sabido!(self.regiao(e));
        let b = r.aabb(self.q.dim);
        let p = &self.q.particulas;
        let ps = p
            .vivas()
            .map(|i| i as usize)
            .filter(|&i| b.contains(p.pos[i]) && r.contains(p.pos[i], self.q.dim))
            .collect();
        Ok(Ok((r, ps)))
    }

    /// Entidades vivas com a etiqueta que contam para gatilhos.
    fn com_etiqueta(&self, tag: &str) -> impl Iterator<Item = &str> {
        self.q
            .entidades
            .lista
            .iter()
            .zip(&self.q.estados)
            .filter(move |(e, s)| {
                s.vivo
                    && !matches!(
                        e.tipo.as_str(),
                        "camera" | "luz" | "fonte" | "pintura" | "regiao"
                    )
                    && e.tags.iter().any(|t| t == tag)
            })
            .map(|(e, _)| e.id.as_str())
    }

    fn media(ps: &[usize], v: &[f32]) -> f64 {
        ps.iter().map(|&i| v[i] as f64).sum::<f64>() / ps.len() as f64
    }

    fn chamada(&self, e: &Expr, func: Func, args: &[Expr]) -> R<Value> {
        let q = self.q;
        let viva = |id: &str| q.entidade(id).is_some_and(|(_, s)| s.vivo);
        let jogo = || self.jogo.ok_or("o estado do jogo não está no quadro");
        macro_rules! jogo {
            () => {
                match jogo() {
                    Ok(j) => j,
                    Err(m) => return Ok(Err(m.to_string())),
                }
            };
        }
        Ok(Ok(match func {
            Func::Alive => Value::Bool(viva(&sabido!(self.entidade(&args[0])))),
            Func::Dead => Value::Bool(!viva(&sabido!(self.entidade(&args[0])))),
            Func::Exists => Value::Bool(q.entidade(&sabido!(self.entidade(&args[0]))).is_some()),
            Func::Pos => Value::Vec3(sabido!(self.posicao(&args[0]))),
            Func::Distance => {
                let a = sabido!(self.posicao(&args[0]));
                let b = sabido!(self.posicao(&args[1]));
                Value::Float(a.distance(b) as f64)
            }
            Func::Inside => {
                let id = sabido!(self.entidade(&args[0]));
                let r = sabido!(self.regiao(&args[1]));
                Value::Bool(viva(&id) && q.posicao(&id).is_some_and(|p| r.contains(p, q.dim)))
            }
            Func::CountAlive => {
                let tag = sabido!(self.texto(&args[0]));
                Value::Int(self.com_etiqueta(&tag).count() as i64)
            }
            Func::CountIn => {
                let tag = sabido!(self.texto(&args[0]));
                let r = sabido!(self.regiao(&args[1]));
                let n = self
                    .com_etiqueta(&tag)
                    .filter(|id| q.posicao(id).is_some_and(|p| r.contains(p, q.dim)))
                    .count();
                Value::Int(n as i64)
            }
            Func::Health => {
                let id = sabido!(self.entidade(&args[0]));
                Value::Float(q.entidade(&id).map_or(0.0, |(x, s)| {
                    x.props
                        .get("vida")
                        .and_then(Value::as_f64)
                        .unwrap_or(if s.vivo { 100.0 } else { 0.0 })
                }))
            }
            Func::DanoDe => {
                let id = sabido!(self.entidade(&args[0]));
                let parte = match args.get(1) {
                    Some(p) => sabido!(self.texto(p)),
                    None => String::new(),
                };
                let s = q.superficie(&id);
                Value::Float(s.map_or(0.0, |s| {
                    if parte.is_empty() {
                        s.dano.into()
                    } else {
                        s.danos.get(&parte).copied().unwrap_or(0.0).into()
                    }
                }))
            }
            Func::Sujeira => {
                let id = sabido!(self.entidade(&args[0]));
                let nome = sabido!(self.texto(&args[1]));
                let canal = world::ext::rigidos::superficies::CanalSuperficie::do_nome(&nome);
                let v = canal.and_then(|c| Some(q.superficie(&id)?.medias[c as usize]));
                Value::Float(v.unwrap_or(0.0).into())
            }
            Func::Molhado => {
                let id = sabido!(self.entidade(&args[0]));
                let c = world::ext::rigidos::superficies::CanalSuperficie::Molhado as usize;
                Value::Float(q.superficie(&id).map_or(0.0, |s| s.medias[c]).into())
            }
            Func::Prop => {
                let id = sabido!(self.entidade(&args[0]));
                let chave = sabido!(self.texto(&args[1]));
                q.entidade(&id)
                    .and_then(|(x, _)| x.props.get(&chave).cloned())
                    .unwrap_or(Value::Int(0))
            }
            Func::Var => {
                let nome = sabido!(self.texto(&args[0]));
                match (jogo!().vars.get(&nome), args.get(1)) {
                    (Some(v), _) => v.clone(),
                    (None, Some(p)) => sabido!(self.valor(p)),
                    (None, None) => Value::Int(0),
                }
            }
            Func::Has | Func::Quantity => {
                let id = sabido!(self.entidade(&args[0]));
                let item = sabido!(self.texto(&args[1]));
                let n: u32 = jogo!()
                    .inventarios
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter(|p| p.item == item)
                    .map(|p| p.quantidade)
                    .sum();
                if func == Func::Quantity {
                    Value::Int(n as i64)
                } else {
                    let minimo = match args.get(2) {
                        Some(x) => {
                            let v = sabido!(self.valor(x));
                            v.as_f64().ok_or_else(|| {
                                self.erro(
                                    x.span,
                                    format!("esperado número, encontrado {}", v.type_name()),
                                )
                            })?
                        }
                        None => 1.0,
                    };
                    Value::Bool(n as f64 >= minimo)
                }
            }
            Func::ParticlesIn => {
                let nome = sabido!(self.texto(&args[0]));
                let m = q.materiais.try_id(&nome).ok_or_else(|| {
                    self.erro(args[0].span, format!("material '{nome}' não existe"))
                })?;
                let (_, ps) = sabido!(self.particulas(&args[1]));
                Value::Int(
                    ps.iter()
                        .filter(|&&i| q.particulas.material[i] == m)
                        .count() as i64,
                )
            }
            Func::TemperatureIn => {
                let (r, ps) = sabido!(self.particulas(&args[0]));
                Value::Float(if ps.is_empty() {
                    q.clima.amostra(r.centro()).temperatura as f64
                } else {
                    Self::media(&ps, &q.particulas.temperatura)
                })
            }
            Func::MoistureIn => {
                let (r, ps) = sabido!(self.particulas(&args[0]));
                Value::Float(if ps.is_empty() {
                    q.clima.amostra(r.centro()).umidade_relativa as f64
                } else {
                    Self::media(&ps, &q.particulas.umidade)
                })
            }
            Func::BurningIn => {
                let (_, ps) = sabido!(self.particulas(&args[0]));
                let fogo = |i: &&usize| q.particulas.sinais[**i].contains(ParticleFlags::BURNING);
                Value::Int(ps.iter().filter(fogo).count() as i64)
            }
            Func::Time => Value::Float(q.tempo_s),
            Func::Step => Value::Int(q.passo as i64),
            Func::Hour => Value::Float(q.relogio.hour_of_day()),
            Func::Objective => {
                let id = sabido!(self.sem_barra(&args[0]));
                let o = jogo!().objetivos.iter().find(|o| o.id == id);
                let o = o.ok_or_else(|| {
                    self.erro(args[0].span, format!("objetivo '{id}' não existe"))
                })?;
                Value::Text(o.status.as_str().to_string())
            }
            Func::ObjectivesDone => Value::Bool(
                jogo!()
                    .objetivos
                    .iter()
                    .all(|o| o.opcional || o.status == StatusObjetivo::Done),
            ),
            Func::State => {
                let id = sabido!(self.sem_barra(&args[0]));
                let s = jogo!()
                    .maquinas
                    .get(&id)
                    .ok_or_else(|| self.erro(args[0].span, format!("máquina '{id}' não existe")))?;
                Value::Text(s.clone())
            }
            Func::Deaths => Value::Int(jogo!().mortes as i64),
            Func::Music => Value::Text(jogo!().musica.clone()),
            Func::Dialog => Value::Text(
                jogo!()
                    .dialogo
                    .as_ref()
                    .map(|d| d.dialogo.clone())
                    .unwrap_or_default(),
            ),
            Func::Ammo | Func::Weapon => {
                let id = sabido!(self.entidade(&args[0]));
                let Some(c) = jogo!().combate.as_ref().filter(|c| c.entidade == id) else {
                    return falta(&format!("o combate de '{id}'"));
                };
                if func == Func::Ammo {
                    Value::Int(c.pente.map_or(-1, i64::from))
                } else {
                    Value::Text(c.arma.clone())
                }
            }
            Func::Sensor => {
                let id = sabido!(self.sem_barra(&args[0]));
                Value::Bool(jogo!().sensores.get(&id).copied().unwrap_or(false))
            }
            Func::Daytime => Value::Bool(jogo!().de_dia),
            Func::RacePosition | Func::RaceLap | Func::RaceFinished => {
                let id = sabido!(self.entidade(&args[0]));
                let c = sabido!(self.sem_barra(&args[1]));
                let corrida = jogo!().corridas.iter().find(|x| x.id == c);
                let quem = corrida
                    .and_then(|x| Some((x, x.corredores.iter().find(|r| r.entidade == id)?)));
                let chegou = quem.is_some_and(|(_, r)| r.chegada_s.is_some());
                match func {
                    Func::RacePosition => Value::Int(quem.map_or(0, |(_, r)| i64::from(r.posicao))),
                    // voltas completas: a que está em andamento não conta
                    Func::RaceLap => Value::Int(quem.map_or(0, |(x, r)| {
                        if chegou {
                            i64::from(x.voltas)
                        } else {
                            i64::from(r.volta) - 1
                        }
                    })),
                    _ => Value::Bool(chegou),
                }
            }
            Func::RaceTime => {
                let c = sabido!(self.sem_barra(&args[0]));
                Value::Float(
                    jogo!()
                        .corridas
                        .iter()
                        .find(|x| x.id == c)
                        .map_or(0.0, |x| x.tempo_s),
                )
            }
            Func::Occupants => return falta("quem ocupa cada gatilho"),
            Func::MaterialIn => return falta("a massa das partículas"),
            Func::WaterDepth => return falta("a profundidade de líquido"),
            Func::Event => return falta("os eventos do passo"),
            Func::Random => return falta("o sorteio do jogo"),
            Func::Vec
            | Func::Abs
            | Func::Min
            | Func::Max
            | Func::Floor
            | Func::Ceil
            | Func::Round
            | Func::Sqrt
            | Func::Clamp => {
                let mut lits = Vec::with_capacity(args.len());
                for a in args {
                    lits.push(sabido!(self.lit(a)));
                }
                return self.puro(e, ExprKind::Chamada { func, args: lits });
            }
        }))
    }
}
