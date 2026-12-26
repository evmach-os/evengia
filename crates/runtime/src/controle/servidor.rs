//! Lado do jogo: aceita conexões em `127.0.0.1` e entrega os pedidos ao laço de quadros.

use super::{
    Anuncio, ErroControle, LINHA_MAX, Pedido, Presenca, Requisicao, Resposta, Saudacao, VERSAO,
    chaves_iguais,
};
use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::time::{Duration, Instant};

/// Conexões ao mesmo tempo.
const CONEXOES_MAX: usize = 8;
/// Tempo para o cliente se identificar.
const ESPERA_SAUDACAO: Duration = Duration::from_secs(5);

/// Tempo para as últimas respostas saírem quando o jogo fecha.
const ESPERA_FECHAR: Duration = Duration::from_millis(1500);

/// Pedido à espera do laço de quadros. Soltar sem responder devolve erro a quem pediu.
#[derive(Debug)]
pub struct PedidoPendente {
    /// O pedido.
    pub pedido: Pedido,
    id: u64,
    resposta: SyncSender<Resposta>,
}

impl PedidoPendente {
    /// Responde com dados.
    pub fn responder(self, dados: &impl Serialize) {
        let _ = self.resposta.try_send(Resposta::ok(self.id, dados));
    }

    /// Responde com erro.
    pub fn recusar(self, erro: impl Into<String>) {
        let _ = self.resposta.try_send(Resposta::falha(self.id, erro));
    }
}

/// Servidor do canal. Soltar encerra e apaga o anúncio.
#[derive(Debug)]
pub struct Servidor {
    pedidos: Receiver<PedidoPendente>,
    parar: Arc<AtomicBool>,
    /// Pedidos lidos cuja resposta ainda não foi escrita.
    abertos: Arc<AtomicUsize>,
    presenca: Presenca,
    porta: u16,
    anuncio: PathBuf,
}

impl Servidor {
    /// Abre o canal numa porta livre e grava o anúncio em `arquivo`. `acordar` é chamado a cada
    /// pedido (para pedir um quadro à janela).
    pub fn abrir(
        arquivo: &Path,
        chave: &str,
        acordar: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, ErroControle> {
        if chave.len() < 32 {
            return Err(ErroControle::Chave(
                "a chave precisa de 32 caracteres ou mais".into(),
            ));
        }
        let ouvinte = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let porta = ouvinte.local_addr()?.port();
        let (tx, pedidos) = channel();
        let parar = Arc::new(AtomicBool::new(false));
        let acordar: Arc<dyn Fn() + Send + Sync> = Arc::new(acordar);
        let abertos = Arc::new(AtomicUsize::new(0));
        let presenca = Presenca::default();
        let (chave, p, ab) = (chave.to_string(), parar.clone(), abertos.clone());
        let pr = presenca.clone();
        std::thread::Builder::new()
            .name("evengia-controle".into())
            .spawn(move || aceitar(ouvinte, &chave, &tx, &p, &ab, &pr, &acordar))?;
        let s = Self {
            pedidos,
            parar,
            abertos,
            presenca,
            porta,
            anuncio: arquivo.to_path_buf(),
        };
        // grava ao lado e troca: quem espera nunca lê pela metade
        let tmp = arquivo.with_extension("tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec(&Anuncio {
                versao: VERSAO,
                porta,
                pid: std::process::id(),
            })?,
        )?;
        std::fs::rename(&tmp, arquivo)?;
        Ok(s)
    }

    /// Porta em uso.
    pub fn porta(&self) -> u16 {
        self.porta
    }

    /// Clientes ligados.
    pub fn presenca(&self) -> Presenca {
        self.presenca.clone()
    }

    /// Próximo pedido, sem esperar (chame a cada quadro).
    pub fn proximo(&self) -> Option<PedidoPendente> {
        self.pedidos.try_recv().ok()
    }
}

impl Drop for Servidor {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::SeqCst);
        // quem ainda espera recebe "o jogo fechou" antes de o processo sair
        let ate = Instant::now() + ESPERA_FECHAR;
        loop {
            while self.pedidos.try_recv().is_ok() {}
            if self.abertos.load(Ordering::SeqCst) == 0 || Instant::now() >= ate {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        // destrava o `accept`
        let _ = TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, self.porta).into(),
            Duration::from_millis(200),
        );
        let _ = std::fs::remove_file(&self.anuncio);
    }
}

