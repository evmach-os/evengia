//! Ritmos desacoplados: (1) os passos da simulação, (2) a resposta às ações do personagem e o
//! salvamento, (3) os quadros da tela.
//!
//! 1. **Simulação** — o passo (`dt`) é uma das predefinições 100 / 75 / 50 / 33 / 25 / 16 /
//!    10 ms ou, abaixo de 10 ms, livre até o piso técnico de 2 ms (ver `world::ritmo`). No
//!    ritmo [`Ritmo::Adaptativo`] o [`RateGovernor`] mede o custo real de cada passo e escolhe o
//!    **menor** passo em que o custo mediano previsto caiba com folga (padrão: até 80% do passo).
//!    Decide pela **sequência**, nunca por um pico: sobe com 8 dos últimos 12 passos acima do
//!    orçamento e volta em cerca de 0,5 s quando o custo cabe com folga. Com jogador vivo o passo não passa de 1/30 s; se
//!    nem assim couber, quem cede é o tempo do jogo ([`Andamento`]). Cada troca entra no
//!    mundo como a entrada `InputEvent::Sistema { dt_ms }`, gravada no replay e no anel de
//!    voltar no tempo — replays e snapshots reproduzem exatamente a mesma sequência de passos.
//!    Com folga sobrando, o passo não desce de 1/60 s (a menos que a cena peça um passo menor), e o
//!    tempo que o quadro usa na mesma placa fica reservado ([`GovernorConfig::quadro_ms`]).
//!    [`Ritmo::Fixo`] mantém um passo só (o treino sem janela usa o passo da cena).
//! 2. **Entradas e salvamento** — as entradas do jogador vão para a fila
//!    ([`Engine::queue_input`], [`crate::EngineHandle::queue_input`], sem esperar o passo em
//!    andamento) e são aplicadas no começo do passo seguinte: latência de no máximo um passo
//!    (medida em [`RhythmMetrics::latencia_entrada_ms`]). O salvamento automático
//!    ([`AutoSave`]) tem o próprio intervalo: copia o estado no fim de um passo e comprime e
//!    grava o arquivo numa thread própria.
//! 3. **Quadros** — a tela desenha entre os dois últimos passos publicados
//!    ([`crate::EngineHandle::quadro`]), com o `alpha` do próprio par, sem esperar o passo.

use super::Engine;
use crate::config::EngineMode;
use crate::error::{ApiError, ApiResult};
use crossbeam_channel::{Sender, TrySendError};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use world::ritmo::{DT_GOVERNADO_MIN_MS, DT_LIVRE_MS, DT_MAX_MS, DT_MIN_MS, PREDEFINICOES_MS};
use world::{InputEvent, Snapshot, WorldResult};

/// Chave em `configuracoes` do manifesto com o ritmo do jogo: `"adaptativo"`, `"cena"` ou
/// `"fixo:<ms>"`.
pub const CONFIG_RITMO: &str = "ritmo";

/// De quantos em quantos passos se confere se há jogador vivo.
const CONFERE_JOGADOR: u64 = 16;

/// Maior passo com o jogador vivo, ms.
const DT_COM_JOGADOR_MS: f32 = 1000.0 / 30.0;

/// Passos olhados para subir, e quantos deles precisam estourar o orçamento.
const SEQUENCIA: usize = 12;
const ESTOUROS: usize = 8;

/// Ritmo da simulação (ver o módulo).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ritmo {
    /// O governador escolhe o passo pelo custo medido (predefinições e passo livre).
    Adaptativo,
    /// Passo fixo, s (`0` = o passo da cena).
    Fixo(f32),
}

impl Ritmo {
    /// Lê `adaptativo`, `cena` ou `fixo:<ms>` (maiúsculas e minúsculas valem o mesmo).
    pub fn de_texto(t: &str) -> Result<Self, String> {
        let t = t.trim().to_lowercase();
        match t.as_str() {
            "adaptativo" | "auto" => Ok(Ritmo::Adaptativo),
            "cena" | "fixo" => Ok(Ritmo::Fixo(0.0)),
            _ => t
                .strip_prefix("fixo:")
                .map(|x| x.trim().trim_end_matches("ms").trim().replace(',', "."))
                .and_then(|x| x.parse::<f32>().ok())
                .filter(|x| x.is_finite() && *x > 0.0)
                .map(|ms| Ritmo::Fixo(ms.clamp(DT_MIN_MS, DT_MAX_MS) / 1000.0))
                .ok_or_else(|| format!("ritmo '{t}': use adaptativo, cena ou fixo:<ms>")),
        }
    }

    /// O ritmo pedido em `configuracoes.ritmo` do manifesto do projeto. Inválido = aviso e o padrão.
    pub fn do_projeto(manifesto: &world::ProjectManifest) -> Option<Self> {
        let v = manifesto.configuracoes.get(CONFIG_RITMO)?;
        let lido = v
            .as_str()
            .ok_or_else(|| "não é texto".to_string())
            .and_then(Self::de_texto);
        match lido {
            Ok(r) => Some(r),
            Err(e) => {
                tracing::warn!("configuracoes.{CONFIG_RITMO} do projeto: {e}; usando o padrão");
                None
            }
        }
    }

    /// Padrão do modo: adaptativo no editor e no runtime; o passo da cena no headless.
    pub fn default_for(modo: EngineMode) -> Self {
        match modo {
            EngineMode::Headless => Ritmo::Fixo(0.0),
            _ => Ritmo::Adaptativo,
        }
    }
}

