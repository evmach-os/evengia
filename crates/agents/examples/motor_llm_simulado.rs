//! O cliente do motor-llm contra um motor SIMULADO, dentro deste processo: um servidor gRPC do
//! mesmo contrato (`motorllm.v1`) servindo num named pipe próprio e num TCP local. Confere de ponta
//! a ponta o que o exemplo `motor_llm` só confere com o motor de verdade aberto: conexão por pipe
//! e por TCP, saúde, modelos, pergunta em streaming, resposta JSON validada (com uma resposta
//! errada que força a segunda tentativa), cancelamento e prazo (a geração é cancelada no motor) e
//! o motor caindo no meio. Nada sai da máquina; tudo termina junto com o processo.
//!
//! `cargo run -p agents --example motor_llm_simulado`

use agents::llm::proto::motor_server::{Motor, MotorServer};
use agents::llm::proto::{
    Capacidades, Delta, EstadoMotor, EventoGeracao, Fim, ListaModelos, Metricas, Modelo,
    PedidoGerar, Situacao, Vazio, evento_geracao, parte,
};
use agents::llm::{Cancelamento, Endereco, ErroLlm, MotorLlm, OpcoesPergunta};
use serde::Deserialize;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tonic::codegen::BoxStream;
use tonic::codegen::tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::{Request, Response, Status};

/// Estado do motor simulado (o que ele observou dos pedidos).
#[derive(Default)]
struct Observado {
    pedidos: AtomicU32,
    com_ferramentas: AtomicU32,
    cancelados_no_motor: AtomicU32,
    json_pedidos: AtomicU32,
}

struct Simulado {
    obs: Arc<Observado>,
}

fn modelo() -> Modelo {
    Modelo {
        nome: "simulado-pequeno".into(),
        repositorio: "evengia/simulado".into(),
        arquitetura: "simulado".into(),
        situacao: Situacao::NaVram as i32,
        dispositivo: "cpu".into(),
        capacidades: Some(Capacidades {
            texto: true,
            json: true,
            ..Default::default()
        }),
        padrao: true,
        contexto_max: 4096,
        ..Default::default()
    }
}

fn delta(texto: &str, indice: u32) -> Result<EventoGeracao, Status> {
    Ok(EventoGeracao {
        tipo: Some(evento_geracao::Tipo::Delta(Delta {
            texto: texto.into(),
            indice,
            ..Default::default()
        })),
    })
}

fn fim(texto: &str, tokens: u32) -> Result<EventoGeracao, Status> {
    Ok(EventoGeracao {
        tipo: Some(evento_geracao::Tipo::Fim(Fim {
            motivo: "fim".into(),
            texto: texto.into(),
            metricas: Some(Metricas {
                tokens_gerados: tokens,
                dispositivo: "cpu".into(),
                total_ms: 1.0,
                ..Default::default()
            }),
            ..Default::default()
        })),
    })
}

/// Resposta inteira em pedaços (um "token" por palavra).
fn em_pedacos(texto: &str) -> BoxStream<EventoGeracao> {
    let mut eventos: Vec<_> = texto
        .split_inclusive(' ')
        .enumerate()
        .map(|(i, p)| delta(p, i as u32))
        .collect();
    let n = eventos.len() as u32;
    eventos.push(fim("", n));
    Box::pin(tonic::codegen::tokio_stream::iter(eventos))
}

#[tonic::async_trait]
impl Motor for Simulado {
    async fn saude(&self, _: Request<Vazio>) -> Result<Response<EstadoMotor>, Status> {
        Ok(Response::new(EstadoMotor {
            versao_motor: "simulado-1".into(),
            versao_protocolo: 2,
            modelos: vec![modelo()],
            clientes: 1,
            ..Default::default()
        }))
    }

    async fn modelos(&self, _: Request<Vazio>) -> Result<Response<ListaModelos>, Status> {
        Ok(Response::new(ListaModelos {
            modelos: vec![modelo()],
            padrao: "simulado-pequeno".into(),
        }))
    }

