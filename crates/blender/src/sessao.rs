//! Sessão com um Blender: processo, ligação, pedidos, prazos, queda e log.

use crate::instalacao::{Instalacao, localizar, localizar_addon};
use crate::protocolo::{
    DaEngine, DoAddon, LINHA_MAX, LINHA_OLA_MAX, PROTOCOLO, ler_linha, segredo_igual,
    sortear_segredo,
};
use crate::{ErroBlender, OP_PYTHON};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

const LOG_LINHAS: usize = 500;
const LOG_ARQUIVO_MAX: u64 = 4 * 1024 * 1024;
const EVENTOS_MAX: usize = 256;
const TAREFAS_PRONTAS_MAX: usize = 64;
const APERTOS_SIMULTANEOS: usize = 8;
const VALIDADE_CONVITE: Duration = Duration::from_secs(600);
const TOLERANCIA_CANCELAR: Duration = Duration::from_secs(5);
const JANELA_QUEDAS: Duration = Duration::from_secs(300);
const QUEDAS_MAX: usize = 3;

/// Como o Blender aparece.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Modo {
    /// Sem janela (`--background`); fecha junto com a engine.
    Oculto,
    /// Com janela; continua aberto depois da engine.
    Visivel,
}

/// Opções da sessão.
#[derive(Clone, Debug)]
pub struct Opcoes {
    /// Pasta do projeto: o add-on só lê e grava dentro dela.
    pub raiz: PathBuf,
    /// `blender.exe` ou a pasta dele. `None` = procurar.
    pub executavel: Option<PathBuf>,
    /// Pasta do add-on. `None` = procurar.
    pub addon: Option<PathBuf>,
    /// Libera a operação [`OP_PYTHON`].
    pub permitir_python: bool,
    /// Prazo para abrir.
    pub prazo_abertura: Duration,
    /// Prazo padrão de cada operação.
    pub prazo_operacao: Duration,
}

impl Opcoes {
    /// Padrão para um projeto.
    pub fn do_projeto(raiz: impl Into<PathBuf>) -> Self {
        Self {
            raiz: raiz.into(),
            executavel: None,
            addon: None,
            permitir_python: false,
            prazo_abertura: Duration::from_secs(90),
            prazo_operacao: Duration::from_secs(300),
        }
    }
}

/// Aviso vindo da sessão.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "evento", rename_all = "lowercase")]
pub enum Evento {
    /// Ligou.
    Conectou {
        /// Versão do Blender.
        versao: String,
    },
    /// Desligou ou caiu.
    Desligou {
        /// Motivo.
        motivo: String,
    },
    /// O objeto do jogo aberto no Blender foi salvo de volta no projeto.
    Atualizado {
        /// Arquivo do projeto, relativo, com `/`.
        arquivo: String,
    },
    /// Outro aviso do add-on.
    Outro {
        /// Nome.
        nome: String,
        /// Dados.
        dados: Value,
    },
}

/// Andamento de uma tarefa.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EstadoTarefa {
    /// Número.
    pub id: u64,
    /// Operação.
    pub op: String,
    /// 0..1.
    pub fracao: f32,
    /// Etapa atual.
    pub texto: String,
    /// Terminou (bem ou mal).
    pub pronta: bool,
    /// Foi pedido o cancelamento.
    pub cancelando: bool,
    /// Tempo desde o início, s.
    pub segundos: f32,
    /// Erro, se terminou mal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub erro: Option<String>,
}

/// Retrato da sessão.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Estado {
    /// Instalação achada.
    pub instalacao: Option<Instalacao>,
    /// Por que não dá para usar, se não der.
    pub problema: Option<String>,
    /// Há um Blender ligado.
    pub conectado: bool,
    /// Modo do Blender ligado.
    pub modo: Option<Modo>,
    /// Versão informada pelo Blender ligado.
    pub versao: String,
    /// Porta local.
    pub porta: u16,
    /// Python livre liberado.
    pub python: bool,
    /// Quedas nos últimos minutos.
    pub quedas: usize,
    /// Tarefas em curso e as terminadas ainda não colhidas.
    pub tarefas: Vec<EstadoTarefa>,
}

struct Convite {
    codigo: String,
    vence: Instant,
    modo: Modo,
}

