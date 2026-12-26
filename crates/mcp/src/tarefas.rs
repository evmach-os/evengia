//! Tarefas longas (gerar imagem ou 3D, exportar, roteiro de jogo): a ferramenta devolve um id na
//! hora e o cliente acompanha com `tarefa_estado` e `tarefa_cancelar`.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::tool::{ToolOutput, ToolResult};

/// Tarefas encerradas guardadas (as mais antigas saem).
const GUARDADAS: usize = 64;
/// Tempo para a tarefa parar sozinha depois do pedido de cancelamento.
const ESPERA_CANCELAR: Duration = Duration::from_secs(20);

/// Fase de uma tarefa.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FaseTarefa {
    /// Em andamento.
    Rodando,
    /// Cancelamento pedido, parando.
    Cancelando,
    /// Terminou bem; há resultado.
    Concluida,
    /// Terminou com erro.
    Falhou,
    /// Parada a pedido.
    Cancelada,
}

impl FaseTarefa {
    /// Não muda mais.
    pub fn terminou(self) -> bool {
        matches!(self, Self::Concluida | Self::Falhou | Self::Cancelada)
    }
}

/// Situação de uma tarefa.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EstadoTarefa {
    /// Id.
    pub id: String,
    /// Ferramenta que a criou.
    pub tipo: String,
    /// Título.
    pub titulo: String,
    /// Fase.
    pub fase: FaseTarefa,
    /// Fração, 0..1.
    pub progresso: f32,
    /// O que está fazendo, ou o erro.
    pub mensagem: String,
    /// Duração até agora, s.
    pub segundos: f64,
}

struct Tarefa {
    estado: EstadoTarefa,
    inicio: Instant,
    resultado: Option<ToolOutput>,
    parar: Arc<AtomicBool>,
    parar_tx: watch::Sender<bool>,
    abortar: Option<AbortHandle>,
}

#[derive(Default)]
struct Interno {
    lista: Mutex<VecDeque<Tarefa>>,
    proximo: AtomicU64,
}

/// Registro de tarefas do servidor. Barato de clonar.
#[derive(Clone, Default)]
pub struct Tarefas(Arc<Interno>);

impl std::fmt::Debug for Tarefas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tarefas")
            .field("quantas", &self.0.lista.lock().len())
            .finish()
    }
}

/// O que a tarefa usa para informar o andamento e saber se deve parar.
#[derive(Clone, Debug)]
pub struct Andamento {
    tarefas: Tarefas,
    id: String,
    parar: Arc<AtomicBool>,
    parar_rx: watch::Receiver<bool>,
}

