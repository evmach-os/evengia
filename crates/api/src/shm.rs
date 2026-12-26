//! Memória compartilhada das partículas (docs/CONTRACTS.md §8.2, layout v1): arquivo mapeado em
//! `<projeto>/.evengia/shm/particles.bin` que a engine reescreve a cada passo enquanto houver
//! leitor (o host de scripts C#, ferramentas, a IA), para leituras em massa sem gRPC.
//!
//! Cabeçalho de 64 bytes, little-endian:
//!
//! | offset | tipo | campo |
//! | --- | --- | --- |
//! | 0 | `[u8; 4]` | `EVSM` |
//! | 4 | `u32` | versão do layout (1) |
//! | 8 | `u64` | contador de escrita (seqlock: ímpar = escrita em andamento) |
//! | 16 | `u64` | passo da simulação |
//! | 24 | `u32` | quantidade de partículas (`count`) |
//! | 28 | `u32` | capacidade do arquivo, partículas |
//! | 32 | `u32` | sinais (bit 0 = arquivo substituído: reabra pelo caminho) |
//! | 36 | `u32` | reservado (0) |
//! | 40 | `f64` | tempo simulado, s |
//! | 48 | 16 bytes | reservado (0) |
//!
//! Depois do cabeçalho: `count` × (x, y, z, temperatura) em `f32` e, logo em seguida,
//! `count` × `u16` com o id do material. O índice `i` é o id da partícula no `Sim`; slot livre
//! (partícula morta) tem material `0xFFFF`.
//!
//! Leitura (seqlock): leia o contador; se for ímpar, espere e repita; copie os dados; leia o
//! contador de novo: se mudou, repita. Quando o arquivo precisa crescer, a engine marca o bit 0
//! dos sinais no arquivo antigo, cria um arquivo novo no mesmo caminho e o leitor reabre.

use memmap2::MmapMut;
use sim_core::Sim;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{Ordering, fence};

/// Versão do layout.
pub const SHM_LAYOUT_VERSION: u32 = 1;
/// Assinatura do arquivo.
pub const SHM_MAGIC: &[u8; 4] = b"EVSM";
/// Tamanho do cabeçalho, bytes.
pub const SHM_HEADER_SIZE: usize = 64;
/// Bytes por partícula (4 × `f32` + `u16`).
pub const SHM_BYTES_PER_PARTICLE: usize = 18;
/// Material de slot livre.
pub const SHM_DEAD_MATERIAL: u16 = 0xFFFF;
/// Bit 0 dos sinais: este arquivo foi substituído por um novo no mesmo caminho.
pub const SHM_FLAG_REPLACED: u32 = 1;
/// Capacidade mínima do arquivo, partículas.
pub const SHM_MIN_CAPACITY: usize = 16 * 1024;

/// Descrição do arquivo (o `SharedMemoryInfo` do proto).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedMemoryInfo {
    /// Caminho absoluto do arquivo.
    pub caminho: PathBuf,
    /// Tamanho do arquivo, bytes.
    pub tamanho: u64,
    /// Versão do layout.
    pub versao: u32,
}

/// Escritor do arquivo de memória compartilhada.
pub struct SharedMemoryWriter {
    caminho: PathBuf,
    arquivo: File,
    mapa: MmapMut,
    capacidade: usize,
    contador: u64,
    geracao: u32,
    antigos: Vec<PathBuf>,
}

impl std::fmt::Debug for SharedMemoryWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedMemoryWriter")
            .field("caminho", &self.caminho)
            .field("capacidade", &self.capacidade)
            .field("contador", &self.contador)
            .finish()
    }
}

fn tamanho_para(capacidade: usize) -> u64 {
    (SHM_HEADER_SIZE + capacidade * SHM_BYTES_PER_PARTICLE) as u64
}

