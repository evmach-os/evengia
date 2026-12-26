//! Ações longas do ModBridge (`player.autopilot`, `companion.*`): máquinas de estados que a ponte de
//! eventos avança a cada tick (10 Hz de simulação). São primitivas: o host decide o que e em que
//! ordem; aqui só se executa.
//!
//! - Uma ação por entidade; a nova interrompe a anterior, e um comando direto (andar, seguir, parar)
//!   também a interrompe.
//! - Toda mudança no mundo passa pela [`Engine`] (entradas gravadas), então o replay repete o
//!   resultado sem repetir as decisões. O tempo é o da simulação: pausada, a ação espera.
//! - Fim: `player.task_finished` ou `companion.action_finished` com `action`, `success`, `reason` (na
//!   falha) e os dados da ação. Andamento: `*.task_progress` a cada mudança de etapa ou de ponto.
//! - `wait` com `sandbox` passeia sem fim até outra ordem (sem evento de fim); os pontos saem de
//!   `DetRng`, com a semente da cena, a entidade e o passo inicial.

use super::conv;
use super::eventos::evento;
use super::materia::{self, Celula};
use super::objetos::{self, Uso};
use super::proto as mb;
use super::receitas::{self, Busca, Escolha, Solto, Via};
use crate::engine::{Engine, LookTarget, MoveOptions};
use crate::error::{ApiError, ApiResult};
use crate::navegacao::AlvoRota;
use game::Pilha;
use glam::Vec3;
use sim_core::DetRng;
use std::collections::{BTreeMap, BTreeSet};
use world::Value;

/// Velocidade ao correr (a mesma da ação `mover` com `correr`).
const CORRER: f32 = 1.8;
/// Tolerância padrão de chegada do `walk`, m.
pub(crate) const CHEGADA_PADRAO: f32 = 0.5;
/// Raio padrão do `collect` e do `pick_up`, m.
const RAIO_COLETA: f64 = 8.0;
/// Pontos aceitos num `walk`.
const PONTOS_MAX: usize = 4096;
/// `reason` de quem foi interrompido por outra ordem.
pub(crate) const INTERROMPIDA: &str = "interrupted";

/// Quem executa (muda o nome dos eventos).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quem {
    /// Protagonista.
    Jogador,
    /// Companheiro.
    Companheiro,
}

impl Quem {
    fn evento_fim(self) -> &'static str {
        match self {
            Quem::Jogador => "player.task_finished",
            Quem::Companheiro => "companion.action_finished",
        }
    }

    fn evento_andamento(self) -> &'static str {
        match self {
            Quem::Jogador => "player.task_progress",
            Quem::Companheiro => "companion.task_progress",
        }
    }
}

/// O que aconteceu num avanço.
enum Passo {
    /// Continua.
    Segue,
    /// Terminou: certo, ou o `reason` da falha.
    Fim(Result<(), String>),
}

fn falha(motivo: impl Into<String>) -> ApiResult<Passo> {
    Ok(Passo::Fim(Err(motivo.into())))
}

const PRONTO: ApiResult<Passo> = Ok(Passo::Fim(Ok(())));

/// Contexto de um avanço.
struct Ctx<'a> {
    e: &'a mut Engine,
    id: &'a str,
    /// Tempo simulado, s.
    agora: f64,
    /// Motivos de `nav.failed` desde o último avanço.
    falhas: &'a BTreeMap<String, String>,
}

impl Ctx<'_> {
    fn pos(&self) -> ApiResult<Vec3> {
        materia::posicao(self.e, self.id)
    }
}

// ---------------------------------------------------------------------------------------------
// Andar
// ---------------------------------------------------------------------------------------------

/// Uma ida a um ponto pela extensão `nav`.
#[derive(Clone, Debug, PartialEq)]
struct Ida {
    destino: Vec3,
    chegada: f32,
}

enum Andamento {
    Indo,
    Chegou,
    /// `interrupted`, `stuck` ou `unreachable`.
    Falhou(&'static str),
}

/// Motivo de `nav.failed` → `reason` do protocolo.
fn motivo_nav(m: Option<&str>) -> &'static str {
    match m {
        Some("preso") => "stuck",
        _ => "unreachable",
    }
}

impl Ida {
    fn iniciar(c: &mut Ctx<'_>, destino: Vec3, chegada: f32, velocidade: f32) -> ApiResult<Self> {
        c.e.move_to(
            c.id,
            destino,
            &MoveOptions {
                velocidade,
                distancia: chegada,
                ..MoveOptions::default()
            },
        )?;
        Ok(Self { destino, chegada })
    }

    fn andamento(&self, c: &Ctx<'_>) -> ApiResult<Andamento> {
        let agente = c.e.locomotion(c.id);
        if let Some(r) = agente.as_ref().and_then(|a| a.rota.as_ref()) {
            return Ok(if r.alvo == AlvoRota::Ponto(self.destino) {
                Andamento::Indo
            } else {
                Andamento::Falhou(INTERROMPIDA)
            });
        }
        if agente.is_some_and(|a| a.mover.is_some()) {
            return Ok(Andamento::Falhou(INTERROMPIDA));
        }
        let d = c.pos()? - self.destino;
        Ok(if Vec3::new(d.x, 0.0, d.z).length() <= self.chegada + 0.6 {
            Andamento::Chegou
        } else {
            Andamento::Falhou(motivo_nav(c.falhas.get(c.id).map(String::as_str)))
        })
    }
}

