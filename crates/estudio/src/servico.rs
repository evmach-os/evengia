//! O estúdio para a interface: roda num runtime próprio e nunca faz a tela esperar.

use crate::agente::{Agente, Config, ControleTurno, Partes};
use crate::desfazer::Desfazivel;
use crate::ferramentas::Ferramentas;
use crate::fiscal::{FiscalProjeto, Perguntar};
use crate::registro::{Missao, Registro, ResumoSessao};
use crate::visao::{Pergunta, Situacao, Tela, Visao};
use mcp::Consentimento;
use mcp::consentimento::{ReservaPendente, Teto};
use motor::{
    AceitePessoa, Baixaveis, Cancelamento, ConsentimentoOnline, Contexto, Escolha, Escolhas,
    EstadoMotor, Funcao, Imagem, Mensagem, ModeloInfo, Motor, PedidoAceite, Recurso,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// O que o editor entrega ao estúdio.
#[derive(Clone)]
pub struct Ligacao {
    /// Pasta do projeto.
    pub projeto: PathBuf,
    /// O mesmo motor das ferramentas do MCP.
    pub motor: Motor,
    /// Ferramentas (o [`mcp::Catalogo`]).
    pub ferramentas: Arc<dyn Ferramentas>,
    /// Desfazer (a [`crate::DesfazerEngine`]).
    pub desfazer: Arc<dyn Desfazivel>,
    /// Livro de gastos e modo autônomo.
    pub gastos: Consentimento,
    /// Pede um quadro novo da tela. Não pode bloquear.
    pub avisar: Arc<dyn Fn() + Send + Sync>,
}

/// O que se sabe do motor, para a tela de modelos.
#[derive(Clone, Debug, Default)]
pub struct EstadoIa {
    /// Consulta em andamento.
    pub consultando: bool,
    /// Retrato do motor, ou por que não há.
    pub motor: Option<Result<EstadoMotor, String>>,
    /// Modelos de todas as funções.
    pub modelos: Vec<ModeloInfo>,
    /// O que dá para baixar.
    pub baixaveis: Option<Baixaveis>,
    /// Consentimento dos modelos online.
    pub online: Option<ConsentimentoOnline>,
    /// Downloads em andamento: andamento de 0 a 1 e etapa, por função e id.
    pub downloads: BTreeMap<(Funcao, String), (f32, String)>,
    /// Último erro de uma ação da tela.
    pub erro: Option<String>,
}

enum Comando {
    Enviar {
        texto: String,
        imagens: Vec<Imagem>,
        missao: Option<Missao>,
    },
    Desfazer(u32),
    Nova,
    Abrir(String),
}

struct Comum {
    tela: Tela,
    ia: Mutex<EstadoIa>,
    downloads: Mutex<BTreeMap<(Funcao, String), Cancelamento>>,
    avisar: Arc<dyn Fn() + Send + Sync>,
}

impl Comum {
    fn mudar_ia<R>(&self, f: impl FnOnce(&mut EstadoIa) -> R) -> R {
        let r = f(&mut trava(&self.ia));
        (self.avisar)();
        r
    }
}

fn trava<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Aceites respondidos na tela.
struct NaTela(Arc<Comum>);

impl Perguntar for NaTela {
    fn aceitar<'a>(&'a self, pedido: &'a PedidoAceite) -> mcp::BoxFuture<'a, bool> {
        let (tx, rx) = oneshot::channel();
        self.0.tela.mudar(|v| {
            v.perguntas.push(Pergunta::Aceite {
                pedido: pedido.clone(),
                resposta: tx,
            });
        });
        Box::pin(async move {
            // Se a geração for cancelada, a pergunta some sozinha da tela.
            rx.await.unwrap_or(false)
        })
    }
}

/// O estúdio de um projeto aberto. Soltar cancela o que estiver rodando.
pub struct Estudio {
    ligacao: Ligacao,
    comum: Arc<Comum>,
    controle: ControleTurno,
    comandos: mpsc::UnboundedSender<Comando>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl std::fmt::Debug for Estudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Estudio")
            .field("projeto", &self.ligacao.projeto)
            .finish_non_exhaustive()
    }
}