fn criar(caminho: &Path, capacidade: usize) -> std::io::Result<(File, MmapMut)> {
    if let Some(p) = caminho.parent() {
        std::fs::create_dir_all(p)?;
    }
    let arquivo = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(caminho)?;
    arquivo.set_len(tamanho_para(capacidade))?;
    // SAFETY: o arquivo é da engine (criado agora, em `.evengia/shm/`); outros processos só o
    // mapeiam para leitura e o protocolo seqlock do cabeçalho cuida da concorrência. O mapa
    // vive enquanto o `File` vive (os dois ficam no mesmo `SharedMemoryWriter`).
    let mut mapa = unsafe { MmapMut::map_mut(&arquivo)? };
    mapa[0..4].copy_from_slice(SHM_MAGIC);
    mapa[4..8].copy_from_slice(&SHM_LAYOUT_VERSION.to_le_bytes());
    mapa[8..SHM_HEADER_SIZE].fill(0);
    mapa[28..32].copy_from_slice(&(capacidade as u32).to_le_bytes());
    Ok((arquivo, mapa))
}

impl SharedMemoryWriter {
    /// Cria (ou recria) o arquivo com espaço para `particulas` partículas (com folga).
    pub fn create(caminho: &Path, particulas: usize) -> std::io::Result<Self> {
        let capacidade = (particulas + particulas / 2).max(SHM_MIN_CAPACITY);
        let (arquivo, mapa) = criar(caminho, capacidade)?;
        Ok(Self {
            caminho: caminho.to_path_buf(),
            arquivo,
            mapa,
            capacidade,
            contador: 0,
            geracao: 0,
            antigos: Vec::new(),
        })
    }

    /// Descrição do arquivo.
    pub fn info(&self) -> SharedMemoryInfo {
        SharedMemoryInfo {
            caminho: self.caminho.clone(),
            tamanho: self
                .arquivo
                .metadata()
                .map(|m| m.len())
                .unwrap_or_else(|_| tamanho_para(self.capacidade)),
            versao: SHM_LAYOUT_VERSION,
        }
    }

    /// Capacidade atual, partículas.
    pub fn capacity(&self) -> usize {
        self.capacidade
    }

    /// Quadros escritos.
    pub fn frames(&self) -> u64 {
        self.contador / 2
    }

    /// Troca o arquivo por um maior: marca o antigo como substituído, tira-o do caminho e cria
    /// um novo no mesmo lugar (leitores reabrem pelo caminho).
    fn grow(&mut self, particulas: usize) -> std::io::Result<()> {
        let capacidade = (particulas + particulas / 2).max(SHM_MIN_CAPACITY);
        self.mapa[32..36].copy_from_slice(&SHM_FLAG_REPLACED.to_le_bytes());
        fence(Ordering::SeqCst);
        let _ = self.mapa.flush();
        self.geracao += 1;
        let antigo = self
            .caminho
            .with_extension(format!("bin.{}.antigo", self.geracao));
        let (arquivo, mapa) = match std::fs::rename(&self.caminho, &antigo) {
            Ok(()) => {
                self.antigos.push(antigo);
                criar(&self.caminho, capacidade)?
            }
            Err(e) => {
                tracing::debug!(
                    "não foi possível renomear {} ({e}); recriando no lugar",
                    self.caminho.display()
                );
                let _ = self.mapa.flush();
                criar(&self.caminho, capacidade)?
            }
        };
        self.arquivo = arquivo;
        self.mapa = mapa;
        self.capacidade = capacidade;
        self.mapa[8..16].copy_from_slice(&self.contador.to_le_bytes());
        self.limpar_antigos();
        Ok(())
    }

    /// Apaga os arquivos antigos que nenhum leitor segura mais.
    fn limpar_antigos(&mut self) {
        self.antigos
            .retain(|p| std::fs::remove_file(p).is_err() && p.exists());
    }

    /// Escreve o quadro atual da simulação.
    pub fn write(&mut self, sim: &Sim, tempo_s: f64) -> std::io::Result<()> {
        let p = &sim.particles;
        let n = p.len();
        if n > self.capacidade {
            self.grow(n)?;
        }
        let impar = self.contador + 1;
        let m = &mut self.mapa[..];
        m[8..16].copy_from_slice(&impar.to_le_bytes());
        fence(Ordering::SeqCst);
        m[16..24].copy_from_slice(&sim.step_index.to_le_bytes());
        m[24..28].copy_from_slice(&(n as u32).to_le_bytes());
        m[28..32].copy_from_slice(&(self.capacidade as u32).to_le_bytes());
        m[40..48].copy_from_slice(&tempo_s.to_le_bytes());
        let (dados, resto) = m[SHM_HEADER_SIZE..].split_at_mut(16 * n);
        for (i, bloco) in dados.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            let pos = p.pos[i];
            bloco[0..4].copy_from_slice(&pos.x.to_le_bytes());
            bloco[4..8].copy_from_slice(&pos.y.to_le_bytes());
            bloco[8..12].copy_from_slice(&pos.z.to_le_bytes());
            bloco[12..16].copy_from_slice(&p.temperature[i].to_le_bytes());
        }
        for (i, par) in resto[..2 * n].as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let mat = if p.is_alive(i as u32) {
                p.material[i].0
            } else {
                SHM_DEAD_MATERIAL
            };
            par.copy_from_slice(&mat.to_le_bytes());
        }
        fence(Ordering::SeqCst);
        self.contador += 2;
        m[8..16].copy_from_slice(&self.contador.to_le_bytes());
        Ok(())
    }
}