#[derive(Debug)]
struct Caminhada {
    pontos: Vec<Vec3>,
    /// Pontos alcançados.
    k: usize,
    chegada: f32,
    velocidade: f32,
    ida: Option<Ida>,
    ultima: Option<Vec3>,
    andou: f32,
}

impl Caminhada {
    fn avancar(&mut self, c: &mut Ctx<'_>) -> ApiResult<Passo> {
        let p = c.pos()?;
        self.andou += self.ultima.map_or(0.0, |u| u.distance(p));
        self.ultima = Some(p);
        if let Some(ida) = &self.ida {
            match ida.andamento(c)? {
                Andamento::Indo => return Ok(Passo::Segue),
                // os pontos vêm do host: sem passagem até o próximo é o mesmo que preso
                Andamento::Falhou("unreachable") => return falha("stuck"),
                Andamento::Falhou(m) => return falha(m),
                Andamento::Chegou => {
                    self.k += 1;
                    self.ida = None;
                }
            }
        }
        let Some(alvo) = self.pontos.get(self.k).copied() else {
            return PRONTO;
        };
        let chegada = if self.k + 1 == self.pontos.len() {
            self.chegada
        } else {
            CHEGADA_PADRAO
        };
        self.ida = Some(Ida::iniciar(c, alvo, chegada, self.velocidade)?);
        Ok(Passo::Segue)
    }
}

// ---------------------------------------------------------------------------------------------
// Quebrar um bloco
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Quebra {
    celula: Celula,
    recolher: bool,
    /// Quando o bloco cede, s (`None` = ainda não começou a bater).
    ate: Option<f64>,
    /// Material do bloco.
    bloco: String,
    quebrou: bool,
}

impl Quebra {
    fn avancar(&mut self, c: &mut Ctx<'_>) -> ApiResult<Passo> {
        let Some(m) = materia::bloco_em(c.e, self.celula) else {
            return falha("no_block");
        };
        if !materia::ao_alcance(c.e, c.id, self.celula) {
            return falha("too_far");
        }
        let centro = materia::centro(self.celula);
        let Some(ate) = self.ate else {
            c.e.look(c.id, LookTarget::Ponto(centro))?;
            self.ate = Some(c.agora + materia::tempo_de_quebra(c.e, m));
            return Ok(Passo::Segue);
        };
        if c.agora < ate {
            return Ok(Passo::Segue);
        }
        // esvaziar a célula levaria junto o corpo de quem estivesse nela
        if materia::ocupado_por_alguem(c.e, centro) {
            return falha("unsafe");
        }
        self.bloco = c.e.world().materiais.name(m).to_string();
        if materia::quebrar(c.e, self.celula)? == 0 {
            return falha("no_block");
        }
        self.quebrou = true;
        if self.recolher {
            c.e.game_input(game::comandos::dar_item(c.id, &self.bloco, 1))?;
        } else {
            receitas::soltar(c.e, &self.bloco, 1, centro - Vec3::Y * 0.5)?;
        }
        PRONTO
    }
}

// ---------------------------------------------------------------------------------------------
// Pegar do chão
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Coleta {
    /// Só este item (vazio = qualquer).
    item: String,
    /// Só esta entidade (vazio = qualquer).
    entidade: String,
    /// Para no primeiro que pegar.
    um: bool,
    meio: Vec3,
    raio: f32,
    vistos: BTreeSet<String>,
    pegos: BTreeMap<String, u32>,
    motivo: Option<String>,
    indo: Option<(Ida, Solto)>,
}

impl Coleta {
    fn candidatos(&self, e: &Engine, id: &str) -> Vec<Solto> {
        receitas::soltos(e, id, self.meio, self.raio)
            .into_iter()
            .filter(|s| {
                !self.vistos.contains(&s.id)
                    && (self.item.is_empty()
                        || s.item == self.item
                        || self.item.rsplit(':').next() == Some(s.item.as_str()))
                    && (self.entidade.is_empty() || s.id == self.entidade)
            })
            .collect()
    }

    fn pegar(&mut self, c: &mut Ctx<'_>, s: &Solto) {
        self.vistos.insert(s.id.clone());
        match receitas::pegar(c.e, c.id, s) {
            Ok(()) => *self.pegos.entry(s.item.clone()).or_default() += s.quantidade,
            Err(x) => self.motivo = Some(x.detail()),
        }
    }

