//! O único lugar que conhece o contrato gRPC (`proto/motorllm/v1`): conexão, canal de conversa e
//! tradução entre os tipos gerados e os do crate.
//!
//! O contrato daqui é o protocolo [`PROTOCOLO`]. O motor pode ser mais antigo: o que ele não tem vira
//! [`ErroMotor::RecursoAusente`], e o que ele não informa (preço, licença) sai como `None`
//! ou [`Custo::Desconhecido`], nunca como "local" ou "grátis".

mod assets;
mod modelos;
mod recorte;
mod tarefas;

use crate::assets::{ArquivoGerado, Estimativa, PedidoAsset, PedidoTranscricao, Transcricao};
use crate::conexao::{
    Endereco, OpcoesConexao, VARIAVEL_ENDERECO, canal_pipe, canal_tcp, pipe_existe,
};
use crate::conversa::{
    Abertura, ChamadaFerramenta, EventoConversa, Ferramenta, Mensagem, Motivo, OpcoesConversa,
    Papel, Parte, PedidoPergunta, RespostaConversa,
};
use crate::erro::{CodigoMotor, ErroMotor};
use crate::tipos::{
    AceitePessoa, Baixaveis, Capacidades, ConsentimentoOnline, Contexto, Custo, EstadoMotor,
    Funcao, ModeloInfo, Origem, PedidoReserva, Placa, Preco, Progresso, Recurso, Reserva,
    Residencia, Situacao, Uso,
};
use crate::transporte::{Futuro, SessaoTransporte, Transporte};
use proto::do_cliente::Conteudo as Envio;
use proto::do_motor::Conteudo as Recebido;
use proto::motor_client::MotorClient;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::Channel;
use tonic::{Code, Status, Streaming};

/// Tipos e cliente gerados do contrato.
#[allow(missing_docs, clippy::all)]
pub mod proto {
    tonic::include_proto!("motorllm.v1");
}

/// Versão do protocolo que este módulo fala.
const PROTOCOLO: u32 = 8;
/// Tamanho máximo de mensagem do contrato.
const MENSAGEM_MAX: usize = 64 << 20;
/// Intervalo sem mensagens até mandar um ping.
const PING: Duration = Duration::from_secs(20);
/// Pings sem nenhuma resposta até dar a conexão por perdida.
const PINGS_PERDIDOS: u32 = 6;
/// Espera pela confirmação de um cancelamento.
const PRAZO_CANCELAR: Duration = Duration::from_secs(5);

/// Conexão gRPC com o motor.
pub(crate) struct Grpc {
    explicito: Option<Endereco>,
    opcoes: OpcoesConexao,
    conexao: tokio::sync::Mutex<Option<MotorClient<Channel>>>,
    endereco: Mutex<Option<String>>,
    protocolo: AtomicU32,
    sequencia: AtomicU64,
}

impl Grpc {
    pub(crate) fn novo(explicito: Option<Endereco>, opcoes: OpcoesConexao) -> Self {
        Self {
            explicito,
            opcoes,
            conexao: tokio::sync::Mutex::new(None),
            endereco: Mutex::new(None),
            protocolo: AtomicU32::new(0),
            sequencia: AtomicU64::new(1),
        }
    }

    fn candidatos(&self) -> Vec<(Endereco, Duration)> {
        let p = self.opcoes.prazo_conexao;
        if let Some(e) = &self.explicito {
            return vec![(e.clone(), p)];
        }
        match Endereco::do_ambiente() {
            Some(Ok(e)) => return vec![(e, p)],
            Some(Err(e)) => tracing::warn!("{VARIAVEL_ENDERECO} ignorada: {e}"),
            None => {}
        }
        vec![
            (Endereco::pipe_padrao(), p),
            (Endereco::tcp_padrao(), self.opcoes.prazo_tcp_recuo.min(p)),
        ]
    }