fn aceitar(
    ouvinte: TcpListener,
    chave: &str,
    tx: &Sender<PedidoPendente>,
    parar: &Arc<AtomicBool>,
    abertos: &Arc<AtomicUsize>,
    presenca: &Presenca,
    acordar: &Arc<dyn Fn() + Send + Sync>,
) {
    let abertas = Arc::new(AtomicUsize::new(0));
    for c in ouvinte.incoming() {
        if parar.load(Ordering::SeqCst) {
            return;
        }
        let Ok(c) = c else { continue };
        if abertas.fetch_add(1, Ordering::SeqCst) >= CONEXOES_MAX {
            abertas.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (chave, tx, a) = (chave.to_string(), tx.clone(), abertas.clone());
        let (parar, abertos, acordar) = (parar.clone(), abertos.clone(), acordar.clone());
        let presenca = presenca.clone();
        let r = std::thread::Builder::new()
            .name("evengia-controle-cliente".into())
            .spawn(move || {
                let _ = atender(c, &chave, &tx, &parar, &abertos, &presenca, &*acordar);
                a.fetch_sub(1, Ordering::SeqCst);
            });
        if r.is_err() {
            abertas.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Conta um pedido como aberto até sair de escopo.
struct Aberto<'a>(&'a AtomicUsize);

impl<'a> Aberto<'a> {
    fn novo(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n)
    }
}

impl Drop for Aberto<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn ler_linha(l: &mut BufReader<TcpStream>, max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut linha = Vec::new();
    let n = l.take(max as u64).read_until(b'\n', &mut linha)?;
    if n == 0 || linha.last() != Some(&b'\n') {
        return Ok(None); // fechou, ou passou do tamanho máximo
    }
    Ok(Some(linha))
}

fn escrever(c: &mut TcpStream, r: &Resposta) -> std::io::Result<()> {
    let mut b = serde_json::to_vec(r)?;
    b.push(b'\n');
    c.write_all(&b)
}

fn atender(
    c: TcpStream,
    chave: &str,
    tx: &Sender<PedidoPendente>,
    parar: &AtomicBool,
    abertos: &AtomicUsize,
    presenca: &Presenca,
    acordar: &(dyn Fn() + Send + Sync),
) -> std::io::Result<()> {
    c.set_nodelay(true)?;
    c.set_read_timeout(Some(ESPERA_SAUDACAO))?;
    let mut escritor = c.try_clone()?;
    let mut leitor = BufReader::new(c);
    let Some(linha) = ler_linha(&mut leitor, 4096)? else {
        return Ok(());
    };
    let s: Saudacao = match serde_json::from_slice(&linha) {
        Ok(s) => s,
        Err(_) => return Ok(()),
    };
    if !chaves_iguais(&s.chave, chave) {
        return escrever(&mut escritor, &Resposta::falha(0, "chave recusada"));
    }
    if s.versao != VERSAO {
        return escrever(
            &mut escritor,
            &Resposta::falha(
                0,
                format!("o jogo fala a versão {VERSAO}; o cliente, a {}", s.versao),
            ),
        );
    }
    let _presente = presenca.entrar();
    escrever(&mut escritor, &Resposta::ok(0, &VERSAO))?;
    leitor.get_ref().set_read_timeout(None)?;
    while let Some(linha) = ler_linha(&mut leitor, LINHA_MAX)? {
        let _aberto = Aberto::novo(abertos);
        let r = match serde_json::from_slice::<Requisicao>(&linha) {
            Err(e) => Resposta::falha(0, format!("pedido inválido: {e}")),
            Ok(q) if parar.load(Ordering::SeqCst) => Resposta::falha(q.id, "o jogo está fechando"),
            Ok(q) => {
                let (rtx, rrx) = sync_channel(1);
                let enviado = tx
                    .send(PedidoPendente {
                        pedido: q.pedido,
                        id: q.id,
                        resposta: rtx,
                    })
                    .is_ok();
                // sem quem receba, a resposta é a de jogo fechado
                if enviado {
                    acordar();
                }
                rrx.recv()
                    .unwrap_or_else(|_| Resposta::falha(q.id, "o jogo fechou antes de responder"))
            }
        };
        escrever(&mut escritor, &r)?;
    }
    Ok(())
}