impl Estudio {
    /// Abre o estúdio e reabre a última sessão do projeto, se houver. Nada roda até o usuário
    /// mandar. Instala o fiscal do projeto no `motor` da ligação.
    pub fn abrir(ligacao: Ligacao, config: Config) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .thread_name("estudio")
            .enable_all()
            .build()?;
        ligacao.ferramentas.preparar();
        let comum = Arc::new(Comum {
            tela: Tela::nova(ligacao.avisar.clone()),
            ia: Mutex::default(),
            downloads: Mutex::default(),
            avisar: ligacao.avisar.clone(),
        });
        match Escolhas::carregar(&ligacao.projeto) {
            Ok(e) => ligacao.motor.definir_escolhas(e),
            Err(e) => comum.mudar_ia(|ia| ia.erro = Some(e.to_string())),
        }
        ligacao
            .motor
            .definir_fiscal(Some(Arc::new(FiscalProjeto::novo(
                ligacao.gastos.clone(),
                Some(Arc::new(NaTela(comum.clone()))),
            ))));
        let controle = ControleTurno::default();
        let partes = Partes {
            projeto: ligacao.projeto.clone(),
            motor: ligacao.motor.clone(),
            ferramentas: ligacao.ferramentas.clone(),
            desfazer: ligacao.desfazer.clone(),
            gastos: ligacao.gastos.clone(),
            tela: comum.tela.clone(),
            controle: controle.clone(),
            config,
        };
        let agente = {
            let _dentro = runtime.enter();
            match Registro::listar(&ligacao.projeto).first() {
                Some(s) => Agente::retomar(partes.clone(), &s.id)
                    .or_else(|_| Agente::novo(partes.clone()))?,
                None => Agente::novo(partes.clone())?,
            }
        };
        let (comandos, rx) = mpsc::unbounded_channel();
        runtime.spawn(atender(agente, partes, rx));
        let e = Self {
            ligacao,
            comum,
            controle,
            comandos,
            runtime: Some(runtime),
        };
        e.atualizar_ia();
        Ok(e)
    }

    /// A conversa agora. Copie o que precisa e solte: o agente espera para escrever.
    pub fn visao(&self) -> MutexGuard<'_, Visao> {
        self.comum.tela.ver()
    }

    /// O motor e os modelos.
    pub fn ia(&self) -> MutexGuard<'_, EstadoIa> {
        trava(&self.comum.ia)
    }

    /// Manda um pedido. Com o agente trabalhando, vira um recado que entra na próxima volta.
    pub fn enviar(&self, texto: String, imagens: Vec<Imagem>, missao: Option<Missao>) {
        if self.trabalhando() && missao.is_none() {
            self.comum.tela.mudar(|v| {
                let (id, turno) = (v.itens.last().map_or(1, |i| i.id + 1), v.turno);
                v.itens.push(crate::visao::Item {
                    id,
                    turno,
                    tipo: crate::visao::TipoItem::Usuario {
                        texto: texto.clone(),
                    },
                    imagens: Vec::new(),
                });
            });
            self.controle
                .recado(Mensagem::usuario(texto).com_imagens(imagens));
        } else {
            self.mandar(Comando::Enviar {
                texto,
                imagens,
                missao,
            });
        }
    }

    fn mandar(&self, c: Comando) {
        if self.comandos.send(c).is_err() {
            tracing::error!("o agente do estúdio não está mais rodando");
        }
    }

    /// Há um turno em andamento.
    pub fn trabalhando(&self) -> bool {
        self.visao().situacao != Situacao::Parado
    }

    /// Cancela o turno em andamento.
    pub fn cancelar(&self) {
        self.controle.cancelar();
        // Pergunta sem resposta é recusa: solta quem espera por ela.
        self.comum.tela.mudar(|v| v.perguntas.clear());
    }

    /// Pausa ou continua.
    pub fn pausar(&self, pausado: bool) {
        self.controle.pausar(pausado);
        (self.comum.avisar)();
    }

    /// Está pausado (ou vai pausar na próxima volta).
    pub fn pausado(&self) -> bool {
        self.controle.pausado()
    }

    /// Desfaz o que o agente mudou a partir de um turno.
    pub fn desfazer(&self, turno: u32) {
        self.mandar(Comando::Desfazer(turno));
    }

    /// Começa outra conversa.
    pub fn nova_sessao(&self) {
        self.mandar(Comando::Nova);
    }

    /// Reabre uma conversa.
    pub fn abrir_sessao(&self, id: String) {
        self.mandar(Comando::Abrir(id));
    }

    /// Conversas do projeto. Lê o disco: chame ao abrir a lista, não a cada quadro.
    pub fn sessoes(&self) -> Vec<ResumoSessao> {
        Registro::listar(&self.ligacao.projeto)
    }

    /// Responde à pergunta do agente na posição `i`.
    pub fn responder(&self, i: usize, texto: String) {
        self.comum.tela.mudar(|v| {
            if matches!(v.perguntas.get(i), Some(Pergunta::Texto { .. }))
                && let Pergunta::Texto { resposta, .. } = v.perguntas.remove(i)
            {
                let _ = resposta.send(texto);
            }
        });
    }

    /// Responde a um pedido de aceite na posição `i`. **Só** no clique do usuário.
    pub fn aceitar(&self, i: usize, aceita: bool) {
        self.comum.tela.mudar(|v| {
            if matches!(v.perguntas.get(i), Some(Pergunta::Aceite { .. }))
                && let Pergunta::Aceite { resposta, .. } = v.perguntas.remove(i)
            {
                let _ = resposta.send(aceita);
            }
        });
    }

    /// Modo autônomo ligado.
    pub fn autonomo(&self) -> bool {
        self.ligacao.gastos.autonomo()
    }

    /// Liga ou desliga o modo autônomo. **Só** no clique do usuário.
    pub fn definir_autonomo(&self, ligado: bool) {
        if let Err(e) = self.ligacao.gastos.definir_autonomo(ligado) {
            self.erro(e.to_string());
        }
    }

    /// Muda o teto. **Só** no clique do usuário.
    pub fn definir_teto(&self, teto: Teto) {
        if let Err(e) = self.ligacao.gastos.definir_teto(teto) {
            self.erro(e.to_string());
        }
        self.reler_gasto();
    }

    /// Reservas que ficaram abertas de outra vez que o editor caiu. Lê o disco: chame ao abrir a
    /// página, não a cada quadro.
    pub fn reservas_perdidas(&self) -> Vec<ReservaPendente> {
        let eu = std::process::id();
        match self.ligacao.gastos.pendentes() {
            Ok(v) => v.into_iter().filter(|r| r.pid != eu).collect(),
            Err(e) => {
                self.erro(e.to_string());
                Vec::new()
            }
        }
    }

    /// Encerra uma reserva perdida: pergunta ao motor quanto custou e, sem resposta, conta o valor
    /// reservado.
    pub fn encerrar_reserva(&self, r: ReservaPendente) {
        let (motor, comum) = (self.ligacao.motor.clone(), self.comum.clone());
        let gastos = self.ligacao.gastos.clone();
        self.rodar(async move {
            let custo = match &r.tarefa {
                Some(t) => match motor.custo_da_tarefa(t).await {
                    Ok(None) => {
                        comum.mudar_ia(|ia| {
                            ia.erro =
                                Some(format!("\"{}\" ainda está rodando no motor.", r.descricao));
                        });
                        return;
                    }
                    Ok(Some(c)) => c.dolares(),
                    Err(_) => None,
                },
                None => None,
            };
            if let Err(e) = gastos.conciliar(&r.id, custo, None) {
                comum.mudar_ia(|ia| ia.erro = Some(e.to_string()));
            }
            if let Ok(g) = gastos.gasto() {
                comum.tela.mudar(|v| v.gasto = g);
            }
        });
    }

    /// Zera o gasto contado. **Só** no clique do usuário.
    pub fn zerar_gasto(&self) {
        if let Err(e) = self.ligacao.gastos.zerar_gasto() {
            self.erro(e.to_string());
        }
        self.reler_gasto();
    }

    fn reler_gasto(&self) {
        match self.ligacao.gastos.gasto() {
            Ok(g) => self.comum.tela.mudar(|v| v.gasto = g),
            Err(e) => self.erro(e.to_string()),
        }
    }

    fn erro(&self, e: String) {
        self.comum.mudar_ia(|ia| ia.erro = Some(e));
    }

    /// Escolha de modelo de uma função.
    pub fn escolha(&self, f: Funcao) -> Escolha {
        self.ligacao.motor.escolhas().obter(f)
    }

    /// Troca o modelo de uma função e grava no projeto. A conversa em andamento muda no próximo
    /// pedido.
    pub fn escolher(&self, f: Funcao, e: Escolha) {
        self.ligacao.motor.escolher(f, e);
        if let Err(e) = self.ligacao.motor.escolhas().salvar(&self.ligacao.projeto) {
            self.erro(e.to_string());
        }
        (self.comum.avisar)();
    }

    fn rodar(&self, f: impl Future<Output = ()> + Send + 'static) {
        if let Some(r) = &self.runtime {
            r.spawn(f);
        }
    }

    /// Consulta de novo o motor, os modelos, os downloads e o consentimento online.
    pub fn atualizar_ia(&self) {
        let ja = self
            .comum
            .mudar_ia(|ia| std::mem::replace(&mut ia.consultando, true));
        if ja {
            return;
        }
        let (motor, comum) = (self.ligacao.motor.clone(), self.comum.clone());
        self.rodar(async move {
            let estado = motor.estado().await;
            let recursos = estado
                .as_ref()
                .map(|e| e.recursos.clone())
                .unwrap_or_default();
            let modelos = match &estado {
                Ok(_) => motor.modelos().await,
                Err(_) => Ok(Vec::new()),
            };
            let baixaveis = match recursos.contains(&Recurso::Baixar) {
                true => motor.baixaveis(None).await.ok(),
                false => None,
            };
            let online = match recursos.contains(&Recurso::ConsentimentoOnline) {
                true => motor.consentimento_online().await.ok(),
                false => None,
            };
            comum.mudar_ia(|ia| {
                ia.consultando = false;
                ia.motor = Some(estado.map_err(|e| e.to_string()));
                match modelos {
                    Ok(m) => ia.modelos = m,
                    Err(e) => ia.erro = Some(e.to_string()),
                }
                ia.baixaveis = baixaveis;
                ia.online = online;
            });
        });
    }

    /// Baixa um modelo. `aceite` vem do clique de quem leu a licença na tela.
    pub fn baixar(&self, funcao: Funcao, id: String, aceite: Option<AceitePessoa>) {
        let chave = (funcao, id.clone());
        let cancelar = Cancelamento::new();
        trava(&self.comum.downloads).insert(chave.clone(), cancelar.clone());
        let (motor, comum) = (self.ligacao.motor.clone(), self.comum.clone());
        comum.mudar_ia(|ia| ia.downloads.insert(chave.clone(), (0.0, "na fila".into())));
        let (c2, k2) = (comum.clone(), chave.clone());
        let ctx = Contexto {
            cancelar,
            progresso: Some(Arc::new(move |p| {
                c2.mudar_ia(|ia| {
                    ia.downloads
                        .insert(k2.clone(), (p.fracao.unwrap_or(0.0), p.etapa));
                });
            })),
            ..Default::default()
        };
        self.rodar(async move {
            let r = motor.baixar(funcao, &id, aceite, &ctx).await;
            trava(&comum.downloads).remove(&chave);
            let baixaveis = motor.baixaveis(None).await.ok();
            let modelos = motor.modelos().await.ok();
            comum.mudar_ia(|ia| {
                ia.downloads.remove(&chave);
                if let Err(e) = r
                    && e != motor::ErroMotor::Cancelado
                {
                    ia.erro = Some(format!("{id}: {e}"));
                }
                if let Some(b) = baixaveis {
                    ia.baixaveis = Some(b);
                }
                if let Some(m) = modelos {
                    ia.modelos = m;
                }
            });
        });
    }

    /// Para um download; o que veio fica para continuar depois.
    pub fn parar_download(&self, funcao: Funcao, id: &str) {
        if let Some(c) = trava(&self.comum.downloads).get(&(funcao, id.to_string())) {
            c.cancelar();
        }
    }

    /// Aceita (com o aceite de quem leu o texto) ou revoga o uso de modelos online.
    pub fn decidir_online(&self, aceite: Option<AceitePessoa>) {
        let (motor, comum) = (self.ligacao.motor.clone(), self.comum.clone());
        self.rodar(async move {
            let r = motor.decidir_consentimento_online(aceite).await;
            let modelos = motor.modelos().await.ok();
            comum.mudar_ia(|ia| {
                match r {
                    Ok(c) => ia.online = Some(c),
                    Err(e) => ia.erro = Some(e.to_string()),
                }
                if let Some(m) = modelos {
                    ia.modelos = m;
                }
            });
        });
    }

    /// Limpa o erro mostrado.
    pub fn limpar_erro(&self) {
        self.comum.mudar_ia(|ia| ia.erro = None);
    }
}