    async fn conectar(&self) -> Result<MotorClient<Channel>, ErroMotor> {
        let candidatos = self.candidatos();
        let unico = candidatos.len() == 1;
        let mut falhas = Vec::new();
        for (endereco, prazo) in candidatos {
            let canal = match &endereco {
                Endereco::Pipe(nome) if !unico && !pipe_existe(nome) => {
                    falhas.push(format!("{endereco}: não existe"));
                    continue;
                }
                Endereco::Pipe(nome) => canal_pipe(nome, prazo).await,
                Endereco::Tcp { host, porta } => canal_tcp(host, *porta, prazo).await,
            };
            let mut cliente = match canal {
                Ok(c) => MotorClient::new(c)
                    .max_decoding_message_size(MENSAGEM_MAX)
                    .max_encoding_message_size(MENSAGEM_MAX),
                Err(ErroMotor::MotorIndisponivel(m)) => {
                    falhas.push(m);
                    continue;
                }
                Err(e) => {
                    falhas.push(e.to_string());
                    continue;
                }
            };
            match tokio::time::timeout(prazo, cliente.saude(proto::Vazio {})).await {
                Ok(Ok(r)) => {
                    // Motor antigo que não informa a versão fala a 1.
                    let versao = r.into_inner().versao_protocolo.max(1);
                    self.protocolo.store(versao, Ordering::SeqCst);
                    *trava(&self.endereco) = Some(endereco.to_string());
                    return Ok(cliente);
                }
                Ok(Err(s)) => falhas.push(format!("{endereco}: {}", s.message())),
                Err(_) => falhas.push(format!("{endereco}: sem resposta em {prazo:?}")),
            }
        }
        Err(ErroMotor::MotorIndisponivel(format!(
            "o motor-llm não respondeu ({}). Abra o EvMachMotorLLM.exe (ele fica na bandeja).",
            falhas.join("; ")
        )))
    }

    async fn cliente(&self) -> Result<MotorClient<Channel>, ErroMotor> {
        let mut guarda = self.conexao.lock().await;
        if let Some(c) = guarda.as_ref() {
            return Ok(c.clone());
        }
        let c = self.conectar().await?;
        *guarda = Some(c.clone());
        Ok(c)
    }

    /// Traduz o erro e, se a conexão caiu, esquece-a: a próxima chamada procura o motor de novo.
    async fn falhou(&self, s: Status) -> ErroMotor {
        let e = traduzir(&s);
        if matches!(e, ErroMotor::MotorIndisponivel(_)) {
            self.esquecer().await;
        }
        e
    }

    async fn esquecer(&self) {
        *self.conexao.lock().await = None;
        *trava(&self.endereco) = None;
        self.protocolo.store(0, Ordering::SeqCst);
    }

    fn protocolo_atual(&self) -> u32 {
        self.protocolo.load(Ordering::SeqCst)
    }

    fn proximo(&self) -> u64 {
        self.sequencia.fetch_add(1, Ordering::Relaxed)
    }

    /// Chamada só de leitura: repete uma vez se a conexão guardada tinha caído.
    async fn ler<T, F, Fut>(&self, prazo: Duration, f: F) -> Result<T, ErroMotor>
    where
        F: Fn(MotorClient<Channel>) -> Fut,
        Fut: Future<Output = Result<tonic::Response<T>, Status>>,
    {
        let havia = self.conexao.lock().await.is_some();
        let mut repetir = havia;
        loop {
            let c = self.cliente().await?;
            let r = match tokio::time::timeout(prazo, f(c)).await {
                Ok(r) => r,
                Err(_) => {
                    self.esquecer().await;
                    return Err(ErroMotor::MotorIndisponivel(format!(
                        "sem resposta em {prazo:?}"
                    )));
                }
            };
            match r {
                Ok(r) => return Ok(r.into_inner()),
                Err(s) => {
                    let e = self.falhou(s).await;
                    if !repetir || !matches!(e, ErroMotor::MotorIndisponivel(_)) {
                        return Err(e);
                    }
                    repetir = false;
                }
            }
        }
    }

