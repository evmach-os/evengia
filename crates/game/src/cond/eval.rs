//! Avaliação das condições sobre o mundo (`&World<GameRules>`) e o estado do jogo
//! ([`GameRuntime`], para objetivos, inventários, máquinas, mortes, música e diálogo).

use super::CondError;
use super::ast::{Eixo, Expr, ExprKind, OpBinario, OpUnario, Span};
use super::func::Func;
use crate::regiao::{self, Regiao};
use crate::rules::GameRules;
use crate::runtime::{GameRuntime, StatusObjetivo};
use glam::Vec3;
use sim_core::{DetRng, ParticleFlags};
use std::cell::RefCell;
use std::collections::BTreeMap;
use world::{Value, World, WorldEvent};

/// Semente dos sorteios de `random()` fora do runtime (misturada ao seed da cena e ao passo).
const SAL_RANDOM: u64 = 0x636f_6e64_6963_616f;

/// Contexto de avaliação.
pub struct EvalCtx<'a> {
    /// Mundo.
    pub world: &'a World<GameRules>,
    /// Estado do jogo em execução (sem ele, objetivos e máquinas valem o estado inicial).
    pub jogo: Option<&'a GameRuntime>,
    /// Quem disparou (`@ator`).
    pub ator: Option<String>,
    /// Alvo (`@alvo`).
    pub alvo: Option<String>,
    /// Eventos visíveis para `event()`.
    pub eventos: &'a [WorldEvent],
    rng: RefCell<DetRng>,
    cache: Option<&'a RefCell<BTreeMap<String, Vec<u32>>>>,
}

impl<'a> EvalCtx<'a> {
    /// Contexto com o estado do jogo do próprio mundo (extensão [`GameRuntime`], se houver),
    /// eventos do último passo e sorteio derivado do seed e do passo.
    pub fn new(world: &'a World<GameRules>) -> Self {
        let seed = world.scene.seed ^ SAL_RANDOM ^ world.sim.step_index.wrapping_mul(0x9e37_79b9);
        Self {
            world,
            jogo: world.extension::<GameRuntime>(),
            ator: None,
            alvo: None,
            eventos: &world.events,
            rng: RefCell::new(DetRng::new(seed)),
            cache: None,
        }
    }

    /// Com ator e alvo.
    pub fn with_actor(mut self, ator: Option<&str>, alvo: Option<&str>) -> Self {
        self.ator = ator.map(str::to_string);
        self.alvo = alvo.map(str::to_string);
        self
    }

    /// Com o estado de jogo dado.
    pub fn with_game(mut self, jogo: Option<&'a GameRuntime>) -> Self {
        self.jogo = jogo;
        self
    }

    /// Com os eventos dados.
    pub fn with_events(mut self, eventos: &'a [WorldEvent]) -> Self {
        self.eventos = eventos;
        self
    }

    /// Com o gerador de sorteios dado.
    pub fn with_rng(mut self, rng: DetRng) -> Self {
        self.rng = RefCell::new(rng);
        self
    }