struct Conexao {
    escrita: Arc<Mutex<TcpStream>>,
    chave: String,
    modo: Modo,
    versao: String,
    numero: u64,
}

struct Tarefa {
    op: String,
    inicio: Instant,
    fim: Option<Instant>,
    fracao: f32,
    texto: String,
    cancelando: bool,
    /// Ninguém mais espera: o resultado é descartado.
    abandonada: bool,
    resultado: Option<Result<Value, ErroBlender>>,
}

struct Dados {
    python: bool,
    convite: Option<Convite>,
    conexao: Option<Conexao>,
    processo: Option<(Child, Modo)>,
    tarefas: BTreeMap<u64, Tarefa>,
    proxima: u64,
    conexoes: u64,
    eventos: VecDeque<Evento>,
    log: VecDeque<String>,
    quedas: Vec<Instant>,
}

struct Interno {
    opcoes: Opcoes,
    porta: u16,
    dados: Mutex<Dados>,
    mudou: Condvar,
    abrindo: Mutex<()>,
    apertos: AtomicUsize,
}

/// Sessão com um Blender. Pode ser usada por várias threads; as operações entram em fila no
/// Blender e cada uma tem prazo e cancelamento próprios.
pub struct Blender {
    interno: Arc<Interno>,
}

impl std::fmt::Debug for Blender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Blender")
            .field("raiz", &self.interno.opcoes.raiz)
            .field("porta", &self.interno.porta)
            .finish_non_exhaustive()
    }
}