    async fn abrir_canal(
        &self,
        abertura: Abertura,
        ctx: Contexto,
    ) -> Result<Box<dyn SessaoTransporte>, ErroMotor> {
        let mut cliente = self.cliente().await?;
        let (envio, saida) = mpsc::channel(32);
        // O canal acabou de nascer, com folga: as duas primeiras mensagens sempre cabem.
        let fila = |c| {
            let _ = envio.try_send(proto::DoCliente { conteudo: Some(c) });
        };
        let n = self.proximo();
        // Id próprio desta conexão: uma sessão velha com o mesmo nome nunca é reaproveitada.
        let id = format!("{}-{}-{n}", abertura.nome, std::process::id());
        let pedido = format!("{id}-abrir");
        fila(Envio::Ola(proto::Ola {
            cliente: "evengia".into(),
            versao_protocolo: PROTOCOLO,
        }));
        fila(Envio::AbrirSessao(proto::AbrirSessao {
            pedido_id: pedido.clone(),
            sessao_id: id.clone(),
            modelo: abertura.modelo.clone().unwrap_or_default(),
            system: abertura.sistema.clone(),
            reaproveitar: false,
            parametros: Some(parametros(&abertura.opcoes, None)),
            ferramentas: abertura.ferramentas.iter().map(ferramenta).collect(),
            ao_vivo: None,
            ferramentas_internas: Some(proto::FerramentasInternas { nomes: Vec::new() }),
        }));
        let entrada = tokio::select! {
            r = cliente.canal(ReceiverStream::new(saida)) => match r {
                Ok(r) => r.into_inner(),
                Err(s) => return Err(self.falhou(s).await),
            },
            _ = ctx.cancelar.esperar() => return Err(ErroMotor::Cancelado),
        };
        let mut s = SessaoGrpc {
            envio,
            entrada,
            id,
            modelo: String::new(),
            prioridade: abertura.opcoes.prioridade,
            protocolo: self.protocolo_atual(),
            sequencia: 0,
        };
        let r = loop {
            match s.receber(&ctx, None).await {
                Ok(Recebido::SessaoAberta(a)) if a.pedido_id == pedido => {
                    s.id = a.sessao_id;
                    s.modelo = a.modelo;
                    break Ok(());
                }
                Ok(Recebido::Erro(e)) if e.pedido_id == pedido || e.pedido_id.is_empty() => {
                    break Err(ler_erro(e));
                }
                Ok(Recebido::EstadoModelo(m)) => informar_carga(m, &ctx),
                Ok(_) => {}
                Err(e) => break Err(e),
            }
        };
        if let Err(e) = r {
            if matches!(e, ErroMotor::MotorIndisponivel(_)) {
                self.esquecer().await;
            }
            return Err(e);
        }
        Ok(Box::new(s))
    }
}

impl Transporte for Grpc {
    fn recursos(&self) -> BTreeSet<Recurso> {
        match self.protocolo_atual() {
            0 => BTreeSet::new(),
            v => Recurso::do_protocolo(v),
        }
    }

    fn protocolo(&self) -> u32 {
        self.protocolo_atual()
    }

    fn endereco(&self) -> Option<String> {
        trava(&self.endereco).clone()
    }

