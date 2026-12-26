//! Experimentos: execuções longas (neuroevolução e estratégia de evolução do núcleo, testes
//! automáticos de fase, eras do mundo) em fios de fundo, com progresso, cancelamento e
//! resultados persistidos — a API que as ferramentas MCP do grupo "IA e projeto" e os painéis
//! do editor chamam.
//!
//! Cada experimento fica em `<projeto>/.evengia/experimentos/<id>/`:
//!
//! | Arquivo | Conteúdo |
//! | --- | --- |
//! | `config.json` | o [`TipoExperimento`] com a configuração completa |
//! | `progresso.json` | o [`EstadoExperimento`] (reescrito a cada etapa) |
//! | `metricas.jsonl` | uma linha JSON por geração / iteração / partida / bloco de eras |
//! | `resultado.json` | o resumo final |
//! | `artefatos/` | políticas `.onnx`, checkpoints, relatório e PNGs do teste, replays, snapshots |
//!
//! [`Experimentos::abrir`] lê o que já existe (um experimento que estava rodando quando o
//! processo caiu aparece como [`Situacao::Interrompido`]). Ao soltar o [`Experimentos`], os
//! que ainda rodam são cancelados e os fios terminam (nada fica rodando).
//!
//! Determinismo: o resultado de um experimento depende só da configuração (sementes nela); o
//! relógio do sistema só entra nos carimbos de tempo e no id.

mod trabalhos;

use crate::envs::EnvParams;
use crate::es::EsConfig;
use crate::neuro::PopulationConfig;
use crate::playtest::PlaytestConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Pasta dos experimentos, relativa ao projeto.
pub const PASTA_EXPERIMENTOS: &str = ".evengia/experimentos";

/// Neuroevolução de uma política (MLP) num ambiente registrado (`envs::make`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigNeuro {
    /// Ambiente registrado (`pendulo`, `carrinho`, `criatura`, `humano`...).
    pub ambiente: String,
    /// Parâmetros do ambiente.
    pub params: EnvParams,
    /// Camadas ocultas.
    pub ocultas: Vec<usize>,
    /// População.
    pub populacao: PopulationConfig,
    /// Gerações.
    pub geracoes: u32,
    /// Episódios por avaliação.
    pub episodios: u32,
    /// Semente.
    pub seed: u64,
    /// Checkpoint a cada N gerações (0 = só no fim).
    pub checkpoint_a_cada: u32,
}

impl Default for ConfigNeuro {
    fn default() -> Self {
        Self {
            ambiente: "pendulo".into(),
            params: EnvParams::new(),
            ocultas: vec![16],
            populacao: PopulationConfig::default(),
            geracoes: 50,
            episodios: 3,
            seed: 42,
            checkpoint_a_cada: 10,
        }
    }
}

/// Estratégia de evolução (OpenAI-ES) de uma política num ambiente registrado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigEs {
    /// Ambiente registrado.
    pub ambiente: String,
    /// Parâmetros do ambiente.
    pub params: EnvParams,
    /// Camadas ocultas.
    pub ocultas: Vec<usize>,
    /// Configuração da ES.
    pub es: EsConfig,
    /// Iterações.
    pub iteracoes: u32,
    /// Episódios por avaliação.
    pub episodios: u32,
    /// Semente.
    pub seed: u64,
}

impl Default for ConfigEs {
    fn default() -> Self {
        Self {
            ambiente: "pendulo".into(),
            params: EnvParams::new(),
            ocultas: vec![16],
            es: EsConfig::default(),
            iteracoes: 50,
            episodios: 3,
            seed: 42,
        }
    }
}

/// Eras: o mundo de uma cena avança em blocos de anos (clima, biomassa, população agregada),
/// com snapshot e entrada na linha do tempo a cada N blocos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigEras {
    /// Cena (`None` = a inicial do projeto).
    pub cena: Option<String>,
    /// Anos por bloco.
    pub anos_por_bloco: f64,
    /// Blocos.
    pub blocos: u32,
    /// Semente do mundo (`None` = a da cena).
    pub seed: Option<u64>,
    /// Snapshot a cada N blocos (0 = só no fim).
    pub snapshot_a_cada: u32,
}

