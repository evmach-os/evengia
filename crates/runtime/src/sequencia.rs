//! Quadros seguidos da janela gravados sem compactar, para o canal de controle comparar um com o
//! outro. A gravação corre numa thread: o jogo não espera o disco.

use crate::atendimento::DestinoDeQuadros;
use crossbeam_channel::{Receiver, TryRecvError};
use runtime::controle::SequenciaJogo;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

/// Máximo de quadros por pedido.
const QUADROS_MAX: u32 = 600;
/// Tempo sem terminar depois do último pedido de quadro, s.
const PRAZO_S: f64 = 60.0;

/// Uma sequência em andamento.
pub struct Sequencia {
    /// `None` depois do último quadro pedido: a thread sabe que acabou quando os remetentes somem.
    destino: Option<DestinoDeQuadros>,
    faltam: u32,
    fim: Receiver<Result<SequenciaJogo, String>>,
    prazo: f64,
}

fn gravar(
    quadros: Receiver<(u64, Arc<egui::ColorImage>)>,
    arquivo: &Path,
    esperados: u32,
) -> Result<SequenciaJogo, String> {
    let erro = |e: std::io::Error| format!("{}: {e}", arquivo.display());
    let mut f = std::io::BufWriter::new(std::fs::File::create(arquivo).map_err(erro)?);
    let mut s = SequenciaJogo {
        arquivo: arquivo.display().to_string(),
        ..SequenciaJogo::default()
    };
    let mut bytes = Vec::new();
    for (n, img) in quadros {
        let [w, h] = img.resolution();
        if s.quadros.is_empty() {
            (s.largura, s.altura) = (w as u32, h as u32);
        } else if (s.largura, s.altura) != (w as u32, h as u32) {
            return Err("a janela mudou de tamanho durante a sequência".into());
        }
        bytes.clear();
        for c in img.pixels() {
            let [r, g, b, _] = c.to_array();
            bytes.extend_from_slice(&[r, g, b, 255]);
        }
        f.write_all(&bytes).map_err(erro)?;
        s.quadros.push(n);
    }
    f.flush().map_err(erro)?;
    if s.quadros.len() != esperados as usize {
        return Err(format!(
            "a janela entregou {} de {esperados} quadros",
            s.quadros.len()
        ));
    }
    Ok(s)
}

impl Sequencia {
    /// Começa: `arquivo` é um `.rgba` numa pasta que existe.
    pub fn nova(quadros: u32, arquivo: &Path, agora: f64) -> Result<Self, String> {
        if !(1..=QUADROS_MAX).contains(&quadros) {
            return Err(format!("`quadros` vai de 1 a {QUADROS_MAX}"));
        }
        let extensao = arquivo.extension().is_some_and(|e| e == "rgba");
        if !arquivo.is_absolute() || !extensao || !arquivo.parent().is_some_and(Path::is_dir) {
            return Err(
                "`arquivo` precisa ser o caminho completo de um `.rgba`, numa pasta que existe"
                    .into(),
            );
        }
        let (destino, chegada) = crossbeam_channel::unbounded();
        let (tx, fim) = crossbeam_channel::bounded(1);
        let arquivo = arquivo.to_path_buf();
        std::thread::Builder::new()
            .name("evengia-sequencia".into())
            .spawn(move || {
                let _ = tx.send(gravar(chegada, &arquivo, quadros));
            })
            .map_err(|e| format!("thread da sequência: {e}"))?;
        Ok(Self {
            destino: Some(destino),
            faltam: quadros,
            fim,
            prazo: agora + f64::from(quadros) + PRAZO_S,
        })
    }

    /// Destino do quadro a pedir agora, se ainda falta algum.
    pub fn proximo(&mut self) -> Option<DestinoDeQuadros> {
        let d = self.destino.clone()?;
        self.faltam -= 1;
        if self.faltam == 0 {
            self.destino = None;
        }
        Some(d)
    }

    /// `None` = em andamento.
    pub fn resultado(&self, agora: f64) -> Option<Result<SequenciaJogo, String>> {
        match self.fim.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Disconnected) => Some(Err("a gravação da sequência parou".into())),
            Err(TryRecvError::Empty) if agora > self.prazo => {
                Some(Err("a janela não entregou todos os quadros".into()))
            }
            Err(TryRecvError::Empty) => None,
        }
    }
}
