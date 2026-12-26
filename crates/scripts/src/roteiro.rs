//! O que Lua e TypeScript têm em comum: ler a pasta, recarregar ao salvar, chamar os scripts em ordem fixa, registrar
//! erros com arquivo e linha, desligar quem estoura o tempo, avisar quem pesa no passo e respeitar o orçamento. O
//! algoritmo do ponto fixo é o mesmo de `scripting/src/Evengia.ScriptHost/ScriptRuntime.Step.cs`.

use crate::dinamico;
use crate::relogio::Relogio;
use api::EngineEvent;
use api::events::TIPO_TICK;
use api::scripts::{Ambiente, Chamadas, MotorDeScripts};
use api::{ScriptDiagnostic, ScriptStatus};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime};
use world::project::linguagem::{Linguagem, arquivos_de_script};

/// De quanto em quanto tempo se olha se os arquivos mudaram.
const PROCURA: Duration = Duration::from_millis(250);
/// Tempo máximo na carga, na recarga e na parada, e da primeira chamada demorada de cada função.
const TEMPO_DE_CARGA: Duration = Duration::from_millis(500);
/// Depois de uma chamada demorada, quantas seguintes têm o teto curto (a primeira é tolerada, como no C#).
const CHAMADAS_ESTRITAS: u32 = 600;
/// Estouros seguidos do tempo máximo que desligam o script.
const ESTOUROS: u32 = 3;
/// Falhas seguidas registradas uma a uma; depois, uma a cada cem.
const FALHAS_NO_LOG: u32 = 3;
/// Tick que já pesa no passo.
const TICK_PESADO: Duration = Duration::from_millis(2);
/// Ticks de cada conta de peso; o aviso sai se um em cada dez pesar.
const JANELA_DE_PESO: u32 = 120;
/// Intervalo mínimo entre avisos de peso do mesmo script.
const AVISO_DE_PESO: Duration = Duration::from_secs(5);
/// Intervalo mínimo entre avisos de adiamento.
const AVISO_DE_ADIAMENTO: Duration = Duration::from_secs(30);

/// Fontes: caminho relativo a `scripts/`, com `/` → texto.
pub type Fontes = BTreeMap<String, String>;

/// Função do script a chamar.
#[derive(Clone, Copy)]
pub enum Gancho<'a> {
    Inicio,
    Tique(f32),
    Evento(&'a EngineEvent),
    Fim,
}

impl Gancho<'_> {
    fn numero(self) -> usize {
        match self {
            Gancho::Inicio => 0,
            Gancho::Tique(_) => 1,
            Gancho::Evento(_) => 2,
            Gancho::Fim => 3,
        }
    }

    pub fn nome(self) -> &'static str {
        match self {
            Gancho::Inicio => "onStart",
            Gancho::Tique(_) => "onTick",
            Gancho::Evento(_) => "onEvent",
            Gancho::Fim => "onStop",
        }
    }
}

/// Script carregado.
pub struct Script {
    pub nome: String,
    pub ordem: i64,
    /// Roda em todo passo, sem esperar o orçamento.
    pub critico: bool,
    /// De quantos em quantos passos o tick roda.
    pub cada: u32,
    /// Número dele no interpretador.
    pub numero: usize,
}

/// `every` do script: de 1 em 1 passo se faltar, for inválido ou o script for crítico.
pub fn a_cada(every: Option<f64>, critico: bool) -> u32 {
    match every {
        Some(n) if !critico && n >= 1.0 => n as u32,
        _ => 1,
    }
}

/// Interpretador com uma versão dos scripts carregada.
pub trait Interprete: Send + Sized {
    const LINGUAGEM: Linguagem;
    /// Carrega tudo. Erro = diagnósticos com arquivo e linha.
    fn carregar(
        fontes: &Fontes,
        chamadas: &Chamadas,
        relogio: &Arc<Relogio>,
    ) -> Result<(Self, Vec<Script>), Vec<ScriptDiagnostic>>;
    /// Chama uma função do script, se ele a tiver. Erro = mensagem com `arquivo:linha`.
    fn chamar(&mut self, script: &Script, g: Gancho, momento: Momento) -> Result<(), String>;
}