/// Parâmetros do [`RateGovernor`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GovernorConfig {
    /// Passos na janela de medida (p50/p99).
    pub janela: usize,
    /// Fração do passo que o custo mediano previsto pode ocupar no passo escolhido.
    pub folga: f64,
    /// Acima desta fração do passo, um passo conta como estouro.
    pub estouro: f64,
    /// Passos no passo atual antes de poder descer.
    pub min_amostras: usize,
    /// Tempo de parede com folga sobrando antes de descer para um passo menor, s.
    pub descer_apos_s: f64,
    /// Menor passo, ms (preso ao piso técnico de 2 ms). Uma cena com passo próprio menor que este
    /// baixa o piso até o dela.
    pub dt_min_ms: f32,
    /// Maior passo, ms (preso ao teto de 100 ms).
    pub dt_max_ms: f32,
    /// Resolução do passo livre, ms.
    pub resolucao_livre_ms: f32,
    /// Custo de um quadro na placa em que a simulação também roda, ms (0 = placas separadas ou
    /// passo na CPU). Fica reservado: passo + quadro cabem no quadro de 16,7 ms.
    pub quadro_ms: f64,
}

impl Default for GovernorConfig {
    fn default() -> Self {
        Self {
            janela: 120,
            folga: 0.8,
            estouro: 1.0,
            min_amostras: 8,
            descer_apos_s: 0.3,
            dt_min_ms: DT_GOVERNADO_MIN_MS,
            dt_max_ms: DT_MAX_MS,
            resolucao_livre_ms: 0.5,
            quadro_ms: 0.0,
        }
    }
}

/// Uma medida: custo de parede do passo e os subpassos com que ele rodou.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Amostra {
    custo_ms: f64,
    subpassos: u32,
}

/// Governador de ritmo: mede o custo dos passos e escolhe o passo da simulação (ver o módulo).
///
/// O custo previsto num passo candidato vem das amostras da janela pelo modelo
/// `custo = fixo + variável × subpassos`: a parte fixa (extensões, eventos, anel de voltar no
/// tempo) é estimada pelas medianas de dois números de subpassos diferentes vistos na janela
/// (sem isso, 25% da mediana).
#[derive(Clone, Debug)]
pub struct RateGovernor {
    cfg: GovernorConfig,
    amostras: VecDeque<Amostra>,
    desde_troca: usize,
    folga_desde: Option<Instant>,
    /// Última descida. Desfeita logo, a próxima pede mais folga (não mais espera).
    ultima_descida: Option<Instant>,
    desfeita: Option<Instant>,
    /// Com jogador vivo o passo não passa de [`DT_COM_JOGADOR_MS`].
    jogador_vivo: bool,
    fixo_ms: Option<f64>,
    trocas: u64,
    rascunho: Vec<f64>,
    piso_cena_ms: Option<f32>,
}

impl Default for RateGovernor {
    fn default() -> Self {
        Self::new(GovernorConfig::default())
    }
}