    /// Com um cache de partículas por região (reaproveitado no passo).
    pub fn with_cache(mut self, cache: &'a RefCell<BTreeMap<String, Vec<u32>>>) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Devolve o gerador (para guardar o estado depois da avaliação).
    pub fn into_rng(self) -> DetRng {
        self.rng.into_inner()
    }

    /// Resolve um nome de entidade: `@ator`, `@alvo`, `@jogador` e `/global`.
    pub fn resolver(&self, nome: &str) -> String {
        resolver_nome(nome, self.ator.as_deref(), self.alvo.as_deref(), || {
            regiao::jogador_id(self.world)
        })
    }
}

/// Resolve referências de contexto num nome de entidade.
pub fn resolver_nome(
    nome: &str,
    ator: Option<&str>,
    alvo: Option<&str>,
    jogador: impl FnOnce() -> Option<String>,
) -> String {
    let n = nome.strip_prefix('/').unwrap_or(nome);
    match n {
        "@ator" => ator.unwrap_or("").to_string(),
        "@alvo" => alvo.unwrap_or("").to_string(),
        "@jogador" => jogador().unwrap_or_default(),
        outro => outro.to_string(),
    }
}

/// O tipo do evento bate com o padrão: igual, `familia.` (prefixo), `familia.*`, `familia`
/// (casa `familia.x`) ou sem ponto (`porta_aberta` casa `game.porta_aberta`).
pub fn tipo_casa(padrao: &str, tipo: &str) -> bool {
    if padrao == tipo || padrao == "*" {
        return true;
    }
    if let Some(p) = padrao.strip_suffix(".*") {
        return tipo.starts_with(p) && tipo[p.len()..].starts_with('.');
    }
    if padrao.ends_with('.') {
        return tipo.starts_with(padrao);
    }
    if tipo.starts_with(padrao) && tipo[padrao.len()..].starts_with('.') {
        return true;
    }
    !padrao.contains('.') && tipo.strip_prefix("game.") == Some(padrao)
}

struct Av<'c, 'a> {
    ctx: &'c EvalCtx<'a>,
    fonte: &'c str,
}

impl Av<'_, '_> {
    fn erro(&self, span: Span, msg: impl Into<String>) -> CondError {
        CondError {
            mensagem: msg.into(),
            coluna: span.inicio,
            fim: span.fim.max(span.inicio + 1),
            expressao: self.fonte.to_string(),
        }
    }

    fn texto(&self, e: &Expr) -> Result<String, CondError> {
        match self.eval(e)? {
            Value::Text(s) => Ok(s),
            outro => Err(self.erro(
                e.span,
                format!("esperado texto, encontrado {}", outro.type_name()),
            )),
        }
    }

    fn numero(&self, e: &Expr) -> Result<f64, CondError> {
        let v = self.eval(e)?;
        v.as_f64().ok_or_else(|| {
            self.erro(
                e.span,
                format!("esperado número, encontrado {}", v.type_name()),
            )
        })
    }

    fn entidade(&self, e: &Expr) -> Result<String, CondError> {
        Ok(self.ctx.resolver(&self.texto(e)?))
    }

    fn posicao(&self, e: &Expr) -> Result<Vec3, CondError> {
        match self.eval(e)? {
            Value::Vec3(v) => Ok(v),
            Value::Text(s) => {
                let id = self.ctx.resolver(&s);
                self.ctx
                    .world
                    .entity_position(&id)
                    .ok_or_else(|| self.erro(e.span, format!("entidade '{id}' não existe")))
            }
            outro => Err(self.erro(
                e.span,
                format!(
                    "esperado entidade ou vetor, encontrado {}",
                    outro.type_name()
                ),
            )),
        }
    }

    fn regiao(&self, e: &Expr) -> Result<(String, Regiao), CondError> {
        let nome = self.ctx.resolver(&self.texto(e)?);
        let r = regiao::resolver_regiao(self.ctx.world, &nome).ok_or_else(|| {
            self.erro(
                e.span,
                format!("região '{nome}' não existe (gatilho, checkpoint ou entidade com volume)"),
            )
        })?;
        Ok((nome, r))
    }

    fn particulas(&self, e: &Expr) -> Result<(Regiao, Vec<u32>), CondError> {
        let (nome, r) = self.regiao(e)?;
        if let Some(c) = self.ctx.cache
            && let Some(v) = c.borrow().get(&nome)
        {
            return Ok((r, v.clone()));
        }
        let v = regiao::particulas_em(self.ctx.world, &r);
        if let Some(c) = self.ctx.cache {
            c.borrow_mut().insert(nome, v.clone());
        }
        Ok((r, v))
    }

    fn material(&self, e: &Expr) -> Result<sim_core::MaterialId, CondError> {
        let nome = self.texto(e)?;
        self.ctx
            .world
            .materiais
            .try_id(&nome)
            .ok_or_else(|| self.erro(e.span, format!("material '{nome}' não existe")))
    }