/// O que o contexto do script mostra numa chamada.
#[derive(Clone, Copy, Debug, Default)]
pub struct Momento {
    pub passo: u64,
    pub tempo_s: f64,
    /// Tempo simulado dos ticks interrompidos desde o último que chegou ao fim, s.
    pub perdido_s: f64,
}

struct Rodando {
    script: Script,
    /// Falhas e estouros seguidos, por função ([`Gancho::numero`]).
    falhas: [u32; 4],
    estouros: [u32; 4],
    desligado: bool,
    /// Chamadas que faltam para `onTick` e `onEvent` voltarem a ter tolerância.
    estritas: [u32; 2],
    /// Número do próximo evento a entregar.
    proximo: u64,
    /// Desencontro entre os scripts com o mesmo `cada`, pela ordem de execução.
    fase: u32,
    /// Tempo simulado desde o último tick entregue.
    acumulado: f32,
    /// Há um tick a entregar.
    devido: bool,
    /// Tempo dos ticks interrompidos desde o último que chegou ao fim. Não volta ao tick seguinte: um passo enorme
    /// quebraria o script que já estava com dificuldade.
    perdido: f64,
    /// Passos seguidos em que o tick foi adiado.
    esperou: u32,
    /// Começo da conta de peso atual.
    conta_desde: Instant,
    ticks: u32,
    pesados: u32,
    pior: Duration,
    avisado: Option<Instant>,
}

/// Motor de Lua ou de TypeScript.
pub struct Roteiro<I: Interprete> {
    pasta: PathBuf,
    chamadas: Chamadas,
    limite: Duration,
    relogio: Arc<Relogio>,
    mudou: Arc<AtomicBool>,
    atual: Option<(I, Vec<Rodando>)>,
    estado: ScriptStatus,
    carregou: bool,
    momento: (u64, f64),
    /// Eventos ainda não entregues a todos; `primeiro` é o número do mais antigo.
    eventos: VecDeque<EngineEvent>,
    primeiro: u64,
    adiamento: Adiamento,
}

/// Conta de passos em que algum tick ficou para depois.
#[derive(Default)]
struct Adiamento {
    passos: u32,
    adiados: u32,
    nomes: BTreeSet<String>,
    avisado: Option<Instant>,
}

impl<I: Interprete> Roteiro<I> {
    pub fn abrir(a: Ambiente) -> Self {
        let mudou = Arc::new(AtomicBool::new(true));
        observar(a.pasta.clone(), Arc::downgrade(&mudou), a.chamadas.clone());
        gravar_tipos(&a.projeto, I::LINGUAGEM);
        Self {
            pasta: a.pasta,
            chamadas: a.chamadas,
            limite: a.tempo_maximo,
            relogio: Arc::new(Relogio::new()),
            mudou,
            atual: None,
            estado: ScriptStatus {
                host: format!("{} (no processo)", I::LINGUAGEM.nome()),
                ..Default::default()
            },
            carregou: false,
            momento: (0, 0.0),
            eventos: VecDeque::new(),
            primeiro: 0,
            adiamento: Adiamento::default(),
        }
    }

