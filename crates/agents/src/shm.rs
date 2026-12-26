//! Buffers do [`VecEnv`] num arquivo mapeado em memória (`memmap2`), para outro processo (Python,
//! C#, o ModBridge) ler observações e escrever ações sem cópia por gRPC.
//!
//! # Layout v1 (`EVAG`), little-endian
//!
//! | Deslocamento | Tipo | Campo |
//! | --- | --- | --- |
//! | 0 | `[u8; 4]` | assinatura `EVAG` |
//! | 4 | `u32` | versão do layout (1) |
//! | 8 | `u64` | contador de escrita da engine (seqlock: ímpar = escrevendo, par = pronto) |
//! | 16 | `u64` | passo do lote publicado |
//! | 24 | `u32` | N (instâncias) |
//! | 28 | `u32` | `obs_dim` |
//! | 32 | `u32` | `act_dim` |
//! | 36 | `u32` | reservado (0) |
//! | 40 | `u64` | contador de ações do cliente (incrementa depois de escrever as ações) |
//! | 48 | `u64` | deslocamento das observações |
//! | 56 | `u64` | deslocamento das ações |
//! | 64 | `u64` | deslocamento das recompensas |
//! | 72 | `u64` | deslocamento de `terminou` |
//! | 80 | `u64` | deslocamento de `truncado` |
//! | 88 | `u64` | tamanho total do arquivo |
//! | 96..128 | — | reservado (zeros) |
//!
//! Seções, cada uma alinhada a 64 bytes: observações `N × obs_dim` `f32`, ações `N × act_dim`
//! `f32`, recompensas `N` `f32`, `terminou` `N` `u8`, `truncado` `N` `u8`.
//!
//! Protocolo: o cliente escreve as ações e incrementa o contador de ações; a engine lê as ações
//! ([`SharedBuffers::read_actions`]), avança o lote e publica ([`SharedBuffers::publish`]): marca
//! o contador de escrita como ímpar, copia observações, recompensas e marcadores, grava o passo e
//! deixa o contador par. O leitor que vir o mesmo valor par antes e depois de copiar tem um
//! retrato consistente.

use crate::env::EnvError;
use crate::vec_env::VecEnv;
use memmap2::MmapRaw;
use std::fs::OpenOptions;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Assinatura do arquivo.
pub const SHM_MAGIC: [u8; 4] = *b"EVAG";
/// Versão do layout.
pub const SHM_VERSION: u32 = 1;
/// Tamanho do cabeçalho, bytes.
pub const SHM_HEADER: usize = 128;

const OFF_WRITE_COUNTER: usize = 8;
const OFF_STEP: usize = 16;
const OFF_ACTION_COUNTER: usize = 40;

fn align64(x: usize) -> usize {
    x.div_ceil(64) * 64
}

/// Deslocamentos e tamanhos das seções.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedLayout {
    /// Instâncias.
    pub n: usize,
    /// Componentes da observação.
    pub obs_dim: usize,
    /// Componentes da ação.
    pub act_dim: usize,
    /// Início das observações.
    pub obs: usize,
    /// Início das ações.
    pub actions: usize,
    /// Início das recompensas.
    pub rewards: usize,
    /// Início de `terminou`.
    pub terminated: usize,
    /// Início de `truncado`.
    pub truncated: usize,
    /// Tamanho total.
    pub total: usize,
}

impl SharedLayout {
    /// Layout para `n` instâncias.
    pub fn new(n: usize, obs_dim: usize, act_dim: usize) -> Self {
        let obs = SHM_HEADER;
        let actions = align64(obs + n * obs_dim * 4);
        let rewards = align64(actions + n * act_dim * 4);
        let terminated = align64(rewards + n * 4);
        let truncated = align64(terminated + n);
        let total = align64(truncated + n);
        Self {
            n,
            obs_dim,
            act_dim,
            obs,
            actions,
            rewards,
            terminated,
            truncated,
            total,
        }
    }
}

/// Os buffers de um lote num arquivo mapeado. O mapeamento é acessado só por ponteiros crus
/// (`MmapRaw`), porque outro processo escreve nele ao mesmo tempo.
pub struct SharedBuffers {
    map: MmapRaw,
    layout: SharedLayout,
}

impl std::fmt::Debug for SharedBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedBuffers")
            .field("layout", &self.layout)
            .finish()
    }
}

fn io_err(e: std::io::Error) -> EnvError {
    EnvError::State(format!("memória compartilhada: {e}"))
}

