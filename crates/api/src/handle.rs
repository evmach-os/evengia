//! [`EngineHandle`]: dono do [`Engine`] com uma thread de simulação que avança em tempo real ×
//! velocidade enquanto tocando, liberando o lock entre passos para que as chamadas (gRPC, MCP,
//! editor) entrem no meio. Clone + Send + Sync; o último clone solto desliga a engine.
//!
//! As chamadas rodam com o lock da engine (`with`/`with_mut`, ou `call`/`call_mut` em código
//! assíncrono): nenhuma thread muta o mundo fora dele, e todas as mudanças passam pelos métodos
//! da engine, que gravam replay e voltar no tempo.
//!
//! Ritmos (ver [`crate::engine::ritmo`]): a thread avança os passos devidos um a um com o passo
//! atual (o governador pode trocá-lo entre dois passos); as entradas do jogador entram pela fila
//! ([`EngineHandle::queue_input`], sem esperar o lock) e valem no passo seguinte; o quadro pede
//! os dois últimos passos com [`EngineHandle::quadro`], que nunca espera a trava da engine: quem
//! desenha, toca som ou mostra a interface lê só ele e o [`EngineHandle::painel`].

use crate::condicoes::{AvaliadorQuadro, Resposta};
use crate::config::EngineConfig;
use crate::engine::{Engine, InputQueue, RhythmMetrics};
use crate::error::{ApiError, ApiResult};
use crate::events::{EventHub, EventSubscription, SubscribeOptions};
use crate::logs::LogBuffer;
use crate::quadro::{Painel, VitrineEngine};
use crate::scripts::{Ambiente, Camada, Chamadas};
use crate::vigia::{Diario, Parada, Trava, subir_prioridade};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use std::any::type_name;
use std::cell::Cell;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use world::project::linguagem::{
    Linguagem, linguagem_dos_scripts, orcamento_dos_scripts, tempo_maximo_dos_scripts,
};
use world::quadro::{OpcoesDepuracao, QuadroPar};

thread_local! {
    /// Engine cuja trava esta thread já tem, no ponto fixo dos scripts.
    static EM_MAOS: Cell<Option<NonNull<Engine>>> = const { Cell::new(None) };
}

/// Roda `f` com `e` em mãos: as chamadas desta thread pela [`EngineHandle`] usam `e` direto, sem pedir de novo
/// a trava que ela já tem. `e` fica emprestada durante `f`, então ninguém mais a alcança.
pub(crate) fn com_engine_em_maos<R>(e: &mut Engine, f: impl FnOnce() -> R) -> R {
    struct Volta(Option<NonNull<Engine>>);
    impl Drop for Volta {
        fn drop(&mut self) {
            EM_MAOS.set(self.0);
        }
    }
    let _volta = Volta(EM_MAOS.replace(Some(NonNull::from(e))));
    f()
}

/// A engine em mãos, em uso por uma chamada. Enquanto existe, outra chamada desta thread não a acha: nunca há
/// duas referências ao mesmo tempo.
struct EmMaos(NonNull<Engine>);

impl EmMaos {
    fn pegar(m: &Trava) -> Option<Self> {
        let p = EM_MAOS.get().filter(|p| p.as_ptr() == m.ponteiro())?;
        EM_MAOS.set(None);
        Some(Self(p))
    }
}

impl Deref for EmMaos {
    type Target = Engine;

    fn deref(&self) -> &Engine {
        // SAFETY: o ponteiro vem do empréstimo exclusivo de `com_engine_em_maos`, ainda na pilha desta
        // thread, e `pegar` o tira do lugar: não há outra referência.
        unsafe { self.0.as_ref() }
    }
}

impl DerefMut for EmMaos {
    fn deref_mut(&mut self) -> &mut Engine {
        // SAFETY: como em `deref`.
        unsafe { self.0.as_mut() }
    }
}

impl Drop for EmMaos {
    fn drop(&mut self) {
        EM_MAOS.set(Some(self.0));
    }
}

enum Controle {
    Acordar,
    Desligar,
}