/// Percentil (posto mais próximo) de valores já ordenados.
fn percentil_ordenado(v: &[f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let k = ((q * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1;
    v[k]
}

impl RateGovernor {
    /// Governador com os parâmetros dados.
    pub fn new(cfg: GovernorConfig) -> Self {
        Self {
            cfg,
            amostras: VecDeque::with_capacity(cfg.janela.max(8)),
            desde_troca: 0,
            folga_desde: None,
            ultima_descida: None,
            desfeita: None,
            jogador_vivo: false,
            fixo_ms: None,
            trocas: 0,
            rascunho: Vec::new(),
            piso_cena_ms: None,
        }
    }

    /// Parâmetros.
    pub fn config(&self) -> &GovernorConfig {
        &self.cfg
    }

    /// Troca os parâmetros (a janela medida continua).
    pub fn set_config(&mut self, cfg: GovernorConfig) {
        self.cfg = cfg;
        while self.amostras.len() > cfg.janela.max(8) {
            self.amostras.pop_front();
        }
    }

    /// Esquece as medidas (mundo refeito).
    pub fn reset(&mut self) {
        self.amostras.clear();
        self.desde_troca = 0;
        self.folga_desde = None;
        self.fixo_ms = None;
        self.ultima_descida = None;
        self.desfeita = None;
    }

    /// Passo da cena, ms: menor que `dt_min_ms`, é um pedido da cena e vira o piso.
    pub fn set_scene_dt(&mut self, dt_ms: f32) {
        self.piso_cena_ms = (dt_ms.is_finite() && dt_ms > 0.0).then_some(dt_ms);
    }

    /// Há jogador vivo: o passo fica até 1/30 s.
    pub fn set_player_alive(&mut self, vivo: bool) {
        self.jogador_vivo = vivo;
    }

    /// Maior passo permitido agora, ms.
    fn teto_ms(&self) -> f32 {
        if self.jogador_vivo {
            self.cfg.dt_max_ms.min(DT_COM_JOGADOR_MS)
        } else {
            self.cfg.dt_max_ms
        }
    }

    /// Custo do quadro na placa compartilhada com a simulação, ms (0 = nenhum).
    pub fn set_frame_cost(&mut self, ms: f64) {
        self.cfg.quadro_ms = if ms.is_finite() { ms.max(0.0) } else { 0.0 };
    }

    /// Fração do passo que a simulação pode ocupar: `limite`, menos o que o quadro precisa.
    fn fracao(&self, limite: f64) -> f64 {
        let livre = 1.0 - self.cfg.quadro_ms / DT_GOVERNADO_MIN_MS as f64;
        limite.min(livre).max(0.25)
    }

    /// Trocas de passo decididas desde a criação.
    pub fn changes(&self) -> u64 {
        self.trocas
    }

    /// Medidas na janela.
    pub fn samples(&self) -> usize {
        self.amostras.len()
    }

    /// Registra o custo de parede de um passo (`custo_ms`) e os subpassos com que ele rodou.
    pub fn observe(&mut self, custo_ms: f64, subpassos: u32) {
        if !custo_ms.is_finite() {
            return;
        }
        if self.amostras.len() >= self.cfg.janela.max(8) {
            self.amostras.pop_front();
        }
        self.amostras.push_back(Amostra {
            custo_ms: custo_ms.max(0.0),
            subpassos: subpassos.max(1),
        });
        self.desde_troca += 1;
    }

    /// Percentil `q` (0..1) do custo medido na janela, ms.
    pub fn percentile_ms(&mut self, q: f64) -> f64 {
        self.rascunho.clear();
        self.rascunho
            .extend(self.amostras.iter().map(|a| a.custo_ms));
        self.rascunho.sort_by(f64::total_cmp);
        percentil_ordenado(&self.rascunho, q)
    }

    /// Mediana do custo na janela, ms.
    pub fn p50_ms(&mut self) -> f64 {
        self.percentile_ms(0.5)
    }

    /// p99 do custo na janela, ms.
    pub fn p99_ms(&mut self) -> f64 {
        self.percentile_ms(0.99)
    }

    /// Passos candidatos, ms, do menor para o maior: o passo livre (de `dt_min_ms` até abaixo
    /// de 10 ms, na resolução configurada) e as predefinições até `dt_max_ms`.
    pub fn candidates(&self) -> Vec<f32> {
        let min = self
            .piso_cena_ms
            .map_or(self.cfg.dt_min_ms, |p| p.min(self.cfg.dt_min_ms))
            .clamp(DT_MIN_MS, DT_MAX_MS);
        let max = self.teto_ms().clamp(min, DT_MAX_MS);
        let res = self.cfg.resolucao_livre_ms.max(0.1);
        let mut v = Vec::new();
        let mut k = 0u32;
        loop {
            let c = ((min / res).ceil() + k as f32) * res;
            if c >= DT_LIVRE_MS - 1e-3 || c > max + 1e-3 {
                break;
            }
            v.push(c);
            k += 1;
        }
        // o piso exato (o passo da cena) também vale, fora da resolução
        if v.first().is_none_or(|c| *c > min + 1e-3) {
            v.insert(0, min);
        }
        for &p in PREDEFINICOES_MS.iter().rev() {
            if p > min + 1e-3 && p <= max + 1e-3 && p >= DT_LIVRE_MS {
                v.push(p);
            }
        }
        if v.is_empty() {
            v.push(max);
        }
        v
    }

    /// Estima a parte fixa do custo (independente dos subpassos), ms.
    fn estimar_fixo(&mut self) {
        // os dois números de subpassos mais recentes com amostras suficientes
        let mut grupos: Vec<(u32, Vec<f64>)> = Vec::new();
        for a in self.amostras.iter().rev() {
            if let Some(k) = grupos.iter().position(|(n, _)| *n == a.subpassos) {
                grupos[k].1.push(a.custo_ms);
            } else if grupos.len() < 2 {
                grupos.push((a.subpassos, vec![a.custo_ms]));
            }
        }
        if grupos.len() < 2 || grupos.iter().any(|(_, v)| v.len() < 8) {
            return;
        }
        let mediana = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            percentil_ordenado(v, 0.5)
        };
        let (na, mut va) = grupos.swap_remove(0);
        let (nb, mut vb) = grupos.swap_remove(0);
        let (ma, mb) = (mediana(&mut va), mediana(&mut vb));
        let c1 = (ma - mb) / (na as f64 - nb as f64);
        if c1 > 0.0 {
            let c0 = (ma - c1 * na as f64).clamp(0.0, ma.max(0.0));
            self.fixo_ms = Some(c0);
        }
    }

    /// Mediana prevista, ms, de um passo que rode com `subpassos`, a partir das amostras desde
    /// `inicio`, com a parte fixa `fixo` (ms).
    fn previsto(&mut self, subpassos: u32, inicio: usize, fixo: f64) -> f64 {
        self.rascunho.clear();
        for a in self.amostras.iter().skip(inicio) {
            let c0 = fixo.min(a.custo_ms);
            let var = (a.custo_ms - c0) * subpassos.max(1) as f64 / a.subpassos as f64;
            self.rascunho.push(c0 + var);
        }
        self.rascunho.sort_by(f64::total_cmp);
        percentil_ordenado(&self.rascunho, 0.5)
    }

    /// O menor candidato (acima de `acima_de_ms`, se dado) em que a mediana prevista das últimas
    /// `ultimas` amostras ocupe até `folga` do orçamento de parede (`dt / velocidade`); nenhum = o maior.
    fn escolher(
        &mut self,
        velocidade: f32,
        subpassos_para: &dyn Fn(f32) -> u32,
        ultimas: usize,
        folga: f64,
        acima_de_ms: Option<f32>,
    ) -> f32 {
        let inicio = self.amostras.len().saturating_sub(ultimas);
        let fixo = match self.fixo_ms {
            Some(f) => f,
            None => {
                self.rascunho.clear();
                self.rascunho
                    .extend(self.amostras.iter().skip(inicio).map(|a| a.custo_ms));
                self.rascunho.sort_by(f64::total_cmp);
                0.25 * percentil_ordenado(&self.rascunho, 0.5)
            }
        };
        let candidatos = self.candidates();
        let v = velocidade.max(1e-3) as f64;
        let mut ultimo_n = None;
        let mut ultimo_custo = 0.0;
        for &c in &candidatos {
            if acima_de_ms.is_some_and(|a| c <= a + 1e-3) {
                continue;
            }
            // candidatos com os mesmos subpassos têm o mesmo custo previsto
            let n = subpassos_para(c / 1000.0);
            if ultimo_n != Some(n) {
                ultimo_custo = self.previsto(n, inicio, fixo);
                ultimo_n = Some(n);
            }
            if ultimo_custo <= folga * c as f64 / v {
                return c;
            }
        }
        candidatos.last().copied().unwrap_or(DT_MAX_MS)
    }

    /// Passo que o governador escolheria agora, ms (sem histerese), para o estado medido.
    pub fn target_ms(&mut self, velocidade: f32, subpassos_para: &dyn Fn(f32) -> u32) -> f32 {
        if self.fixo_ms.is_none() {
            self.estimar_fixo();
        }
        let folga = self.fracao(self.cfg.folga);
        self.escolher(velocidade, subpassos_para, usize::MAX, folga, None)
    }

    /// Decide depois de um passo: devolve o passo novo, ms, quando é hora de trocar.
    ///
    /// `dt_ms` é o passo atual, `velocidade` o multiplicador de tempo e `subpassos_para(dt_s)` dá os
    /// subpassos que o mundo usaria em cada passo.
    pub fn decide(
        &mut self,
        agora: Instant,
        dt_ms: f32,
        velocidade: f32,
        subpassos_para: &dyn Fn(f32) -> u32,
    ) -> Option<f32> {
        if self.amostras.is_empty() {
            return None;
        }
        // o jogador nasceu com o passo acima do teto dele
        if dt_ms > self.teto_ms() + 1e-3
            && let Some(&c) = self.candidates().last()
            && c < dt_ms - 1e-3
        {
            return Some(self.trocar(c));
        }
        if self.desde_troca.is_multiple_of(16) {
            self.estimar_fixo();
        }
        let orcamento = dt_ms as f64 / velocidade.max(1e-3) as f64;
        let recentes = self.desde_troca.min(SEQUENCIA);
        // subir: só com uma sequência de passos caros
        let limite = self.fracao(self.cfg.estouro) * orcamento;
        let estouros = self
            .amostras
            .iter()
            .rev()
            .take(recentes)
            .filter(|a| a.custo_ms > limite)
            .count();
        if estouros >= ESTOUROS {
            let folga = self.fracao(self.cfg.folga);
            let alvo = self.escolher(velocidade, subpassos_para, recentes, folga, Some(dt_ms));
            if alvo > dt_ms + 1e-3 {
                if self
                    .ultima_descida
                    .take()
                    .is_some_and(|t| agora.duration_since(t).as_secs_f64() < 5.0)
                {
                    self.desfeita = Some(agora);
                }
                return Some(self.trocar(alvo));
            }
        }
        // descer: o custo recente cabe com folga num passo menor
        if self.desde_troca >= self.cfg.min_amostras.max(1) {
            let desfeita = self
                .desfeita
                .is_some_and(|t| agora.duration_since(t).as_secs_f64() < 10.0);
            let folga = self.cfg.folga * if desfeita { 0.75 } else { 1.0 };
            let folga = self.fracao(folga);
            let alvo = self.escolher(velocidade, subpassos_para, recentes, folga, None);
            if alvo < dt_ms - 1e-3 {
                let desde = *self.folga_desde.get_or_insert(agora);
                if agora.duration_since(desde).as_secs_f64() >= self.cfg.descer_apos_s {
                    self.ultima_descida = Some(agora);
                    return Some(self.trocar(alvo));
                }
            } else {
                self.folga_desde = None;
            }
        }
        None
    }

    fn trocar(&mut self, alvo: f32) -> f32 {
        self.trocas += 1;
        self.desde_troca = 0;
        self.folga_desde = None;
        alvo
    }
}

/// Salvamento automático: copia o estado no fim de um passo a cada `intervalo_s` (de parede) e
/// comprime e grava numa thread própria, em `snapshots/<nome>_<k>.evsnap` (k = 0..manter,
/// em rodízio; carregue com `Engine::load_snapshot("<nome>_<k>")`).
#[derive(Clone, Debug, PartialEq)]
pub struct AutoSave {
    /// Intervalo entre salvamentos, s de parede.
    pub intervalo_s: f64,
    /// Prefixo do nome dos snapshots (letras, dígitos, `_` e `-`).
    pub nome: String,
    /// Quantos arquivos manter em rodízio (≥ 1).
    pub manter: u32,
}

impl Default for AutoSave {
    fn default() -> Self {
        Self {
            intervalo_s: 60.0,
            nome: "auto".into(),
            manter: 3,
        }
    }
}

/// Situação do salvamento automático.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutoSaveStatus {
    /// Salvamentos gravados.
    pub salvos: u64,
    /// Salvamentos pulados (a gravação anterior ainda não tinha terminado).
    pub pulados: u64,
    /// Último arquivo gravado.
    pub ultimo_caminho: Option<PathBuf>,
    /// Passo do último salvamento gravado.
    pub ultimo_passo: u64,
    /// Custo da cópia do estado na thread da simulação, ms (último).
    pub captura_ms: f64,
    /// Compressão e gravação na thread de salvamento, ms (último).
    pub gravacao_ms: f64,
    /// Bytes do último arquivo.
    pub bytes: u64,
    /// Último erro.
    pub erro: Option<String>,
}

/// Estado capturado no passo, terminado (hash, texto) na thread de salvamento, e o arquivo.
type Gravacao = (Box<dyn FnOnce() -> WorldResult<Snapshot> + Send>, PathBuf);

/// Thread de salvamento.
struct Salvador {
    cfg: AutoSave,
    tx: Option<Sender<Gravacao>>,
    status: Arc<Mutex<AutoSaveStatus>>,
    thread: Option<JoinHandle<()>>,
    ultimo: Instant,
    k: u64,
}

impl Salvador {
    fn new(cfg: AutoSave) -> Self {
        let (tx, rx) = crossbeam_channel::bounded::<Gravacao>(1);
        let status = Arc::new(Mutex::new(AutoSaveStatus::default()));
        let st = status.clone();
        let thread = std::thread::Builder::new()
            .name("evengia-salvamento".into())
            .spawn(move || {
                for (terminar, caminho) in rx {
                    let t0 = Instant::now();
                    let r = terminar().and_then(|s| Ok((s.save(&caminho)?, s.cabecalho.passo)));
                    let ms = t0.elapsed().as_secs_f64() * 1000.0;
                    let mut s = st.lock();
                    s.gravacao_ms = ms;
                    match r {
                        Ok((bytes, passo)) => {
                            s.salvos += 1;
                            s.bytes = bytes;
                            s.ultimo_passo = passo;
                            s.ultimo_caminho = Some(caminho);
                            s.erro = None;
                        }
                        Err(e) => {
                            tracing::warn!("salvamento automático falhou: {e}");
                            s.erro = Some(e.to_string());
                        }
                    }
                }
            });
        let thread = match thread {
            Ok(t) => Some(t),
            Err(e) => {
                tracing::error!("não foi possível criar a thread de salvamento: {e}");
                None
            }
        };
        Self {
            cfg,
            tx: Some(tx),
            status,
            thread,
            ultimo: Instant::now(),
            k: 0,
        }
    }
}

impl Drop for Salvador {
    fn drop(&mut self) {
        // fecha o canal e espera a gravação em andamento
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Fila de entradas do jogador (ver o módulo): enfileirar não espera o passo em andamento.
#[derive(Clone, Default)]
pub struct InputQueue {
    fila: Arc<Mutex<Vec<(InputEvent, Instant)>>>,
}

impl std::fmt::Debug for InputQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputQueue")
            .field("pendentes", &self.len())
            .finish()
    }
}

impl InputQueue {
    /// Enfileira uma entrada (aplicada no começo do próximo passo).
    pub fn push(&self, entrada: InputEvent) {
        self.fila.lock().push((entrada, Instant::now()));
    }

    /// Entradas esperando o próximo passo.
    pub fn len(&self) -> usize {
        self.fila.lock().len()
    }

    /// Nenhuma entrada esperando.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn drain_into(&self, out: &mut Vec<(InputEvent, Instant)>) {
        out.append(&mut self.fila.lock());
    }
}