impl Drop for SharedMemoryWriter {
    fn drop(&mut self) {
        let _ = self.mapa.flush();
        self.limpar_antigos();
    }
}

/// Quadro lido do arquivo (para ferramentas em Rust e para conferir o escritor).
#[derive(Clone, Debug, PartialEq)]
pub struct SharedFrame {
    /// Contador de escrita.
    pub contador: u64,
    /// Passo.
    pub passo: u64,
    /// Tempo simulado, s.
    pub tempo_s: f64,
    /// Posições x, y, z intercaladas.
    pub posicoes: Vec<f32>,
    /// Temperaturas, °C.
    pub temperaturas: Vec<f32>,
    /// Ids de material (`0xFFFF` = slot livre).
    pub materiais: Vec<u16>,
}

fn u32_em(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn u64_em(b: &[u8], o: usize) -> u64 {
    let mut x = [0u8; 8];
    x.copy_from_slice(&b[o..o + 8]);
    u64::from_le_bytes(x)
}

fn f32_em(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Contador de escrita gravado agora no arquivo.
fn contador_atual(caminho: &Path) -> std::io::Result<u64> {
    use std::io::Read;
    let mut cab = [0u8; 16];
    File::open(caminho)?.read_exact(&mut cab)?;
    Ok(u64_em(&cab, 8))
}

/// Lê um quadro de um arquivo de memória compartilhada (lendo o arquivo inteiro; o protocolo
/// seqlock é conferido pelo contador antes e depois).
pub fn read_frame(caminho: &Path) -> std::io::Result<SharedFrame> {
    use std::io::{Error, ErrorKind};
    for _ in 0..16 {
        let b = std::fs::read(caminho)?;
        if b.len() < SHM_HEADER_SIZE || &b[0..4] != SHM_MAGIC {
            return Err(Error::new(ErrorKind::InvalidData, "não é um arquivo EVSM"));
        }
        let versao = u32_em(&b, 4);
        if versao != SHM_LAYOUT_VERSION {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("layout v{versao} não suportado"),
            ));
        }
        let antes = u64_em(&b, 8);
        if antes % 2 == 1 {
            std::thread::yield_now();
            continue;
        }
        let n = u32_em(&b, 24) as usize;
        if SHM_HEADER_SIZE + n * SHM_BYTES_PER_PARTICLE > b.len() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("{n} partículas não cabem em {} bytes", b.len()),
            ));
        }
        let mut posicoes = Vec::with_capacity(3 * n);
        let mut temperaturas = Vec::with_capacity(n);
        for i in 0..n {
            let o = SHM_HEADER_SIZE + 16 * i;
            posicoes.extend([f32_em(&b, o), f32_em(&b, o + 4), f32_em(&b, o + 8)]);
            temperaturas.push(f32_em(&b, o + 12));
        }
        let base = SHM_HEADER_SIZE + 16 * n;
        let materiais = (0..n)
            .map(|i| u16::from_le_bytes([b[base + 2 * i], b[base + 2 * i + 1]]))
            .collect();
        let mut tempo = [0u8; 8];
        tempo.copy_from_slice(&b[40..48]);
        if contador_atual(caminho)? != antes {
            continue;
        }
        return Ok(SharedFrame {
            contador: antes,
            passo: u64_em(&b, 16),
            tempo_s: f64::from_le_bytes(tempo),
            posicoes,
            temperaturas,
            materiais,
        });
    }
    Err(Error::new(
        ErrorKind::WouldBlock,
        "o escritor não parou de escrever durante a leitura",
    ))
}