    fn estado(&self) -> Futuro<'_, EstadoMotor> {
        Box::pin(async move {
            let e = self
                .ler(self.opcoes.prazo_conexao, |mut c| async move {
                    c.saude(proto::Vazio {}).await
                })
                .await?;
            Ok(EstadoMotor {
                versao_motor: e.versao_motor,
                versao_protocolo: e.versao_protocolo.max(1),
                recursos: self.recursos(),
                modelos: e.modelos.into_iter().map(ler_modelo).collect(),
                clientes: e.clientes,
                sessoes: e.sessoes,
                na_fila: e.na_fila,
                ram_total: e.ram_total,
                ram_livre: e.ram_livre,
                placas: e
                    .placas
                    .into_iter()
                    .map(|p| Placa {
                        indice: p.indice,
                        nome: p.nome,
                        vram_total: p.vram_total,
                        vram_livre: p.vram_livre,
                    })
                    .collect(),
            })
        })
    }

    fn modelos(&self, funcao: Option<Funcao>) -> Futuro<'_, Vec<ModeloInfo>> {
        Box::pin(self.listar_modelos(funcao))
    }

    fn consentimento(&self) -> Futuro<'_, ConsentimentoOnline> {
        Box::pin(self.ler_consentimento())
    }

    fn decidir_consentimento(
        &self,
        aceite: Option<AceitePessoa>,
    ) -> Futuro<'_, ConsentimentoOnline> {
        Box::pin(self.gravar_consentimento(aceite))
    }

    fn baixaveis(&self, funcao: Option<Funcao>) -> Futuro<'_, Baixaveis> {
        Box::pin(self.listar_baixaveis(funcao))
    }

    fn baixar(
        &self,
        funcao: Funcao,
        id: String,
        aceite: Option<AceitePessoa>,
        ctx: Contexto,
    ) -> Futuro<'_, ()> {
        Box::pin(self.baixar_modelo(funcao, id, aceite, ctx))
    }

    fn reservar(self: Arc<Self>, pedido: PedidoReserva) -> Futuro<'static, Reserva> {
        Box::pin(self.manter_reserva(pedido))
    }

    fn estimar<'a>(
        &'a self,
        modelo: Option<String>,
        pedido: &'a PedidoAsset,
    ) -> Futuro<'a, Estimativa> {
        Box::pin(self.estimar_asset(modelo, pedido))
    }

    fn custo_da_tarefa(&self, tarefa: String) -> Futuro<'_, Option<Custo>> {
        Box::pin(async move { self.custo_de(&tarefa).await })
    }

    fn gerar(
        &self,
        modelo: Option<String>,
        pedido: PedidoAsset,
        ctx: Contexto,
    ) -> Futuro<'_, ArquivoGerado> {
        Box::pin(self.gerar_asset(modelo, pedido, ctx))
    }

    fn transcrever(
        &self,
        modelo: Option<String>,
        pedido: PedidoTranscricao,
        ctx: Contexto,
    ) -> Futuro<'_, Transcricao> {
        Box::pin(self.transcrever_audio(modelo, pedido, ctx))
    }

    fn abrir(&self, abertura: Abertura, ctx: Contexto) -> Futuro<'_, Box<dyn SessaoTransporte>> {
        Box::pin(self.abrir_canal(abertura, ctx))
    }

    fn perguntar<'a>(
        &'a self,
        pedido: PedidoPergunta,
        ctx: Contexto,
        eventos: &'a (dyn Fn(EventoConversa) + Send + Sync),
    ) -> Futuro<'a, RespostaConversa> {
        Box::pin(async move {
            if ctx.cancelar.cancelado() {
                return Err(ErroMotor::Cancelado);
            }
            let modelo = pedido.modelo.clone();
            let mut cliente = self.cliente().await?;
            let protocolo = self.protocolo_atual();
            let req = proto::PedidoGerar {
                modelo: pedido.modelo.unwrap_or_default(),
                system: pedido.sistema,
                mensagens: pedido
                    .mensagens
                    .iter()
                    .map(|m| proto::Mensagem {
                        papel: papel(m.papel).into(),
                        partes: partes(m, protocolo),
                    })
                    .collect(),
                parametros: Some(parametros(&pedido.opcoes, pedido.esquema.as_ref())),
                prioridade: pedido.opcoes.prioridade,
                ferramentas: Vec::new(),
                ferramentas_internas: Some(proto::FerramentasInternas { nomes: Vec::new() }),
            };
            let trabalho = async {
                let mut fluxo = match cliente.gerar(req).await {
                    Ok(r) => r.into_inner(),
                    Err(s) => return Err(self.falhou(s).await),
                };
                let mut ac = Acumulo::default();
                loop {
                    use proto::evento_geracao::Tipo;
                    match fluxo.message().await {
                        Ok(Some(ev)) => match ev.tipo {
                            Some(Tipo::Delta(d)) => ac.delta(d, eventos),
                            Some(Tipo::PosicaoFila(p)) => {
                                eventos(EventoConversa::Fila(p.posicao));
                            }
                            Some(Tipo::Fim(f)) => {
                                let nome = modelo.clone().unwrap_or_default();
                                return Ok(ac.fim(f, nome));
                            }
                            Some(Tipo::Erro(e)) => return Err(ler_erro(e)),
                            Some(Tipo::ChamadaFerramenta(_) | Tipo::UsoFerramenta(_)) | None => {}
                        },
                        Ok(None) => {
                            return Err(ErroMotor::MotorIndisponivel(
                                "o motor encerrou o pedido sem resposta".into(),
                            ));
                        }
                        Err(s) => return Err(self.falhou(s).await),
                    }
                }
            };
            // Na pergunta avulsa, soltar o fluxo cancela a geração no motor.
            let mut r = tokio::select! {
                r = trabalho => r?,
                _ = ctx.cancelar.esperar() => return Err(ErroMotor::Cancelado),
            };
            if r.origem.modelo.is_empty()
                && let Ok(ms) = self.listar_modelos(Some(Funcao::Conversa)).await
                && let Some(m) = ms
                    .into_iter()
                    .find(|m| m.padrao_em.contains(&Funcao::Conversa))
            {
                r.origem.modelo = m.id;
            }
            Ok(r)
        })
    }

    fn carregar(&self, modelo: String, onde: Residencia, ctx: Contexto) -> Futuro<'_, ()> {
        Box::pin(async move {
            let req = proto::PedidoCarregar {
                modelo,
                dispositivo: String::new(),
                residencia: match onde {
                    Residencia::Padrao => proto::Residencia::Padrao,
                    Residencia::Disco => proto::Residencia::Disco,
                    Residencia::Ram => proto::Residencia::Ram,
                    Residencia::Vram => proto::Residencia::Vram,
                } as i32,
            };
            let mut cliente = self.cliente().await?;
            let trabalho = async {
                let mut fluxo = match cliente.carregar(req).await {
                    Ok(r) => r.into_inner(),
                    Err(s) => return Err(self.falhou(s).await),
                };
                loop {
                    match fluxo.message().await {
                        Ok(Some(p)) => {
                            if let Some(m) = p.modelo.filter(|m| !m.erro.is_empty()) {
                                return Err(ErroMotor::Motor {
                                    codigo: CodigoMotor::ModeloIndisponivel,
                                    mensagem: m.erro,
                                });
                            }
                            ctx.informar(Progresso {
                                etapa: p.etapa,
                                fracao: Some(p.progresso),
                                posicao_fila: None,
                                ..Default::default()
                            });
                        }
                        Ok(None) => return Ok(()),
                        Err(s) => return Err(self.falhou(s).await),
                    }
                }
            };
            tokio::select! {
                r = trabalho => r,
                _ = ctx.cancelar.esperar() => Err(ErroMotor::Cancelado),
            }
        })
    }

    fn descarregar(&self, modelo: String) -> Futuro<'_, ()> {
        Box::pin(async move {
            let mut c = self.cliente().await?;
            match c.descarregar(proto::PedidoDescarregar { modelo }).await {
                Ok(_) => Ok(()),
                Err(s) => Err(self.falhou(s).await),
            }
        })
    }
}