/// Tempo recuperado depois de uma parada, s: cabe nos passos que a `world::quadro::Vitrine` guarda, e
/// a imagem volta a andar de onde parou, sem saltar.
const RECUPERA_S: f64 = 0.04;

/// Quanto do tempo real a máquina acompanha. Com folga, 1; quando o passo não cabe no orçamento, o
/// jogo inteiro desacelera por igual, aos poucos, em vez de descartar passos em blocos. Só muda o
/// ritmo em que os passos são pedidos: o resultado de cada um é o mesmo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Andamento {
    fator: f64,
    custo_medio_s: f64,
}

impl Default for Andamento {
    fn default() -> Self {
        Self {
            fator: 1.0,
            custo_medio_s: 0.0,
        }
    }
}

impl Andamento {
    /// Fração do tempo real (0,1 a 1).
    pub fn fator(&self) -> f64 {
        self.fator
    }

    /// Um passo de `dt` s rodou em `custo_s` de parede, com o tempo multiplicado por `velocidade` e
    /// `devido_s` de simulação à espera.
    pub fn passo(&mut self, custo_s: f64, dt: f64, velocidade: f64, devido_s: f64) {
        /// Tempo de parede em que uma mudança se completa, s.
        const SUAVE_S: f64 = 0.4;
        let v = velocidade.max(1e-6);
        // um tropeço isolado não é carga: pesa no máximo como três passos
        let teto = if self.custo_medio_s > 0.0 {
            3.0 * self.custo_medio_s
        } else {
            dt / v
        };
        let custo = custo_s.min(teto);
        self.custo_medio_s = if self.custo_medio_s > 0.0 {
            self.custo_medio_s + 0.05 * (custo - self.custo_medio_s)
        } else {
            custo
        };
        let mut alvo = (0.97 * dt / (v * self.custo_medio_s).max(1e-9)).min(1.0);
        let fila = (devido_s - (custo_s - custo) * v * self.fator) / dt;
        let normal = (0.025 / dt).max(1.5);
        if fila > normal {
            alvo *= 1.0 - 0.15 * (fila - normal).min(3.0);
        }
        self.fator += (alvo.max(0.1) - self.fator) * (custo / SUAVE_S).min(1.0);
    }
}