impl SharedBuffers {
    /// Cria (ou recria) o arquivo no tamanho do lote e escreve o cabeçalho.
    pub fn create(path: &Path, n: usize, obs_dim: usize, act_dim: usize) -> Result<Self, EnvError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io_err)?;
        }
        let layout = SharedLayout::new(n, obs_dim, act_dim);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(io_err)?;
        file.set_len(layout.total as u64).map_err(io_err)?;
        let map = MmapRaw::map_raw(&file).map_err(io_err)?;
        let mut me = Self { map, layout };
        let header = me.bytes_mut(0, layout.total);
        header.fill(0);
        header[0..4].copy_from_slice(&SHM_MAGIC);
        header[4..8].copy_from_slice(&SHM_VERSION.to_le_bytes());
        header[24..28].copy_from_slice(&(n as u32).to_le_bytes());
        header[28..32].copy_from_slice(&(obs_dim as u32).to_le_bytes());
        header[32..36].copy_from_slice(&(act_dim as u32).to_le_bytes());
        for (off, v) in [
            (48, layout.obs),
            (56, layout.actions),
            (64, layout.rewards),
            (72, layout.terminated),
            (80, layout.truncated),
            (88, layout.total),
        ] {
            header[off..off + 8].copy_from_slice(&(v as u64).to_le_bytes());
        }
        Ok(me)
    }

    /// Cria o arquivo no tamanho de um [`VecEnv`].
    pub fn create_for(path: &Path, env: &VecEnv) -> Result<Self, EnvError> {
        Self::create(path, env.len(), env.obs_dim(), env.act_dim())
    }

    /// Abre um arquivo existente e confere assinatura, versão e tamanhos.
    pub fn open(path: &Path) -> Result<Self, EnvError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(io_err)?;
        let map = MmapRaw::map_raw(&file).map_err(io_err)?;
        let len = map.len();
        let provisional = Self {
            map,
            layout: SharedLayout::new(0, 0, 0),
        };
        if len < SHM_HEADER {
            return Err(EnvError::State("arquivo menor que o cabeçalho".into()));
        }
        let head = provisional.bytes(0, SHM_HEADER);
        if head[0..4] != SHM_MAGIC {
            return Err(EnvError::State("arquivo sem a assinatura EVAG".into()));
        }
        let u32_at =
            |o: usize| u32::from_le_bytes([head[o], head[o + 1], head[o + 2], head[o + 3]]);
        let version = u32_at(4);
        if version != SHM_VERSION {
            return Err(EnvError::State(format!(
                "versão {version} do layout não suportada (esta engine lê a {SHM_VERSION})"
            )));
        }
        let layout = SharedLayout::new(
            u32_at(24) as usize,
            u32_at(28) as usize,
            u32_at(32) as usize,
        );
        if len < layout.total {
            return Err(EnvError::State(format!(
                "arquivo com {len} bytes, o layout pede {}",
                layout.total
            )));
        }
        Ok(Self {
            map: provisional.map,
            layout,
        })
    }

    /// O layout.
    pub fn layout(&self) -> &SharedLayout {
        &self.layout
    }

    fn bytes(&self, offset: usize, len: usize) -> &[u8] {
        assert!(offset + len <= self.map.len(), "fora do mapeamento");
        // SAFETY: faixa conferida dentro do mapeamento, que vive enquanto `self` viver. Outro
        // processo pode escrever ao mesmo tempo; o protocolo (seqlock) diz quando o conteúdo vale.
        unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(offset), len) }
    }

    fn bytes_mut(&mut self, offset: usize, len: usize) -> &mut [u8] {
        assert!(offset + len <= self.map.len(), "fora do mapeamento");
        // SAFETY: como em `bytes`; `&mut self` impede outra vista deste processo ao mesmo tempo.
        unsafe { std::slice::from_raw_parts_mut(self.map.as_mut_ptr().add(offset), len) }
    }

    fn counter(&self, offset: usize) -> &AtomicU64 {
        debug_assert!(offset + 8 <= SHM_HEADER && offset.is_multiple_of(8));
        // SAFETY: o ponteiro vem do mapeamento (não de uma referência), que começa alinhado à
        // página; os deslocamentos dos contadores são múltiplos de 8 dentro do cabeçalho, que só é
        // acessado por operações atômicas; a memória vive enquanto `self.map` viver.
        unsafe {
            let ptr = self.map.as_mut_ptr().add(offset) as *mut u64;
            AtomicU64::from_ptr(ptr)
        }
    }

    /// Contador de escrita da engine (par = retrato pronto).
    pub fn write_counter(&self) -> u64 {
        self.counter(OFF_WRITE_COUNTER).load(Ordering::Acquire)
    }

    /// Contador de ações do cliente.
    pub fn action_counter(&self) -> u64 {
        self.counter(OFF_ACTION_COUNTER).load(Ordering::Acquire)
    }

    /// Passo publicado.
    pub fn step(&self) -> u64 {
        self.counter(OFF_STEP).load(Ordering::Acquire)
    }

    /// Observações (`N × obs_dim`).
    pub fn observations(&self) -> &[f32] {
        let l = &self.layout;
        bytemuck::cast_slice(self.bytes(l.obs, l.n * l.obs_dim * 4))
    }

    /// Ações (`N × act_dim`).
    pub fn actions(&self) -> &[f32] {
        let l = &self.layout;
        bytemuck::cast_slice(self.bytes(l.actions, l.n * l.act_dim * 4))
    }

    /// Ações para escrita (lado do cliente). Depois de escrever, chame
    /// [`SharedBuffers::commit_actions`].
    pub fn actions_mut(&mut self) -> &mut [f32] {
        let l = self.layout;
        bytemuck::cast_slice_mut(self.bytes_mut(l.actions, l.n * l.act_dim * 4))
    }

    /// Marca as ações como escritas (lado do cliente) e devolve o novo contador.
    pub fn commit_actions(&self) -> u64 {
        self.counter(OFF_ACTION_COUNTER)
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    }

    /// Recompensas.
    pub fn rewards(&self) -> &[f32] {
        let l = &self.layout;
        bytemuck::cast_slice(self.bytes(l.rewards, l.n * 4))
    }

    /// `terminou` (0 ou 1).
    pub fn terminated(&self) -> &[u8] {
        let l = &self.layout;
        self.bytes(l.terminated, l.n)
    }

    /// `truncado` (0 ou 1).
    pub fn truncated(&self) -> &[u8] {
        let l = &self.layout;
        self.bytes(l.truncated, l.n)
    }

    fn check(&self, env: &VecEnv) -> Result<(), EnvError> {
        let l = &self.layout;
        if l.n != env.len() || l.obs_dim != env.obs_dim() || l.act_dim != env.act_dim() {
            return Err(EnvError::Mismatch(format!(
                "memória compartilhada para {}×({}, {}), lote {}×({}, {})",
                l.n,
                l.obs_dim,
                l.act_dim,
                env.len(),
                env.obs_dim(),
                env.act_dim()
            )));
        }
        Ok(())
    }

    /// Lado da engine: copia as ações do arquivo para o lote e devolve o contador de ações lido.
    pub fn read_actions(&self, env: &mut VecEnv) -> Result<u64, EnvError> {
        self.check(env)?;
        let c = self.action_counter();
        env.actions_mut().copy_from_slice(self.actions());
        Ok(c)
    }

    /// Lado da engine: publica observações, recompensas e marcadores do lote (seqlock).
    pub fn publish(&mut self, env: &VecEnv) -> Result<u64, EnvError> {
        self.check(env)?;
        let start = self.counter(OFF_WRITE_COUNTER).load(Ordering::Acquire);
        let writing = start | 1;
        self.counter(OFF_WRITE_COUNTER)
            .store(writing, Ordering::Release);
        let l = self.layout;
        let obs: &mut [f32] = bytemuck::cast_slice_mut(self.bytes_mut(l.obs, l.n * l.obs_dim * 4));
        obs.copy_from_slice(env.observations());
        let rew: &mut [f32] = bytemuck::cast_slice_mut(self.bytes_mut(l.rewards, l.n * 4));
        rew.copy_from_slice(env.rewards());
        self.bytes_mut(l.terminated, l.n)
            .copy_from_slice(env.terminated());
        self.bytes_mut(l.truncated, l.n)
            .copy_from_slice(env.truncated());
        self.counter(OFF_STEP).store(env.steps(), Ordering::Release);
        let done = writing.wrapping_add(1);
        self.counter(OFF_WRITE_COUNTER)
            .store(done, Ordering::Release);
        Ok(done)
    }

    /// Grava as páginas modificadas no disco (opcional: entre processos o mapeamento já é
    /// compartilhado; útil para inspecionar o arquivo depois).
    pub fn flush(&self) -> Result<(), EnvError> {
        self.map.flush().map_err(io_err)
    }
}