    fn avancar(&mut self, c: &mut Ctx<'_>) -> ApiResult<Passo> {
        if let Some((ida, s)) = self.indo.take() {
            match ida.andamento(c)? {
                Andamento::Indo => {
                    self.indo = Some((ida, s));
                    return Ok(Passo::Segue);
                }
                Andamento::Falhou(INTERROMPIDA) => return falha(INTERROMPIDA),
                Andamento::Falhou(m) => {
                    self.vistos.insert(s.id.clone());
                    self.motivo = Some(m.into());
                }
                Andamento::Chegou => self.pegar(c, &s),
            }
        }
        if self.um && !self.pegos.is_empty() {
            return PRONTO;
        }
        let Some(s) = self.candidatos(c.e, c.id).into_iter().next() else {
            return if self.pegos.is_empty() {
                falha(self.motivo.take().unwrap_or_else(|| "nothing_found".into()))
            } else {
                PRONTO
            };
        };
        if c.pos()?.distance(s.pos) <= s.alcance {
            self.pegar(c, &s);
        } else {
            let ida = Ida::iniciar(c, s.pos, (s.alcance * 0.6).clamp(0.4, 1.2), 1.0)?;
            self.indo = Some((ida, s));
        }
        Ok(Passo::Segue)
    }
}

// ---------------------------------------------------------------------------------------------
// Fabricar e comer
// ---------------------------------------------------------------------------------------------

/// Uma receita rodando até a quantidade pedida, com o ator já ao alcance da bancada. Serve à ação do
/// companheiro (um avanço por tick) e à resposta do `craft` do jogador.
#[derive(Debug)]
pub(crate) struct Producao {
    receita: Escolha,
    vezes: u32,
    feitas: u32,
    /// Rodada com tempo em andamento: quando o jogo entrega, s, e o inventário antes disso.
    entrega: Option<(f64, Vec<Pilha>)>,
    /// Itens que saíram.
    pub(crate) feito: BTreeMap<String, u32>,
    /// Itens gastos.
    pub(crate) gasto: BTreeMap<String, u32>,
    /// Itens que faltaram.
    pub(crate) falta: BTreeMap<String, u32>,
}

impl Producao {
    pub(crate) fn nova(busca: &Busca, receita: Escolha, quantidade: i32) -> Self {
        Self {
            vezes: receitas::vezes(busca, &receita, quantidade),
            receita,
            feitas: 0,
            entrega: None,
            feito: BTreeMap::new(),
            gasto: BTreeMap::new(),
            falta: BTreeMap::new(),
        }
    }

    /// Tempo de jogo que leva, s.
    pub(crate) fn duracao(&self) -> f64 {
        match self.receita.via {
            Via::Receita(_, t) => t * f64::from(self.vezes),
            _ => 0.0,
        }
    }

    /// Avança o que der agora. `None` = esperando o tempo da receita; senão o fim, com o `reason`.
    pub(crate) fn avancar(&mut self, e: &mut Engine, ator: &str) -> Option<Result<(), String>> {
        fn somar(em: &mut BTreeMap<String, u32>, m: &BTreeMap<String, u32>) {
            for (k, n) in m {
                *em.entry(k.clone()).or_default() += n;
            }
        }
        if let Some((t, base)) = &self.entrega {
            let agora = e.world().sim.time;
            if agora < *t {
                return None;
            }
            // só conta o que chegou de fato: o jogo pode ter parado (fim de fase) antes da entrega
            let da = &self.receita.saldo.da;
            let chegou: BTreeMap<String, u32> = receitas::ganhos(base, &e.inventory(ator))
                .into_iter()
                .filter_map(|(k, n)| da.get(&k).map(|q| (k, n.min(*q))))
                .collect();
            if chegou.is_empty() {
                return (agora > t + 1.0).then(|| Err("not_delivered".into()));
            }
            self.entrega = None;
            somar(&mut self.feito, &chegou);
            self.feitas += 1;
        }
        while self.feitas < self.vezes {
            let antes = e.inventory(ator);
            match receitas::rodar(e, ator, &self.receita) {
                Ok(tempo) => {
                    let depois = e.inventory(ator);
                    somar(&mut self.gasto, &receitas::ganhos(&depois, &antes));
                    if tempo > 0.0 {
                        self.entrega = Some((e.world().sim.time + tempo, depois));
                        return None;
                    }
                    somar(&mut self.feito, &receitas::ganhos(&antes, &depois));
                    self.feitas += 1;
                }
                Err(m) => {
                    let resto = self.vezes - self.feitas;
                    self.falta = self
                        .receita
                        .saldo
                        .tira
                        .iter()
                        .filter_map(|(item, n)| {
                            let tem = receitas::carrega(e, ator, item);
                            let f = (n * resto).saturating_sub(tem);
                            (f > 0).then(|| (item.clone(), f))
                        })
                        .collect();
                    return Some(Err(m));
                }
            }
        }
        Some(Ok(()))
    }
}

#[derive(Debug)]
struct Fabrica {
    busca: Busca,
    quantidade: i32,
    estacao: String,
    indo: Option<(Ida, Escolha)>,
    /// Bancada usada (vazia = a receita é do próprio ator).
    usou: String,
    producao: Option<Producao>,
    falta: BTreeMap<String, u32>,
}