    fn recarregar(&mut self) {
        let t = Instant::now();
        let r = ler(&self.pasta, I::LINGUAGEM)
            .and_then(|f| I::carregar(&f, &self.chamadas, &self.relogio));
        match r {
            Ok((interprete, mut scripts)) => {
                self.chamar_todos(Gancho::Fim);
                scripts.sort_by(|a, b| (a.ordem, &a.nome).cmp(&(b.ordem, &b.nome)));
                self.estado.scripts = scripts.iter().map(|s| s.nome.clone()).collect();
                self.estado.diagnosticos.clear();
                self.estado.estado = "ok".into();
                // o script de mesmo nome herda os eventos ainda não entregues
                let fim = self.primeiro + self.eventos.len() as u64;
                let antes: BTreeMap<String, u64> = self
                    .atual
                    .iter()
                    .flat_map(|(_, v)| v.iter().map(|r| (r.script.nome.clone(), r.proximo)))
                    .collect();
                let mut fases: BTreeMap<u32, u32> = BTreeMap::new();
                let rodando = scripts
                    .into_iter()
                    .map(|s| {
                        let n = fases.entry(s.cada).or_default();
                        let fase = *n % s.cada;
                        *n += 1;
                        Rodando {
                            proximo: antes.get(&s.nome).copied().unwrap_or(fim),
                            fase,
                            ..Rodando::new(s)
                        }
                    })
                    .collect();
                self.estado.pesados.clear();
                self.atual = Some((interprete, rodando));
                self.chamar_todos(Gancho::Inicio);
                if self.carregou {
                    self.estado.recargas += 1;
                }
                self.carregou = true;
            }
            // a versão anterior continua rodando
            Err(d) => {
                self.estado.estado = "error".into();
                self.estado.diagnosticos = d;
            }
        }
        self.estado.ultima_recarga_ms = t.elapsed().as_millis() as i64;
        self.chamadas.relatar(self.estado.clone());
    }

    /// Início ou parada de todos, fora do orçamento.
    fn chamar_todos(&mut self, g: Gancho) {
        for i in 0..self.quantos() {
            self.chamar(i, g, self.momento);
        }
    }

    fn quantos(&self) -> usize {
        self.atual.as_ref().map_or(0, |(_, v)| v.len())
    }

    fn chamar(&mut self, i: usize, g: Gancho, momento: (u64, f64)) {
        let Some((interprete, scripts)) = &mut self.atual else {
            return;
        };
        let r = &mut scripts[i];
        if r.desligado {
            return;
        }
        let k = match g {
            Gancho::Tique(_) => Some(0),
            Gancho::Evento(_) => Some(1),
            Gancho::Inicio | Gancho::Fim => None,
        };
        let limite = if k.is_some_and(|k| r.estritas[k] > 0) {
            self.limite
        } else {
            self.limite.max(TEMPO_DE_CARGA)
        };
        let t = Instant::now();
        self.relogio.comecar(limite);
        let agora = Momento {
            passo: momento.0,
            tempo_s: momento.1,
            perdido_s: r.perdido,
        };
        let ok = interprete.chamar(&r.script, g, agora);
        let gasto = t.elapsed();
        if let Some(k) = k {
            r.estritas[k] = if gasto >= self.limite {
                CHAMADAS_ESTRITAS
            } else {
                r.estritas[k].saturating_sub(1)
            };
        }
        let mut novo = None;
        match ok {
            Ok(()) => {
                r.falhas[g.numero()] = 0;
                r.estouros[g.numero()] = 0;
                if let Gancho::Tique(_) = g {
                    r.perdido = 0.0;
                }
            }
            Err(m) => novo = r.falhou(g, &m, self.relogio.estourou(), limite),
        }
        let mut mudou = false;
        if let Gancho::Tique(_) = g
            && let Some(peso) = r.pesar(gasto)
        {
            let nome = r.script.nome.clone();
            let antes = self.estado.pesados.len();
            self.estado.pesados.retain(|(n, _)| *n != nome);
            mudou = peso.is_some() || self.estado.pesados.len() != antes;
            if let Some(pior) = peso {
                self.estado.pesados.push((nome, pior.as_micros() as u32));
                self.estado.pesados.sort();
            }
        }
        if let Some(d) = novo {
            self.estado.estado = "error".into();
            self.estado.diagnosticos.push(d);
            let nome = &r.script.nome;
            self.estado.pesados.retain(|(n, _)| n != nome);
            mudou = true;
        }
        if mudou {
            self.chamadas.relatar(self.estado.clone());
        }
    }

    fn script(&mut self, i: usize) -> Option<&mut Rodando> {
        self.atual.as_mut().and_then(|(_, v)| v.get_mut(i))
    }