impl Default for ConfigEras {
    fn default() -> Self {
        Self {
            cena: None,
            anos_por_bloco: 10.0,
            blocos: 10,
            seed: None,
            snapshot_a_cada: 5,
        }
    }
}

/// Tipo e configuração de um experimento.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum TipoExperimento {
    /// Neuroevolução.
    Neuroevolucao(ConfigNeuro),
    /// Estratégia de evolução.
    Estrategia(ConfigEs),
    /// Teste automático de uma fase (a pasta de saída vira `artefatos/playtest`).
    Playtest(PlaytestConfig),
    /// Eras do mundo.
    Eras(ConfigEras),
}

impl TipoExperimento {
    /// Nome curto (`neuro`, `es`, `playtest`, `eras`).
    pub fn nome(&self) -> &'static str {
        match self {
            TipoExperimento::Neuroevolucao(_) => "neuro",
            TipoExperimento::Estrategia(_) => "es",
            TipoExperimento::Playtest(_) => "playtest",
            TipoExperimento::Eras(_) => "eras",
        }
    }
}

/// Situação de um experimento.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Situacao {
    /// Rodando.
    Rodando,
    /// Terminou.
    Concluido,
    /// Parado a pedido (resultado parcial gravado).
    Cancelado,
    /// Falhou (ver `erro`).
    Falhou,
    /// Estava rodando quando o processo terminou.
    Interrompido,
}

/// Estado de um experimento (o `progresso.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstadoExperimento {
    /// Id.
    pub id: String,
    /// Tipo (`neuro`, `es`, `playtest`, `eras`).
    pub tipo: String,
    /// Situação.
    pub situacao: Situacao,
    /// Progresso, 0..1.
    pub progresso: f64,
    /// Etapa atual (geração, iteração, partida, bloco).
    pub etapa: u64,
    /// Total de etapas.
    pub total: u64,
    /// Mensagem da última etapa.
    pub mensagem: String,
    /// Início (segundos desde 1970, UTC).
    pub iniciado_em: u64,
    /// Última atualização (segundos desde 1970, UTC).
    pub atualizado_em: u64,
    /// Tempo de parede rodando, s.
    pub duracao_s: f64,
    /// Última métrica registrada.
    pub ultima_metrica: Option<serde_json::Value>,
    /// Erro, se falhou.
    pub erro: Option<String>,
    /// Pasta do experimento.
    pub pasta: PathBuf,
}

/// Resultado de um experimento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResultadoExperimento {
    /// Estado final (ou atual, se ainda roda).
    pub estado: EstadoExperimento,
    /// Configuração.
    pub config: Option<serde_json::Value>,
    /// Resumo (`resultado.json`; `None` se ainda roda).
    pub resumo: Option<serde_json::Value>,
    /// Métricas (uma por etapa).
    pub metricas: Vec<serde_json::Value>,
    /// Artefatos (arquivos em `artefatos/`, recursivo, em ordem).
    pub artefatos: Vec<PathBuf>,
}

/// Erros dos experimentos.
#[derive(Debug, thiserror::Error)]
pub enum ErroExperimento {
    /// Arquivo.
    #[error("arquivo: {0}")]
    Io(String),
    /// Experimento que não existe.
    #[error("experimento '{0}' não existe")]
    NaoExiste(String),
    /// Configuração inválida.
    #[error("configuração inválida: {0}")]
    Config(String),
}

/// Segundos desde 1970 (UTC).
fn agora() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `AAAAMMDD-HHMMSS` (UTC) de segundos desde 1970.
fn carimbo(seg: u64) -> String {
    let dias = (seg / 86_400) as i64;
    let resto = seg % 86_400;
    // Algoritmo de dias → data civil (calendário gregoriano proléptico).
    let z = dias + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        resto / 3600,
        (resto % 3600) / 60,
        resto % 60
    )
}