impl Fabrica {
    fn avancar(&mut self, c: &mut Ctx<'_>) -> ApiResult<Passo> {
        if let Some(p) = &mut self.producao {
            return Ok(match p.avancar(c.e, c.id) {
                None => Passo::Segue,
                Some(r) => {
                    self.falta = std::mem::take(&mut p.falta);
                    Passo::Fim(r)
                }
            });
        }
        let r = match self.indo.take() {
            Some((ida, r)) => match ida.andamento(c)? {
                Andamento::Indo => {
                    self.indo = Some((ida, r));
                    return Ok(Passo::Segue);
                }
                Andamento::Falhou(m) => return falha(m),
                Andamento::Chegou => r,
            },
            None => {
                let r = match receitas::escolher(c.e, c.id, &self.busca, &self.estacao) {
                    Ok(r) => r,
                    Err(x) => return falha(x.motivo()),
                };
                if !r.falta.is_empty() {
                    self.falta = r.falta;
                    return falha("missing_materials");
                }
                if c.pos()?.distance(r.pos) > r.alcance {
                    let ida = Ida::iniciar(c, r.pos, (r.alcance * 0.7).max(0.4), 1.0)?;
                    self.indo = Some((ida, r));
                    return Ok(Passo::Segue);
                }
                r
            }
        };
        if r.alvo != c.id {
            self.usou = receitas::estacao(c.e, &r.alvo);
        }
        self.producao = Some(Producao::nova(&self.busca, r, self.quantidade));
        // a primeira rodada já sai neste tick
        self.avancar(c)
    }
}

// ---------------------------------------------------------------------------------------------
// Usar um objeto
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Ativacao {
    entidade: String,
    ponto: Option<Vec3>,
    /// Anda até o alvo se precisar.
    anda: bool,
    indo: Option<(Ida, Uso)>,
    alvo: Option<Uso>,
    itens: BTreeMap<String, u32>,
    estado: &'static str,
}

impl Ativacao {
    fn avancar(&mut self, c: &mut Ctx<'_>) -> ApiResult<Passo> {
        let u = match self.indo.take() {
            Some((ida, u)) => match ida.andamento(c)? {
                Andamento::Indo => {
                    self.indo = Some((ida, u));
                    return Ok(Passo::Segue);
                }
                Andamento::Falhou(m) => return falha(m),
                Andamento::Chegou => u,
            },
            None => {
                let Some(u) = objetos::achar(c.e, c.id, &self.entidade, self.ponto) else {
                    return falha("not_found");
                };
                self.alvo = Some(u.clone());
                if c.pos()?.distance(u.pos) > u.alcance {
                    if !self.anda {
                        return falha("too_far");
                    }
                    let ida = Ida::iniciar(c, u.pos, (u.alcance * 0.7).max(0.4), 1.0)?;
                    self.indo = Some((ida, u));
                    return Ok(Passo::Segue);
                }
                u
            }
        };
        c.e.look(c.id, LookTarget::Ponto(u.pos))?;
        match objetos::usar(c.e, c.id, &u) {
            Ok(itens) => {
                self.itens = itens;
                self.estado = c.e.entity(&u.id).map_or("", |x| objetos::estado(&x));
                PRONTO
            }
            Err(m) => falha(m),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Passear (`wait` com sandbox)
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Passeio {
    meio: Vec3,
    raio: f32,
    rng: DetRng,
    ida: Option<Ida>,
    /// Parado até, s.
    ate: f64,
}

impl Passeio {
    fn avancar(&mut self, c: &mut Ctx<'_>) -> ApiResult<Passo> {
        if let Some(ida) = &self.ida {
            match ida.andamento(c)? {
                Andamento::Indo => return Ok(Passo::Segue),
                Andamento::Falhou(INTERROMPIDA) => return falha(INTERROMPIDA),
                Andamento::Falhou(_) | Andamento::Chegou => {
                    self.ida = None;
                    self.ate = c.agora + self.rng.range_f32(2.0, 6.0) as f64;
                }
            }
        }
        if c.agora < self.ate {
            return Ok(Passo::Segue);
        }
        let eu = c.pos()?;
        for _ in 0..8 {
            let a = self.rng.range_f32(0.0, std::f32::consts::TAU);
            // raiz: pontos espalhados por igual na área
            let r = self.raio * self.rng.next_f32().sqrt();
            let (x, z) = (self.meio.x + a.cos() * r, self.meio.z + a.sin() * r);
            let Some(y) = materia::chao(c.e, Vec3::new(x, self.meio.y, z)) else {
                continue;
            };
            let p = Vec3::new(x, y, z);
            if c.e
                .path_preview(eu, p, "humano")
                .is_ok_and(|x| x.completo && x.comprimento <= self.raio * 3.0)
            {
                self.ida = Some(Ida::iniciar(c, p, CHEGADA_PADRAO, 0.7)?);
                return Ok(Passo::Segue);
            }
        }
        self.ate = c.agora + 3.0;
        Ok(Passo::Segue)
    }
}

// ---------------------------------------------------------------------------------------------
// Tarefa
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
enum Plano {
    Andar(Caminhada),
    Quebrar(Quebra),
    Coletar(Coleta),
    Fabricar(Fabrica),
    Ativar(Ativacao),
    Passear(Passeio),
}

/// Ação pronta para [`Tarefas::iniciar`].
#[derive(Debug)]
pub(crate) struct Tarefa {
    /// Nome da ação no protocolo.
    acao: &'static str,
    /// Tempo máximo de simulação, s.
    limite_s: f64,
    plano: Plano,
    /// O que a resposta já diz, além de `accepted`.
    resposta: Vec<(&'static str, mb::Value)>,
}

fn nao_negativo(v: f64, nome: &str) -> ApiResult<()> {
    if v.is_finite() && v >= 0.0 {
        Ok(())
    } else {
        Err(ApiError::invalid(format!("{nome} inválido: {v}")))
    }
}

/// Quantidade do protocolo: 0 = 1; negativa é inválida.
pub(crate) fn quantidade(n: i32) -> ApiResult<i32> {
    if n < 0 {
        Err(ApiError::invalid(format!("count inválido: {n}")))
    } else {
        Ok(n.max(1))
    }
}

fn rng_para(e: &Engine, id: &str) -> DetRng {
    let w = e.world();
    // FNV-1a do id: estável entre execuções
    let h = id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ b as u64).wrapping_mul(0x0100_0000_01b3)
    });
    DetRng::new(w.scene.seed).fork(h ^ w.sim.step_index)
}

/// Canto da célula, como as posições de bloco do protocolo.
fn canto(c: Celula) -> mb::Value {
    conv::valor(&Value::Vec3(materia::centro(c) - Vec3::splat(0.5)))
}

impl Tarefa {
    /// Nome da ação.
    pub(crate) fn acao(&self) -> &'static str {
        self.acao
    }