struct Interno {
    engine: Arc<Trava>,
    controle: Sender<Controle>,
    thread: Mutex<Option<JoinHandle<()>>>,
    hub: EventHub,
    logs: LogBuffer,
    fila: InputQueue,
    vitrine: VitrineEngine,
    quadro_ms: Arc<AtomicU64>,
    ponte: Mutex<Option<Arc<dyn crate::PonteJogo>>>,
    audio: Mutex<Option<Box<dyn crate::AudioTap>>>,
    condicoes: Mutex<Option<AvaliadorQuadro>>,
    desligada: AtomicBool,
    /// A procura por scripts novos já corre.
    vigiando: AtomicBool,
}

impl Interno {
    fn desligar(&self) {
        if self.desligada.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.controle.send(Controle::Desligar);
        if let Some(t) = self.thread.lock().take()
            && t.thread().id() != std::thread::current().id()
        {
            // um script pode esperar para sempre dentro do passo, o que nenhuma linguagem deixa interromper
            let limite = Instant::now() + PRAZO_DA_SIMULACAO;
            while !t.is_finished() {
                if Instant::now() > limite {
                    tracing::error!(
                        "a simulação não terminou em {} s (um script travado?); fechando sem ela",
                        PRAZO_DA_SIMULACAO.as_secs()
                    );
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = t.join();
        }
        // O host de scripts pode estar esperando a engine numa chamada: para fora do lock.
        let host = self.engine.travar("desligar").take_script_host();
        if let Some(mut h) = host {
            h.stop(Duration::from_secs(3));
        }
        self.engine.travar("desligar").close();
    }
}

/// Desliga a engine quando o último clone de fora some.
struct Dono(Arc<Interno>);

impl Drop for Dono {
    fn drop(&mut self) {
        self.0.desligar();
    }
}

/// Espera pelo fim do passo em andamento ao desligar.
const PRAZO_DA_SIMULACAO: Duration = Duration::from_secs(30);

/// De quanto em quanto tempo se procura script novo num projeto sem scripts ligados.
const PROCURA_DE_SCRIPTS: Duration = Duration::from_secs(2);

/// Alça compartilhada da engine (ver o módulo).
#[derive(Clone)]
pub struct EngineHandle {
    interno: Arc<Interno>,
    /// `None` na alça dos scripts, que mora na própria engine e não pode mantê-la aberta.
    _dono: Option<Arc<Dono>>,
}

impl std::fmt::Debug for EngineHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineHandle")
            .field("desligada", &self.is_shutdown())
            .finish()
    }
}

impl EngineHandle {
    /// Abre a engine e sobe a thread de simulação.
    pub fn open(cfg: EngineConfig) -> ApiResult<EngineHandle> {
        Ok(Self::spawn(Engine::open(cfg)?))
    }

    /// Assume uma engine já aberta e sobe a thread de simulação.
    pub fn spawn(mut engine: Engine) -> EngineHandle {
        let vitrine = engine.ligar_publicacao();
        let audio = engine.audio.take();
        let hub = engine.event_hub();
        let logs = engine.log_buffer();
        let fila = engine.input_queue();
        let quadro_ms = engine.ritmo.quadro_ms.clone();
        let engine = Arc::new(Trava::new(engine));
        let (tx, rx) = crossbeam_channel::unbounded();
        let e2 = engine.clone();
        let thread = std::thread::Builder::new()
            .name("evengia-simulacao".into())
            .spawn(move || {
                // Pool de threads só da simulação. No pool global, as tarefas longas da
                // interface (extração e superfícies do quadro, de 10 a 40 ms cada) ocupavam as
                // threads e cada uma das dezenas de barreiras paralelas de um subpasso esperava
                // por elas: no editor o passo custava 3× o mesmo passo sem janela. O resultado
                // não depende do número de threads (determinismo do `sim-core`).
                match rayon::ThreadPoolBuilder::new()
                    .thread_name(|i| format!("evengia-sim-{i}"))
                    .build()
                {
                    Ok(pool) => pool.install(|| laco(e2, rx)),
                    Err(e) => {
                        tracing::warn!("pool de threads da simulação: {e}; usando o global");
                        laco(e2, rx)
                    }
                }
            });
        let thread = match thread {
            Ok(t) => Some(t),
            Err(e) => {
                tracing::error!("não foi possível criar a thread de simulação: {e}");
                None
            }
        };
        let interno = Arc::new(Interno {
            engine,
            controle: tx,
            thread: Mutex::new(thread),
            hub,
            logs,
            fila,
            vitrine,
            quadro_ms,
            ponte: Mutex::new(None),
            audio: Mutex::new(audio),
            condicoes: Mutex::new(None),
            desligada: AtomicBool::new(false),
            vigiando: AtomicBool::new(false),
        });
        EngineHandle {
            _dono: Some(Arc::new(Dono(interno.clone()))),
            interno,
        }
    }