/// Métricas dos ritmos.
#[derive(Clone, Debug, PartialEq)]
pub struct RhythmMetrics {
    /// Ritmo configurado.
    pub modo: Ritmo,
    /// Passo atual, ms.
    pub dt_ms: f32,
    /// Índice da predefinição atual em [`PREDEFINICOES_MS`] (`None` = passo livre).
    pub predefinicao: Option<usize>,
    /// Subpassos do solver no passo atual.
    pub subpassos: u32,
    /// Custo de parede dos passos na janela: mediana, ms.
    pub custo_p50_ms: f64,
    /// Custo de parede dos passos na janela: p99, ms.
    pub custo_p99_ms: f64,
    /// Fração do orçamento de parede do passo ocupada pelo p99 (`p99 × velocidade / dt`).
    pub carga: f64,
    /// Passos por segundo de parede (último segundo).
    pub passos_por_s: f64,
    /// Latência das entradas da fila (chegada → fim do passo que as aplicou), média da
    /// janela, ms.
    pub latencia_entrada_ms: f64,
    /// Latência máxima das entradas na janela, ms.
    pub latencia_entrada_max_ms: f64,
    /// Trocas de passo feitas pelo governador.
    pub trocas: u64,
    /// Passo que o governador escolheria agora (sem histerese), ms (`None` fora do adaptativo
    /// ou sem medidas).
    pub alvo_ms: Option<f32>,
    /// Salvamento automático (`None` = desligado).
    pub salvamento: Option<AutoSaveStatus>,
}

