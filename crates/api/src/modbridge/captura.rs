//! Captura contínua da tela (`media.screen`): uma tarefa tira quadros pelo capturador da engine
//! ([`crate::FrameCapture`]) e os publica na memória compartilhada `Local\\ModBridge.Frames`, no layout do
//! contrato do ModBridge (CONTRACTS §8.1), que o SDK do host lê sem gRPC:
//!
//! - cabeçalho global de 64 bytes: `MBFR`, versão 1, 3 slots, bytes por slot, `write_seq` (16),
//!   `latest_slot` (24);
//! - 3 cabeçalhos de slot de 64 bytes: `seq` (0 = sendo escrito), horário em µs, largura, altura,
//!   bytes por linha, formato (1 = BGRA8), tamanho;
//! - os 3 slots de pixels.
//!
//! O nome é único por sessão do Windows: com o bridge do ModBridge no ar e capturando, ele já existe
//! e a captura é recusada (não se escreve na memória de outro processo).
//!
//! A captura roda com o lock da engine, então cada quadro atrasa a simulação pelo tempo do render;
//! por isso a tarefa descansa ao menos o dobro do que o quadro custou, e a taxa real (em
//! `MediaStatus.fps`) pode ficar abaixo da pedida.

use super::conv;
use super::memoria::Memoria;
use super::proto as mb;
use crate::config::CaptureRequest;
use crate::handle::EngineHandle;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, watch};
use tonic::Status;

/// Nome do mapeamento.
pub(crate) const MAPEAMENTO: &str = "Local\\ModBridge.Frames";
const SLOTS: usize = 3;
const CABECALHO: usize = 64;
/// Tamanho padrão do slot (1280×720 BGRA8).
const SLOT_PADRAO: usize = 1280 * 720 * 4;
/// Falhas seguidas do capturador antes de desistir.
const FALHAS_MAX: u32 = 5;

/// Escritor dos quadros no layout do ModBridge.
struct Quadros {
    m: Memoria,
    slot: usize,
    seq: u64,
    ultimo: u32,
}

impl Quadros {
    fn criar(nome: &str, slot: usize) -> Result<Self, String> {
        let q = Self {
            m: Memoria::criar(nome, CABECALHO * (1 + SLOTS) + SLOTS * slot)?,
            slot,
            seq: 0,
            ultimo: SLOTS as u32 - 1,
        };
        q.m.gravar(4, &1u32.to_le_bytes());
        q.m.gravar(8, &(SLOTS as u32).to_le_bytes());
        q.m.gravar(12, &(slot as u32).to_le_bytes());
        // a assinatura por último: quem abrir antes vê um cabeçalho vazio
        q.m.gravar(0, b"MBFR");
        Ok(q)
    }

    fn escrever(&mut self, largura: u32, altura: u32, bgra: &[u8], us: i64) -> Result<u64, String> {
        if bgra.len() > self.slot {
            return Err(format!(
                "quadro de {} bytes não cabe no slot de {}",
                bgra.len(),
                self.slot
            ));
        }
        let i = (self.ultimo + 1) % SLOTS as u32;
        let cab = CABECALHO * (1 + i as usize);
        let n = self.seq + 1;
        self.m.publicar64(cab, 0);
        // os dados não podem ser vistos antes do zero
        std::sync::atomic::fence(Ordering::SeqCst);
        self.m.gravar(cab + 8, &us.to_le_bytes());
        for (k, v) in [largura, altura, largura * 4, 1, bgra.len() as u32]
            .into_iter()
            .enumerate()
        {
            self.m.gravar(cab + 16 + 4 * k, &v.to_le_bytes());
        }
        self.m
            .gravar(CABECALHO * (1 + SLOTS) + i as usize * self.slot, bgra);
        self.m.publicar64(cab, n);
        self.m.publicar32(24, i);
        self.m.publicar64(16, n);
        self.ultimo = i;
        self.seq = n;
        Ok(n)
    }
}

/// Último quadro escrito.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Quadro {
    seq: u64,
    largura: u32,
    altura: u32,
    us: i64,
    /// Taxa medida, quadros/s.
    fps: f64,
}

struct Ativa {
    largura: u32,
    altura: u32,
    pedir: Arc<Notify>,
    quadros: watch::Receiver<Quadro>,
    tarefa: tokio::task::JoinHandle<()>,
}

/// Captura contínua do adaptador.
#[derive(Default)]
pub(crate) struct Captura {
    ativa: Mutex<Option<Ativa>>,
    /// Fica aberta enquanto o adaptador vive: recriá-la falharia com um leitor ainda na antiga.
    memoria: Arc<Mutex<Option<Quadros>>>,
}