fn informar_carga(m: proto::EstadoModelo, ctx: &Contexto) {
    if let Some(m) = m
        .modelo
        .filter(|m| m.situacao() == proto::Situacao::Carregando)
    {
        ctx.informar(Progresso {
            etapa: format!("carregando {}", m.nome),
            fracao: Some(m.progresso),
            ..Default::default()
        });
    }
}

/// Sessão num `Canal` próprio.
struct SessaoGrpc {
    envio: mpsc::Sender<proto::DoCliente>,
    entrada: Streaming<proto::DoMotor>,
    id: String,
    modelo: String,
    prioridade: i32,
    protocolo: u32,
    sequencia: u64,
}

impl SessaoGrpc {
    async fn enviar(&self, c: Envio) -> Result<(), ErroMotor> {
        self.envio
            .send(proto::DoCliente { conteudo: Some(c) })
            .await
            .map_err(|_| ErroMotor::MotorIndisponivel("o canal do motor fechou".into()))
    }

    fn pedido(&mut self) -> String {
        self.sequencia += 1;
        format!("{}-p{}", self.id, self.sequencia)
    }

    /// Próxima mensagem do motor, com ping no silêncio. No cancelamento, cancela o pedido no motor
    /// e espera a confirmação por um tempo curto.
    async fn receber(
        &mut self,
        ctx: &Contexto,
        pedido: Option<&str>,
    ) -> Result<Recebido, ErroMotor> {
        let mut silencio = 0;
        loop {
            let r = tokio::select! {
                r = tokio::time::timeout(PING, self.entrada.message()) => r,
                _ = ctx.cancelar.esperar() => {
                    if let Some(p) = pedido {
                        self.cancelar(p).await;
                    }
                    return Err(ErroMotor::Cancelado);
                }
            };
            match r {
                Ok(Ok(Some(m))) => {
                    silencio = 0;
                    match m.conteudo {
                        Some(Recebido::Pong(_)) | None => {}
                        Some(c) => return Ok(c),
                    }
                }
                Ok(Ok(None)) => {
                    return Err(ErroMotor::MotorIndisponivel(
                        "o motor fechou o canal".into(),
                    ));
                }
                Ok(Err(s)) => return Err(traduzir(&s)),
                Err(_) if silencio >= PINGS_PERDIDOS => {
                    return Err(ErroMotor::MotorIndisponivel(
                        "o motor parou de responder".into(),
                    ));
                }
                Err(_) => {
                    silencio += 1;
                    self.enviar(Envio::Ping(proto::Ping { t: silencio.into() }))
                        .await?;
                }
            }
        }
    }

    async fn cancelar(&mut self, pedido: &str) {
        let c = proto::Cancelar {
            pedido_id: pedido.into(),
        };
        if self.enviar(Envio::Cancelar(c)).await.is_err() {
            return;
        }
        let espera = async {
            while let Ok(Some(m)) = self.entrada.message().await {
                match m.conteudo {
                    Some(Recebido::Fim(f)) if f.pedido_id == pedido => return,
                    Some(Recebido::Erro(e)) if e.pedido_id == pedido => return,
                    _ => {}
                }
            }
        };
        if tokio::time::timeout(PRAZO_CANCELAR, espera).await.is_err() {
            tracing::warn!("o motor não confirmou o cancelamento de {pedido}");
        }
    }