    /// Entrega os eventos pendentes, um de cada vez a todos. `false` = o orçamento acabou antes.
    fn entregar(&mut self, critico: bool, conta: &mut Conta) -> bool {
        let fila = std::mem::take(&mut self.eventos);
        let mut coube = true;
        'fila: for (n, e) in (self.primeiro..).zip(&fila) {
            for i in 0..self.quantos() {
                let Some(r) = self.script(i) else {
                    continue;
                };
                if r.script.critico != critico || r.proximo > n {
                    continue;
                }
                if !critico && conta.acabou() {
                    coube = false;
                    break 'fila;
                }
                r.proximo = n + 1;
                self.chamar(i, Gancho::Evento(e), (e.passo, e.tempo_s));
                conta.normais += u32::from(!critico);
            }
        }
        self.eventos = fila;
        coube
    }

    fn tique(&mut self, i: usize) {
        let Some(r) = self.script(i) else {
            return;
        };
        r.esperou = 0;
        if std::mem::take(&mut r.devido) {
            let dt = std::mem::take(&mut r.acumulado);
            self.chamar(i, Gancho::Tique(dt), self.momento);
        }
    }

    fn soltar_entregues(&mut self) {
        let ate = match &self.atual {
            Some((_, v)) => v.iter().map(|r| r.proximo).min().unwrap_or(u64::MAX),
            None => u64::MAX,
        };
        while self.primeiro < ate && self.eventos.pop_front().is_some() {
            self.primeiro += 1;
        }
    }

    /// Avisa, com os nomes, quando adiar vira rotina.
    fn contar_adiados(&mut self, orcamento: Duration) {
        let a = &mut self.adiamento;
        let mut adiou = false;
        for r in self.atual.iter_mut().flat_map(|(_, v)| v) {
            if r.devido && !r.desligado {
                r.esperou += 1;
                adiou = true;
                a.nomes.insert(r.script.nome.clone());
            }
        }
        a.adiados += u32::from(adiou);
        a.passos += 1;
        if a.passos < JANELA_DE_PESO {
            return;
        }
        if a.adiados >= JANELA_DE_PESO / 10
            && a.avisado.is_none_or(|t| t.elapsed() >= AVISO_DE_ADIAMENTO)
        {
            a.avisado = Some(Instant::now());
            tracing::warn!(
                "os scripts passaram do orçamento de {:.1} ms em {} dos últimos {} passos; ticks adiados de: {}",
                orcamento.as_secs_f64() * 1000.0,
                a.adiados,
                a.passos,
                a.nomes.iter().cloned().collect::<Vec<_>>().join(", ")
            );
        }
        a.passos = 0;
        a.adiados = 0;
        a.nomes.clear();
    }
}

/// Orçamento de um passo. Uma chamada que não é crítica roda sempre, para ninguém esperar para sempre.
struct Conta {
    inicio: Instant,
    /// `None` = nada é adiado (ritmo fixo: o resultado é o mesmo em qualquer máquina).
    orcamento: Option<Duration>,
    normais: u32,
}

impl Conta {
    fn acabou(&self) -> bool {
        self.orcamento
            .is_some_and(|o| self.normais > 0 && self.inicio.elapsed() >= o)
    }
}

impl<I: Interprete> MotorDeScripts for Roteiro<I> {
    fn nome(&self) -> String {
        format!("scripts {}", I::LINGUAGEM.nome())
    }

