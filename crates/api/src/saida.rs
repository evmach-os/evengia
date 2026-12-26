//! Saída do log fora do caminho do jogo: quem registra uma linha a põe numa fila, e uma thread escreve no arquivo ou no
//! terminal. Escrita direta espera o disco, e a linha pode vir de dentro do passo ou de quem tem a trava da engine: com o
//! disco ocupado, uma linha parou o jogo por 25 s.
//!
//! Para uma queda não levar as últimas linhas, cada uma também vai na hora para o [`Fim`], um anel num arquivo mapeado em
//! memória: o sistema guarda essas páginas mesmo que o processo morra sem avisar.

use crossbeam_channel::{Receiver, Sender};
use memmap2::MmapMut;
use parking_lot::Mutex;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tracing::{Level, Metadata};

/// Linhas à espera a partir das quais informação e depuração se perdem (e são contadas). Aviso e erro nunca: o jogo não
/// espera, e a fila cresce com eles.
const LINHAS: usize = 16_384;

enum Pedido {
    Linha(Vec<u8>),
    Avisar(Sender<()>),
}

#[derive(Default)]
struct Conta {
    esperando: AtomicUsize,
    perdidas: AtomicU64,
}

static ATUAL: OnceLock<Saida> = OnceLock::new();

/// Escritor para o `tracing_subscriber`: cada linha vai para a fila.
#[derive(Clone)]
pub struct Saida {
    tx: Sender<Pedido>,
    conta: Arc<Conta>,
    fim: Option<Arc<Fim>>,
}

impl Saida {
    /// Escreve em `destino`, numa thread própria, e as últimas linhas também em `fim`. Sem a thread, as linhas se perdem.
    pub fn nova(destino: impl Write + Send + 'static, fim: Option<Fim>) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let conta = Arc::new(Conta::default());
        let c = conta.clone();
        let r = std::thread::Builder::new()
            .name("evengia-log".into())
            .spawn(move || escrever(destino, &rx, &c));
        if let Err(e) = r {
            eprintln!("log desligado: {e}");
        }
        let s = Self {
            tx,
            conta,
            fim: fim.map(Arc::new),
        };
        let _ = ATUAL.set(s.clone());
        s
    }

    fn mandar(&self, linha: Vec<u8>, importante: bool) {
        if let Some(f) = &self.fim {
            f.guardar(&linha);
        }
        if !importante && self.conta.esperando.load(Ordering::Relaxed) >= LINHAS {
            self.conta.perdidas.fetch_add(1, Ordering::Relaxed);
            return;
        }
        self.conta.esperando.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(Pedido::Linha(linha));
    }

    fn esperar(&self, prazo: Duration) -> bool {
        let (feito, visto) = crossbeam_channel::bounded(1);
        self.tx.send(Pedido::Avisar(feito)).is_ok()
            && visto.recv_deadline(Instant::now() + prazo).is_ok()
    }
}

fn escrever(mut destino: impl Write, rx: &Receiver<Pedido>, conta: &Conta) {
    while let Ok(p) = rx.recv() {
        match p {
            Pedido::Linha(l) => {
                conta.esperando.fetch_sub(1, Ordering::Relaxed);
                let _ = destino.write_all(&l);
            }
            Pedido::Avisar(feito) => {
                let _ = destino.flush();
                let _ = feito.send(());
            }
        }
        if rx.is_empty() {
            let n = conta.perdidas.swap(0, Ordering::Relaxed);
            if n > 0 {
                let _ = writeln!(
                    destino,
                    "({n} linhas de informação se perderam: o disco não acompanhou)"
                );
            }
            let _ = destino.flush();
        }
    }
}

/// Espera as linhas já registradas chegarem ao destino (num pânico, antes de sair à força). `false` = o prazo passou.
pub fn esvaziar(prazo: Duration) -> bool {
    ATUAL.get().is_none_or(|s| s.esperar(prazo))
}

/// Esvazia a fila ao ser solto e marca que o programa saiu direito: guarde um no começo do `main`, para valer em
/// qualquer retorno.
#[derive(Debug, Default)]
pub struct EsvaziarNoFim;

impl Drop for EsvaziarNoFim {
    fn drop(&mut self) {
        // num pânico o programa não saiu direito: as últimas linhas ficam para a próxima abertura
        if esvaziar(Duration::from_secs(3))
            && !std::thread::panicking()
            && let Some(f) = ATUAL.get().and_then(|s| s.fim.as_ref())
        {
            f.saiu_direito();
        }
    }
}

const MARCA: &[u8; 8] = b"EVFIM01\n";
const CABECALHO: usize = 64;
const ANEL: usize = 128 << 10;

/// Anel com as últimas linhas, num arquivo mapeado em memória. Guardar uma linha é uma cópia de memória: não espera o
/// disco. Depois de uma queda, [`Fim::da_queda`] as recupera.
pub struct Fim(Mutex<MmapMut>);

impl Fim {
    /// Começa um anel novo no arquivo dado.
    pub fn criar(arquivo: &Path) -> std::io::Result<Self> {
        if let Some(p) = arquivo.parent() {
            std::fs::create_dir_all(p)?;
        }
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(arquivo)?;
        f.set_len((CABECALHO + ANEL) as u64)?;
        // SAFETY: o arquivo é só deste processo enquanto ele roda; outro que o leia vê, no pior caso, uma linha pela metade.
        let mut m = unsafe { MmapMut::map_mut(&f)? };
        // toca todas as páginas já, na abertura
        m.fill(b' ');
        m[..8].copy_from_slice(MARCA);
        m[8..24].fill(0);
        Ok(Self(Mutex::new(m)))
    }

