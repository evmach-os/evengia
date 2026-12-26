//! Camada de scripts no processo (docs/CONTRATO-SCRIPTS.md §3 a §5): o motor de uma linguagem roda no
//! ponto fixo do passo, com a engine em mãos, e chama a API pela [`super::tabela`].

use super::tabela::TABELA;
use super::{ScriptDiagnostic, ScriptStatus};
use crate::engine::Engine;
use crate::events::{EngineEvent, EventSubscription, SubscribeOptions};
use crate::grpc::Servico;
use crate::handle::{EngineHandle, com_engine_em_maos};
use crate::proto;
use parking_lot::{Condvar, Mutex};
use std::collections::BTreeSet;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};
use tonic::{Code, Status};
use world::project::linguagem::{Linguagem, orcamento_do_passo};

/// Motor de uma linguagem, com os scripts de um projeto.
pub trait MotorDeScripts: Send {
    /// Nome para os logs e o estado dos scripts.
    fn nome(&self) -> String;
    /// Ponto fixo, com a engine em mãos: aplica carga e troca pendentes e entrega os eventos na ordem. Passado o
    /// `orcamento`, o que não é crítico fica para o próximo (docs/CONTRATO-SCRIPTS.md §4). `None` = nada é adiado.
    fn rodar(&mut self, eventos: &[EngineEvent], orcamento: Option<Duration>);
    /// Chama a parada dos scripts e solta tudo, com a engine em mãos.
    fn parar(&mut self);
}

/// O que um motor recebe ao abrir.
pub struct Ambiente {
    /// Linguagem do projeto.
    pub linguagem: Linguagem,
    /// Pasta do projeto.
    pub projeto: PathBuf,
    /// Pasta dos scripts.
    pub pasta: PathBuf,
    /// Tempo máximo de cada chamada a um script com o jogo andando, em CPU.
    pub tempo_maximo: Duration,
    /// Orçamento por passo fixado pelo projeto (`None` = [`orcamento_do_passo`]).
    pub orcamento: Option<Duration>,
    /// Chamadas à engine.
    pub chamadas: Chamadas,
}

/// Abre o motor da linguagem pedida.
pub type Fabrica = fn(Ambiente) -> Result<Box<dyn MotorDeScripts>, String>;

static FABRICA: OnceLock<Fabrica> = OnceLock::new();

/// Registra quem abre os motores (o crate `scripts`), uma vez por processo.
pub fn registrar_fabrica(f: Fabrica) {
    let _ = FABRICA.set(f);
}

/// Erro de uma chamada: código do gRPC e mensagem.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{mensagem}")]
pub struct Falha {
    /// Código do gRPC (5 = não existe, 9 = estado não permite...).
    pub codigo: i32,
    /// Mensagem.
    pub mensagem: String,
}

impl From<Status> for Falha {
    fn from(s: Status) -> Self {
        Falha {
            codigo: s.code() as i32,
            mensagem: s.message().to_string(),
        }
    }
}

/// O que falta de uma chamada quando a engine já não é precisa (gravar o jogo salvo em disco). Roda em qualquer thread.
pub type Resto = Box<dyn FnOnce() -> Result<Vec<u8>, Falha> + Send>;

/// Tempo máximo à espera do disco.
const PRAZO_DO_DISCO: Duration = Duration::from_secs(20);

/// Gravações pedidas pelos scripts e ainda não terminadas. Saem na ordem dos pedidos: a mais nova fica por último.
#[derive(Debug, Default)]
struct Gravacoes {
    fila: Mutex<(u64, BTreeSet<u64>)>,
    mudou: Condvar,
}

impl Gravacoes {
    fn entrar(self: &Arc<Self>) -> Vez {
        let mut f = self.fila.lock();
        f.0 += 1;
        let n = f.0;
        f.1.insert(n);
        drop(f);
        Vez(self.clone(), n)
    }