    /// Dados da resposta imediata.
    pub(crate) fn resposta(&mut self) -> Vec<(&'static str, mb::Value)> {
        std::mem::take(&mut self.resposta)
    }

    /// `walk`: passa pelos pontos, em ordem.
    pub(crate) fn andar(
        de: Vec3,
        pontos: Vec<Vec3>,
        chegada: f64,
        velocidade: f64,
    ) -> ApiResult<Self> {
        nao_negativo(chegada, "arrive_m")?;
        nao_negativo(velocidade, "speed")?;
        if pontos.is_empty() || pontos.len() > PONTOS_MAX {
            return Err(ApiError::invalid(format!(
                "walk aceita de 1 a {PONTOS_MAX} pontos, não {}",
                pontos.len()
            )));
        }
        if pontos.iter().any(|p| !p.is_finite()) {
            return Err(ApiError::invalid("walk com ponto não finito"));
        }
        let velocidade = if velocidade > 0.0 {
            velocidade.clamp(0.1, 4.0) as f32
        } else {
            1.0
        };
        let comprimento: f32 = std::iter::once(&de)
            .chain(&pontos)
            .zip(&pontos)
            .map(|(a, b)| a.distance(*b))
            .sum();
        Ok(Self {
            acao: "walk",
            // o prazo do protocolo (2 s por ponto + 10 s) e o tempo de andar com folga
            limite_s: 10.0
                + 2.0 * pontos.len() as f64
                + 2.0 * (comprimento / (1.4 * velocidade)) as f64,
            resposta: vec![("points", conv::inteiro(pontos.len() as i64))],
            plano: Plano::Andar(Caminhada {
                pontos,
                k: 0,
                chegada: if chegada > 0.0 {
                    chegada.min(10.0) as f32
                } else {
                    CHEGADA_PADRAO
                },
                velocidade,
                ida: None,
                ultima: None,
                andou: 0.0,
            }),
        })
    }

    /// Velocidade do `walk` do jogador.
    pub(crate) fn velocidade_do_jogador(correr: bool) -> f64 {
        if correr { CORRER as f64 } else { 1.0 }
    }

    /// `break_block` e `mine_block`: um bloco, sem andar. Sem bloco ali → `NOT_FOUND` já aqui.
    pub(crate) fn quebrar(
        e: &Engine,
        acao: &'static str,
        p: Vec3,
        recolher: bool,
    ) -> ApiResult<Self> {
        let celula = materia::celula_de(p);
        let m = materia::bloco_em(e, celula).ok_or_else(|| {
            ApiError::not_found(
                "no_block: não há bloco nesse lugar (chão estático e terreno sem partículas não são blocos)",
            )
        })?;
        let bloco = e.world().materiais.name(m).to_string();
        Ok(Self {
            acao,
            limite_s: 30.0,
            resposta: vec![("block", conv::texto(&bloco)), ("position", canto(celula))],
            plano: Plano::Quebrar(Quebra {
                celula,
                recolher,
                ate: None,
                bloco,
                quebrou: false,
            }),
        })
    }