impl Drop for Estudio {
    fn drop(&mut self) {
        self.cancelar();
        self.ligacao.motor.definir_fiscal(None);
        if let Some(r) = self.runtime.take() {
            // Dá um instante para o motor receber os cancelamentos, sem travar a tela.
            std::thread::spawn(move || r.shutdown_timeout(Duration::from_secs(5)));
        }
    }
}

/// Atende os comandos da tela, um por vez.
async fn atender(
    mut agente: Agente,
    partes: Partes,
    mut comandos: mpsc::UnboundedReceiver<Comando>,
) {
    let erro = |agente: &Agente, texto: String| {
        let _ = agente;
        partes.tela.mudar(|v| {
            let (id, turno) = (v.itens.last().map_or(1, |i| i.id + 1), v.turno);
            v.itens.push(crate::visao::Item {
                id,
                turno,
                tipo: crate::visao::TipoItem::Aviso { texto, grave: true },
                imagens: Vec::new(),
            });
        });
    };
    while let Some(c) = comandos.recv().await {
        match c {
            Comando::Enviar {
                texto,
                imagens,
                missao,
            } => {
                agente.turno(&texto, imagens, missao).await;
                // Recado que chegou quando o turno já acabava vira um pedido próprio.
                for m in partes.controle.tomar_recados() {
                    let imagens = m
                        .partes
                        .iter()
                        .filter_map(|p| match p {
                            motor::Parte::Imagem(i) => Some(i.clone()),
                            _ => None,
                        })
                        .collect();
                    agente.turno(&m.texto(), imagens, None).await;
                }
            }
            Comando::Desfazer(t) => {
                if let Err(e) = agente.desfazer(t).await {
                    erro(&agente, format!("Desfazer: {e}"));
                }
            }
            Comando::Nova => match Agente::novo(partes.clone()) {
                Ok(a) => agente = a,
                Err(e) => erro(&agente, format!("Não criei a conversa: {e}")),
            },
            Comando::Abrir(id) => match Agente::retomar(partes.clone(), &id) {
                Ok(a) => agente = a,
                Err(e) => erro(&agente, format!("Não abri a conversa: {e}")),
            },
        }
    }
}