    fn eval(&self, e: &Expr) -> Result<Value, CondError> {
        match &e.kind {
            ExprKind::Lit(v) => Ok(v.clone()),
            ExprKind::Campo { base, eixo } => match self.eval(base)? {
                Value::Vec3(v) => Ok(Value::Float(match eixo {
                    Eixo::X => v.x,
                    Eixo::Y => v.y,
                    Eixo::Z => v.z,
                } as f64)),
                outro => Err(self.erro(
                    e.span,
                    format!("'.x/.y/.z' em {}, que não é vetor", outro.type_name()),
                )),
            },
            ExprKind::Unario { op, arg } => {
                let v = self.eval(arg)?;
                match op {
                    OpUnario::Not => Ok(Value::Bool(!v.truthy())),
                    OpUnario::Neg => match v {
                        Value::Int(i) => Ok(i
                            .checked_neg()
                            .map_or(Value::Float(-(i as f64)), Value::Int)),
                        Value::Float(f) => Ok(Value::Float(-f)),
                        Value::Vec3(x) => Ok(Value::Vec3(-x)),
                        outro => {
                            Err(self
                                .erro(e.span, format!("'-' não se aplica a {}", outro.type_name())))
                        }
                    },
                }
            }
            ExprKind::Binario { op, a, b } => self.binario(*op, a, b, e.span),
            ExprKind::Chamada { func, args } => self.chamada(*func, args, e.span),
        }
    }

    fn binario(&self, op: OpBinario, a: &Expr, b: &Expr, span: Span) -> Result<Value, CondError> {
        match op {
            OpBinario::E => {
                if !self.eval(a)?.truthy() {
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(self.eval(b)?.truthy()))
            }
            OpBinario::Ou => {
                if self.eval(a)?.truthy() {
                    return Ok(Value::Bool(true));
                }
                Ok(Value::Bool(self.eval(b)?.truthy()))
            }
            _ => {
                let va = self.eval(a)?;
                let vb = self.eval(b)?;
                match op {
                    OpBinario::Igual => Ok(Value::Bool(iguais(&va, &vb))),
                    OpBinario::Diferente => Ok(Value::Bool(!iguais(&va, &vb))),
                    OpBinario::Menor
                    | OpBinario::MenorIgual
                    | OpBinario::Maior
                    | OpBinario::MaiorIgual => {
                        let ord = match (&va, &vb) {
                            (Value::Text(x), Value::Text(y)) => x.cmp(y),
                            _ => match (va.as_f64(), vb.as_f64()) {
                                (Some(x), Some(y)) => x.total_cmp(&y),
                                _ => {
                                    return Err(self.erro(
                                        span,
                                        format!(
                                            "não dá para comparar {} com {}",
                                            va.type_name(),
                                            vb.type_name()
                                        ),
                                    ));
                                }
                            },
                        };
                        use std::cmp::Ordering::*;
                        Ok(Value::Bool(match op {
                            OpBinario::Menor => ord == Less,
                            OpBinario::MenorIgual => ord != Greater,
                            OpBinario::Maior => ord == Greater,
                            _ => ord != Less,
                        }))
                    }
                    _ => self.aritmetica(op, va, vb, span),
                }
            }
        }
    }