    async fn gerar(
        &self,
        request: Request<PedidoGerar>,
    ) -> Result<Response<BoxStream<EventoGeracao>>, Status> {
        let p = request.into_inner();
        self.obs.pedidos.fetch_add(1, Ordering::SeqCst);
        // Ausente = o padrão do motor (que pode ligar a busca na web); o cliente sempre manda
        // a lista presente e vazia.
        if !p
            .ferramentas_internas
            .as_ref()
            .is_some_and(|f| f.nomes.is_empty())
        {
            self.obs.com_ferramentas.fetch_add(1, Ordering::SeqCst);
        }
        let prompt: String = p
            .mensagens
            .last()
            .map(|m| {
                m.partes
                    .iter()
                    .filter_map(|x| match &x.tipo {
                        Some(parte::Tipo::Texto(t)) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let esquema = p
            .parametros
            .as_ref()
            .map(|x| x.esquema_json.clone())
            .unwrap_or_default();
        if prompt.contains("devagar") {
            // 50 pedaços, um a cada 50 ms; se o cliente soltar o fluxo, o envio falha e o motor
            // "cancela a geração".
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            let obs = self.obs.clone();
            tokio::spawn(async move {
                for i in 0..50u32 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    if tx.send(delta("bla ", i)).await.is_err() {
                        obs.cancelados_no_motor.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                }
                let _ = tx.send(fim("", 50)).await;
            });
            return Ok(Response::new(Box::pin(ReceiverStream::new(rx))));
        }
        if !esquema.is_empty() {
            let n = self.obs.json_pedidos.fetch_add(1, Ordering::SeqCst);
            let texto = if prompt.contains("erre primeiro") && n == 0 {
                // Fora do enum do esquema: o cliente tem que recusar e perguntar de novo.
                r#"{"acao": "voar", "motivo": "porque sim"}"#
            } else {
                r#"{"acao": "fugir", "motivo": "está ferida e o lobo é maior"}"#
            };
            return Ok(Response::new(em_pedacos(texto)));
        }
        Ok(Response::new(em_pedacos(&format!(
            "Olá! (motor simulado) Recebi: {prompt}"
        ))))
    }
}

/// Conexão de named pipe aceita pelo servidor simulado.
#[cfg(windows)]
struct ConexaoPipe(tokio::net::windows::named_pipe::NamedPipeServer);

#[cfg(windows)]
impl tonic::transport::server::Connected for ConexaoPipe {
    type ConnectInfo = ();
    fn connect_info(&self) {}
}

#[cfg(windows)]
impl tokio::io::AsyncRead for ConexaoPipe {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

#[cfg(windows)]
impl tokio::io::AsyncWrite for ConexaoPipe {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

/// Serve o motor simulado num named pipe; devolve o sinal de desligar e a tarefa do servidor.
#[cfg(windows)]
fn servir_pipe(
    nome: &str,
    obs: Arc<Observado>,
) -> std::io::Result<(
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
)> {
    use tokio::net::windows::named_pipe::ServerOptions;
    let caminho = format!(r"\\.\pipe\{nome}");
    let mut servidor = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&caminho)?;
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    tokio::spawn(async move {
        loop {
            if servidor.connect().await.is_err() {
                return;
            }
            let conectado = servidor;
            servidor = match ServerOptions::new().create(&caminho) {
                Ok(s) => s,
                Err(_) => return,
            };
            if tx
                .send(Ok::<_, std::io::Error>(ConexaoPipe(conectado)))
                .await
                .is_err()
            {
                return;
            }
        }
    });
    let (parar, sinal) = tokio::sync::oneshot::channel::<()>();
    let tarefa = tokio::spawn(async move {
        let _ = tonic::transport::Server::builder()
            .add_service(MotorServer::new(Simulado { obs }))
            .serve_with_incoming_shutdown(ReceiverStream::new(rx), async {
                let _ = sinal.await;
            })
            .await;
    });
    Ok((parar, tarefa))
}

/// Serve o motor simulado num TCP local (porta livre); devolve a porta, o sinal e a tarefa.
async fn servir_tcp(
    obs: Arc<Observado>,
) -> std::io::Result<(
    u16,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
)> {
    let ouvinte = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let porta = ouvinte.local_addr()?.port();
    let (parar, sinal) = tokio::sync::oneshot::channel::<()>();
    let tarefa = tokio::spawn(async move {
        let _ = tonic::transport::Server::builder()
            .add_service(MotorServer::new(Simulado { obs }))
            .serve_with_incoming_shutdown(TcpListenerStream::new(ouvinte), async {
                let _ = sinal.await;
            })
            .await;
    });
    Ok((porta, parar, tarefa))
}

#[derive(Debug, Deserialize)]
struct Decisao {
    acao: String,
    motivo: String,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

async fn exercita(nome: &str, motor: &MotorLlm) -> Result<(), Box<dyn std::error::Error>> {
    let t = Instant::now();
    let s = motor.saude().await?;
    println!(
        "[{nome}] saúde: {} protocolo {} via {} ({:.1} ms)",
        s.versao_motor,
        s.versao_protocolo,
        motor.endereco().unwrap_or_default(),
        ms(t)
    );
    let m = motor.modelos().await?;
    println!(
        "[{nome}] modelos: {:?} (padrão {:?})",
        m.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
        m.iter()
            .find(|x| !x.padrao_em.is_empty())
            .map(|x| x.id.as_str())
    );
    let t = Instant::now();
    let r = motor
        .perguntar("Você é conciso.", "diga olá", &OpcoesPergunta::curta(32))
        .await?;
    println!("[{nome}] pergunta em streaming ({:.1} ms): \"{r}\"", ms(t));
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let obs = Arc::new(Observado::default());
    let (porta, parar_tcp, tarefa_tcp) = servir_tcp(obs.clone()).await?;
    let tcp = MotorLlm::com_endereco(Endereco::Tcp {
        host: "127.0.0.1".into(),
        porta,
    });
    exercita("tcp", &tcp).await?;

    #[cfg(windows)]
    let (parar_pipe, tarefa_pipe, pipe) = {
        let nome = format!("evengia-motor-llm-simulado-{}", std::process::id());
        let (parar, tarefa) = servir_pipe(&nome, obs.clone())?;
        let cliente = MotorLlm::com_endereco(Endereco::Pipe(nome));
        exercita("pipe", &cliente).await?;
        (parar, tarefa, cliente)
    };
    #[cfg(not(windows))]
    let pipe = MotorLlm::com_endereco(Endereco::Tcp {
        host: "127.0.0.1".into(),
        porta,
    });

    // Resposta estruturada: a primeira sai fora do esquema e é recusada; a segunda vale.
    let esquema = serde_json::json!({
        "type": "object",
        "properties": {
            "acao": { "type": "string", "enum": ["fugir", "atacar", "esconder"] },
            "motivo": { "type": "string", "minLength": 1 }
        },
        "required": ["acao", "motivo"],
        "additionalProperties": false
    });
    let d: Decisao = pipe
        .perguntar_json(
            "Você decide a ação de uma criatura.",
            "Um lobo se aproxima (erre primeiro).",
            &esquema,
            &OpcoesPergunta::curta(64),
        )
        .await?;
    println!(
        "JSON validado depois de {} pedidos: ação = {}, motivo = {}",
        obs.json_pedidos.load(Ordering::SeqCst),
        d.acao,
        d.motivo
    );
    let uma_tentativa = OpcoesPergunta {
        tentativas_json: 1,
        ..OpcoesPergunta::curta(64)
    };
    obs.json_pedidos.store(0, Ordering::SeqCst);
    match pipe
        .perguntar_json::<Decisao>("", "erre primeiro", &esquema, &uma_tentativa)
        .await
    {
        Err(ErroLlm::Json { erro, .. }) => {
            println!("com uma tentativa só, a resposta fora do esquema vira erro: {erro}")
        }
        outro => println!("inesperado: {outro:?}"),
    }

    // Cancelamento: o cliente cancela no meio e o motor percebe (o fluxo é solto).
    let cancelar = Cancelamento::new();
    let c2 = cancelar.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        c2.cancelar();
    });
    let t = Instant::now();
    let r = pipe
        .perguntar_com(
            "",
            "responda devagar",
            &OpcoesPergunta::default(),
            Some(&cancelar),
        )
        .await;
    println!(
        "cancelado pelo cliente em {:.0} ms → {}",
        ms(t),
        match r {
            Err(ErroLlm::Cancelado) => "ErroLlm::Cancelado".to_string(),
            outro => format!("inesperado: {outro:?}"),
        }
    );
    // Prazo vencido.
    let curto = OpcoesPergunta {
        prazo: Duration::from_millis(300),
        ..OpcoesPergunta::default()
    };
    let t = Instant::now();
    let r = tcp.perguntar("", "responda devagar", &curto).await;
    println!(
        "prazo de 300 ms vencido em {:.0} ms → {}",
        ms(t),
        match r {
            Err(ErroLlm::TempoEsgotado(d)) => format!("ErroLlm::TempoEsgotado({d:?})"),
            outro => format!("inesperado: {outro:?}"),
        }
    );
    tokio::time::sleep(Duration::from_millis(150)).await;
    println!(
        "o motor viu {} pedidos, {} gerações canceladas no meio; pedidos com ferramentas internas (busca na web etc.) permitidas: {}",
        obs.pedidos.load(Ordering::SeqCst),
        obs.cancelados_no_motor.load(Ordering::SeqCst),
        obs.com_ferramentas.load(Ordering::SeqCst)
    );

    // O motor cai: o erro é tipado e a próxima chamada procura o motor de novo (sem pânico).
    let _ = parar_tcp.send(());
    let _ = tarefa_tcp.await;
    #[cfg(windows)]
    {
        let _ = parar_pipe.send(());
        let _ = tarefa_pipe.await;
    }
    for i in 1..=2 {
        let t = Instant::now();
        match tcp.saude().await {
            Err(ErroLlm::MotorIndisponivel(m)) => {
                println!(
                    "motor desligado, tentativa {i} ({:.0} ms): MotorIndisponivel — {m}",
                    ms(t)
                )
            }
            outro => println!("motor desligado, tentativa {i}: inesperado {outro:?}"),
        }
    }
    println!("disponível agora: {}", tcp.disponivel().await);
    Ok(())
}