    pub(crate) fn acordar(&self) {
        let _ = self.interno.controle.send(Controle::Acordar);
    }

    /// Esta thread está no ponto fixo dos scripts desta engine.
    pub(crate) fn esta_em_maos(&self) -> bool {
        EM_MAOS
            .get()
            .is_some_and(|p| p.as_ptr() == self.interno.engine.ponteiro())
    }

    /// Espera a trava até `prazo` e roda `f` com a engine em mãos. `None` = não deu tempo.
    pub(crate) fn com_trava<R>(&self, prazo: Duration, f: impl FnOnce() -> R) -> Option<R> {
        let mut g = self.interno.engine.esperar(prazo, "script")?;
        let r = com_engine_em_maos(&mut g, f);
        g.publicar_mudancas();
        drop(g);
        self.acordar();
        Some(r)
    }

    // -----------------------------------------------------------------------------------------
    // Scripts
    // -----------------------------------------------------------------------------------------

    /// Liga os scripts do projeto dentro do processo, na linguagem dele (docs/CONTRATO-SCRIPTS.md).
    /// `pasta`: scripts prontos de um jogo exportado; `None` = `<projeto>/scripts`, com recarga ao salvar
    /// e procura de scripts novos. Não espera a compilação ([`EngineHandle::esperar_scripts`]). Um erro
    /// fica no log e no estado dos scripts; o jogo segue sem eles. Vale também em headless, se pedido. Devolve se ligou.
    pub fn iniciar_scripts(&self, pasta: Option<&Path>) -> bool {
        let projeto = self.with(|e| {
            let vale = e.host_modo == crate::ScriptHostMode::Auto && !e.is_closed();
            vale.then(|| e.project().clone())
        });
        let Some(projeto) = projeto else {
            return false;
        };
        let linguagem = match pasta {
            Some(_) => Ok(Some(Linguagem::CSharp)),
            None => {
                self.vigiar_scripts_novos();
                linguagem_dos_scripts(&projeto)
            }
        };
        let linguagem = match linguagem {
            Ok(Some(l)) => l,
            Ok(None) => {
                self.with_mut(|e| e.scripts_a_procurar = Some(None));
                return false;
            }
            Err(m) => {
                self.with_mut(|e| {
                    e.erro_ao_ligar_scripts(m.clone());
                    e.scripts_a_procurar = Some(Some(m));
                });
                return false;
            }
        };
        let pasta = pasta.map_or_else(|| projeto.raiz.join("scripts"), Path::to_path_buf);
        let aberta = tempo_maximo_dos_scripts(&projeto).and_then(|tempo_maximo| {
            let orcamento = orcamento_dos_scripts(&projeto)?;
            let ambiente = Ambiente {
                linguagem,
                projeto: projeto.raiz.clone(),
                pasta: pasta.clone(),
                tempo_maximo,
                orcamento,
                chamadas: Chamadas::new(self.interna()),
            };
            Camada::abrir(ambiente, self)
        });
        self.with_mut(|e| {
            e.scripts_a_procurar = None;
            match aberta {
                Ok(c) => {
                    e.instalar_scripts(c, pasta);
                    true
                }
                Err(m) => {
                    e.erro_ao_ligar_scripts(m);
                    false
                }
            }
        })
    }