    fn aritmetica(
        &self,
        op: OpBinario,
        a: Value,
        b: Value,
        span: Span,
    ) -> Result<Value, CondError> {
        let erro = |s: &Self| {
            s.erro(
                span,
                format!(
                    "'{}' não se aplica a {} e {}",
                    op.simbolo(),
                    a.type_name(),
                    b.type_name()
                ),
            )
        };
        if op == OpBinario::Soma && (matches!(a, Value::Text(_)) || matches!(b, Value::Text(_))) {
            let ta = match &a {
                Value::Text(s) => s.clone(),
                outro => outro.to_string(),
            };
            let tb = match &b {
                Value::Text(s) => s.clone(),
                outro => outro.to_string(),
            };
            return Ok(Value::Text(ta + &tb));
        }
        match (&a, &b) {
            (Value::Int(x), Value::Int(y)) => {
                let r = match op {
                    OpBinario::Soma => x.checked_add(*y),
                    OpBinario::Sub => x.checked_sub(*y),
                    OpBinario::Mul => x.checked_mul(*y),
                    OpBinario::Div => {
                        if *y == 0 {
                            return Err(self.erro(span, "divisão por zero"));
                        }
                        return Ok(Value::Float(*x as f64 / *y as f64));
                    }
                    OpBinario::Resto => {
                        if *y == 0 {
                            return Err(self.erro(span, "resto da divisão por zero"));
                        }
                        x.checked_rem_euclid(*y)
                    }
                    _ => None,
                };
                Ok(match r {
                    Some(v) => Value::Int(v),
                    None => Value::Float(flt(op, *x as f64, *y as f64)),
                })
            }
            (Value::Vec3(x), Value::Vec3(y)) => match op {
                OpBinario::Soma => Ok(Value::Vec3(*x + *y)),
                OpBinario::Sub => Ok(Value::Vec3(*x - *y)),
                _ => Err(erro(self)),
            },
            (Value::Vec3(v), n) | (n, Value::Vec3(v))
                if n.as_f64().is_some() && op == OpBinario::Mul =>
            {
                Ok(Value::Vec3(*v * n.as_f64().unwrap_or(0.0) as f32))
            }
            (Value::Vec3(v), n) if n.as_f64().is_some() && op == OpBinario::Div => {
                let d = n.as_f64().unwrap_or(0.0);
                if d == 0.0 {
                    return Err(self.erro(span, "divisão por zero"));
                }
                Ok(Value::Vec3(*v / d as f32))
            }
            _ => match (a.as_f64(), b.as_f64()) {
                (Some(x), Some(y)) => {
                    if matches!(op, OpBinario::Div | OpBinario::Resto) && y == 0.0 {
                        return Err(self.erro(span, "divisão por zero"));
                    }
                    Ok(Value::Float(flt(op, x, y)))
                }
                _ => Err(erro(self)),
            },
        }
    }