    fn rodar(&mut self, eventos: &[EngineEvent], orcamento: Option<Duration>) {
        if self.mudou.swap(false, Ordering::Relaxed) {
            self.recarregar();
        }
        let mut passou = false;
        for e in eventos {
            self.momento = (e.passo, e.tempo_s);
            if e.tipo != TIPO_TICK {
                self.eventos.push_back(e.clone());
                continue;
            }
            passou = true;
            for r in self.atual.iter_mut().flat_map(|(_, v)| v) {
                r.acumulado += e.dt;
                // o tick devido e ainda não entregue continua devido: os dois viram um, com o tempo somado
                r.devido |= (e.passo + u64::from(r.fase)).is_multiple_of(u64::from(r.script.cada));
            }
        }
        let mut conta = Conta {
            inicio: Instant::now(),
            orcamento,
            normais: 0,
        };
        self.entregar(true, &mut conta);
        // com o jogo parado o motor também é chamado, para eventos e recarga: tick, mesmo o adiado, só dentro de um passo
        for i in 0..self.quantos() {
            if passou && self.script(i).is_some_and(|r| r.script.critico) {
                self.tique(i);
            }
        }
        if self.entregar(false, &mut conta) && passou {
            // quem mais esperou vai primeiro; no empate, a ordem de sempre
            let mut fila: Vec<(std::cmp::Reverse<u32>, usize)> = (0..self.quantos())
                .filter_map(|i| {
                    let r = self.script(i)?;
                    (r.devido && !r.desligado).then_some((std::cmp::Reverse(r.esperou), i))
                })
                .collect();
            fila.sort();
            for (_, i) in fila {
                if conta.acabou() {
                    break;
                }
                self.tique(i);
                conta.normais += 1;
            }
        }
        self.soltar_entregues();
        if passou && let Some(orcamento) = orcamento {
            self.contar_adiados(orcamento);
        }
    }

    fn parar(&mut self) {
        self.chamar_todos(Gancho::Fim);
        self.atual = None;
    }
}

impl Rodando {
    fn new(script: Script) -> Self {
        Self {
            script,
            falhas: [0; 4],
            estouros: [0; 4],
            desligado: false,
            estritas: [0; 2],
            proximo: 0,
            fase: 0,
            acumulado: 0.0,
            devido: false,
            perdido: 0.0,
            esperou: 0,
            conta_desde: Instant::now(),
            ticks: 0,
            pesados: 0,
            pior: Duration::ZERO,
            avisado: None,
        }
    }

    /// Registra a falha; devolve o diagnóstico se o script foi desligado.
    fn falhou(
        &mut self,
        g: Gancho,
        mensagem: &str,
        estourou: bool,
        limite: Duration,
    ) -> Option<ScriptDiagnostic> {
        let nome = &self.script.nome;
        let k = g.numero();
        let mut corte = String::new();
        if let (true, Gancho::Tique(dt)) = (estourou, g) {
            self.perdido += f64::from(dt);
            corte = aviso_de_corte(dt, self.perdido);
        }
        self.falhas[k] += 1;
        self.estouros[k] = if estourou { self.estouros[k] + 1 } else { 0 };
        if self.falhas[k] <= FALHAS_NO_LOG || self.falhas[k].is_multiple_of(100) {
            tracing::error!("[script:{nome}] erro em {}: {mensagem}{corte}", g.nome());
        }
        if self.estouros[k] < ESTOUROS {
            return None;
        }
        self.desligado = true;
        let d = ScriptDiagnostic {
            severidade: "error".into(),
            codigo: "EVS0021".into(),
            mensagem: format!(
                "o script '{nome}' foi desligado: {} passou de {} ms {ESTOUROS} vezes seguidas; corrija e salve para religar",
                g.nome(),
                limite.as_millis()
            ),
            ..localizar(mensagem)
        };
        tracing::error!("{d}");
        Some(d)
    }

    /// Soma um tick à conta de peso. Quando ela fecha: o pior tick, ou `None` se ele não pesa mais.
    fn pesar(&mut self, gasto: Duration) -> Option<Option<Duration>> {
        if self.ticks == 0 {
            self.conta_desde = Instant::now();
        }
        self.ticks += 1;
        if gasto >= TICK_PESADO {
            self.pesados += 1;
            self.pior = self.pior.max(gasto);
        }
        // quem roda de N em N passos demora a somar ticks: a conta também fecha por tempo
        if self.ticks < JANELA_DE_PESO
            && (self.ticks < 5 || self.conta_desde.elapsed() < AVISO_DE_PESO)
        {
            return None;
        }
        let pesado = self.pesados * 10 >= self.ticks;
        let pior = pesado.then_some(self.pior);
        if pesado && self.avisado.is_none_or(|t| t.elapsed() >= AVISO_DE_PESO) {
            self.avisado = Some(Instant::now());
            tracing::warn!(
                "o script '{}' passou de {} ms em {} dos últimos {} ticks (o pior, {:.1} ms): o passo da simulação espera por ele",
                self.script.nome,
                TICK_PESADO.as_millis(),
                self.pesados,
                self.ticks,
                self.pior.as_secs_f64() * 1000.0
            );
        }
        self.ticks = 0;
        self.pesados = 0;
        self.pior = Duration::ZERO;
        Some(pior)
    }
}