    fn guardar(&self, linha: &[u8]) {
        let linha = &linha[linha.len().saturating_sub(ANEL)..];
        let mut m = self.0.lock();
        let total = u64::from_le_bytes(m[8..16].try_into().unwrap_or_default());
        let inicio = (total % ANEL as u64) as usize;
        let primeira = linha.len().min(ANEL - inicio);
        m[CABECALHO + inicio..][..primeira].copy_from_slice(&linha[..primeira]);
        m[CABECALHO..][..linha.len() - primeira].copy_from_slice(&linha[primeira..]);
        m[8..16].copy_from_slice(&(total + linha.len() as u64).to_le_bytes());
    }

    fn saiu_direito(&self) {
        self.0.lock()[16..24].copy_from_slice(&1u64.to_le_bytes());
    }

    /// As últimas linhas de uma sessão que caiu. `None` = não há arquivo, ou ela saiu direito. Uma sessão ainda aberta
    /// também parece caída; nela, [`Fim::criar`] falha no Windows, porque o arquivo está mapeado.
    pub fn da_queda(arquivo: &Path) -> Option<String> {
        let b = std::fs::read(arquivo).ok()?;
        if b.len() != CABECALHO + ANEL || &b[..8] != MARCA {
            return None;
        }
        let numero = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap_or_default());
        let (total, saiu) = (numero(8), numero(16));
        if saiu != 0 || total == 0 {
            return None;
        }
        let anel = &b[CABECALHO..];
        let texto = if total <= ANEL as u64 {
            anel[..total as usize].to_vec()
        } else {
            let corte = (total % ANEL as u64) as usize;
            // a linha mais antiga foi cortada pela mais nova
            let v = [&anel[corte..], &anel[..corte]].concat();
            let n = v.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
            v[n..].to_vec()
        };
        Some(String::from_utf8_lossy(&texto).into_owned())
    }
}

/// Uma linha em montagem; vai para a fila ao ser solta.
pub struct Linha<'a> {
    saida: &'a Saida,
    texto: Vec<u8>,
    importante: bool,
}

impl Write for Linha<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.texto.extend_from_slice(b);
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Linha<'_> {
    fn drop(&mut self) {
        if !self.texto.is_empty() {
            self.saida
                .mandar(std::mem::take(&mut self.texto), self.importante);
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Saida {
    type Writer = Linha<'a>;

    /// Sem saber o nível, trata como importante.
    fn make_writer(&'a self) -> Linha<'a> {
        Linha {
            saida: self,
            texto: Vec::new(),
            importante: true,
        }
    }

    fn make_writer_for(&'a self, meta: &Metadata<'_>) -> Linha<'a> {
        let mut l = self.make_writer();
        // no `tracing`, mais grave é menor
        l.importante = *meta.level() <= Level::WARN;
        l
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::sync::Mutex;

    /// Disco que só aceita escrita depois de solto.
    struct Preso {
        solto: Receiver<()>,
        abriu: bool,
        escrito: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Preso {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if !self.abriu {
                let _ = self.solto.recv();
                self.abriu = true;
            }
            self.escrito.lock().expect("escrito").extend_from_slice(b);
            Ok(b.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn registrar(s: &Saida, texto: &str, importante: bool) {
        s.mandar(format!("{texto}\n").into_bytes(), importante);
    }

    #[test]
    fn disco_preso_nao_segura_quem_registra_nem_perde_aviso() {
        let (soltar, solto) = crossbeam_channel::bounded(1);
        let escrito = Arc::new(Mutex::new(Vec::new()));
        let saida = Saida::nova(
            Preso {
                solto,
                abriu: false,
                escrito: escrito.clone(),
            },
            None,
        );
        for n in 0..LINHAS + 100 {
            registrar(&saida, &format!("info {n}"), false);
        }
        for n in 0..500 {
            registrar(&saida, &format!("erro {n}"), true);
        }
        // chegou aqui com o disco parado: ninguém esperou por ele
        assert!(!saida.esperar(Duration::from_millis(20)));
        soltar.send(()).expect("soltar");
        assert!(saida.esperar(Duration::from_secs(20)));
        let t = String::from_utf8(escrito.lock().expect("escrito").clone()).expect("texto");
        let em_ordem = |tipo: &str| {
            let v: Vec<&str> = t.lines().filter(|l| l.starts_with(tipo)).collect();
            assert!(
                v.iter()
                    .enumerate()
                    .all(|(i, l)| *l == format!("{tipo} {i}"))
            );
            v.len()
        };
        assert!((LINHAS..LINHAS + 100).contains(&em_ordem("info")));
        assert_eq!(em_ordem("erro"), 500, "aviso e erro nunca se perdem");
        assert!(t.contains("se perderam"));
    }

    #[test]
    fn queda_deixa_as_ultimas_linhas_e_saida_normal_nao() {
        let arquivo = std::env::temp_dir().join(format!("evengia-fim-{}.log", std::process::id()));
        let (_segura, solto) = crossbeam_channel::bounded(1);
        let preso = Preso {
            solto,
            abriu: false,
            escrito: Arc::default(),
        };
        // o disco nunca responde: só o anel tem as linhas
        let saida = Saida::nova(preso, Some(Fim::criar(&arquivo).expect("anel")));
        for n in 0..20_000 {
            registrar(&saida, &format!("linha {n} com acentuação"), n % 2 == 0);
        }
        let t = Fim::da_queda(&arquivo).expect("caiu");
        assert!(t.ends_with("linha 19999 com acentuação\n"));
        assert!(t.lines().count() > 3000);
        assert!(
            t.lines()
                .all(|l| l.starts_with("linha ") && l.ends_with(" com acentuação"))
        );
        saida.fim.as_ref().expect("anel").saiu_direito();
        assert!(Fim::da_queda(&arquivo).is_none());
    }
}