/// Tamanho do quadro: o pedido, completando a dimensão que faltar em 16:9 (0 e 0 = 1280×720).
fn tamanho(largura: u32, altura: u32) -> (u32, u32) {
    let (l, a) = match (largura, altura) {
        (0, 0) => (1280, 720),
        (l, 0) => (l, (l as f32 * 9.0 / 16.0).round() as u32),
        (0, a) => ((a as f32 * 16.0 / 9.0).round() as u32, a),
        x => x,
    };
    (l.clamp(16, 3840), a.clamp(16, 2160))
}

impl Captura {
    /// Começa (ou recomeça, com os parâmetros novos).
    pub(crate) async fn iniciar(
        &self,
        h: &EngineHandle,
        r: &mb::StartScreenCaptureRequest,
    ) -> Result<(), Status> {
        if (r.process_id != 0 && r.process_id != std::process::id())
            || !r.window_title.is_empty()
            || r.monitor_index != 0
        {
            return Err(Status::invalid_argument(
                "o adaptador só captura a própria engine (deixe process_id, window_title e monitor_index vazios)",
            ));
        }
        let (largura, altura) = tamanho(r.max_width, r.max_height);
        let fps = if r.fps == 0 { 30 } else { r.fps.min(60) };
        let tem = h.call(|e| e.has_capture()).await.map_err(super::status)?;
        if !tem {
            return Err(Status::unavailable(
                "esta sessão não tem render para capturar a tela (abra pelo editor ou pelo runtime)",
            ));
        }
        self.parar();
        {
            let precisa = (largura as usize * altura as usize * 4).max(SLOT_PADRAO);
            let mut m = self.memoria.lock();
            if m.as_ref().is_none_or(|q| q.slot < precisa) {
                // fecha a menor antes de criar a maior: o nome é um só
                *m = None;
                *m =
                    Some(Quadros::criar(MAPEAMENTO, precisa).map_err(Status::failed_precondition)?);
            }
        }
        let (tx, rx) = watch::channel(Quadro::default());
        let pedir = Arc::new(Notify::new());
        let tarefa = tokio::spawn(laco(
            h.clone(),
            self.memoria.clone(),
            CaptureRequest {
                largura,
                altura,
                ..CaptureRequest::default()
            },
            (!r.on_demand).then(|| Duration::from_secs_f64(1.0 / fps as f64)),
            pedir.clone(),
            tx,
        ));
        *self.ativa.lock() = Some(Ativa {
            largura,
            altura,
            pedir,
            quadros: rx,
            tarefa,
        });
        Ok(())
    }

    /// Para a captura (a memória fica com o último quadro).
    pub(crate) fn parar(&self) {
        if let Some(a) = self.ativa.lock().take() {
            a.tarefa.abort();
        }
    }

    /// Situação.
    pub(crate) fn estado(&self) -> mb::MediaStatus {
        let g = self.ativa.lock();
        let Some(a) = g.as_ref().filter(|a| !a.tarefa.is_finished()) else {
            return mb::MediaStatus::default();
        };
        let q = *a.quadros.borrow();
        mb::MediaStatus {
            screen_active: true,
            screen_target: "evengia: câmera ativa".into(),
            width: if q.largura > 0 { q.largura } else { a.largura },
            height: if q.altura > 0 { q.altura } else { a.altura },
            fps: q.fps,
            frames_written: q.seq,
            frames_mapping: MAPEAMENTO.into(),
            ..mb::MediaStatus::default()
        }
    }

    /// Pede um quadro novo e espera ele ser escrito.
    pub(crate) async fn quadro(&self, espera_ms: i64) -> Result<mb::CaptureFrameResponse, Status> {
        let (mut rx, pedir) = {
            let g = self.ativa.lock();
            let a = g
                .as_ref()
                .filter(|a| !a.tarefa.is_finished())
                .ok_or_else(|| {
                    Status::failed_precondition(
                        "a captura de tela não está ativa (chame StartScreenCapture)",
                    )
                })?;
            (a.quadros.clone(), a.pedir.clone())
        };
        rx.borrow_and_update();
        pedir.notify_one();
        let espera = if espera_ms > 0 {
            espera_ms.min(60_000) as u64
        } else {
            2_000
        };
        match tokio::time::timeout(Duration::from_millis(espera), rx.changed()).await {
            Ok(Ok(())) => {
                let q = *rx.borrow();
                Ok(mb::CaptureFrameResponse {
                    seq: q.seq,
                    width: q.largura,
                    height: q.altura,
                    timestamp_us: q.us,
                })
            }
            Ok(Err(_)) => Err(Status::unavailable("a captura de tela parou")),
            Err(_) => Err(Status::deadline_exceeded(format!(
                "nenhum quadro em {espera} ms"
            ))),
        }
    }
}