/// Canal de um trabalho com o gerenciador: progresso, métricas, cancelamento.
#[derive(Clone)]
pub(crate) struct Relator {
    estado: Arc<Mutex<EstadoExperimento>>,
    cancelar: Arc<AtomicBool>,
    pasta: PathBuf,
    inicio: Instant,
    metricas: Arc<Mutex<Option<std::fs::File>>>,
}

impl Relator {
    /// Pedido de cancelamento.
    pub(crate) fn cancelado(&self) -> bool {
        self.cancelar.load(Ordering::Relaxed)
    }

    /// Sinal de cancelamento compartilhável.
    pub(crate) fn sinal(&self) -> Arc<AtomicBool> {
        self.cancelar.clone()
    }

    /// Pasta dos artefatos.
    pub(crate) fn artefatos(&self) -> PathBuf {
        self.pasta.join("artefatos")
    }

    /// Atualiza o progresso (e grava `progresso.json`).
    pub(crate) fn progresso(&self, etapa: u64, total: u64, mensagem: &str) {
        // O arquivo é gravado com a trava do estado: fios diferentes (partidas do teste) não se
        // atropelam.
        let mut e = self.estado.lock().unwrap_or_else(|x| x.into_inner());
        e.etapa = etapa.max(e.etapa);
        e.total = total;
        e.progresso = if total > 0 {
            (e.etapa as f64 / total as f64).clamp(0.0, 1.0)
        } else {
            0.0
        };
        e.mensagem = mensagem.to_string();
        e.atualizado_em = agora();
        e.duracao_s = self.inicio.elapsed().as_secs_f64();
        gravar_json(&self.pasta.join("progresso.json"), &*e);
    }

    /// Registra uma métrica (linha de `metricas.jsonl`).
    pub(crate) fn metrica(&self, m: serde_json::Value) {
        {
            let mut e = self.estado.lock().unwrap_or_else(|x| x.into_inner());
            e.ultima_metrica = Some(m.clone());
        }
        let mut f = self.metricas.lock().unwrap_or_else(|x| x.into_inner());
        if f.is_none() {
            *f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.pasta.join("metricas.jsonl"))
                .ok();
        }
        if let Some(arq) = f.as_mut() {
            let _ = writeln!(arq, "{m}");
            let _ = arq.flush();
        }
    }
}

fn gravar_json<T: Serialize>(caminho: &Path, v: &T) {
    match serde_json::to_string_pretty(v) {
        Ok(t) => {
            // Escreve num temporário e troca: quem lê nunca vê um arquivo pela metade.
            let tmp = caminho.with_extension("json.tmp");
            if std::fs::write(&tmp, t).is_ok() && std::fs::rename(&tmp, caminho).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        Err(e) => tracing::warn!("experimentos: {}: {e}", caminho.display()),
    }
}

fn ler_json<T: serde::de::DeserializeOwned>(caminho: &Path) -> Option<T> {
    let t = std::fs::read_to_string(caminho).ok()?;
    serde_json::from_str(&t).ok()
}

struct Ativo {
    estado: Arc<Mutex<EstadoExperimento>>,
    cancelar: Arc<AtomicBool>,
    fio: Option<JoinHandle<()>>,
}

/// Gerenciador dos experimentos de um projeto (ver o módulo).
pub struct Experimentos {
    projeto: PathBuf,
    pasta: PathBuf,
    ativos: Mutex<BTreeMap<String, Ativo>>,
    contador: AtomicU64,
}

impl std::fmt::Debug for Experimentos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Experimentos")
            .field("pasta", &self.pasta)
            .finish()
    }
}

impl Experimentos {
    /// Abre (e cria, se preciso) a pasta de experimentos do projeto. Experimentos que estavam
    /// rodando quando o processo anterior terminou passam a [`Situacao::Interrompido`].
    pub fn abrir(projeto: &Path) -> Result<Self, ErroExperimento> {
        let pasta = PASTA_EXPERIMENTOS
            .split('/')
            .fold(projeto.to_path_buf(), |p, c| p.join(c));
        std::fs::create_dir_all(&pasta)
            .map_err(|e| ErroExperimento::Io(format!("{}: {e}", pasta.display())))?;
        let ex = Self {
            projeto: projeto.to_path_buf(),
            pasta,
            ativos: Mutex::new(BTreeMap::new()),
            contador: AtomicU64::new(0),
        };
        for mut e in ex.do_disco() {
            if e.situacao == Situacao::Rodando {
                e.situacao = Situacao::Interrompido;
                e.mensagem = "o processo terminou com o experimento rodando".into();
                gravar_json(&e.pasta.join("progresso.json"), &e);
            }
        }
        Ok(ex)
    }