impl RhythmMetrics {
    /// O passo está fora das predefinições (passo livre).
    pub fn is_free(&self) -> bool {
        self.predefinicao.is_none()
    }
}

/// Estado dos ritmos dentro da engine.
pub(crate) struct EstadoRitmo {
    modo: Ritmo,
    governador: RateGovernor,
    fila: InputQueue,
    chegadas: Vec<(InputEvent, Instant)>,
    aplicadas: Vec<Instant>,
    latencias: VecDeque<f64>,
    fins: VecDeque<Instant>,
    pub(crate) ultimo_acumulo: Option<Instant>,
    /// Tempo médio entre duas contas, s.
    pub(crate) intervalo_medio_s: f64,
    salvador: Option<Salvador>,
    /// Custo do quadro (bits de `f64`, ms), informado por quem desenha sem travar a engine.
    pub(crate) quadro_ms: Arc<AtomicU64>,
}

impl EstadoRitmo {
    pub(crate) fn new(modo: Ritmo, salvamento: Option<AutoSave>) -> Self {
        Self {
            modo,
            governador: RateGovernor::default(),
            fila: InputQueue::default(),
            chegadas: Vec::new(),
            aplicadas: Vec::new(),
            latencias: VecDeque::new(),
            fins: VecDeque::new(),
            ultimo_acumulo: None,
            intervalo_medio_s: 0.0,
            salvador: salvamento.map(Salvador::new),
            quadro_ms: Arc::default(),
        }
    }

    /// Fecha a thread de salvamento (espera a gravação em andamento).
    pub(crate) fn close(&mut self) {
        self.salvador = None;
    }
}