    /// Espera as anteriores a `n`.
    fn esperar(&self, n: u64) {
        let limite = Instant::now() + PRAZO_DO_DISCO;
        let mut f = self.fila.lock();
        while f.1.first().is_some_and(|p| *p < n) {
            if self.mudou.wait_until(&mut f, limite).timed_out() {
                break;
            }
        }
    }
}

/// Lugar na fila de [`Gravacoes`]; soltar dá a vez à próxima.
struct Vez(Arc<Gravacoes>, u64);

impl Drop for Vez {
    fn drop(&mut self) {
        self.0.fila.lock().1.remove(&self.1);
        self.0.mudou.notify_all();
    }
}

/// Chamadas à engine a partir dos scripts.
#[derive(Clone, Debug)]
pub struct Chamadas {
    servico: Servico,
    gravacoes: Arc<Gravacoes>,
}

impl Chamadas {
    pub(crate) fn new(h: EngineHandle) -> Self {
        Self {
            servico: Servico::new(h),
            gravacoes: Arc::default(),
        }
    }

    /// Número da função (`"Entities.Get"`), estável durante o processo.
    pub fn metodo(nome: &str) -> Option<usize> {
        TABELA.iter().position(|f| f.nome == nome)
    }

    /// Nomes de todas as funções.
    pub fn nomes() -> impl Iterator<Item = &'static str> {
        TABELA.iter().map(|f| f.nome)
    }

    /// Chama uma função com o pedido e a resposta em protobuf. No ponto fixo usa a engine em mãos; de
    /// outra thread espera a trava até `prazo`.
    pub fn chamar(&self, metodo: usize, pedido: &[u8], prazo: Duration) -> Result<Vec<u8>, Falha> {
        self.comecar(metodo, pedido, prazo)()
    }

    /// Como [`Chamadas::chamar`], em duas partes: o que precisa da engine é feito já, com o mundo deste instante, e o
    /// disco fica no [`Resto`], para quem não pode segurar o passo.
    pub fn comecar(&self, metodo: usize, pedido: &[u8], prazo: Duration) -> Resto {
        match protegida(|| self.executar(metodo, pedido, prazo)) {
            Ok(Etapa::Pronta(r)) => Box::new(|| Ok(r)),
            Ok(Etapa::Disco(f)) => Box::new(|| protegida(f)),
            Err(e) => Box::new(|| Err(e)),
        }
    }

    fn executar(&self, metodo: usize, pedido: &[u8], prazo: Duration) -> Result<Etapa, Status> {
        use prost::Message as _;
        let f = TABELA
            .get(metodo)
            .ok_or_else(|| Status::unimplemented(format!("função {metodo} desconhecida")))?;
        if f.nome == "Snapshots.Save" {
            let nome = proto::SnapshotRequest::decode(pedido)
                .map_err(|e| Status::invalid_argument(format!("pedido ilegível: {e}")))?
                .name;
            let captura = self.com_a_engine(
                prazo,
                self.servico.mudar(move |e| e.capturar_snapshot(&nome)),
            )?;
            let vez = self.gravacoes.entrar();
            return Ok(Etapa::Disco(Box::new(move || {
                vez.0.esperar(vez.1);
                Ok(crate::grpc::snapshot_to_proto(captura.gravar()?).encode_to_vec())
            })));
        }
        if f.nome.starts_with("Snapshots.") {
            // quem lista ou carrega logo depois de salvar encontra o que salvou
            self.gravacoes.esperar(u64::MAX);
        }
        self.com_a_engine(prazo, (f.chamar)(&self.servico, pedido)?)
            .map(Etapa::Pronta)
    }

    fn com_a_engine<T>(
        &self,
        prazo: Duration,
        futuro: impl Future<Output = Result<T, Status>>,
    ) -> Result<T, Status> {
        if self.servico.h.esta_em_maos() {
            return na_hora(futuro);
        }
        self.servico
            .h
            .com_trava(prazo, || na_hora(futuro))
            .unwrap_or_else(|| {
                Err(Status::deadline_exceeded(format!(
                    "a engine ficou ocupada por mais de {} ms",
                    prazo.as_millis()
                )))
            })
    }

    /// Informa o estado dos scripts (compilação, diagnósticos). Pode esperar a engine.
    pub fn relatar(&self, s: ScriptStatus) {
        self.servico.h.with_mut(|e| e.report_script_status(s));
    }

    /// Pede um ponto fixo logo, mesmo com o jogo parado.
    pub fn acordar(&self) {
        self.servico.h.acordar();
    }
}