    /// Alça que não mantém a engine aberta (para o que mora dentro dela).
    fn interna(&self) -> Self {
        Self {
            interno: self.interno.clone(),
            _dono: None,
        }
    }

    /// Projeto aberto sem scripts, ou com linguagens misturadas: liga os scripts assim que os arquivos da
    /// pasta resolverem isso (o editor e as IAs criam scripts com o projeto aberto).
    fn vigiar_scripts_novos(&self) {
        if self.interno.vigiando.swap(true, Ordering::SeqCst) {
            return;
        }
        let fraco = Arc::downgrade(&self.interno);
        let r = std::thread::Builder::new()
            .name("evengia-procura-scripts".into())
            .spawn(move || {
                loop {
                    std::thread::sleep(PROCURA_DE_SCRIPTS);
                    let Some(interno) = fraco.upgrade() else {
                        return;
                    };
                    let h = EngineHandle {
                        interno,
                        _dono: None,
                    };
                    if h.is_shutdown() {
                        return;
                    }
                    let procura = h.with(|e| {
                        let anterior = e.scripts_a_procurar.clone()?;
                        Some((anterior, e.project().clone()))
                    });
                    let Some((anterior, projeto)) = procura else {
                        continue;
                    };
                    let agora = match linguagem_dos_scripts(&projeto) {
                        Ok(None) => None,
                        Ok(Some(_)) => {
                            h.iniciar_scripts(None);
                            continue;
                        }
                        Err(m) => Some(m),
                    };
                    if agora != anterior {
                        h.iniciar_scripts(None);
                    }
                }
            });
        if let Err(e) = r {
            tracing::warn!("procura de scripts novos desligada: {e}");
        }
    }