impl Andamento {
    /// Id da tarefa.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Informa a fração (0..1) e o que está fazendo.
    pub fn progresso(&self, fracao: f32, mensagem: impl Into<String>) {
        self.tarefas.com(&self.id, |t| {
            if !t.estado.fase.terminou() {
                t.estado.progresso = if fracao.is_finite() {
                    fracao.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                t.estado.mensagem = mensagem.into();
            }
        });
    }

    /// O cancelamento foi pedido.
    pub fn cancelada(&self) -> bool {
        self.parar.load(Ordering::SeqCst)
    }

    /// Sinal de cancelamento para código síncrono.
    pub fn sinal(&self) -> Arc<AtomicBool> {
        self.parar.clone()
    }

    /// Espera o pedido de cancelamento (para `tokio::select!`).
    pub async fn aguardar_cancelamento(&self) {
        let mut rx = self.parar_rx.clone();
        if rx.wait_for(|p| *p).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

impl Tarefas {
    fn com<R>(&self, id: &str, f: impl FnOnce(&mut Tarefa) -> R) -> Option<R> {
        self.0
            .lista
            .lock()
            .iter_mut()
            .find(|t| t.estado.id == id)
            .map(f)
    }

    /// Começa uma tarefa em segundo plano (precisa de um runtime tokio) e devolve o id.
    pub fn iniciar<F, Fut>(&self, tipo: &str, titulo: &str, f: F) -> String
    where
        F: FnOnce(Andamento) -> Fut,
        Fut: Future<Output = ToolResult> + Send + 'static,
    {
        let id = format!("t{}", self.0.proximo.fetch_add(1, Ordering::SeqCst) + 1);
        let parar = Arc::new(AtomicBool::new(false));
        let (parar_tx, parar_rx) = watch::channel(false);
        {
            let mut l = self.0.lista.lock();
            while l.len() >= GUARDADAS {
                let Some(i) = l.iter().position(|t| t.estado.fase.terminou()) else {
                    break;
                };
                l.remove(i);
            }
            l.push_back(Tarefa {
                estado: EstadoTarefa {
                    id: id.clone(),
                    tipo: tipo.to_string(),
                    titulo: titulo.to_string(),
                    fase: FaseTarefa::Rodando,
                    progresso: 0.0,
                    mensagem: String::new(),
                    segundos: 0.0,
                },
                inicio: Instant::now(),
                resultado: None,
                parar: parar.clone(),
                parar_tx,
                abortar: None,
            });
        }
        let futuro = f(Andamento {
            tarefas: self.clone(),
            id: id.clone(),
            parar,
            parar_rx,
        });
        let trabalho = tokio::spawn(futuro);
        self.com(&id, |t| t.abortar = Some(trabalho.abort_handle()));
        let (tarefas, id2) = (self.clone(), id.clone());
        tokio::spawn(async move {
            let r = trabalho.await;
            tarefas.com(&id2, |t| {
                t.estado.segundos = t.inicio.elapsed().as_secs_f64();
                let pedida = t.parar.load(Ordering::SeqCst);
                let (fase, msg) = match r {
                    // terminou antes de ver o cancelamento: o resultado vale
                    Ok(Ok(saida)) => {
                        t.resultado = Some(saida);
                        t.estado.progresso = 1.0;
                        (FaseTarefa::Concluida, "concluída".to_string())
                    }
                    Ok(Err(_)) if pedida => (FaseTarefa::Cancelada, "cancelada".into()),
                    Ok(Err(e)) => (FaseTarefa::Falhou, e.mensagem),
                    Err(e) if e.is_cancelled() => (FaseTarefa::Cancelada, "cancelada".into()),
                    Err(_) => (
                        FaseTarefa::Falhou,
                        "erro interno (pânico); veja o log".into(),
                    ),
                };
                t.estado.fase = fase;
                t.estado.mensagem = msg;
            });
        });
        id
    }

    /// Situação de uma tarefa.
    pub fn estado(&self, id: &str) -> Option<EstadoTarefa> {
        self.com(id, |t| retrato(t))
    }

    /// Todas, da mais antiga para a mais nova.
    pub fn listar(&self) -> Vec<EstadoTarefa> {
        self.0.lista.lock().iter().map(retrato).collect()
    }

    /// Resultado de uma tarefa concluída.
    pub fn resultado(&self, id: &str) -> Option<ToolOutput> {
        self.com(id, |t| t.resultado.clone()).flatten()
    }

    /// Espera terminar por até `limite`; devolve a situação ao fim da espera.
    pub async fn esperar(&self, id: &str, limite: Duration) -> Option<EstadoTarefa> {
        let fim = Instant::now() + limite;
        loop {
            let e = self.estado(id)?;
            if e.fase.terminou() || Instant::now() >= fim {
                return Some(e);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Pede o cancelamento. A tarefa tem um tempo para parar (e cancelar o serviço remoto);
    /// depois é abortada. `None` se o id não existe.
    pub fn cancelar(&self, id: &str) -> Option<EstadoTarefa> {
        let novo = self.com(id, |t| {
            if t.estado.fase != FaseTarefa::Rodando {
                return false;
            }
            t.estado.fase = FaseTarefa::Cancelando;
            t.parar.store(true, Ordering::SeqCst);
            t.parar_tx.send_replace(true);
            true
        })?;
        if novo {
            let (tarefas, id) = (self.clone(), id.to_string());
            tokio::spawn(async move {
                tokio::time::sleep(ESPERA_CANCELAR).await;
                tarefas.com(&id, |t| {
                    if !t.estado.fase.terminou()
                        && let Some(a) = &t.abortar
                    {
                        a.abort();
                    }
                });
            });
        }
        self.estado(id)
    }
}

fn retrato(t: &Tarefa) -> EstadoTarefa {
    let mut e = t.estado.clone();
    if !e.fase.terminou() {
        e.segundos = t.inicio.elapsed().as_secs_f64();
    }
    e
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::tool::ToolError;

    #[tokio::test]
    async fn conclui_com_resultado() {
        let ts = Tarefas::default();
        let id = ts.iniciar("teste", "Teste", |a| async move {
            a.progresso(0.5, "meio");
            Ok(ToolOutput::texto("pronto"))
        });
        let e = ts.esperar(&id, Duration::from_secs(5)).await.unwrap();
        assert_eq!(e.fase, FaseTarefa::Concluida);
        assert_eq!(ts.resultado(&id), Some(ToolOutput::texto("pronto")));
        assert!(ts.estado("t999").is_none());
    }

    #[tokio::test]
    async fn cancela_quem_escuta_o_sinal() {
        let ts = Tarefas::default();
        let id = ts.iniciar("teste", "Teste", |a| async move {
            a.aguardar_cancelamento().await;
            assert!(a.cancelada());
            Err(ToolError::new("parei"))
        });
        assert_eq!(ts.cancelar(&id).unwrap().fase, FaseTarefa::Cancelando);
        let e = ts.esperar(&id, Duration::from_secs(5)).await.unwrap();
        assert_eq!(e.fase, FaseTarefa::Cancelada);
        assert!(ts.resultado(&id).is_none());
    }

    #[tokio::test]
    async fn erro_e_panico_viram_falha() {
        let ts = Tarefas::default();
        let a = ts.iniciar("t", "T", |_| async { Err(ToolError::new("não deu")) });
        let b = ts.iniciar("t", "T", |_| async { panic!("teste") });
        let limite = Duration::from_secs(5);
        let ea = ts.esperar(&a, limite).await.unwrap();
        assert_eq!(
            (ea.fase, ea.mensagem.as_str()),
            (FaseTarefa::Falhou, "não deu")
        );
        assert_eq!(
            ts.esperar(&b, limite).await.unwrap().fase,
            FaseTarefa::Falhou
        );
    }
}