/// Uma chamada depois de largar a engine.
enum Etapa {
    Pronta(Vec<u8>),
    Disco(Box<dyn FnOnce() -> Result<Vec<u8>, Status> + Send>),
}

/// Um pânico da engine vira erro da chamada.
fn protegida<T>(f: impl FnOnce() -> Result<T, Status>) -> Result<T, Falha> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err(Status::internal("erro interno da engine na chamada")))
        .map_err(Falha::from)
}

/// Acrescenta os eventos a `saida` em protobuf (`GameEvent`), cada um com o tamanho antes.
pub fn codificar_eventos(eventos: &[EngineEvent], saida: &mut Vec<u8>) {
    use prost::Message as _;
    for e in eventos {
        // só falha sem espaço, e um `Vec` cresce
        let _ = crate::grpc::event_to_proto(e.clone()).encode_length_delimited(saida);
    }
}

/// Com a engine em mãos nenhuma função da tabela espera: o futuro termina na primeira consulta. Aqui não há Tokio:
/// o que precisa dele (`spawn_blocking`, `sleep`) falha, e o que é demorado vira [`Etapa::Disco`].
fn na_hora<T>(f: impl Future<Output = Result<T, Status>>) -> Result<T, Status> {
    let mut f = std::pin::pin!(f);
    match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(r) => r,
        Poll::Pending => Err(Status::new(
            Code::Internal,
            "a chamada ficou esperando com a engine em mãos",
        )),
    }
}

/// Motor ligado a uma engine, com a fila de eventos dele.
pub(crate) struct Camada {
    motor: Box<dyn MotorDeScripts>,
    assinatura: EventSubscription,
    orcamento: Option<Duration>,
    gravacoes: Arc<Gravacoes>,
}

impl Camada {
    /// Abre o motor. Não segura a trava da engine: ligar o .NET leva décimos de segundo.
    pub(crate) fn abrir(ambiente: Ambiente, h: &EngineHandle) -> Result<Self, String> {
        let fabrica = FABRICA
            .get()
            .ok_or("este programa não traz os motores de script (scripts::registrar)")?;
        let orcamento = ambiente.orcamento;
        let gravacoes = ambiente.chamadas.gravacoes.clone();
        let motor = fabrica(ambiente)?;
        let assinatura = h.subscribe(SubscribeOptions {
            prefixos: Vec::new(),
            tick_a_cada: 1,
            cliente: motor.nome(),
        });
        Ok(Self {
            motor,
            assinatura,
            orcamento,
            gravacoes,
        })
    }
}

impl Engine {
    /// Ponto fixo dos scripts. Sem scripts, ou chamado de dentro de um, não faz nada.
    pub(crate) fn rodar_scripts(&mut self) {
        let Some(mut c) = self.camada.take() else {
            return;
        };
        let eventos = c.assinatura.drain();
        // só o jogo em tempo real, no ritmo adaptativo, se defende de script pesado pelo relógio. No ritmo fixo e no
        // passo dado à mão (testes, partidas automáticas, passo fixo) o resultado é o mesmo em qualquer máquina
        let orcamento = self
            .tempo_real_adaptativo()
            .then(|| c.orcamento.unwrap_or_else(|| orcamento_do_passo(self.dt())));
        com_engine_em_maos(self, || c.motor.rodar(&eventos, orcamento));
        self.camada = Some(c);
    }