impl Interno {
    fn dados(&self) -> MutexGuard<'_, Dados> {
        self.dados.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn esperar<'a>(&self, d: MutexGuard<'a, Dados>, t: Duration) -> MutexGuard<'a, Dados> {
        self.mudou
            .wait_timeout(d, t)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    fn arquivo_log(&self) -> PathBuf {
        self.opcoes.raiz.join(".evengia/blender/blender.log")
    }

    fn registrar(&self, linha: &str) {
        let mut d = self.dados();
        if d.log.len() >= LOG_LINHAS {
            d.log.pop_front();
        }
        d.log.push_back(linha.to_string());
    }

    /// Envia para a ligação atual. Falha de escrita derruba a ligação.
    fn enviar(
        &self,
        montar: impl Fn(&str) -> Result<Vec<u8>, ErroBlender>,
    ) -> Result<(), ErroBlender> {
        let (escrita, linha, numero) = {
            let d = self.dados();
            let c = d.conexao.as_ref().ok_or(ErroBlender::Desconectado)?;
            (c.escrita.clone(), montar(&c.chave)?, c.numero)
        };
        let r = escrita
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write_all(&linha);
        r.map_err(|e| {
            self.desligou(numero, &e.to_string());
            ErroBlender::Caiu(e.to_string())
        })
    }

    /// A ligação `numero` acabou: falha o que estava em curso.
    fn desligou(&self, numero: u64, motivo: &str) {
        let mut d = self.dados();
        if d.conexao.as_ref().is_none_or(|c| c.numero != numero) {
            return;
        }
        let c = d.conexao.take();
        if let Some(c) = &c
            && let Ok(s) = c.escrita.try_lock()
        {
            let _ = s.shutdown(Shutdown::Both);
        }
        let agora = Instant::now();
        let mut em_curso = false;
        for t in d.tarefas.values_mut().filter(|t| t.resultado.is_none()) {
            em_curso = true;
            t.fim = Some(agora);
            t.resultado = Some(Err(ErroBlender::Caiu(motivo.to_string())));
        }
        let oculto = c.is_some_and(|c| c.modo == Modo::Oculto);
        if em_curso || oculto {
            d.quedas.push(agora);
        }
        // o oculto sem ligação não serve mais; o visível é do usuário
        if let Some((mut p, modo)) = d.processo.take()
            && modo == Modo::Oculto
        {
            let _ = p.kill();
            let _ = p.wait();
        }
        empurrar(
            &mut d.eventos,
            Evento::Desligou {
                motivo: motivo.to_string(),
            },
        );
        tracing::warn!("Blender desligado: {motivo}");
        drop(d);
        self.mudou.notify_all();
    }

    fn atender(self: &Arc<Self>, s: TcpStream) {
        if let Err(e) = self.conversar(s) {
            tracing::warn!("ligação do Blender recusada: {e}");
        }
    }

    fn conversar(self: &Arc<Self>, s: TcpStream) -> Result<(), ErroBlender> {
        let es = |e: std::io::Error| ErroBlender::es("ligação", e);
        s.set_nonblocking(false).map_err(es)?;
        s.set_nodelay(true).map_err(es)?;
        s.set_read_timeout(Some(Duration::from_secs(5)))
            .map_err(es)?;
        s.set_write_timeout(Some(Duration::from_secs(10)))
            .map_err(es)?;
        let mut escrita = s.try_clone().map_err(es)?;
        let mut leitor = BufReader::new(s);

        let linha = ler_linha(&mut leitor, LINHA_OLA_MAX)?
            .ok_or_else(|| ErroBlender::Protocolo("fechou antes de se apresentar".into()))?;
        let recusar = |w: &mut TcpStream, motivo: &str| {
            if let Ok(l) = (DaEngine::Recusado { motivo }).linha() {
                let _ = w.write_all(&l);
            }
            ErroBlender::Protocolo(motivo.to_string())
        };
        let Ok(DoAddon::Ola {
            protocolo,
            convite,
            versao,
        }) = serde_json::from_slice(&linha)
        else {
            return Err(recusar(&mut escrita, "apresentação inválida"));
        };
        if protocolo != PROTOCOLO {
            return Err(recusar(&mut escrita, "versão de protocolo diferente"));
        }
        let chave = sortear_segredo()?;
        let numero = {
            let mut d = self.dados();
            let vale = d
                .convite
                .as_ref()
                .is_some_and(|c| c.vence > Instant::now() && segredo_igual(&c.codigo, &convite));
            if !vale {
                drop(d);
                std::thread::sleep(Duration::from_millis(200));
                return Err(recusar(&mut escrita, "convite inválido ou vencido"));
            }
            if d.conexao.is_some() {
                drop(d);
                return Err(recusar(&mut escrita, "já há um Blender ligado"));
            }
            let modo = d.convite.take().map_or(Modo::Visivel, |c| c.modo);
            // o "aceito" sai antes de a ligação ficar visível, para ser sempre o primeiro recado
            let aceito = DaEngine::Aceito {
                protocolo: PROTOCOLO,
                chave: &chave,
                raiz: self.opcoes.raiz.display().to_string(),
                python: d.python,
            }
            .linha()?;
            escrita.write_all(&aceito).map_err(es)?;
            d.conexoes += 1;
            let numero = d.conexoes;
            d.conexao = Some(Conexao {
                escrita: Arc::new(Mutex::new(escrita)),
                chave: chave.clone(),
                modo,
                versao: versao.clone(),
                numero,
            });
            empurrar(&mut d.eventos, Evento::Conectou { versao });
            numero
        };
        self.mudou.notify_all();
        let _ = leitor.get_ref().set_read_timeout(None);
        let motivo = loop {
            match ler_linha(&mut leitor, LINHA_MAX) {
                Ok(Some(l)) => {
                    if let Err(e) = self.receber(&l, &chave) {
                        break e.to_string();
                    }
                }
                Ok(None) => break "o Blender fechou a ligação".to_string(),
                Err(e) => break e.to_string(),
            }
        };
        self.desligou(numero, &motivo);
        Ok(())
    }

    fn receber(&self, linha: &[u8], esperada: &str) -> Result<(), ErroBlender> {
        let m: DoAddon =
            serde_json::from_slice(linha).map_err(|e| ErroBlender::Protocolo(e.to_string()))?;
        let conferir = |chave: &str| {
            segredo_igual(chave, esperada)
                .then_some(())
                .ok_or_else(|| ErroBlender::Protocolo("chave de sessão errada".into()))
        };
        match m {
            DoAddon::Ola { .. } => {
                return Err(ErroBlender::Protocolo("apresentação repetida".into()));
            }
            DoAddon::Progresso {
                chave,
                id,
                fracao,
                texto,
            } => {
                conferir(&chave)?;
                if let Some(t) = self.dados().tarefas.get_mut(&id) {
                    t.fracao = if fracao.is_finite() {
                        fracao.clamp(0.0, 1.0)
                    } else {
                        t.fracao
                    };
                    t.texto = texto;
                }
            }
            DoAddon::Resposta {
                chave,
                id,
                ok,
                resultado,
                erro,
            } => {
                conferir(&chave)?;
                let mut d = self.dados();
                if let Some(t) = d.tarefas.get_mut(&id)
                    && t.resultado.is_none()
                {
                    t.fim = Some(Instant::now());
                    t.resultado = Some(if ok {
                        t.fracao = 1.0;
                        Ok(resultado)
                    } else {
                        let e = erro.unwrap_or_default();
                        Err(match e.codigo.as_str() {
                            "cancelada" => ErroBlender::Cancelada,
                            "permissao" => ErroBlender::SemPermissao,
                            _ => ErroBlender::Operacao {
                                codigo: e.codigo,
                                mensagem: e.mensagem,
                            },
                        })
                    });
                    if t.abandonada {
                        d.tarefas.remove(&id);
                    }
                }
                podar(&mut d.tarefas);
            }
            DoAddon::Evento {
                chave,
                evento,
                dados,
            } => {
                conferir(&chave)?;
                let e = match (
                    evento.as_str(),
                    dados.get("arquivo").and_then(Value::as_str),
                ) {
                    ("atualizado", Some(a)) => Evento::Atualizado {
                        arquivo: a.to_string(),
                    },
                    _ => Evento::Outro {
                        nome: evento,
                        dados,
                    },
                };
                empurrar(&mut self.dados().eventos, e);
            }
        }
        self.mudou.notify_all();
        Ok(())
    }
}