/// Fim do aviso de um tick interrompido, com o tempo que ele levou consigo. O mesmo texto sai do C#.
fn aviso_de_corte(dt: f32, total: f64) -> String {
    format!(
        "; {:.1} ms de tempo simulado perdidos com este tick ({:.1} ms desde o último completo, em ctx.lostTime)",
        f64::from(dt) * 1000.0,
        total * 1000.0
    )
}

/// Diagnóstico a partir de uma mensagem que começa com `arquivo:linha` (ou `arquivo:linha:coluna`).
pub fn localizar(mensagem: &str) -> ScriptDiagnostic {
    let mut partes = mensagem.splitn(3, ':');
    let arquivo = partes.next().unwrap_or_default();
    let linha = partes.next().and_then(|l| l.trim().parse().ok());
    match linha {
        Some(linha) if !arquivo.contains(char::is_whitespace) => ScriptDiagnostic {
            arquivo: arquivo.into(),
            linha,
            coluna: 1,
            severidade: "error".into(),
            codigo: "EVS0030".into(),
            mensagem: partes.next().unwrap_or_default().trim().into(),
        },
        _ => ScriptDiagnostic {
            severidade: "error".into(),
            codigo: "EVS0030".into(),
            mensagem: mensagem.into(),
            ..Default::default()
        },
    }
}

/// Nome de um script sem nome próprio: o arquivo sem a extensão.
pub fn nome_do_arquivo(arquivo: &str) -> String {
    arquivo
        .rsplit_once('.')
        .map_or(arquivo, |(n, _)| n)
        .to_string()
}

fn ler(pasta: &Path, l: Linguagem) -> Result<Fontes, Vec<ScriptDiagnostic>> {
    arquivos_de_script(pasta)
        .into_iter()
        .filter(|(x, _)| *x == l)
        .map(|(_, rel)| match std::fs::read_to_string(pasta.join(&rel)) {
            Ok(t) => Ok((rel, t)),
            Err(e) => Err(vec![ScriptDiagnostic {
                arquivo: rel,
                severidade: "error".into(),
                codigo: "EVS0008".into(),
                mensagem: format!("não foi possível ler: {e}"),
                ..Default::default()
            }]),
        })
        .collect()
}

fn marca(pasta: &Path) -> Vec<(String, Option<SystemTime>, u64)> {
    arquivos_de_script(pasta)
        .into_iter()
        .map(|(_, rel)| {
            let m = pasta.join(&rel).metadata().ok();
            (
                rel,
                m.as_ref().and_then(|m| m.modified().ok()),
                m.map_or(0, |m| m.len()),
            )
        })
        .collect()
}

/// Avisa quando os arquivos mudam, até o motor ser solto. A leitura acontece no ponto fixo.
fn observar(pasta: PathBuf, mudou: Weak<AtomicBool>, chamadas: Chamadas) {
    let mut antes = marca(&pasta);
    let r = std::thread::Builder::new()
        .name("evengia-scripts-pasta".into())
        .spawn(move || {
            loop {
                std::thread::sleep(PROCURA);
                let Some(mudou) = mudou.upgrade() else {
                    return;
                };
                let agora = marca(&pasta);
                if agora != antes {
                    antes = agora;
                    mudou.store(true, Ordering::Relaxed);
                    chamadas.acordar();
                }
            }
        });
    if let Err(e) = r {
        tracing::warn!("recarga de scripts ao salvar desligada: {e}");
    }
}