    /// `collect` (tudo no raio) e `pick_up` (um item).
    pub(crate) fn coletar(
        e: &Engine,
        id: &str,
        acao: &'static str,
        item: &str,
        entidade: &str,
        raio: f64,
    ) -> ApiResult<Self> {
        nao_negativo(raio, "radius_m")?;
        if !entidade.is_empty() {
            e.entity(entidade)?;
        }
        let raio = if raio > 0.0 {
            raio.min(objetos::RAIO_MAX)
        } else if entidade.is_empty() {
            RAIO_COLETA
        } else {
            objetos::RAIO_MAX
        };
        let c = Coleta {
            item: item.trim().to_string(),
            entidade: entidade.to_string(),
            um: acao == "pick_up",
            meio: materia::posicao(e, id)?,
            raio: raio as f32,
            vistos: BTreeSet::new(),
            pegos: BTreeMap::new(),
            motivo: None,
            indo: None,
        };
        let achados = c.candidatos(e, id).len();
        Ok(Self {
            acao,
            limite_s: 60.0 + 10.0 * achados.min(60) as f64,
            resposta: vec![("found", conv::inteiro(achados as i64))],
            plano: Plano::Coletar(c),
        })
    }

    /// `craft` e `eat`: anda até a bancada se precisar. As falhas saem no evento de fim.
    pub(crate) fn fabricar(
        acao: &'static str,
        busca: Busca,
        quantidade: i32,
        estacao: &str,
    ) -> Self {
        Self {
            acao,
            // só o caminho: o tempo da receita entra quando ela é escolhida
            limite_s: 90.0,
            resposta: Vec::new(),
            plano: Plano::Fabricar(Fabrica {
                busca,
                quantidade,
                estacao: estacao.trim().to_string(),
                indo: None,
                usou: String::new(),
                producao: None,
                falta: BTreeMap::new(),
            }),
        }
    }

    /// `interact` (anda até o alvo) e `activate` (o jogador precisa estar perto).
    pub(crate) fn ativar(
        acao: &'static str,
        entidade: &str,
        ponto: Option<Vec3>,
        anda: bool,
    ) -> Self {
        Self {
            acao,
            limite_s: 60.0,
            resposta: Vec::new(),
            plano: Plano::Ativar(Ativacao {
                entidade: entidade.to_string(),
                ponto,
                anda,
                indo: None,
                alvo: None,
                itens: BTreeMap::new(),
                estado: "",
            }),
        }
    }

    /// `wait` com `sandbox`: passeia no raio até outra ordem.
    pub(crate) fn passear(e: &Engine, id: &str, meio: Vec3, raio: f32) -> Self {
        Self {
            acao: "wait",
            limite_s: f64::INFINITY,
            resposta: Vec::new(),
            plano: Plano::Passear(Passeio {
                meio,
                raio,
                rng: rng_para(e, id),
                ida: None,
                ate: 0.0,
            }),
        }
    }

    /// `wait` não é uma ação longa do protocolo: não gera eventos.
    fn silenciosa(&self) -> bool {
        matches!(self.plano, Plano::Passear(_))
    }

    fn avancar(&mut self, c: &mut Ctx<'_>) -> ApiResult<Passo> {
        match &mut self.plano {
            Plano::Andar(x) => x.avancar(c),
            Plano::Quebrar(x) => x.avancar(c),
            Plano::Coletar(x) => x.avancar(c),
            Plano::Fabricar(x) => {
                let parada = x.producao.is_none();
                let r = x.avancar(c);
                if parada && let Some(p) = &x.producao {
                    self.limite_s += p.duracao() * 1.5;
                }
                r
            }
            Plano::Ativar(x) => x.avancar(c),
            Plano::Passear(x) => x.avancar(c),
        }
    }

    /// Etapa, detalhe e fração feita (quando dá para saber).
    fn andamento(&self) -> (&'static str, String, Option<f64>) {
        let indo = |sim: bool, etapa: &'static str| if sim { "andando" } else { etapa };
        match &self.plano {
            Plano::Andar(x) => (
                "ponto",
                format!("{}/{}", x.k, x.pontos.len()),
                Some(x.k as f64 / x.pontos.len().max(1) as f64),
            ),
            Plano::Quebrar(x) => ("quebrando", x.bloco.clone(), None),
            Plano::Coletar(x) => (
                "coletando",
                format!("{} itens", x.pegos.values().sum::<u32>()),
                None,
            ),
            Plano::Fabricar(x) => (
                indo(
                    x.indo.is_some(),
                    if self.acao == "eat" {
                        "comendo"
                    } else {
                        "fabricando"
                    },
                ),
                String::new(),
                None,
            ),
            Plano::Ativar(x) => (
                indo(x.indo.is_some(), "usando"),
                x.alvo.as_ref().map(|u| u.id.clone()).unwrap_or_default(),
                None,
            ),
            Plano::Passear(_) => ("passeando", String::new(), None),
        }
    }