    /// Tempo dos scripts como fase própria do passo.
    pub(crate) fn registrar_scripts(&mut self, ms: f64) {
        if self.camada.is_none() {
            return;
        }
        self.world.somar_fase("scripts", ms);
        self.tempos_scripts.registrar(ms);
        if self.scripts_recentes.len() == 120 {
            self.scripts_recentes.pop_front();
        }
        self.scripts_recentes.push_back(ms);
    }

    pub(crate) fn instalar_scripts(&mut self, c: Camada, pasta: PathBuf) {
        self.parar_scripts();
        self.scripts_pasta = Some(pasta);
        self.camada = Some(c);
    }

    /// Para os scripts que rodam no processo (com a chamada de parada de cada um).
    pub fn parar_scripts(&mut self) {
        if let Some(mut c) = self.camada.take() {
            com_engine_em_maos(self, || c.motor.parar());
            // fechar o jogo logo depois de salvar não perde o arquivo
            c.gravacoes.esperar(u64::MAX);
            self.hub.unsubscribe(c.assinatura.id);
        }
    }

    /// Há scripts rodando no processo.
    pub fn scripts_no_processo(&self) -> bool {
        self.camada.is_some()
    }

    /// Mostra no estado dos scripts um erro que impediu de ligá-los.
    pub(crate) fn erro_ao_ligar_scripts(&mut self, mensagem: String) {
        self.report_script_status(ScriptStatus {
            host: "evengia".into(),
            estado: "error".into(),
            diagnosticos: vec![ScriptDiagnostic {
                severidade: "error".into(),
                codigo: "EVS0020".into(),
                mensagem,
                ..Default::default()
            }],
            ..Default::default()
        });
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Quem chama direto não está no Tokio: nenhuma função pode precisar dele. O campo 1 com o texto `a` é o nome que
    /// a maioria dos pedidos tem; o pedido vazio pega os outros.
    #[test]
    fn nenhuma_funcao_da_chamada_direta_precisa_do_tokio() {
        let raiz = std::env::temp_dir().join(format!("evengia-direta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        world::Project::create(&raiz, "teste").expect("projeto");
        let mut cfg = crate::EngineConfig::new(&raiz, crate::EngineMode::Runtime);
        cfg.tocando = Some(false);
        let h = EngineHandle::open(cfg).expect("engine");
        let c = Chamadas::new(h.clone());
        let prazo = Duration::from_secs(20);
        let mut ruins = Vec::new();
        for (i, f) in TABELA.iter().enumerate() {
            for pedido in [&b"\x0a\x01a"[..], b""] {
                // com a engine em mãos, como no ponto fixo, e de outra thread
                let dentro = h.with_mut(|e| com_engine_em_maos(e, || c.chamar(i, pedido, prazo)));
                for r in [dentro, c.chamar(i, pedido, prazo)] {
                    if let Err(e) = r
                        && e.codigo == Code::Internal as i32
                    {
                        ruins.push(format!("{}: {e}", f.nome));
                    }
                }
            }
        }
        h.shutdown();
        let _ = std::fs::remove_dir_all(&raiz);
        assert!(ruins.is_empty(), "{ruins:#?}");
    }

    #[test]
    fn gravacoes_saem_na_ordem_dos_pedidos() {
        let g: Arc<Gravacoes> = Arc::default();
        let (primeira, segunda) = (g.entrar(), g.entrar());
        let feita = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f = feita.clone();
        let t = std::thread::spawn(move || {
            segunda.0.esperar(segunda.1);
            f.load(std::sync::atomic::Ordering::SeqCst)
        });
        std::thread::sleep(Duration::from_millis(50));
        feita.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(primeira);
        assert!(t.join().expect("thread"), "a segunda passou na frente");
        g.esperar(u64::MAX);
    }
}