    async fn acrescentar(&mut self, m: &Mensagem, ctx: &Contexto) -> Result<(), ErroMotor> {
        let pedido = self.pedido();
        self.enviar(Envio::Adicionar(proto::Adicionar {
            pedido_id: pedido.clone(),
            sessao_id: self.id.clone(),
            papel: papel(m.papel).into(),
            partes: partes(m, self.protocolo),
            processar_agora: false,
        }))
        .await?;
        loop {
            match self.receber(ctx, None).await? {
                Recebido::Adicionado(a) if a.pedido_id == pedido => return Ok(()),
                Recebido::Erro(e) if e.pedido_id == pedido || e.pedido_id.is_empty() => {
                    return Err(ler_erro(e));
                }
                _ => {}
            }
        }
    }
}

impl SessaoTransporte for SessaoGrpc {
    fn modelo(&self) -> &str {
        &self.modelo
    }

    fn adicionar(&mut self, mensagens: Vec<Mensagem>, ctx: Contexto) -> Futuro<'_, ()> {
        Box::pin(async move {
            for m in &mensagens {
                self.acrescentar(m, &ctx).await?;
            }
            Ok(())
        })
    }

    fn gerar<'a>(
        &'a mut self,
        mut mensagens: Vec<Mensagem>,
        ctx: Contexto,
        eventos: &'a (dyn Fn(EventoConversa) + Send + Sync),
    ) -> Futuro<'a, RespostaConversa> {
        Box::pin(async move {
            // As partes do `Gerar` entram como fala do usuário; o resto vai antes, com o seu papel.
            let ultima = mensagens
                .pop_if(|m| m.papel == Papel::Usuario)
                .map(|m| partes(&m, self.protocolo))
                .unwrap_or_default();
            for m in &mensagens {
                self.acrescentar(m, &ctx).await?;
            }
            let pedido = self.pedido();
            self.enviar(Envio::Gerar(proto::Gerar {
                pedido_id: pedido.clone(),
                sessao_id: self.id.clone(),
                partes: ultima,
                prioridade: self.prioridade,
                ..Default::default()
            }))
            .await?;
            let mut ac = Acumulo::default();
            loop {
                match self.receber(&ctx, Some(&pedido)).await? {
                    Recebido::Delta(d) if d.pedido_id == pedido => ac.delta(d, eventos),
                    Recebido::EstadoModelo(m) => informar_carga(m, &ctx),
                    Recebido::PosicaoFila(p) if p.pedido_id == pedido => {
                        eventos(EventoConversa::Fila(p.posicao));
                    }
                    Recebido::ChamadaFerramenta(c) if c.pedido_id == pedido => {
                        ac.chamada(c, eventos);
                    }
                    Recebido::Fim(f) if f.pedido_id == pedido => {
                        for c in &f.chamadas {
                            ac.chamada(c.clone(), eventos);
                        }
                        return Ok(ac.fim(f, self.modelo.clone()));
                    }
                    Recebido::Erro(e) if e.pedido_id == pedido || e.pedido_id.is_empty() => {
                        return Err(ler_erro(e));
                    }
                    _ => {}
                }
            }
        })
    }

    fn fechar(&mut self) -> Futuro<'_, ()> {
        Box::pin(async move {
            self.enviar(Envio::FecharSessao(proto::FecharSessao {
                sessao_id: self.id.clone(),
            }))
            .await
        })
    }
}

/// Resposta em construção.
#[derive(Default)]
struct Acumulo {
    texto: String,
    pensamento: String,
    chamadas: Vec<ChamadaFerramenta>,
}

impl Acumulo {
    fn delta(&mut self, d: proto::Delta, eventos: &(dyn Fn(EventoConversa) + Send + Sync)) {
        if d.pensamento {
            self.pensamento.push_str(&d.texto);
            eventos(EventoConversa::Pensamento(d.texto));
        } else {
            self.texto.push_str(&d.texto);
            eventos(EventoConversa::Texto(d.texto));
        }
    }

    /// O motor manda cada chamada no fluxo e de novo no `Fim`: vale uma vez.
    fn chamada(
        &mut self,
        c: proto::ChamadaFerramenta,
        eventos: &(dyn Fn(EventoConversa) + Send + Sync),
    ) {
        if self.chamadas.iter().any(|x| x.id == c.chamada_id) {
            return;
        }
        let texto = c.argumentos_json.trim();
        let (argumentos, invalida) = match serde_json::from_str::<Value>(texto) {
            Ok(v @ Value::Object(_)) => (v, None),
            _ if texto.is_empty() => (Value::Object(Default::default()), None),
            _ => (Value::Null, Some(texto.to_string())),
        };
        let c = ChamadaFerramenta {
            id: c.chamada_id,
            nome: c.nome,
            argumentos,
            recuperada: false,
            invalida,
        };
        self.chamadas.push(c.clone());
        eventos(EventoConversa::Chamada(c));
    }