/// Tipos para o editor de texto, em `.evengia/tipos/`.
fn gravar_tipos(projeto: &Path, l: Linguagem) {
    let (nome, texto) = match l {
        Linguagem::Lua => ("evengia.lua", dinamico::tipos_lua()),
        Linguagem::TypeScript => ("evengia.d.ts", dinamico::tipos_typescript()),
        Linguagem::CSharp => return,
    };
    let pasta = projeto.join(".evengia").join("tipos");
    let arquivo = pasta.join(nome);
    if std::fs::read_to_string(&arquivo).is_ok_and(|t| t == texto) {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&pasta).and_then(|()| std::fs::write(&arquivo, texto)) {
        tracing::debug!(
            "tipos dos scripts não gravados em {}: {e}",
            arquivo.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apoio::Jogo;
    use crate::{lua::InterpreteLua, typescript::InterpreteTs};
    use world::project::linguagem::Linguagem;

    /// Corta na vigésima conferência do interpretador, e nunca pelo relógio da máquina.
    fn por_conferencias(a: Ambiente) -> Result<Box<dyn MotorDeScripts>, String> {
        fn motor<I: Interprete + 'static>(a: Ambiente) -> Box<dyn MotorDeScripts> {
            let r = Roteiro::<I>::abrir(a);
            r.relogio.por_conferencias(20);
            Box::new(r)
        }
        Ok(match a.linguagem {
            Linguagem::Lua => motor::<InterpreteLua>(a),
            _ => motor::<InterpreteTs>(a),
        })
    }

    /// Os ticks 3 e 4 são cortados: o tempo deles não volta no `dt` do 5, aparece no contexto dele e some no 6.
    fn tempo_cortado(arquivo: &str, texto: &str) {
        api::scripts::registrar_fabrica(por_conferencias);
        let j = Jogo::abrir(&[(arquivo, texto)]);
        let dt = 1.0 / 60.0;
        j.passos(5);
        assert!(!j.estado().has_errors(), "{:?}", j.estado());
        assert_eq!(j.inteiro("comecados"), 5);
        assert_eq!(j.inteiro("inteiros"), 3, "dois foram cortados");
        assert!(
            (j.numero("dt") - dt).abs() < 1e-6,
            "dt = {}",
            j.numero("dt")
        );
        let perdido = j.numero("perdido");
        assert!((perdido - 2.0 * dt).abs() < 1e-6, "perdido = {perdido}");
        j.passos(1);
        assert_eq!(j.numero("perdido"), 0.0, "só o primeiro tick completo o vê");
    }

    #[test]
    fn lua_tempo_cortado_aparece_no_contexto() {
        tempo_cortado(
            "a.lua",
            r#"
local s, n, inteiros = {}, 0, 0
function s.onTick(ctx, dt)
  n = n + 1
  ctx.vars.set("comecados", n)
  if n == 3 or n == 4 then
    for i = 1, 20000000 do end
  end
  inteiros = inteiros + 1
  ctx.vars.set("inteiros", inteiros)
  ctx.vars.set("dt", dt)
  ctx.vars.set("perdido", ctx.lostTime)
end
return s
"#,
        );
    }

    #[test]
    fn typescript_tempo_cortado_aparece_no_contexto() {
        tempo_cortado(
            "a.ts",
            r#"
let n = 0, inteiros = 0;
export default {
  onTick(ctx, dt: number) {
    ctx.vars.set("comecados", ++n);
    if (n === 3 || n === 4) for (let i = 0; i < 20000000; i++) {}
    ctx.vars.set("inteiros", ++inteiros);
    ctx.vars.set("dt", dt);
    ctx.vars.set("perdido", ctx.lostTime);
  },
} satisfies Script;
"#,
        );
    }

    #[test]
    fn aviso_diz_quanto_tempo_se_perdeu() {
        let a = aviso_de_corte(0.05, 0.15);
        assert!(a.contains("50.0 ms") && a.contains("150.0 ms"), "{a}");
    }
}