    /// Pasta dos experimentos.
    pub fn pasta(&self) -> &Path {
        &self.pasta
    }

    fn do_disco(&self) -> Vec<EstadoExperimento> {
        let Ok(dir) = std::fs::read_dir(&self.pasta) else {
            return Vec::new();
        };
        let mut v: Vec<EstadoExperimento> = dir
            .flatten()
            .filter(|d| d.path().is_dir())
            .filter_map(|d| ler_json(&d.path().join("progresso.json")))
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// Inicia um experimento num fio de fundo e devolve o id.
    pub fn iniciar(&self, tipo: TipoExperimento) -> Result<String, ErroExperimento> {
        trabalhos::validar(&tipo, &self.projeto)?;
        let t = agora();
        let n = self.contador.fetch_add(1, Ordering::Relaxed);
        let mut id = format!("{}-{}-{n}", tipo.nome(), carimbo(t));
        while self.pasta.join(&id).exists() {
            id.push('b');
        }
        let pasta = self.pasta.join(&id);
        std::fs::create_dir_all(pasta.join("artefatos"))
            .map_err(|e| ErroExperimento::Io(format!("{}: {e}", pasta.display())))?;
        gravar_json(&pasta.join("config.json"), &tipo);
        let estado = EstadoExperimento {
            id: id.clone(),
            tipo: tipo.nome().into(),
            situacao: Situacao::Rodando,
            progresso: 0.0,
            etapa: 0,
            total: 0,
            mensagem: "começando".into(),
            iniciado_em: t,
            atualizado_em: t,
            duracao_s: 0.0,
            ultima_metrica: None,
            erro: None,
            pasta: pasta.clone(),
        };
        gravar_json(&pasta.join("progresso.json"), &estado);
        let estado = Arc::new(Mutex::new(estado));
        let cancelar = Arc::new(AtomicBool::new(false));
        let relator = Relator {
            estado: estado.clone(),
            cancelar: cancelar.clone(),
            pasta: pasta.clone(),
            inicio: Instant::now(),
            metricas: Arc::new(Mutex::new(None)),
        };
        let projeto = self.projeto.clone();
        let fio = std::thread::Builder::new()
            .name(format!("evengia-experimento-{id}"))
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    trabalhos::rodar(&tipo, &projeto, &relator)
                }));
                let (situacao, erro, resumo) = match r {
                    Ok(Ok(resumo)) => (
                        if relator.cancelado() {
                            Situacao::Cancelado
                        } else {
                            Situacao::Concluido
                        },
                        None,
                        Some(resumo),
                    ),
                    Ok(Err(e)) => (Situacao::Falhou, Some(e), None),
                    Err(_) => (
                        Situacao::Falhou,
                        Some("o trabalho entrou em pânico".to_string()),
                        None,
                    ),
                };
                if let Some(r) = &resumo {
                    gravar_json(&relator.pasta.join("resultado.json"), r);
                }
                let mut e = relator.estado.lock().unwrap_or_else(|x| x.into_inner());
                e.situacao = situacao;
                if situacao == Situacao::Concluido {
                    e.progresso = 1.0;
                }
                e.erro = erro;
                e.mensagem = match situacao {
                    Situacao::Concluido => "concluído".into(),
                    Situacao::Cancelado => "cancelado (resultado parcial gravado)".into(),
                    _ => "falhou".into(),
                };
                e.atualizado_em = agora();
                e.duracao_s = relator.inicio.elapsed().as_secs_f64();
                gravar_json(&relator.pasta.join("progresso.json"), &*e);
            })
            .map_err(|e| ErroExperimento::Io(format!("fio do experimento: {e}")))?;
        self.ativos
            .lock()
            .unwrap_or_else(|x| x.into_inner())
            .insert(
                id.clone(),
                Ativo {
                    estado,
                    cancelar,
                    fio: Some(fio),
                },
            );
        tracing::info!("experimento '{id}' iniciado");
        Ok(id)
    }

    /// Todos os experimentos (os do disco e os desta sessão), em ordem de id.
    pub fn listar(&self) -> Vec<EstadoExperimento> {
        let mut por_id: BTreeMap<String, EstadoExperimento> = self
            .do_disco()
            .into_iter()
            .map(|e| (e.id.clone(), e))
            .collect();
        for (id, a) in self.ativos.lock().unwrap_or_else(|x| x.into_inner()).iter() {
            let e = a.estado.lock().unwrap_or_else(|x| x.into_inner()).clone();
            por_id.insert(id.clone(), e);
        }
        por_id.into_values().collect()
    }

    /// Estado de um experimento.
    pub fn estado(&self, id: &str) -> Result<EstadoExperimento, ErroExperimento> {
        if let Some(a) = self
            .ativos
            .lock()
            .unwrap_or_else(|x| x.into_inner())
            .get(id)
        {
            return Ok(a.estado.lock().unwrap_or_else(|x| x.into_inner()).clone());
        }
        ler_json(&self.pasta.join(id).join("progresso.json"))
            .ok_or_else(|| ErroExperimento::NaoExiste(id.to_string()))
    }

    /// Pede para parar (o trabalho para na próxima etapa e grava o resultado parcial).
    pub fn parar(&self, id: &str) -> Result<EstadoExperimento, ErroExperimento> {
        if let Some(a) = self
            .ativos
            .lock()
            .unwrap_or_else(|x| x.into_inner())
            .get(id)
        {
            a.cancelar.store(true, Ordering::Relaxed);
        }
        self.estado(id)
    }

    /// Espera o experimento terminar (até o prazo) e devolve o estado.
    pub fn esperar(&self, id: &str, prazo: Duration) -> Result<EstadoExperimento, ErroExperimento> {
        let fim = Instant::now() + prazo;
        loop {
            let terminou = {
                let mut ativos = self.ativos.lock().unwrap_or_else(|x| x.into_inner());
                match ativos.get_mut(id) {
                    Some(a) => {
                        let pronto = a.fio.as_ref().is_none_or(JoinHandle::is_finished);
                        if pronto && let Some(f) = a.fio.take() {
                            let _ = f.join();
                        }
                        pronto
                    }
                    None => true,
                }
            };
            if terminou || Instant::now() >= fim {
                return self.estado(id);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Resultado (resumo, métricas e artefatos; parcial se ainda roda).
    pub fn resultado(&self, id: &str) -> Result<ResultadoExperimento, ErroExperimento> {
        let estado = self.estado(id)?;
        let pasta = self.pasta.join(id);
        let metricas = std::fs::read_to_string(pasta.join("metricas.jsonl"))
            .map(|t| {
                t.lines()
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect()
            })
            .unwrap_or_default();
        let mut artefatos = Vec::new();
        listar_arquivos(&pasta.join("artefatos"), &mut artefatos);
        artefatos.sort();
        Ok(ResultadoExperimento {
            config: ler_json(&pasta.join("config.json")),
            resumo: ler_json(&pasta.join("resultado.json")),
            metricas,
            artefatos,
            estado,
        })
    }
}

fn listar_arquivos(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(d) = std::fs::read_dir(dir) else {
        return;
    };
    for e in d.flatten() {
        let p = e.path();
        if p.is_dir() {
            listar_arquivos(&p, out);
        } else {
            out.push(p);
        }
    }
}

impl Drop for Experimentos {
    fn drop(&mut self) {
        let mut ativos = self.ativos.lock().unwrap_or_else(|x| x.into_inner());
        for a in ativos.values() {
            a.cancelar.store(true, Ordering::Relaxed);
        }
        for a in ativos.values_mut() {
            if let Some(f) = a.fio.take() {
                let _ = f.join();
            }
        }
    }
}