    fn fim(self, f: proto::Fim, modelo: String) -> RespostaConversa {
        let m = f.metricas.unwrap_or_default();
        // Modelos online chegaram na versão 3, com o provedor na resposta; vazio = este computador.
        let online = Some(!m.provedor.is_empty());
        let informado = m.online.as_ref().and_then(|o| o.custo_usd);
        let custo = match (online, informado) {
            (Some(false), _) => Custo::Dolares(0.0),
            (_, Some(v)) => Custo::Dolares(v),
            _ if m.custo_usd > 0.0 => Custo::Dolares(m.custo_usd),
            _ => Custo::Desconhecido,
        };
        let ou = |a: String, b: String| if a.is_empty() { b } else { a };
        RespostaConversa {
            texto: ou(f.texto, self.texto),
            pensamento: ou(f.pensamento, self.pensamento),
            motivo: match f.motivo.as_str() {
                "fim" | "" => Motivo::Fim,
                "limite" => Motivo::Limite,
                "cancelado" => Motivo::Cancelado,
                "parada" => Motivo::Parada,
                "ferramenta" => Motivo::Ferramenta,
                o => Motivo::Outro(o.into()),
            },
            chamadas: self.chamadas,
            uso: Uso {
                entrada: m.tokens_prompt,
                reusados: m.tokens_reusados,
                saida: m.tokens_gerados,
            },
            origem: Origem {
                modelo,
                provedor: (!m.provedor.is_empty()).then_some(m.provedor),
                online,
                dispositivo: (!m.dispositivo.is_empty()).then_some(m.dispositivo),
            },
            custo,
            ms: m.total_ms,
        }
    }
}

fn trava<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Erro do gRPC. O `motivo` do contrato vem antes do código: "modelo ausente" chega como
/// `UNAVAILABLE` e não quer dizer que o motor caiu.
fn traduzir(s: &Status) -> ErroMotor {
    let motivo = s.metadata().get("motivo").and_then(|m| m.to_str().ok());
    if let Some(codigo) = motivo.and_then(tarefas::codigo_do_motivo) {
        return ErroMotor::Motor {
            codigo,
            mensagem: s.message().into(),
        };
    }
    let motor = |codigo| ErroMotor::Motor {
        codigo,
        mensagem: s.message().into(),
    };
    match s.code() {
        Code::Unavailable | Code::Unknown => ErroMotor::MotorIndisponivel(format!(
            "a conexão com o motor-llm caiu ({})",
            s.message()
        )),
        Code::Cancelled => {
            ErroMotor::MotorIndisponivel(format!("o motor encerrou o pedido ({})", s.message()))
        }
        Code::InvalidArgument => motor(CodigoMotor::PedidoInvalido),
        Code::NotFound => motor(CodigoMotor::ModeloInexistente),
        Code::OutOfRange => motor(CodigoMotor::ContextoExcedido),
        Code::ResourceExhausted => motor(CodigoMotor::SemMemoria),
        Code::Aborted | Code::PermissionDenied => motor(CodigoMotor::ProvedorOnline),
        c => ErroMotor::Rpc(format!("{c:?}: {}", s.message())),
    }
}

fn papel(p: Papel) -> &'static str {
    match p {
        Papel::Usuario => "user",
        Papel::Assistente => "assistant",
        Papel::Ferramenta => "tool",
    }
}

fn partes(m: &Mensagem, protocolo: u32) -> Vec<proto::Parte> {
    use proto::parte::Tipo;
    m.partes
        .iter()
        .map(|p| proto::Parte {
            tipo: Some(match p {
                Parte::Texto(t) => Tipo::Texto(t.clone()),
                Parte::Imagem(i) => Tipo::Imagem(proto::Imagem {
                    orcamento_tokens: 0,
                    dados: Some(proto::imagem::Dados::Codificada(i.dados.as_ref().clone())),
                }),
                Parte::Chamada(c) if protocolo >= 8 && !c.recuperada => {
                    Tipo::ChamadaFerramenta(proto::ChamadaFerramenta {
                        chamada_id: c.id.clone(),
                        nome: c.nome.clone(),
                        argumentos_json: match &c.invalida {
                            Some(t) => t.clone(),
                            None => c.argumentos.to_string(),
                        },
                        ..Default::default()
                    })
                }
                // Antes da versão 8 o histórico não tinha chamada: vai no formato de texto.
                Parte::Chamada(c) => Tipo::Texto(format!(
                    "<tool_call>{}</tool_call>",
                    serde_json::json!({ "name": c.nome, "arguments": c.argumentos })
                )),
                // O motor não conhece o id de uma chamada recuperada do texto.
                Parte::Resultado(r) if r.recuperada => {
                    Tipo::Texto(format!("Resultado de {}:\n{}", r.nome, r.conteudo))
                }
                Parte::Resultado(r) => Tipo::ResultadoFerramenta(proto::ResultadoFerramenta {
                    chamada_id: r.chamada_id.clone(),
                    nome: r.nome.clone(),
                    conteudo: r.conteudo.clone(),
                }),
            }),
        })
        .collect()
}