fn nome_valido(nome: &str) -> bool {
    !nome.is_empty()
        && nome
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

impl Engine {
    /// Ritmo da simulação.
    pub fn rhythm(&self) -> Ritmo {
        self.ritmo.modo
    }

    /// O jogo toca em tempo real e o passo já varia com a máquina: só aí o relógio pode adiar script.
    pub(crate) fn tempo_real_adaptativo(&self) -> bool {
        self.is_playing() && self.ritmo.modo == Ritmo::Adaptativo
    }

    /// Troca o ritmo. `Fixo(dt)` aplica o passo na hora pela entrada `Sistema` (gravada);
    /// `Fixo(0)` volta ao passo da cena; `Adaptativo` deixa o governador decidir a partir do
    /// passo atual.
    pub fn set_rhythm(&mut self, ritmo: Ritmo) -> ApiResult<()> {
        if let Ritmo::Fixo(dt) = ritmo {
            if !dt.is_finite() || dt < 0.0 {
                return Err(ApiError::invalid(format!("passo fixo {dt} s inválido")));
            }
            let alvo = if dt > 0.0 {
                dt
            } else {
                self.world.scene.sim.dt
            };
            self.set_step_dt(alvo)?;
        }
        self.ritmo.modo = ritmo;
        self.ritmo.governador.reset();
        Ok(())
    }

    /// Troca o passo da simulação agora (`dt_s`, preso a 2..100 ms), pela entrada
    /// `InputEvent::Sistema` (gravada no replay e no voltar no tempo). Devolve o passo aplicado,
    /// s. No ritmo adaptativo o governador pode trocá-lo de novo depois.
    pub fn set_step_dt(&mut self, dt_s: f32) -> ApiResult<f32> {
        let alvo = world::ritmo::clamp_dt_s(dt_s);
        if (alvo - self.world.sim.config.dt).abs() > 1e-7 {
            self.apply_input(InputEvent::step_dt(alvo * 1000.0))?;
        }
        Ok(self.world.sim.config.dt)
    }

    /// Parâmetros do governador.
    pub fn governor_config(&self) -> GovernorConfig {
        *self.ritmo.governador.config()
    }

    /// Troca os parâmetros do governador.
    pub fn set_governor_config(&mut self, cfg: GovernorConfig) {
        self.ritmo.governador.set_config(cfg);
    }

    /// O governador de ritmo (medidas da janela).
    pub fn governor(&self) -> &RateGovernor {
        &self.ritmo.governador
    }

    /// Enfileira uma entrada do jogador: aplicada (e gravada) no começo do próximo passo.
    pub fn queue_input(&self, entrada: InputEvent) {
        self.ritmo.fila.push(entrada);
    }

    /// A fila de entradas (clonável; enfileirar não precisa da engine).
    pub fn input_queue(&self) -> InputQueue {
        self.ritmo.fila.clone()
    }

    /// Fração (0..1) do próximo passo já decorrida em tempo real: o `alpha` da interpolação
    /// visual entre o estado anterior e o atual. Pausada = 1 (o estado atual).
    pub fn interpolation_alpha(&self) -> f32 {
        if !self.exec.tocando {
            return 1.0;
        }
        let dt = self.dt().max(1e-6);
        let decorrido = self
            .ritmo
            .ultimo_acumulo
            .map_or(0.0, |t| t.elapsed().as_secs_f64())
            * self.exec.velocidade as f64
            * self.exec.andamento.fator();
        ((self.exec.acumulador_s + decorrido) / dt).clamp(0.0, 1.0) as f32
    }

    /// Há um jogador vivo no mundo.
    pub(crate) fn jogador_vivo(&self) -> bool {
        crate::quadro::jogador(&self.world)
            .and_then(|j| self.world.entities.get(&j))
            .is_some_and(|e| e.vivo)
    }

    /// Andamento para o quadro publicado (ver `world::quadro::RitmoQuadro`).
    pub(crate) fn ritmo_quadro(&self, custo_s: f64) -> world::RitmoQuadro {
        world::RitmoQuadro {
            tocando: self.exec.tocando,
            velocidade: self.exec.velocidade * self.exec.andamento.fator() as f32,
            acumulado_s: self.exec.acumulador_s,
            atraso_s: custo_s * self.exec.velocidade as f64,
            base: self.ritmo.ultimo_acumulo.unwrap_or_else(Instant::now),
            publicado: Instant::now(),
        }
    }

    /// Liga, troca ou desliga (`None`) o salvamento automático.
    pub fn set_autosave(&mut self, cfg: Option<AutoSave>) -> ApiResult<()> {
        if let Some(c) = &cfg {
            if !nome_valido(&c.nome) {
                return Err(ApiError::invalid(format!(
                    "nome de salvamento '{}' inválido (letras, dígitos, '_' e '-')",
                    c.nome
                )));
            }
            if !(c.intervalo_s.is_finite() && c.intervalo_s > 0.0) {
                return Err(ApiError::invalid("intervalo de salvamento deve ser > 0"));
            }
        }
        self.ritmo.salvador = cfg.map(Salvador::new);
        Ok(())
    }

    /// Situação do salvamento automático (`None` = desligado).
    pub fn autosave_status(&self) -> Option<AutoSaveStatus> {
        self.ritmo
            .salvador
            .as_ref()
            .map(|s| s.status.lock().clone())
    }

    /// Métricas dos ritmos.
    pub fn rhythm_metrics(&self) -> RhythmMetrics {
        let mut g = self.ritmo.governador.clone();
        let dt_ms = self.world.sim.config.dt * 1000.0;
        let (p50, p99) = (g.p50_ms(), g.p99_ms());
        let v = self.exec.velocidade.max(1e-3) as f64;
        let agora = Instant::now();
        let passos = self
            .ritmo
            .fins
            .iter()
            .filter(|t| agora.duration_since(**t) <= Duration::from_secs(1))
            .count();
        let lat = &self.ritmo.latencias;
        let alvo_ms = match self.ritmo.modo {
            Ritmo::Adaptativo if g.samples() > 0 => {
                let w = &self.world;
                Some(g.target_ms(self.exec.velocidade, &|dt| w.substeps_for_dt(dt)))
            }
            _ => None,
        };
        RhythmMetrics {
            modo: self.ritmo.modo,
            dt_ms,
            predefinicao: world::ritmo::preset_index(dt_ms),
            subpassos: self.world.sim.config.substeps,
            custo_p50_ms: p50,
            custo_p99_ms: p99,
            carga: if dt_ms > 0.0 {
                p99 * v / dt_ms as f64
            } else {
                0.0
            },
            passos_por_s: passos as f64,
            latencia_entrada_ms: if lat.is_empty() {
                0.0
            } else {
                lat.iter().sum::<f64>() / lat.len() as f64
            },
            latencia_entrada_max_ms: lat.iter().copied().fold(0.0, f64::max),
            trocas: g.changes(),
            alvo_ms,
            salvamento: self.autosave_status(),
        }
    }

    /// Depois de cada passo: acerta o andamento pelo custo dele e pela fila de passos devidos.
    pub(crate) fn ajustar_andamento(&mut self, custo: Duration) {
        if !self.exec.tocando {
            return;
        }
        let dt = f64::from(self.world.sim.config.dt).max(1e-6);
        let v = f64::from(self.exec.velocidade).max(1e-6);
        let espera = self
            .ritmo
            .ultimo_acumulo
            .map_or(0.0, |t| t.elapsed().as_secs_f64());
        let devido = self.exec.acumulador_s + espera * v * self.exec.andamento.fator();
        self.exec
            .andamento
            .passo(custo.as_secs_f64(), dt, v, devido);
    }

    /// Acumula tempo real × velocidade × andamento para os passos devidos. Só uma parada longa
    /// (carga, janela arrastada) passa do limite de recuperação; aí o jogo continua de onde estava.
    pub(crate) fn accumulate(&mut self, decorrido: Duration) {
        self.ritmo.ultimo_acumulo = Some(Instant::now());
        if !self.exec.tocando {
            return;
        }
        let dt = self.dt().max(1e-6);
        self.exec.acumulador_s +=
            decorrido.as_secs_f64() * self.exec.velocidade as f64 * self.exec.andamento.fator();
        // parada longa (carga, janela arrastada): recupera só um pouco, para o jogo não disparar.
        // Quem chama de longe em longe (laço de quadros lento) tem o limite do próprio intervalo
        let medio = &mut self.ritmo.intervalo_medio_s;
        let limite_s = (2.0 * *medio).max(RECUPERA_S);
        *medio += 0.05 * (decorrido.as_secs_f64().min(0.1) - *medio);
        let v = f64::from(self.exec.velocidade);
        let passos = self.exec.passos_max as f64 * v.ceil().max(1.0) * dt;
        let limite = limite_s.min((passos / v.max(1e-6)).max(RECUPERA_S)) * v;
        let limite = limite.max(2.0 * dt);
        if self.exec.acumulador_s > limite {
            self.exec.descartados += ((self.exec.acumulador_s - limite) / dt).ceil() as u64;
            self.exec.acumulador_s = limite;
        }
    }

    /// Consome um passo devido (com o passo atual), se houver.
    pub(crate) fn take_due_step(&mut self) -> bool {
        if !self.exec.tocando {
            return false;
        }
        let dt = self.dt().max(1e-6);
        if self.exec.acumulador_s + 1e-12 >= dt {
            self.exec.acumulador_s = (self.exec.acumulador_s - dt).max(0.0);
            true
        } else {
            false
        }
    }

    /// Mundo montado ou remontado: aplica o passo fixo e zera as medidas.
    pub(crate) fn rhythm_after_rebuild(&mut self) {
        if let Ritmo::Fixo(dt) = self.ritmo.modo
            && dt > 0.0
        {
            self.world.set_step_dt(dt);
        }
        self.ritmo.governador.reset();
        self.exec.andamento = Andamento::default();
    }

    /// Antes do passo: aplica as entradas da fila.
    pub(crate) fn rhythm_before_step(&mut self) {
        let mut chegadas = std::mem::take(&mut self.ritmo.chegadas);
        self.ritmo.fila.drain_into(&mut chegadas);
        self.ritmo.aplicadas.clear();
        for (e, t) in chegadas.drain(..) {
            match self.apply_input(e) {
                Ok(()) => self.ritmo.aplicadas.push(t),
                Err(x) => tracing::warn!("entrada da fila recusada: {x}"),
            }
        }
        self.ritmo.chegadas = chegadas;
    }

    /// Depois do passo (`custo` = parede do passo inteiro): latência das entradas, passos por
    /// segundo, governador e salvamento automático.
    pub(crate) fn rhythm_after_step(&mut self, custo: Duration) {
        let agora = Instant::now();
        for t in self.ritmo.aplicadas.drain(..) {
            if self.ritmo.latencias.len() >= 120 {
                self.ritmo.latencias.pop_front();
            }
            self.ritmo
                .latencias
                .push_back(agora.duration_since(t).as_secs_f64() * 1000.0);
        }
        self.ritmo.fins.push_back(agora);
        while self
            .ritmo
            .fins
            .front()
            .is_some_and(|t| agora.duration_since(*t) > Duration::from_secs(2))
        {
            self.ritmo.fins.pop_front();
        }
        let custo_ms = custo.as_secs_f64() * 1000.0;
        let subpassos = self.world.sim.config.substeps;
        let quadro_ms = f64::from_bits(self.ritmo.quadro_ms.load(Ordering::Relaxed));
        self.ritmo.governador.set_frame_cost(quadro_ms);
        self.ritmo
            .governador
            .set_scene_dt(self.world.scene.sim.dt * 1000.0);
        self.ritmo.governador.observe(custo_ms, subpassos);
        if self.exec.tocando && self.ritmo.modo == Ritmo::Adaptativo {
            if self.world.sim.step_index.is_multiple_of(CONFERE_JOGADOR) {
                let vivo = self.jogador_vivo();
                self.ritmo.governador.set_player_alive(vivo);
            }
            let dt_ms = self.world.sim.config.dt * 1000.0;
            let w = &self.world;
            let novo = self
                .ritmo
                .governador
                .decide(agora, dt_ms, self.exec.velocidade, &|dt| {
                    w.substeps_for_dt(dt)
                });
            if let Some(ms) = novo {
                tracing::debug!(
                    "ritmo: passo {dt_ms:.1} → {ms:.1} ms (custo p99 {:.2} ms)",
                    self.ritmo.governador.clone().p99_ms()
                );
                if let Err(e) = self.set_step_dt(ms / 1000.0) {
                    tracing::warn!("ritmo: não foi possível trocar o passo: {e}");
                }
            }
        }
        self.autosave_tick(agora);
    }

    fn autosave_tick(&mut self, agora: Instant) {
        let devido = self
            .ritmo
            .salvador
            .as_ref()
            .is_some_and(|s| agora.duration_since(s.ultimo).as_secs_f64() >= s.cfg.intervalo_s);
        if !devido {
            return;
        }
        let dir = self.snapshots_dir();
        let Some(s) = self.ritmo.salvador.as_mut() else {
            return;
        };
        s.ultimo = agora;
        let Some(tx) = s.tx.as_ref() else {
            return;
        };
        if tx.is_full() {
            s.status.lock().pulados += 1;
            return;
        }
        let k = s.k % s.cfg.manter.max(1) as u64;
        let nome = format!("{}_{k}", s.cfg.nome);
        let t0 = Instant::now();
        let captura = self.world.capturar(&nome);
        s.status.lock().captura_ms = t0.elapsed().as_secs_f64() * 1000.0;
        match tx.try_send((
            Box::new(move || captura.finalizar()),
            dir.join(format!("{nome}.evsnap")),
        )) {
            Ok(()) => s.k += 1,
            Err(TrySendError::Full(_)) => s.status.lock().pulados += 1,
            Err(TrySendError::Disconnected(_)) => {
                s.status.lock().erro = Some("thread de salvamento encerrada".into())
            }
        }
    }
}