    /// Espera a primeira carga dos scripts ligados (ou o erro dela). `false` = o prazo passou.
    pub fn esperar_scripts(&self, prazo: Duration) -> bool {
        let limite = Instant::now() + prazo;
        while self.with(|e| e.scripts_no_processo() && e.scripts.estado.is_empty()) {
            if Instant::now() > limite {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// Roda `f` com a engine (leitura), na thread atual, com o lock.
    pub fn with<R, F: FnOnce(&Engine) -> R>(&self, f: F) -> R {
        if let Some(e) = EmMaos::pegar(&self.interno.engine) {
            return f(&e);
        }
        f(&self.interno.engine.travar(type_name::<F>()))
    }

    /// Como [`EngineHandle::with`], sem esperar: `None` se o lock estiver ocupado (a simulação no
    /// meio de um passo). O quadro de uma interface usa isto para nunca esperar um passo lento:
    /// sem o lock, redesenha o que já tinha.
    pub fn try_with<R, F: FnOnce(&Engine) -> R>(&self, f: F) -> Option<R> {
        self.interno.engine.tentar(type_name::<F>()).map(|g| f(&g))
    }

    /// Roda `f` com a engine (escrita), na thread atual, com o lock; depois acorda a thread de
    /// simulação (play, pausa e velocidade valem na hora).
    pub fn with_mut<R, F: FnOnce(&mut Engine) -> R>(&self, f: F) -> R {
        if let Some(mut e) = EmMaos::pegar(&self.interno.engine) {
            return f(&mut e);
        }
        let r = escrever(&self.interno.engine, f);
        self.acordar();
        r
    }

    /// Como [`EngineHandle::with`], para código assíncrono: sem esperar o lock dentro do
    /// executor (se a simulação estiver no meio de um passo, espera numa thread de bloqueio).
    pub async fn call<R, F>(&self, f: F) -> ApiResult<R>
    where
        F: FnOnce(&Engine) -> R + Send + 'static,
        R: Send + 'static,
    {
        if let Some(e) = EmMaos::pegar(&self.interno.engine) {
            return Ok(f(&e));
        }
        if let Some(g) = self.interno.engine.tentar(type_name::<F>()) {
            return Ok(f(&g));
        }
        let e = self.interno.engine.clone();
        tokio::task::spawn_blocking(move || f(&e.travar(type_name::<F>())))
            .await
            .map_err(|x| ApiError::internal(format!("chamada interrompida: {x}")))
    }

    /// Como [`EngineHandle::with_mut`], para código assíncrono.
    pub async fn call_mut<R, F>(&self, f: F) -> ApiResult<R>
    where
        F: FnOnce(&mut Engine) -> R + Send + 'static,
        R: Send + 'static,
    {
        if let Some(mut e) = EmMaos::pegar(&self.interno.engine) {
            return Ok(f(&mut e));
        }
        let r = if let Some(mut g) = self.interno.engine.tentar(type_name::<F>()) {
            let r = f(&mut g);
            g.publicar_mudancas();
            r
        } else {
            let e = self.interno.engine.clone();
            tokio::task::spawn_blocking(move || escrever(&e, f))
                .await
                .map_err(|x| ApiError::internal(format!("chamada interrompida: {x}")))?
        };
        self.acordar();
        Ok(r)
    }

    /// Abre outro projeto na mesma sessão ([`Engine::abrir_projeto`]). O host de scripts do projeto
    /// anterior é encerrado fora da trava e um novo sobe ligado a `scripts`, o acesso ao servidor
    /// gRPC (`None` = não sobe). O arquivo de acesso fica no projeto em que o servidor abriu.
    pub fn abrir_projeto(
        &self,
        pasta: &std::path::Path,
        cena: Option<&str>,
        descartar: bool,
        scripts: Option<&crate::Acesso>,
    ) -> ApiResult<crate::engine::EngineInfo> {
        let (info, host) = self.with_mut(|e| {
            let info = e.abrir_projeto(pasta, cena, descartar)?;
            Ok::<_, ApiError>((info, e.take_script_host()))
        })?;
        if let Some(mut h) = host {
            h.stop(Duration::from_secs(3));
        }
        if let Some(acesso) = scripts {
            self.ligar_scripts(acesso);
        }
        Ok(info)
    }

    /// Liga os scripts do projeto no processo ou, se pedido, no host C# separado. Devolve se subiu o host.
    pub(crate) fn ligar_scripts(&self, acesso: &crate::Acesso) -> bool {
        let separado = self.with(|e| match e.host_modo {
            crate::ScriptHostMode::Exe(_) => true,
            crate::ScriptHostMode::Auto => crate::scripts::em_processo_separado(),
            crate::ScriptHostMode::Off => false,
        });
        if self.with(|e| e.mode()) == crate::EngineMode::Headless {
            return false;
        }
        if !separado {
            self.iniciar_scripts(None);
            return false;
        }
        self.with_mut(|e| e.start_script_host(acesso))
            .unwrap_or_else(|e| {
                tracing::warn!("host de scripts não subiu: {e}");
                None
            })
            .is_some()
    }

    /// Central de eventos (sem lock da engine).
    pub fn events(&self) -> EventHub {
        self.interno.hub.clone()
    }

    /// Assina eventos.
    pub fn subscribe(&self, opcoes: SubscribeOptions) -> EventSubscription {
        let t = self.quadro().atual.tempo_s;
        self.interno.hub.subscribe(opcoes, t)
    }

    /// Buffer de logs (sem lock da engine).
    pub fn logs(&self) -> LogBuffer {
        self.interno.logs.clone()
    }

    /// Enfileira uma entrada do jogador sem esperar o lock da engine (o quadro amostra os
    /// controles e segue): ela é aplicada e gravada no começo do próximo passo (latência de no
    /// máximo um passo).
    pub fn queue_input(&self, entrada: world::InputEvent) {
        self.interno.fila.push(entrada);
    }

    /// A fila de entradas (clonável, sem lock da engine).
    pub fn input_queue(&self) -> InputQueue {
        self.interno.fila.clone()
    }

    /// O último passo publicado e o anterior, sem esperar a simulação: é daqui que o render, a
    /// interface e o som leem. Pegue uma vez por quadro e use o mesmo par do começo ao fim.
    pub fn quadro(&self) -> QuadroPar {
        self.interno.vitrine.mundo.par()
    }

    /// Cena autoral, histórico, métricas e scripts, sem esperar a simulação.
    pub fn painel(&self) -> Arc<Painel> {
        self.interno.vitrine.painel()
    }

    /// Escolhe os dados de depuração (restrições, regiões) dos próximos quadros. Com o jogo parado, a
    /// thread de simulação publica um quadro novo com eles logo em seguida; esta chamada não espera.
    pub fn depurar_quadro(&self, opcoes: OpcoesDepuracao) {
        self.interno.vitrine.mundo.definir_depuracao(opcoes);
        self.acordar();
    }

    /// O par de passos a desenhar num quadro da tela, com o `alpha` já escolhido pelo relógio da
    /// janela: chame uma vez por quadro. `monitor` = intervalo do monitor com sincronia vertical.
    pub fn quadro_na_tela(
        &self,
        relogio: &mut world::RelogioExibicao,
        monitor: Option<std::time::Duration>,
    ) -> QuadroPar {
        relogio.quadro(
            &self.interno.vitrine.mundo,
            std::time::Instant::now(),
            monitor,
        )
    }

    /// `alpha` (0..1) da interpolação visual agora ([`QuadroPar::alpha`] do último quadro).
    pub fn interpolation_alpha(&self) -> f32 {
        self.quadro().alpha()
    }

    /// Quem desenha informa o custo recente de um quadro (p95, ms) quando o render e a simulação
    /// dividem a mesma placa: o governador reserva esse tempo. Informe 0 com placas separadas.
    pub fn informar_quadro(&self, custo_ms: f64) {
        self.interno
            .quadro_ms
            .store(custo_ms.max(0.0).to_bits(), Ordering::Relaxed);
    }

    /// A janela do jogo (runtime, play do editor) se apresenta para responder entrada e telas aos
    /// scripts; `None` ao fechar.
    pub fn definir_ponte(&self, ponte: Option<Arc<dyn crate::PonteJogo>>) {
        *self.interno.ponte.lock() = ponte;
    }

    /// Liga ou desliga a escuta do áudio ([`crate::EngineConfig::audio`] também liga).
    pub fn definir_audio(&self, audio: Option<Box<dyn crate::AudioTap>>) {
        *self.interno.audio.lock() = audio;
    }

    /// Acrescenta a `out` o que foi tocado desde a última leitura e devolve a taxa (Hz) e os canais,
    /// sem esperar a engine. `None` = ninguém toca som nesta sessão.
    pub fn ler_audio(&self, out: &mut Vec<f32>) -> Option<(u32, u16)> {
        Some(self.interno.audio.lock().as_mut()?.read(out))
    }

    /// Avalia uma condição de jogo sobre o último quadro, sem esperar a engine (ver
    /// [`crate::condicoes`]). O que o quadro não tem dá [`Resposta::Desconhecido`]: aí pergunte com
    /// `with(|e| e.evaluate(..))`. Erro = a mensagem com o trecho apontado.
    pub fn avaliar(&self, expressao: &str) -> Result<Resposta, String> {
        let q = self.quadro().atual;
        let mut g = self.interno.condicoes.lock();
        if g.is_none() {
            *g = Some(AvaliadorQuadro::new().map_err(|e| e.to_string())?);
        }
        match g.as_mut() {
            Some(a) => a.avaliar(&q, expressao).map_err(|e| e.to_string()),
            None => Err("avaliador indisponível".into()),
        }
    }

    /// Janela do jogo, se houver.
    pub fn ponte(&self) -> Option<Arc<dyn crate::PonteJogo>> {
        self.interno.ponte.lock().clone()
    }

    /// Métricas dos ritmos (passo atual, custo p50/p99, passos por segundo, latência das
    /// entradas, salvamento automático).
    pub fn rhythm_metrics(&self) -> RhythmMetrics {
        self.painel().ritmo.clone()
    }

    /// Paradas recentes da simulação (passo com mais de 50 ms de atraso), com a causa.
    pub fn paradas(&self) -> Vec<Parada> {
        self.interno.engine.paradas()
    }

    /// Desliga: para a thread de simulação e fecha a engine (replay em gravação salvo, host de
    /// scripts encerrado). Idempotente; as chamadas seguintes ainda leem a engine fechada.
    pub fn shutdown(&self) {
        self.interno.desligar();
    }

    /// Já foi desligada.
    pub fn is_shutdown(&self) -> bool {
        self.interno.desligada.load(Ordering::SeqCst)
    }
}

/// Escreve na engine e publica o que mudou antes de soltar a trava.
fn escrever<R, F: FnOnce(&mut Engine) -> R>(engine: &Trava, f: F) -> R {
    let mut g = engine.travar(type_name::<F>());
    let r = f(&mut g);
    g.publicar_mudancas();
    r
}

/// Até esta espera a thread de simulação dorme com `sleep` de alta resolução (ver [`laco`]).
const ESPERA_CURTA: Duration = Duration::from_millis(20);

/// Laço da thread de simulação.
fn laco(engine: Arc<Trava>, rx: Receiver<Controle>) {
    let mut ultimo = Instant::now();
    let mut diario = Diario::novo();
    let mut prioridade = false;
    loop {
        let mut tocava = true;
        let espera = {
            let mut e = diario.travar(&engine);
            if e.is_closed() {
                return;
            }
            // parado, só o que foi pedido de fora sai daqui: visualização de depuração, carga e troca de scripts
            if !e.is_playing() {
                e.rodar_scripts();
            }
            e.publicar_mudancas();
            if !e.is_playing() {
                tocava = false;
                Duration::from_millis(250)
            } else {
                let agora = Instant::now();
                let passo = e.world().sim.step_index + 1;
                if let Some(p) = diario.conferir(agora - ultimo, passo, &engine) {
                    tracing::warn!("simulação: {p}");
                    if !prioridade && p.causa.sem_processador() && e.jogador_vivo() {
                        prioridade = true;
                        if subir_prioridade() {
                            tracing::info!("simulação: prioridade da thread aumentada");
                        }
                    }
                    engine.parou(p);
                }
                diario = Diario::novo();
                e.accumulate(agora - ultimo);
                ultimo = agora;
                // um passo devido por vez, com o passo atual (o governador troca entre passos)
                loop {
                    if !e.is_playing() || e.is_closed() || !e.take_due_step() {
                        break;
                    }
                    let t0 = Instant::now();
                    e.step_once();
                    diario.rodando += t0.elapsed();
                    e.soltar_justo();
                    if let Ok(Controle::Desligar) = rx.try_recv() {
                        return;
                    }
                    e = diario.travar(&engine);
                }
                if e.is_playing() {
                    e.time_to_next_step()
                } else {
                    Duration::from_millis(250)
                }
            }
        };
        diario.pedido = espera;
        let t0 = Instant::now();
        if tocava && espera <= ESPERA_CURTA {
            // Espera curta (passos de 2 a 20 ms): o `sleep` usa o temporizador de alta resolução
            // do sistema; a espera do canal arredonda para a resolução padrão (~15,6 ms no
            // Windows), o que atrasaria as entradas e juntaria os passos em rajadas. Os
            // controles que chegarem no meio são lidos logo depois.
            std::thread::sleep(espera);
        } else {
            match rx.recv_timeout(espera) {
                Ok(Controle::Desligar) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(Controle::Acordar) | Err(RecvTimeoutError::Timeout) => {}
            }
        }
        diario.dormindo += t0.elapsed();
        // Vários pedidos de acordar acumulados valem como um.
        while let Ok(c) = rx.try_recv() {
            if let Controle::Desligar = c {
                return;
            }
        }
        if !tocava {
            // Pausado não acumula tempo: ao voltar a tocar, conta a partir de agora.
            ultimo = Instant::now();
            diario = Diario::novo();
        }
    }
}