fn ferramenta(f: &Ferramenta) -> proto::Ferramenta {
    proto::Ferramenta {
        nome: f.nome.clone(),
        descricao: f.descricao.clone(),
        parametros_json: f.esquema.to_string(),
    }
}

fn parametros(o: &OpcoesConversa, esquema: Option<&Value>) -> proto::Parametros {
    proto::Parametros {
        max_tokens: Some(o.max_tokens),
        temperatura: o.temperatura,
        top_k: o.top_k,
        top_p: o.top_p,
        semente: o.semente,
        pensar: o.pensar,
        parar_em: o.parar_em.clone(),
        detalhe: Some(proto::Detalhe::Nenhum as i32),
        esquema_json: esquema.map(Value::to_string).unwrap_or_default(),
        candidatos: None,
    }
}

fn ler_erro(e: proto::Erro) -> ErroMotor {
    use proto::CodigoErro as C;
    let codigo = match e.codigo() {
        C::Cancelado => return ErroMotor::Cancelado,
        C::Desconhecido => CodigoMotor::Desconhecido,
        C::PedidoInvalido => CodigoMotor::PedidoInvalido,
        C::ModeloInexistente => CodigoMotor::ModeloInexistente,
        C::ModeloIndisponivel => CodigoMotor::ModeloIndisponivel,
        C::SemSuporteAMidia => CodigoMotor::SemSuporteAMidia,
        C::SemMemoria => CodigoMotor::SemMemoria,
        C::ContextoExcedido => CodigoMotor::ContextoExcedido,
        C::SessaoInexistente => CodigoMotor::SessaoInexistente,
        C::EsquemaInvalido => CodigoMotor::EsquemaInvalido,
        C::MidiaInvalida => CodigoMotor::MidiaInvalida,
        C::Interno => CodigoMotor::Interno,
        C::ConsentimentoOnline => CodigoMotor::ConsentimentoOnline,
        C::ProvedorOnline => CodigoMotor::ProvedorOnline,
    };
    ErroMotor::Motor {
        codigo,
        mensagem: e.mensagem,
    }
}

fn ler_modelo(m: proto::Modelo) -> ModeloInfo {
    use proto::Situacao as S;
    let situacao = match m.situacao() {
        S::Desconhecida => Situacao::Desconhecida,
        S::Ausente => Situacao::Ausente,
        S::NoDisco => Situacao::NoDisco,
        S::Carregando => Situacao::Carregando,
        S::NaRam => Situacao::NaRam,
        S::NaVram => Situacao::NaVram,
        S::Erro => Situacao::Erro,
        S::Online => Situacao::Online,
    };
    let c = m.capacidades.unwrap_or_default();
    // `Modelos` só lista modelos de conversa.
    let funcoes = BTreeSet::from([Funcao::Conversa]);
    ModeloInfo {
        id: m.nome.clone(),
        nome: m.nome,
        padrao_em: if m.padrao {
            funcoes.clone()
        } else {
            BTreeSet::new()
        },
        funcoes,
        situacao,
        progresso: m.progresso,
        dispositivo: m.dispositivo,
        capacidades: Capacidades {
            imagem: c.imagem,
            audio: c.audio,
            video: c.video,
            pensamento: c.pensamento,
            ferramentas: c.ferramentas,
            json: c.json,
        },
        contexto_max: m.contexto_max,
        bytes_ram: m.bytes_ram,
        bytes_vram: m.bytes_vram,
        bytes_disco: m.bytes_disco,
        cabe: Default::default(),
        online: Some(m.online),
        provedor: (!m.provedor.is_empty()).then_some(m.provedor),
        preco: match (m.usd_milhao_entrada, m.usd_milhao_saida) {
            (Some(entrada_por_milhao), Some(saida_por_milhao)) => Some(Preco {
                entrada_por_milhao,
                saida_por_milhao,
                por_geracao: 0.0,
            }),
            _ => None,
        },
        licenca: None,
        erro: (!m.erro.is_empty()).then_some(m.erro),
    }
}