    /// Dados do resultado (vão no evento de fim).
    fn dados(&self, e: &Engine, id: &str) -> Vec<(&'static str, mb::Value)> {
        let itens = |m: &BTreeMap<String, u32>| conv::valor(&receitas::lista_itens(m));
        let texto = |m: &BTreeMap<String, u32>| {
            let l: Vec<String> = m.iter().map(|(i, n)| receitas::texto_item(i, *n)).collect();
            conv::texto(&l.join(", "))
        };
        match &self.plano {
            Plano::Andar(x) => {
                let p = e.world().entity_position(id).unwrap_or_default();
                vec![
                    ("position", conv::valor(&Value::Vec3(p))),
                    ("reached", conv::inteiro(x.k as i64)),
                    ("points", conv::inteiro(x.pontos.len() as i64)),
                    ("distance", conv::real(x.andou as f64)),
                ]
            }
            Plano::Quebrar(x) => vec![
                ("block", conv::texto(&x.bloco)),
                ("position", canto(x.celula)),
                (
                    "drop",
                    conv::texto(&if x.quebrou {
                        receitas::texto_item(&x.bloco, 1)
                    } else {
                        String::new()
                    }),
                ),
                ("collected", conv::booleano(x.quebrou && x.recolher)),
                // a engine não tem ferramentas: sempre a mão
                ("tool", conv::texto("")),
            ],
            Plano::Coletar(x) => vec![
                ("items", itens(&x.pegos)),
                (
                    "collected",
                    conv::inteiro(x.pegos.values().sum::<u32>() as i64),
                ),
            ],
            Plano::Fabricar(x) if self.acao == "eat" => {
                let gasto = x.producao.as_ref().map(|p| texto(&p.gasto));
                let mut v = vec![("item", gasto.unwrap_or_else(|| conv::texto("")))];
                if let Some((food, max)) = conv::fome(e, id) {
                    v.push(("food", conv::real(food)));
                    v.push(("max_food", conv::real(max)));
                }
                v
            }
            Plano::Fabricar(x) => {
                let feito = x.producao.as_ref().map(|p| texto(&p.feito));
                let mut v = vec![
                    ("crafted", feito.unwrap_or_else(|| conv::texto(""))),
                    ("missing", itens(&x.falta)),
                ];
                let estacao = if x.usou.is_empty() {
                    &x.estacao
                } else {
                    &x.usou
                };
                if !estacao.is_empty() {
                    v.push(("station", conv::texto(estacao)));
                }
                v
            }
            Plano::Ativar(x) => vec![
                (
                    "target",
                    conv::texto(x.alvo.as_ref().map_or(&x.entidade, |u| &u.id)),
                ),
                ("kind", conv::texto(x.alvo.as_ref().map_or("", |u| u.kind))),
                ("state", conv::texto(x.estado)),
                ("items", itens(&x.itens)),
            ],
            Plano::Passear(_) => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Conjunto
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
struct Ativa {
    quem: Quem,
    tarefa: Tarefa,
    inicio_s: f64,
    inicio_passo: u64,
    ultimo_passo: u64,
    aviso: Option<(&'static str, String)>,
}

/// Resumo da ação em curso (para `npc.goals`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Resumo {
    /// Ação.
    pub(crate) acao: &'static str,
    /// Etapa.
    pub(crate) etapa: &'static str,
}

/// Ações em andamento, uma por entidade.
#[derive(Debug, Default)]
pub(crate) struct Tarefas {
    ativas: BTreeMap<String, Ativa>,
    /// Último intervalo de passos coberto por uma ação, por entidade.
    cobertos: BTreeMap<String, (u64, u64)>,
}

impl Tarefas {
    /// Nenhuma em andamento.
    pub(crate) fn vazia(&self) -> bool {
        self.ativas.is_empty()
    }

    /// Resumo da ação da entidade.
    pub(crate) fn resumo(&self, id: &str) -> Option<Resumo> {
        self.ativas.get(id).map(|a| Resumo {
            acao: a.tarefa.acao,
            etapa: a.tarefa.andamento().0,
        })
    }

    /// O evento de navegação desse passo é de dentro de uma ação (não vira `move_to`).
    pub(crate) fn cobre(&self, id: &str, passo: u64) -> bool {
        self.ativas.get(id).is_some_and(|a| passo >= a.inicio_passo)
            || self
                .cobertos
                .get(id)
                .is_some_and(|(de, ate)| (*de..=*ate).contains(&passo))
    }

    /// Registra o fim e devolve o evento (nenhum para as silenciosas).
    fn fim(
        &mut self,
        e: &Engine,
        id: &str,
        a: &Ativa,
        resultado: Result<(), String>,
    ) -> Option<mb::Event> {
        self.cobertos
            .insert(id.to_string(), (a.inicio_passo, e.world().sim.step_index));
        if a.tarefa.silenciosa() {
            return None;
        }
        let mut dados = vec![
            ("action", conv::texto(a.tarefa.acao)),
            ("success", conv::booleano(resultado.is_ok())),
        ];
        if let Err(m) = &resultado {
            dados.push(("reason", conv::texto(m)));
        }
        dados.extend(a.tarefa.dados(e, id));
        Some(evento(a.quem.evento_fim(), id, "", dados, None))
    }

    /// Interrompe a ação da entidade e para o movimento dela. Devolve o nome da ação e o evento.
    pub(crate) fn cancelar(
        &mut self,
        e: &mut Engine,
        id: &str,
        motivo: &str,
    ) -> Option<(&'static str, Option<mb::Event>)> {
        let a = self.ativas.remove(id)?;
        if let Err(x) = e.stop_moving(id) {
            tracing::debug!("ModBridge: parar '{id}': {x}");
        }
        let ev = self.fim(e, id, &a, Err(motivo.to_string()));
        Some((a.tarefa.acao, ev))
    }

    /// Interrompe todas (o servidor vai parar).
    pub(crate) fn cancelar_todas(&mut self, e: &mut Engine, motivo: &str) -> Vec<mb::Event> {
        let ids: Vec<String> = self.ativas.keys().cloned().collect();
        ids.iter()
            .filter_map(|id| self.cancelar(e, id, motivo)?.1)
            .collect()
    }

    /// Começa uma ação (a anterior da entidade termina `interrupted`).
    pub(crate) fn iniciar(
        &mut self,
        e: &mut Engine,
        id: &str,
        quem: Quem,
        tarefa: Tarefa,
    ) -> Option<mb::Event> {
        let antes = self.cancelar(e, id, INTERROMPIDA).and_then(|x| x.1);
        let w = e.world();
        self.ativas.insert(
            id.to_string(),
            Ativa {
                quem,
                tarefa,
                inicio_s: w.sim.time,
                inicio_passo: w.sim.step_index,
                ultimo_passo: w.sim.step_index,
                aviso: None,
            },
        );
        antes
    }

    /// Avança todas um tick. `falhas` = motivos de `nav.failed` desde o tick anterior.
    pub(crate) fn avancar(
        &mut self,
        e: &mut Engine,
        falhas: &BTreeMap<String, String>,
    ) -> Vec<mb::Event> {
        let mut saida = Vec::new();
        for (id, mut a) in std::mem::take(&mut self.ativas) {
            let (passo, agora) = (e.world().sim.step_index, e.world().sim.time);
            let vivo = e.world().entity(&id).is_some_and(|x| x.vivo);
            let r = if !vivo {
                falha("dead")
            } else if passo < a.ultimo_passo {
                // um snapshot foi restaurado: a ação era do futuro que não existe mais
                falha(INTERROMPIDA)
            } else if agora - a.inicio_s > a.tarefa.limite_s {
                falha("timeout")
            } else {
                a.ultimo_passo = passo;
                a.tarefa.avancar(&mut Ctx {
                    e,
                    id: &id,
                    agora,
                    falhas,
                })
            };
            let fim = match r {
                Ok(Passo::Segue) => None,
                Ok(Passo::Fim(r)) => Some(r),
                Err(x) => Some(Err(x.detail())),
            };
            let Some(r) = fim else {
                let (etapa, detalhe, fracao) = a.tarefa.andamento();
                let mudou = a
                    .aviso
                    .as_ref()
                    .is_none_or(|(et, d)| *et != etapa || *d != detalhe);
                if mudou && !a.tarefa.silenciosa() {
                    let mut dados = vec![
                        ("action", conv::texto(a.tarefa.acao)),
                        ("step", conv::texto(etapa)),
                        ("detail", conv::texto(&detalhe)),
                    ];
                    if let Some(f) = fracao {
                        dados.push(("progress", conv::real(f)));
                    }
                    saida.push(evento(a.quem.evento_andamento(), &id, "", dados, None));
                    a.aviso = Some((etapa, detalhe));
                }
                self.ativas.insert(id, a);
                continue;
            };
            // larga a rota da ação, mas não a de quem a interrompeu
            if vivo
                && r.as_ref().is_err_and(|m| m != INTERROMPIDA)
                && let Err(x) = e.stop_moving(&id)
            {
                tracing::debug!("ModBridge: parar '{id}': {x}");
            }
            saida.extend(self.fim(e, &id, &a, r));
        }
        saida
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_confere_os_limites() {
        let anda = |p: Vec<Vec3>, chegada, vel| Tarefa::andar(Vec3::ZERO, p, chegada, vel);
        assert!(anda(vec![], 0.0, 0.0).is_err());
        assert!(anda(vec![Vec3::NAN], 0.0, 0.0).is_err());
        assert!(anda(vec![Vec3::X], -1.0, 0.0).is_err());
        assert!(anda(vec![Vec3::X], 0.0, f64::INFINITY).is_err());
        let mut t = anda(vec![Vec3::X, Vec3::X * 2.0], 0.0, 0.0).unwrap();
        // o protocolo pede ao menos 2 s por ponto + 10 s
        assert!(t.limite_s >= 14.0);
        assert_eq!(t.resposta()[0].1, conv::inteiro(2));
        assert_eq!(t.andamento().1, "0/2");
    }

    #[test]
    fn quantidade_zero_e_um() {
        assert_eq!(quantidade(0).unwrap(), 1);
        assert_eq!(quantidade(7).unwrap(), 7);
        assert!(quantidade(-1).is_err());
    }

    #[test]
    fn motivos_da_navegacao() {
        assert_eq!(motivo_nav(Some("preso")), "stuck");
        assert_eq!(motivo_nav(Some("sem_caminho")), "unreachable");
        assert_eq!(motivo_nav(None), "unreachable");
    }
}