    fn chamada(&self, func: Func, args: &[Expr], span: Span) -> Result<Value, CondError> {
        let w = self.ctx.world;
        let jogo = self.ctx.jogo;
        let arg = |i: usize| &args[i];
        Ok(match func {
            Func::Alive => {
                let id = self.entidade(arg(0))?;
                Value::Bool(w.entity(&id).is_some_and(|e| e.vivo))
            }
            Func::Dead => {
                let id = self.entidade(arg(0))?;
                Value::Bool(!w.entity(&id).is_some_and(|e| e.vivo))
            }
            Func::Exists => {
                let id = self.entidade(arg(0))?;
                Value::Bool(w.entity(&id).is_some())
            }
            Func::Pos => Value::Vec3(self.posicao(arg(0))?),
            Func::Distance => {
                let a = self.posicao(arg(0))?;
                let b = self.posicao(arg(1))?;
                Value::Float(a.distance(b) as f64)
            }
            Func::Inside => {
                let id = self.entidade(arg(0))?;
                let (_, r) = self.regiao(arg(1))?;
                match w.entity_position(&id) {
                    Some(p) if w.entity(&id).is_some_and(|e| e.vivo) => {
                        Value::Bool(r.contains(p, w.scene.dim))
                    }
                    _ => Value::Bool(false),
                }
            }
            Func::CountAlive => {
                let tag = self.texto(arg(0))?;
                Value::Int(
                    w.entities
                        .values()
                        .filter(|e| e.vivo && regiao::eh_candidato(e) && e.tags.contains(&tag))
                        .count() as i64,
                )
            }
            Func::CountIn => {
                let tag = self.texto(arg(0))?;
                let (_, r) = self.regiao(arg(1))?;
                Value::Int(
                    w.entities
                        .values()
                        .filter(|e| e.vivo && regiao::eh_candidato(e) && e.tags.contains(&tag))
                        .filter(|e| {
                            w.entity_position(&e.id)
                                .is_some_and(|p| r.contains(p, w.scene.dim))
                        })
                        .count() as i64,
                )
            }
            Func::Occupants => {
                let id = self.ctx.resolver(&self.texto(arg(0))?);
                let g = regiao::gatilho_efetivo(w, &id)
                    .ok_or_else(|| self.erro(arg(0).span, format!("gatilho '{id}' não existe")))?;
                Value::Int(regiao::ocupantes(w, &g).len() as i64)
            }
            Func::Health => {
                let id = self.entidade(arg(0))?;
                match w.entity(&id) {
                    Some(e) => match e.props.get("vida").and_then(Value::as_f64) {
                        Some(v) => Value::Float(v),
                        None => Value::Float(if e.vivo { 100.0 } else { 0.0 }),
                    },
                    None => Value::Float(0.0),
                }
            }
            Func::DanoDe => {
                let id = self.entidade(arg(0))?;
                let parte = match args.get(1) {
                    Some(p) => self.texto(p)?,
                    None => String::new(),
                };
                Value::Float(w.dano_de(&id, &parte).unwrap_or(0.0).into())
            }
            Func::Sujeira => {
                let id = self.entidade(arg(0))?;
                let canal = world::ext::rigidos::superficies::CanalSuperficie::do_nome(
                    &self.texto(arg(1))?,
                );
                let s = canal.and_then(|c| w.sujeira(&id, c));
                Value::Float(s.unwrap_or(0.0).into())
            }
            Func::Molhado => {
                let id = self.entidade(arg(0))?;
                Value::Float(w.molhado(&id).unwrap_or(0.0).into())
            }
            Func::Prop => {
                let id = self.entidade(arg(0))?;
                let chave = self.texto(arg(1))?;
                w.entity(&id)
                    .and_then(|e| e.props.get(&chave).cloned())
                    .unwrap_or(Value::Int(0))
            }
            Func::Var => {
                let nome = self.texto(arg(0))?;
                match w.vars.get(&nome) {
                    Some(v) => v.clone(),
                    None => match args.get(1) {
                        Some(p) => self.eval(p)?,
                        None => Value::Int(0),
                    },
                }
            }
            Func::Has => {
                let id = self.entidade(arg(0))?;
                let item = self.texto(arg(1))?;
                let n = match args.get(2) {
                    Some(x) => self.numero(x)?,
                    None => 1.0,
                };
                Value::Bool(quantidade(w, jogo, &id, &item) as f64 >= n)
            }
            Func::Quantity => {
                let id = self.entidade(arg(0))?;
                let item = self.texto(arg(1))?;
                Value::Int(quantidade(w, jogo, &id, &item) as i64)
            }
            Func::MaterialIn => {
                let m = self.material(arg(0))?;
                let (_, ps) = self.particulas(arg(1))?;
                let p = &w.sim.particles;
                let densidade = w.sim.materials.get(m).density;
                let massa: f64 = ps
                    .iter()
                    .filter(|&&i| p.material[i as usize] == m)
                    .map(|&i| {
                        let k = i as usize;
                        if p.inv_mass[k] > 0.0 {
                            1.0 / p.inv_mass[k] as f64
                        } else {
                            let r = p.radius[k] as f64;
                            densidade as f64 * 4.0 / 3.0 * std::f64::consts::PI * r * r * r
                        }
                    })
                    .sum();
                Value::Float(massa)
            }
            Func::ParticlesIn => {
                let m = self.material(arg(0))?;
                let (_, ps) = self.particulas(arg(1))?;
                Value::Int(
                    ps.iter()
                        .filter(|&&i| w.sim.particles.material[i as usize] == m)
                        .count() as i64,
                )
            }
            Func::TemperatureIn => {
                let (r, ps) = self.particulas(arg(0))?;
                if ps.is_empty() {
                    Value::Float(w.climate_at(r.centro()).temperatura as f64)
                } else {
                    let s: f64 = ps
                        .iter()
                        .map(|&i| w.sim.particles.temperature[i as usize] as f64)
                        .sum();
                    Value::Float(s / ps.len() as f64)
                }
            }
            Func::WaterDepth => {
                let (_, ps) = self.particulas(arg(0))?;
                Value::Float(regiao::profundidade_liquido(w, &ps) as f64)
            }
            Func::MoistureIn => {
                let (r, ps) = self.particulas(arg(0))?;
                if ps.is_empty() {
                    Value::Float(w.climate_at(r.centro()).umidade_relativa as f64)
                } else {
                    let s: f64 = ps
                        .iter()
                        .map(|&i| w.sim.particles.moisture[i as usize] as f64)
                        .sum();
                    Value::Float(s / ps.len() as f64)
                }
            }
            Func::BurningIn => {
                let (_, ps) = self.particulas(arg(0))?;
                Value::Int(
                    ps.iter()
                        .filter(|&&i| {
                            w.sim.particles.flags[i as usize].contains(ParticleFlags::BURNING)
                        })
                        .count() as i64,
                )
            }
            Func::Time => Value::Float(w.sim.time),
            Func::Step => Value::Int(w.sim.step_index as i64),
            Func::Hour => Value::Float(w.clock.hour_of_day()),
            Func::Objective => {
                let id = self.texto(arg(0))?;
                let id = id.strip_prefix('/').unwrap_or(&id);
                if w.game.objetivo(id).is_none() {
                    return Err(self.erro(arg(0).span, format!("objetivo '{id}' não existe")));
                }
                let st = match jogo {
                    Some(j) => j.objective_status(id),
                    None => StatusObjetivo::inicial(w.game.objetivo(id)),
                };
                Value::Text(st.as_str().to_string())
            }
            Func::ObjectivesDone => Value::Bool(match jogo {
                Some(j) => j.objectives_done(&w.game),
                None => w.game.objetivos.iter().all(|o| o.opcional),
            }),
            Func::State => {
                let id = self.texto(arg(0))?;
                let id = id.strip_prefix('/').unwrap_or(&id);
                let m = w
                    .game
                    .maquina(id)
                    .ok_or_else(|| self.erro(arg(0).span, format!("máquina '{id}' não existe")))?;
                let st = jogo
                    .and_then(|j| j.fsm_state(id))
                    .unwrap_or(m.inicial.as_str());
                Value::Text(st.to_string())
            }
            Func::Event => {
                let tipo = self.texto(arg(0))?;
                let origem = match args.get(1) {
                    Some(x) => Some(self.ctx.resolver(&self.texto(x)?)),
                    None => None,
                };
                Value::Bool(self.ctx.eventos.iter().any(|ev| {
                    tipo_casa(&tipo, &ev.tipo) && origem.as_deref().is_none_or(|o| ev.origem == o)
                }))
            }
            Func::Deaths => Value::Int(jogo.map_or(0, |j| j.deaths()) as i64),
            Func::Music => {
                Value::Text(jogo.map_or_else(|| w.game.musica.padrao.clone(), |j| j.music_state()))
            }
            Func::Dialog => Value::Text(
                jogo.and_then(|j| j.dialog_id())
                    .unwrap_or_default()
                    .to_string(),
            ),
            Func::Ammo => {
                let id = self.entidade(arg(0))?;
                let pente = jogo
                    .and_then(|j| j.combat_view(w, &id))
                    .and_then(|v| v.pente);
                Value::Int(pente.map_or(-1, i64::from))
            }
            Func::Weapon => {
                let id = self.entidade(arg(0))?;
                Value::Text(
                    jogo.and_then(|j| j.combat_view(w, &id))
                        .map(|v| v.arma)
                        .unwrap_or_default(),
                )
            }
            Func::Sensor => {
                let id = self.texto(arg(0))?;
                let id = id.strip_prefix('/').unwrap_or(&id);
                Value::Bool(jogo.is_some_and(|j| j.sensor_on(id)))
            }
            Func::Daytime => Value::Bool(jogo.is_none_or(|j| j.de_dia())),
            Func::RacePosition | Func::RaceLap | Func::RaceFinished => {
                let id = self.entidade(arg(0))?;
                let c = self.texto(arg(1))?;
                let c = c.strip_prefix('/').unwrap_or(&c);
                match func {
                    Func::RacePosition => {
                        Value::Int(jogo.map_or(0, |j| i64::from(j.posicao_na_corrida(w, &id, c))))
                    }
                    Func::RaceLap => {
                        Value::Int(jogo.map_or(0, |j| i64::from(j.voltas_completas(w, &id, c))))
                    }
                    _ => Value::Bool(jogo.is_some_and(|j| j.chegou(&id, c))),
                }
            }
            Func::RaceTime => {
                let c = self.texto(arg(0))?;
                let c = c.strip_prefix('/').unwrap_or(&c);
                Value::Float(
                    jogo.and_then(|j| j.race_view(w, c))
                        .map_or(0.0, |v| v.tempo_s),
                )
            }
            Func::Random => Value::Float(self.ctx.rng.borrow_mut().next_f64()),
            Func::Vec => Value::Vec3(Vec3::new(
                self.numero(arg(0))? as f32,
                self.numero(arg(1))? as f32,
                self.numero(arg(2))? as f32,
            )),
            Func::Abs => match self.eval(arg(0))? {
                Value::Int(i) => Value::Int(i.saturating_abs()),
                v => Value::Float(
                    v.as_f64()
                        .ok_or_else(|| self.erro(arg(0).span, "esperado número"))?
                        .abs(),
                ),
            },
            Func::Min => Value::Float(self.numero(arg(0))?.min(self.numero(arg(1))?)),
            Func::Max => Value::Float(self.numero(arg(0))?.max(self.numero(arg(1))?)),
            Func::Floor => Value::Float(self.numero(arg(0))?.floor()),
            Func::Ceil => Value::Float(self.numero(arg(0))?.ceil()),
            Func::Round => Value::Float(self.numero(arg(0))?.round()),
            Func::Sqrt => {
                let x = self.numero(arg(0))?;
                if x < 0.0 {
                    return Err(self.erro(span, "raiz quadrada de número negativo"));
                }
                Value::Float(x.sqrt())
            }
            Func::Clamp => {
                let x = self.numero(arg(0))?;
                let lo = self.numero(arg(1))?;
                let hi = self.numero(arg(2))?;
                if lo > hi {
                    return Err(self.erro(span, "clamp com mínimo maior que o máximo"));
                }
                Value::Float(x.clamp(lo, hi))
            }
        })
    }
}

fn flt(op: OpBinario, x: f64, y: f64) -> f64 {
    match op {
        OpBinario::Soma => x + y,
        OpBinario::Sub => x - y,
        OpBinario::Mul => x * y,
        OpBinario::Div => x / y,
        OpBinario::Resto => x.rem_euclid(y),
        _ => f64::NAN,
    }
}

/// Igualdade da linguagem: números comparam pelo valor (inteiro = real), os demais só com o
/// mesmo tipo.
pub fn iguais(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            a.as_f64() == b.as_f64()
        }
        _ => a == b,
    }
}

/// Unidades de um item no inventário (do runtime ou, sem ele, o inicial das regras).
fn quantidade(w: &World<GameRules>, jogo: Option<&GameRuntime>, ent: &str, item: &str) -> u32 {
    match jogo {
        Some(j) => j.item_count(ent, item),
        None => w
            .game
            .inventarios
            .get(ent)
            .map(|v| {
                v.iter()
                    .filter(|p| p.item == item)
                    .map(|p| p.quantidade)
                    .sum()
            })
            .unwrap_or(0),
    }
}

/// Avalia uma expressão já analisada.
pub(crate) fn avaliar(e: &Expr, fonte: &str, ctx: &EvalCtx<'_>) -> Result<Value, CondError> {
    Av { ctx, fonte }.eval(e)
}