/// Laço da captura. `intervalo` `None` = só quando pedirem.
async fn laco(
    h: EngineHandle,
    memoria: Arc<Mutex<Option<Quadros>>>,
    req: CaptureRequest,
    intervalo: Option<Duration>,
    pedir: Arc<Notify>,
    tx: watch::Sender<Quadro>,
) {
    let mut falhas = 0u32;
    let mut fps = 0.0f64;
    let mut anterior: Option<Instant> = None;
    let mut descanso = Duration::ZERO;
    loop {
        match intervalo {
            Some(_) => tokio::select! {
                _ = tokio::time::sleep(descanso) => {}
                _ = pedir.notified() => {}
            },
            None => pedir.notified().await,
        }
        if h.is_shutdown() {
            return;
        }
        let t0 = Instant::now();
        let (h2, r2, m2) = (h.clone(), req.clone(), memoria.clone());
        // render e cópia podem levar dezenas de ms: fora das threads do servidor
        let r = tokio::task::spawn_blocking(move || {
            let (largura, altura, bgra) =
                h2.with(|e| e.capturar_bgra(r2)).map_err(|e| e.detail())?;
            let us = conv::agora_ms() * 1000;
            let mut m = m2.lock();
            let q = m.as_mut().ok_or("memória de quadros fechada")?;
            let seq = q.escrever(largura, altura, &bgra, us)?;
            Ok::<_, String>((seq, largura, altura, us))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let custo = t0.elapsed();
        descanso = intervalo
            .unwrap_or_default()
            .saturating_sub(custo)
            .max(custo * 2);
        match r {
            Ok((seq, largura, altura, us)) => {
                falhas = 0;
                if let Some(a) = anterior.replace(t0) {
                    let agora = 1.0 / (t0 - a).as_secs_f64().max(1e-3);
                    fps = if fps == 0.0 {
                        agora
                    } else {
                        fps * 0.9 + agora * 0.1
                    };
                }
                let _ = tx.send(Quadro {
                    seq,
                    largura,
                    altura,
                    us,
                    fps,
                });
            }
            Err(m) => {
                falhas += 1;
                tracing::warn!("ModBridge: captura de tela ({falhas}/{FALHAS_MAX}): {m}");
                if falhas >= FALHAS_MAX {
                    return;
                }
                descanso = descanso.max(Duration::from_millis(500));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tamanho_completa_em_16_por_9() {
        assert_eq!(tamanho(0, 0), (1280, 720));
        assert_eq!(tamanho(640, 0), (640, 360));
        assert_eq!(tamanho(0, 1080), (1920, 1080));
        assert_eq!(tamanho(100_000, 100_000), (3840, 2160));
    }

    #[cfg(windows)]
    #[test]
    fn publica_no_layout_do_modbridge() {
        let nome = format!("Local\\Evengia.Teste.{}", std::process::id());
        let mut q = Quadros::criar(&nome, 64).unwrap();
        // o nome é de um dono só
        assert!(Quadros::criar(&nome, 64).is_err());
        let ler = |q: &Quadros, em, n| q.m.ler(em, n);
        let u32_em = |q: &Quadros, em: usize| u32::from_le_bytes(ler(q, em, 4).try_into().unwrap());
        assert_eq!(ler(&q, 0, 4), b"MBFR");
        assert_eq!((u32_em(&q, 8), u32_em(&q, 12)), (3, 64));
        for n in 1..=4u8 {
            assert_eq!(q.escrever(2, 1, &[n; 8], 77).unwrap(), n as u64);
            let i = u32_em(&q, 24) as usize;
            assert_eq!(i, (n as usize - 1) % 3);
            assert_eq!(ler(&q, 16, 8), (n as u64).to_le_bytes());
            let cab = 64 * (1 + i);
            assert_eq!(ler(&q, cab, 8), (n as u64).to_le_bytes());
            let campos: Vec<u32> = (0..5).map(|k| u32_em(&q, cab + 16 + 4 * k)).collect();
            assert_eq!(campos, [2, 1, 8, 1, 8]);
            assert_eq!(ler(&q, 256 + i * 64, 8), [n; 8]);
        }
        assert!(q.escrever(5, 5, &[0; 100], 0).is_err());
    }
}