fn empurrar(fila: &mut VecDeque<Evento>, e: Evento) {
    if fila.len() >= EVENTOS_MAX {
        fila.pop_front();
    }
    fila.push_back(e);
}

/// Resultado que ninguém colheu não pode crescer para sempre.
fn podar(tarefas: &mut BTreeMap<u64, Tarefa>) {
    while tarefas.values().filter(|t| t.resultado.is_some()).count() > TAREFAS_PRONTAS_MAX {
        let velha = tarefas
            .iter()
            .find(|(_, t)| t.resultado.is_some())
            .map(|(id, _)| *id);
        match velha {
            Some(id) => tarefas.remove(&id),
            None => break,
        };
    }
}

fn escutar(ouvinte: &TcpListener, fraco: &Weak<Interno>) {
    loop {
        let Some(i) = fraco.upgrade() else {
            return;
        };
        match ouvinte.accept() {
            Ok((s, _)) => {
                if i.apertos.fetch_add(1, Ordering::SeqCst) >= APERTOS_SIMULTANEOS {
                    i.apertos.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let copia = i.clone();
                let r = std::thread::Builder::new()
                    .name("blender-ligacao".into())
                    .spawn(move || {
                        copia.atender(s);
                        copia.apertos.fetch_sub(1, Ordering::SeqCst);
                    });
                if r.is_err() {
                    i.apertos.fetch_sub(1, Ordering::SeqCst);
                }
            }
            Err(_) => {
                drop(i);
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn copiar_saida(
    saida: impl Read + Send + 'static,
    i: Weak<Interno>,
    arquivo: Option<Arc<Mutex<std::fs::File>>>,
) {
    let _ = std::thread::Builder::new()
        .name("blender-log".into())
        .spawn(move || {
            let mut r = BufReader::new(saida);
            let mut bruto = Vec::new();
            loop {
                bruto.clear();
                match r.by_ref().take(16 * 1024).read_until(b'\n', &mut bruto) {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
                let texto = String::from_utf8_lossy(&bruto);
                let texto = texto.trim_end();
                if let Some(a) = &arquivo {
                    let _ = writeln!(a.lock().unwrap_or_else(PoisonError::into_inner), "{texto}");
                }
                if let Some(i) = i.upgrade() {
                    i.registrar(texto);
                }
            }
        });
}

impl Blender {
    /// Cria a sessão e escuta numa porta livre de 127.0.0.1. Não abre o Blender.
    pub fn novo(mut opcoes: Opcoes) -> Result<Self, ErroBlender> {
        opcoes.raiz = std::path::absolute(&opcoes.raiz)
            .map_err(|e| ErroBlender::es("pasta do projeto", e))?;
        let ouvinte = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .map_err(|e| ErroBlender::es("abrir porta local", e))?;
        ouvinte
            .set_nonblocking(true)
            .map_err(|e| ErroBlender::es("porta local", e))?;
        let porta = ouvinte
            .local_addr()
            .map_err(|e| ErroBlender::es("porta local", e))?
            .port();
        let interno = Arc::new(Interno {
            dados: Mutex::new(Dados {
                python: opcoes.permitir_python,
                convite: None,
                conexao: None,
                processo: None,
                tarefas: BTreeMap::new(),
                proxima: 1,
                conexoes: 0,
                eventos: VecDeque::new(),
                log: VecDeque::new(),
                quedas: Vec::new(),
            }),
            opcoes,
            porta,
            mudou: Condvar::new(),
            abrindo: Mutex::new(()),
            apertos: AtomicUsize::new(0),
        });
        let fraco = Arc::downgrade(&interno);
        std::thread::Builder::new()
            .name("blender-escuta".into())
            .spawn(move || escutar(&ouvinte, &fraco))
            .map_err(|e| ErroBlender::es("thread de escuta", e))?;
        Ok(Self { interno })
    }

    /// Pasta do projeto.
    pub fn raiz(&self) -> &Path {
        &self.interno.opcoes.raiz
    }

    fn novo_convite(&self, modo: Modo) -> Result<String, ErroBlender> {
        let codigo = sortear_segredo()?;
        let texto = format!("127.0.0.1:{}:{codigo}", self.interno.porta);
        self.interno.dados().convite = Some(Convite {
            codigo,
            vence: Instant::now() + VALIDADE_CONVITE,
            modo,
        });
        Ok(texto)
    }

    /// Convite para ligar um Blender que o usuário já tem aberto: ele cola o texto no painel
    /// Evengia. Vale uma vez, por dez minutos; pedir outro invalida o anterior.
    pub fn convite(&self) -> Result<String, ErroBlender> {
        if self.conectado() {
            return Err(ErroBlender::JaConectado);
        }
        self.novo_convite(Modo::Visivel)
    }

    /// Há um Blender ligado.
    pub fn conectado(&self) -> bool {
        self.interno.dados().conexao.is_some()
    }

    /// Abre o Blender e espera ligar. Um visível já ligado serve para os dois modos; pedir visível
    /// com um oculto ligado fecha o oculto (o que não foi exportado se perde).
    pub fn abrir(&self, modo: Modo) -> Result<(), ErroBlender> {
        let i = &self.interno;
        let _vez = i.abrindo.lock().unwrap_or_else(PoisonError::into_inner);
        let atual = i.dados().conexao.as_ref().map(|c| c.modo);
        match (atual, modo) {
            (Some(Modo::Visivel), _) | (Some(Modo::Oculto), Modo::Oculto) => return Ok(()),
            (Some(Modo::Oculto), Modo::Visivel) => self.fechar(),
            (None, _) => {}
        }
        {
            let mut d = i.dados();
            d.quedas.retain(|q| q.elapsed() < JANELA_QUEDAS);
            if d.quedas.len() >= QUEDAS_MAX {
                return Err(ErroBlender::QuedasDemais(d.quedas.len()));
            }
        }
        let instalacao = localizar(i.opcoes.executavel.as_deref())?;
        let addon = localizar_addon(i.opcoes.addon.as_deref())?;
        let convite = self.novo_convite(modo)?;

        let mut c = Command::new(&instalacao.executavel);
        if modo == Modo::Oculto {
            // configuração de fábrica: o resultado não depende das preferências do usuário
            c.args(["--background", "--factory-startup"]);
        }
        c.arg("--disable-autoexec")
            .arg("--python")
            .arg(addon.join("iniciar.py"))
            // o convite vai pelo ambiente: a linha de comando é visível a outros processos
            .env("EVENGIA_BLENDER_CONVITE", &convite)
            .stdin(Stdio::null());
        let arquivo = self.abrir_log();
        match (modo, &arquivo) {
            // o visível sobrevive à engine: um cano quebrado faria os `print` dele falharem
            (Modo::Visivel, a) => {
                let saida = || {
                    a.as_ref()
                        .and_then(|f| {
                            let f = f.lock().unwrap_or_else(PoisonError::into_inner);
                            f.try_clone().ok()
                        })
                        .map_or_else(Stdio::null, Stdio::from)
                };
                c.stdout(saida()).stderr(saida());
            }
            (Modo::Oculto, _) => {
                c.stdout(Stdio::piped()).stderr(Stdio::piped());
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        let mut filho = c.spawn().map_err(|e| {
            ErroBlender::NaoAbriu(format!("{}: {e}", instalacao.executavel.display()))
        })?;
        tracing::info!("abrindo o Blender {} ({modo:?})", instalacao.versao_texto());
        if let Some(s) = filho.stdout.take() {
            copiar_saida(s, Arc::downgrade(i), arquivo.clone());
        }
        if let Some(s) = filho.stderr.take() {
            copiar_saida(s, Arc::downgrade(i), arquivo);
        }

        let limite = Instant::now() + i.opcoes.prazo_abertura;
        let mut d = i.dados();
        d.processo = Some((filho, modo));
        loop {
            if d.conexao.is_some() {
                return Ok(());
            }
            let saiu = match &mut d.processo {
                Some((p, _)) => p.try_wait().ok().flatten().map(|s| s.to_string()),
                None => Some("processo encerrado".into()),
            };
            let motivo = match saiu {
                Some(s) => format!("o programa saiu ({s})"),
                None if Instant::now() >= limite => {
                    format!("não ligou em {} s", i.opcoes.prazo_abertura.as_secs())
                }
                None => {
                    d = i.esperar(d, Duration::from_millis(200));
                    continue;
                }
            };
            d.convite = None;
            if let Some((mut p, _)) = d.processo.take() {
                let _ = p.kill();
                let _ = p.wait();
            }
            d.quedas.push(Instant::now());
            let fim: Vec<String> = d.log.iter().rev().take(8).rev().cloned().collect();
            return Err(ErroBlender::NaoAbriu(format!(
                "{motivo}. Fim do log: {}",
                fim.join(" | ")
            )));
        }
    }

    fn abrir_log(&self) -> Option<Arc<Mutex<std::fs::File>>> {
        let p = self.interno.arquivo_log();
        std::fs::create_dir_all(p.parent()?).ok()?;
        let grande = std::fs::metadata(&p).is_ok_and(|m| m.len() > LOG_ARQUIVO_MAX);
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(!grande)
            .truncate(grande)
            .open(&p)
            .ok()
            .map(|f| Arc::new(Mutex::new(f)))
    }

    /// Começa uma operação e devolve o número da tarefa. Sem Blender ligado, abre um oculto antes
    /// (é também o reinício após queda).
    pub fn iniciar(&self, op: &str, args: Value) -> Result<u64, ErroBlender> {
        let i = &self.interno;
        if op == OP_PYTHON && !i.dados().python {
            return Err(ErroBlender::SemPermissao);
        }
        if !self.conectado() {
            self.abrir(Modo::Oculto)?;
        }
        let id = {
            let mut d = i.dados();
            let id = d.proxima;
            d.proxima += 1;
            d.tarefas.insert(
                id,
                Tarefa {
                    op: op.to_string(),
                    inicio: Instant::now(),
                    fim: None,
                    fracao: 0.0,
                    texto: String::new(),
                    cancelando: false,
                    abandonada: false,
                    resultado: None,
                },
            );
            id
        };
        i.enviar(|chave| {
            DaEngine::Pedido {
                chave,
                id,
                op,
                args: &args,
            }
            .linha()
        })
        .inspect_err(|_| {
            i.dados().tarefas.remove(&id);
        })?;
        Ok(id)
    }

    /// Espera a tarefa e colhe o resultado. Passado o prazo: pede o cancelamento, tolera alguns
    /// segundos e, no modo oculto, encerra o processo travado.
    pub fn aguardar(&self, id: u64, prazo: Duration) -> Result<Value, ErroBlender> {
        self.aguardar_com(id, prazo, |_| true)
    }

    /// Como [`Blender::aguardar`], chamando `progresso` a cada mudança; devolver `false` cancela.
    pub fn aguardar_com(
        &self,
        id: u64,
        prazo: Duration,
        mut progresso: impl FnMut(&EstadoTarefa) -> bool,
    ) -> Result<Value, ErroBlender> {
        let i = &self.interno;
        let limite = Instant::now() + prazo;
        let mut desistir: Option<(Instant, ErroBlender)> = None;
        let mut visto: Option<(f32, String)> = None;
        loop {
            let (retrato, op) = {
                let mut d = i.dados();
                let Some(t) = d.tarefas.get(&id) else {
                    return Err(ErroBlender::TarefaInexistente(id));
                };
                if t.resultado.is_some() {
                    let r = d.tarefas.remove(&id).and_then(|t| t.resultado);
                    return match (r, desistir) {
                        // terminou enquanto se cancelava por prazo: vale o motivo do prazo
                        (Some(Err(ErroBlender::Cancelada)), Some((_, motivo))) => Err(motivo),
                        (Some(r), _) => r,
                        (None, _) => Err(ErroBlender::TarefaInexistente(id)),
                    };
                }
                let novo = (t.fracao, t.texto.clone());
                let r = (visto.as_ref() != Some(&novo)).then(|| retratar(id, t));
                visto = Some(novo);
                (r, t.op.clone())
            };
            let seguir = retrato.as_ref().is_none_or(&mut progresso);
            let agora = Instant::now();
            if desistir.is_none() {
                let motivo = if !seguir {
                    Some(ErroBlender::Cancelada)
                } else if agora >= limite {
                    Some(ErroBlender::Prazo {
                        op,
                        segundos: prazo.as_secs(),
                    })
                } else {
                    None
                };
                if let Some(m) = motivo {
                    let _ = self.cancelar(id);
                    desistir = Some((agora + TOLERANCIA_CANCELAR, m));
                }
            }
            if let Some((ate, motivo)) = &desistir
                && agora >= *ate
            {
                let motivo = motivo.clone();
                self.largar(id);
                return Err(motivo);
            }
            let d = i.dados();
            let pronta = d.tarefas.get(&id).is_none_or(|t| t.resultado.is_some());
            if !pronta {
                drop(i.esperar(d, Duration::from_millis(200)));
            }
        }
    }

    /// Desiste de uma tarefa que não respondeu ao cancelamento.
    fn largar(&self, id: u64) {
        let mut d = self.interno.dados();
        if let Some(t) = d.tarefas.get_mut(&id) {
            t.abandonada = true;
        }
        let travado = d
            .conexao
            .as_ref()
            .filter(|c| c.modo == Modo::Oculto)
            .map(|c| c.numero);
        drop(d);
        if let Some(n) = travado {
            self.interno
                .desligou(n, "operação travada, processo encerrado");
            self.interno.dados().tarefas.remove(&id);
        }
    }

    /// Executa e espera, com o prazo padrão da sessão.
    pub fn executar(&self, op: &str, args: Value) -> Result<Value, ErroBlender> {
        self.executar_em(op, args, self.interno.opcoes.prazo_operacao)
    }

    /// Executa e espera, com prazo próprio.
    pub fn executar_em(
        &self,
        op: &str,
        args: Value,
        prazo: Duration,
    ) -> Result<Value, ErroBlender> {
        let id = self.iniciar(op, args)?;
        self.aguardar(id, prazo)
    }

    /// Pede o cancelamento. O add-on para no próximo ponto seguro.
    pub fn cancelar(&self, id: u64) -> Result<(), ErroBlender> {
        {
            let mut d = self.interno.dados();
            let t = d
                .tarefas
                .get_mut(&id)
                .ok_or(ErroBlender::TarefaInexistente(id))?;
            if t.resultado.is_some() || t.cancelando {
                return Ok(());
            }
            t.cancelando = true;
        }
        self.interno
            .enviar(|chave| DaEngine::Cancelar { chave, id }.linha())
    }

    /// Andamento de uma tarefa.
    pub fn tarefa(&self, id: u64) -> Option<EstadoTarefa> {
        let d = self.interno.dados();
        d.tarefas.get(&id).map(|t| retratar(id, t))
    }

    /// Colhe o resultado se já terminou, sem esperar.
    pub fn colher(&self, id: u64) -> Option<Result<Value, ErroBlender>> {
        let mut d = self.interno.dados();
        d.tarefas.get(&id)?.resultado.as_ref()?;
        d.tarefas.remove(&id)?.resultado
    }

    /// Libera ou bloqueia o Python livre. A decisão é do usuário (modo autônomo ou confirmação).
    pub fn permitir_python(&self, sim: bool) {
        self.interno.dados().python = sim;
        // sem ligação, o valor segue no próximo aperto de mão
        let _ = self
            .interno
            .enviar(|chave| DaEngine::Permissoes { chave, python: sim }.linha());
    }

    /// Retrato da sessão. Procura a instalação, mas não abre nada.
    pub fn estado(&self) -> Estado {
        let i = &self.interno;
        let achado = localizar(i.opcoes.executavel.as_deref())
            .and_then(|x| localizar_addon(i.opcoes.addon.as_deref()).map(|_| x));
        let (instalacao, problema) = match achado {
            Ok(x) => (Some(x), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let d = i.dados();
        Estado {
            instalacao,
            problema,
            conectado: d.conexao.is_some(),
            modo: d.conexao.as_ref().map(|c| c.modo),
            versao: d
                .conexao
                .as_ref()
                .map(|c| c.versao.clone())
                .unwrap_or_default(),
            porta: i.porta,
            python: d.python,
            quedas: d
                .quedas
                .iter()
                .filter(|q| q.elapsed() < JANELA_QUEDAS)
                .count(),
            tarefas: d.tarefas.iter().map(|(id, t)| retratar(*id, t)).collect(),
        }
    }

    /// Retira os avisos acumulados.
    pub fn eventos(&self) -> Vec<Evento> {
        self.interno.dados().eventos.drain(..).collect()
    }

    /// Últimas linhas da saída do Blender. O log inteiro fica em `.evengia/blender/blender.log`.
    pub fn log(&self) -> Vec<String> {
        self.interno.dados().log.iter().cloned().collect()
    }

    /// Esquece as quedas recentes, para tentar de novo depois de [`ErroBlender::QuedasDemais`].
    pub fn perdoar_quedas(&self) {
        self.interno.dados().quedas.clear();
    }

    /// Fecha o Blender oculto ou só desliga do visível, que é do usuário.
    pub fn fechar(&self) {
        let i = &self.interno;
        let _ = i.enviar(|chave| DaEngine::Sair { chave }.linha());
        let mut d = i.dados();
        d.convite = None;
        let conexao = d.conexao.take();
        let processo = d.processo.take();
        let agora = Instant::now();
        for t in d.tarefas.values_mut().filter(|t| t.resultado.is_none()) {
            t.fim = Some(agora);
            t.resultado = Some(Err(ErroBlender::Desconectado));
        }
        drop(d);
        i.mudou.notify_all();
        if let Some((mut p, Modo::Oculto)) = processo {
            let limite = Instant::now() + Duration::from_secs(3);
            while Instant::now() < limite && matches!(p.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = p.kill();
            let _ = p.wait();
        }
        if let Some(c) = conexao {
            let s = c.escrita.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    /// Converte FBX, OBJ, `.blend` ou outro formato aceito em GLB nas convenções da engine.
    pub fn converter(&self, origem: &Path, destino: &Path) -> Result<Value, ErroBlender> {
        self.executar(
            "arquivo.converter",
            json!({ "origem": origem, "destino": destino }),
        )
    }

    /// Modo aberto: abre o Blender com janela e o objeto do jogo dentro. Ao salvar lá (Ctrl+S ou o
    /// botão do painel), o arquivo do projeto é trocado e a recarga a quente atualiza o jogo.
    /// `arquivo` é relativo ao projeto.
    pub fn enviar_objeto(&self, arquivo: &str) -> Result<Value, ErroBlender> {
        self.abrir(Modo::Visivel)?;
        self.executar("jogo.abrir", json!({ "arquivo": arquivo }))
    }
}

impl Drop for Blender {
    fn drop(&mut self) {
        self.fechar();
    }
}

fn retratar(id: u64, t: &Tarefa) -> EstadoTarefa {
    EstadoTarefa {
        id,
        op: t.op.clone(),
        fracao: t.fracao,
        texto: t.texto.clone(),
        pronta: t.resultado.is_some(),
        cancelando: t.cancelando,
        segundos: t
            .fim
            .unwrap_or_else(Instant::now)
            .duration_since(t.inicio)
            .as_secs_f32(),
        erro: match &t.resultado {
            Some(Err(e)) => Some(e.to_string()),
            _ => None,
        },
    }
}
