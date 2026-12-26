//! Snapshot `*.evsnap`: estado completo do mundo (save de jogo, checkpoint, voltar no tempo no
//! editor, eras).
//!
//! Formato: contêiner `EVSN` (ver [`crate::format`]) com cabeçalho legível sem descomprimir
//! ([`SnapshotHeader`]) e corpo postcard + zstd ([`SnapshotData`]): a `Sim` inteira, materiais,
//! variáveis, relógio, clima, entidades vivas, câmeras, ações correntes e os blobs nomeados das
//! extensões (`lod`, `corpos`, `jogo`...). A cena autoral e a seção de jogo vão como texto RON.
//!
//! [`RewindBuffer`] guarda snapshots em anel na memória para "voltar no tempo" no editor.

use crate::entrada::Entrada;
use crate::error::{WorldError, WorldResult};
use crate::format::{decode_body, decode_header, encode_container, ron_text, write_bytes};
use crate::replay::InputEvent;
use crate::scene::{Scene, SceneEntity, SceneGame};
use crate::tarefa::Tarefa;
use crate::vars::Vars;
use crate::world::{
    ActionState, CHECKPOINTS_BLOB, CameraState, ENTRADAS_BLOB, LiveEntity, MARCAS_BLOB,
    PartesDoHash, World, encode_checkpoints, juntar_hash,
};
use crate::{climate::Climate, clock::WorldClock};
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::formato::{SIM_FORMAT_MINIMO, lendo};
use sim_core::{SIM_FORMAT_VERSION, Sim};
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// Versão atual do formato de snapshot.
pub const SNAPSHOT_FORMAT_VERSION: u32 = 1;
/// Cabeçalho mágico.
pub const SNAPSHOT_MAGIC: &[u8; 4] = b"EVSN";
/// Nível de compressão zstd dos snapshots em arquivo.
pub const SNAPSHOT_ZSTD_LEVEL: i32 = 3;

/// Cabeçalho (sem compressão: lista e linha do tempo leem só isto).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapshotHeader {
    /// Nome (era, checkpoint, save).
    pub nome: String,
    /// Versão do formato do snapshot.
    pub versao: u32,
    /// Versão do formato da simulação (`sim_core::SIM_FORMAT_VERSION`).
    pub versao_sim: u32,
    /// Versão da engine que gravou.
    pub versao_engine: String,
    /// Nome da cena.
    pub cena: String,
    /// Passo.
    pub passo: u64,
    /// Tempo de simulação, s.
    pub tempo_s: f64,
    /// Anos do mundo decorridos.
    pub anos_mundo: f64,
    /// Relógio legível.
    pub relogio: String,
    /// Partículas vivas.
    pub particulas: u32,
    /// Hash do estado do mundo.
    pub hash_estado: u64,
}

/// Corpo do snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SnapshotData {
    /// Cena autoral (RON).
    pub cena_ron: String,
    /// Caminho da cena no projeto.
    pub cena_caminho: Option<String>,
    /// Seção de jogo combinada (RON).
    pub game_ron: String,
    /// Simulação inteira.
    pub sim: Sim,
    /// Materiais.
    pub materiais: MaterialRegistry,
    /// Variáveis de jogo.
    pub vars: Vars,
    /// Relógio.
    pub relogio: WorldClock,
    /// Clima.
    pub clima: Climate,
    /// Entidades vivas.
    pub entidades: BTreeMap<String, LiveEntity>,
    /// Definições resolvidas das entidades vivas.
    #[serde(with = "ron_text")]
    pub defs: BTreeMap<String, SceneEntity>,
    /// Câmeras.
    pub cameras: CameraState,
    /// Ações correntes.
    pub acoes: BTreeMap<String, BTreeMap<String, ActionState>>,
    /// Próximo `BodyId` livre.
    pub proximo_corpo: u32,
    /// Estado das extensões, por nome.
    pub extensoes: BTreeMap<String, Vec<u8>>,
}

/// Snapshot completo.
#[derive(Clone, Debug)]
pub struct Snapshot {
    /// Cabeçalho.
    pub cabecalho: SnapshotHeader,
    /// Corpo.
    pub dados: SnapshotData,
}

impl Snapshot {
    /// Bytes do arquivo `.evsnap`.
    pub fn to_bytes(&self) -> WorldResult<Vec<u8>> {
        self.to_bytes_with_level(SNAPSHOT_ZSTD_LEVEL)
    }

    /// Bytes com nível de compressão escolhido (1 = rápido, para o anel em memória).
    pub fn to_bytes_with_level(&self, nivel: i32) -> WorldResult<Vec<u8>> {
        encode_container(
            SNAPSHOT_MAGIC,
            SNAPSHOT_FORMAT_VERSION,
            &self.cabecalho,
            &self.dados,
            nivel,
        )
    }

    /// Lê de bytes (com migração por versão).
    pub fn from_bytes(bytes: &[u8]) -> WorldResult<Self> {
        let (versao, mut cabecalho, corpo) =
            decode_header::<SnapshotHeader>(SNAPSHOT_MAGIC, "snapshot", bytes)?;
        if let Some(m) = Self::incompatibilidade(versao, &cabecalho) {
            return Err(WorldError::Formato(format!(
                "snapshot '{}' incompatível: {m}",
                cabecalho.nome
            )));
        }
        // os campos que nasceram depois da versão em que foi salvo ficam com o valor neutro
        let dados = lendo(cabecalho.versao_sim, || migrate_body(versao, corpo))?;
        cabecalho.versao_sim = SIM_FORMAT_VERSION;
        Ok(Self { cabecalho, dados })
    }

    /// Só o cabeçalho (sem descomprimir o corpo).
    pub fn read_header(bytes: &[u8]) -> WorldResult<(u32, SnapshotHeader)> {
        let (v, h, _) = decode_header::<SnapshotHeader>(SNAPSHOT_MAGIC, "snapshot", bytes)?;
        Ok((v, h))
    }

    /// Por que esta engine não abre um snapshot com este cabeçalho (`None` = abre). Serve para a tela
    /// de jogos salvos avisar sem tentar carregar.
    pub fn incompatibilidade(versao: u32, c: &SnapshotHeader) -> Option<String> {
        let sim_ok = (SIM_FORMAT_MINIMO..=SIM_FORMAT_VERSION).contains(&c.versao_sim);
        if !sim_ok || versao != SNAPSHOT_FORMAT_VERSION {
            return Some(format!(
                "salvo pela engine {} (simulação {}, formato {versao}); esta abre simulação {SIM_FORMAT_MINIMO} a {} e formato {SNAPSHOT_FORMAT_VERSION}. O arquivo não foi alterado",
                c.versao_engine, c.versao_sim, SIM_FORMAT_VERSION
            ));
        }
        None
    }

    /// Guarda ao lado um snapshot que esta engine não abre, antes de o nome ser reaproveitado: um
    /// jogo salvo de outra versão nunca é apagado por um salvamento novo.
    fn preservar_incompativel(caminho: &Path) -> WorldResult<()> {
        let Ok((v, c)) = Self::load_header(caminho) else {
            // não existe, ou não é um snapshot
            return Ok(());
        };
        if Self::incompatibilidade(v, &c).is_none() {
            return Ok(());
        }
        let nome = caminho
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let livre = (0..)
            .map(|k| caminho.with_file_name(format!("{nome}.sim{}-{k}.antigo", c.versao_sim)))
            .find(|p| !p.exists())
            .unwrap_or_else(|| caminho.with_extension("antigo"));
        std::fs::rename(caminho, &livre).map_err(|e| WorldError::io(caminho, e))?;
        tracing::warn!(
            "'{}' é de outra versão da engine e foi guardado como '{}'",
            caminho.display(),
            livre.display()
        );
        Ok(())
    }

    /// Grava em arquivo e devolve o tamanho em bytes. Um snapshot de versão incompatível com o mesmo
    /// nome é guardado ao lado (`.antigo`), não sobrescrito.
    pub fn save(&self, caminho: &Path) -> WorldResult<u64> {
        let b = self.to_bytes()?;
        Self::gravar_pronto(caminho, &b)?;
        Ok(b.len() as u64)
    }

    /// Grava os bytes de [`Snapshot::to_bytes`] com os mesmos cuidados de [`Snapshot::save`].
    pub fn gravar_pronto(caminho: &Path, bytes: &[u8]) -> WorldResult<()> {
        Self::preservar_incompativel(caminho)?;
        write_bytes(caminho, bytes)
    }

    /// Lê de arquivo.
    pub fn load(caminho: &Path) -> WorldResult<Self> {
        let b = std::fs::read(caminho).map_err(|e| WorldError::io(caminho, e))?;
        Self::from_bytes(&b)
    }

    /// Lê só o cabeçalho de um arquivo.
    pub fn load_header(caminho: &Path) -> WorldResult<(u32, SnapshotHeader)> {
        let b = std::fs::read(caminho).map_err(|e| WorldError::io(caminho, e))?;
        Self::read_header(&b)
    }
}

/// Corpo de qualquer versão conhecida → formato atual.
fn migrate_body(versao: u32, corpo: &[u8]) -> WorldResult<SnapshotData> {
    match versao {
        SNAPSHOT_FORMAT_VERSION => decode_body("snapshot", corpo),
        v => Err(WorldError::Versao {
            formato: "snapshot",
            versao: v,
            suportada: SNAPSHOT_FORMAT_VERSION,
        }),
    }
}

type Serializar = Box<dyn FnOnce() -> (Result<Vec<u8>, String>, Option<u64>) + Send>;

/// Estado de uma extensão capturado no passo, serializado depois.
pub struct EstadoAdiado(Serializar);

impl EstadoAdiado {
    /// Já serializado.
    pub fn pronto(bytes: Result<Vec<u8>, String>, hash: Option<u64>) -> Self {
        Self(Box::new(move || (bytes, hash)))
    }

    /// Serializa em outra thread: `f` leva a cópia do estado e devolve os bytes (os mesmos de
    /// `save_state`) e o hash (o mesmo de `state_hash`).
    pub fn depois(
        f: impl FnOnce() -> (Result<Vec<u8>, String>, Option<u64>) + Send + 'static,
    ) -> Self {
        Self(Box::new(f))
    }
}

impl std::fmt::Debug for EstadoAdiado {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EstadoAdiado")
    }
}

/// Cópia do estado do mundo tirada dentro de um passo ([`World::capturar`]).
#[derive(Debug)]
pub struct Captura<G: SceneGame> {
    pub(crate) nome: String,
    pub(crate) scene: Scene<G>,
    pub(crate) cena_caminho: Option<String>,
    pub(crate) game: G,
    pub(crate) sim: Sim,
    pub(crate) materiais: MaterialRegistry,
    pub(crate) vars: Vars,
    pub(crate) clock: WorldClock,
    pub(crate) climate: Climate,
    pub(crate) entities: BTreeMap<String, LiveEntity>,
    pub(crate) defs: BTreeMap<String, SceneEntity>,
    pub(crate) cameras: CameraState,
    pub(crate) acoes: BTreeMap<String, BTreeMap<String, ActionState>>,
    pub(crate) proximo_corpo: u32,
    pub(crate) checkpoints: BTreeMap<String, Checkpoint>,
    pub(crate) entradas: Vec<Entrada>,
    pub(crate) com_checkpoints: bool,
    pub(crate) extensoes: Vec<(String, EstadoAdiado)>,
}

impl<G: SceneGame> Captura<G> {
    /// Passo da captura.
    pub fn passo(&self) -> u64 {
        self.sim.step_index
    }

    /// Hash, textos e estado das extensões: a parte cara, em qualquer thread.
    pub fn finalizar(self) -> WorldResult<Snapshot> {
        let mut extensoes = BTreeMap::new();
        if self.com_checkpoints && !self.checkpoints.is_empty() {
            extensoes.insert(
                CHECKPOINTS_BLOB.to_string(),
                encode_checkpoints(&self.checkpoints)?,
            );
        }
        if !self.entradas.is_empty() {
            let b = postcard::to_allocvec(&self.entradas)
                .map_err(|e| WorldError::Formato(e.to_string()))?;
            extensoes.insert(ENTRADAS_BLOB.to_string(), b);
        }
        let b = postcard::to_allocvec(&self.materiais.marcas())
            .map_err(|e| WorldError::Formato(e.to_string()))?;
        extensoes.insert(MARCAS_BLOB.to_string(), b);
        let mut hashes: Vec<(String, u64)> = Vec::new();
        for (nome, estado) in self.extensoes {
            let (bytes, hash) = (estado.0)();
            let bytes = bytes.map_err(|m| WorldError::Mundo(format!("extensão '{nome}': {m}")))?;
            if let Some(h) = hash {
                hashes.push((nome.clone(), h));
            }
            extensoes.insert(nome, bytes);
        }
        let hash_estado = juntar_hash(
            &PartesDoHash {
                sim: &self.sim,
                vars: &self.vars,
                clock: &self.clock,
                climate: &self.climate,
                acoes: &self.acoes,
                entidades: self.entities.len(),
                checkpoints: &self.checkpoints,
                entradas: &self.entradas,
            },
            hashes.iter().map(|(n, h)| (n.as_str(), *h)),
        );
        let cabecalho = SnapshotHeader {
            nome: self.nome,
            versao: SNAPSHOT_FORMAT_VERSION,
            versao_sim: SIM_FORMAT_VERSION,
            versao_engine: crate::ENGINE_VERSION.to_string(),
            cena: self.scene.nome.clone(),
            passo: self.sim.step_index,
            tempo_s: self.sim.time,
            anos_mundo: self.clock.world_years(),
            relogio: self.clock.label(),
            particulas: self.sim.particles.alive_count() as u32,
            hash_estado,
        };
        let dados = SnapshotData {
            cena_ron: self.scene.to_ron_string()?,
            cena_caminho: self.cena_caminho,
            game_ron: crate::format::ron_options()
                .to_string(&self.game)
                .map_err(|e| WorldError::Formato(e.to_string()))?,
            sim: self.sim,
            materiais: self.materiais,
            vars: self.vars,
            relogio: self.clock,
            clima: self.climate,
            entidades: self.entities,
            defs: self.defs,
            cameras: self.cameras,
            acoes: self.acoes,
            proximo_corpo: self.proximo_corpo,
            extensoes,
        };
        Ok(Snapshot { cabecalho, dados })
    }
}

/// Snapshot nomeado em memória: terminado numa tarefa e comprimido uma vez só, na primeira vez que
/// vai junto de outro snapshot.
#[derive(Clone, Debug)]
pub(crate) struct Checkpoint {
    tarefa: Tarefa<WorldResult<Snapshot>>,
    bytes: Arc<OnceLock<Vec<u8>>>,
}

impl Checkpoint {
    pub(crate) fn nova<G: SceneGame>(c: Captura<G>) -> Self {
        Self {
            tarefa: Tarefa::nova(move || {
                c.finalizar()
                    .inspect_err(|e| tracing::warn!("checkpoint: {e}"))
            }),
            bytes: Arc::default(),
        }
    }

    pub(crate) fn pronto(s: Snapshot) -> Self {
        Self {
            tarefa: Tarefa::feita(Ok(s)),
            bytes: Arc::default(),
        }
    }

    /// O snapshot, esperando a tarefa se preciso.
    pub(crate) fn snapshot(&self) -> Option<&Snapshot> {
        self.tarefa.esperar()?.as_ref().ok()
    }

    pub(crate) fn bytes(&self) -> WorldResult<&[u8]> {
        if self.bytes.get().is_none() {
            let s = self
                .snapshot()
                .ok_or_else(|| WorldError::Mundo("checkpoint ilegível".into()))?;
            let _ = self.bytes.set(s.to_bytes_with_level(1)?);
        }
        Ok(self.bytes.get().map(Vec::as_slice).unwrap_or_default())
    }
}

/// Capturas esperando compressão além das quais o anel pula uma: a memória não cresce se a
/// máquina não acompanha. Voltar no tempo só parte de um ponto mais antigo.
const PENDENTES_MAX: usize = 3;

/// Snapshots automáticos em anel para voltar no tempo: guarda `capacidade` snapshots, um a cada
/// `a_cada` passos, mais as entradas aplicadas desde o mais antigo; voltar = restaurar o mais
/// próximo anterior e simular de novo até o passo pedido (determinístico). No passo só se copia o
/// estado; hash, texto e compressão saem numa tarefa.
#[derive(Clone, Debug)]
pub struct RewindBuffer {
    capacidade: usize,
    a_cada: u64,
    snaps: VecDeque<(u64, Tarefa<WorldResult<Vec<u8>>>)>,
    entradas: Vec<(u64, InputEvent)>,
}

impl RewindBuffer {
    /// Anel com `capacidade` snapshots, um a cada `a_cada` passos.
    pub fn new(capacidade: usize, a_cada: u64) -> Self {
        Self {
            capacidade: capacidade.max(1),
            a_cada: a_cada.max(1),
            snaps: VecDeque::new(),
            entradas: Vec::new(),
        }
    }

    /// Registra uma entrada aplicada no passo corrente (antes do `step`).
    pub fn record_input(&mut self, passo: u64, entrada: InputEvent) {
        self.entradas.push((passo, entrada));
    }

    /// Chamar depois de cada passo: grava um snapshot quando o passo é múltiplo de `a_cada`.
    pub fn after_step<G: SceneGame>(&mut self, world: &World<G>) -> WorldResult<()> {
        let passo = world.sim.step_index;
        if !passo.is_multiple_of(self.a_cada) || self.snaps.back().is_some_and(|(p, _)| *p == passo)
        {
            return Ok(());
        }
        let pendentes = self.snaps.iter().filter(|(_, t)| !t.pronta()).count();
        if pendentes >= PENDENTES_MAX {
            return Ok(());
        }
        self.capture(world)
    }

    /// Grava um snapshot agora.
    pub fn capture<G: SceneGame>(&mut self, world: &World<G>) -> WorldResult<()> {
        let passo = world.sim.step_index;
        let c = world.capturar("rewind");
        let b = Tarefa::nova(move || c.finalizar()?.to_bytes_with_level(1));
        self.snaps.retain(|(p, _)| *p < passo);
        self.snaps.push_back((passo, b));
        while self.snaps.len() > self.capacidade {
            self.snaps.pop_front();
        }
        if let Some((mais_antigo, _)) = self.snaps.front() {
            let m = *mais_antigo;
            self.entradas.retain(|(p, _)| *p >= m);
        }
        Ok(())
    }

    /// Volta `passos` passos. Devolve o passo alcançado.
    pub fn rewind<G: SceneGame>(&mut self, world: &mut World<G>, passos: u64) -> WorldResult<u64> {
        let alvo = world.sim.step_index.saturating_sub(passos);
        let Some((passo_snap, tarefa)) = self.snaps.iter().rev().find(|(p, _)| *p <= alvo).cloned()
        else {
            return Err(WorldError::Mundo(format!(
                "não há snapshot até o passo {alvo} (o mais antigo é {})",
                self.snaps
                    .front()
                    .map_or("nenhum".to_string(), |(p, _)| p.to_string())
            )));
        };
        let snap = match tarefa.esperar() {
            Some(Ok(b)) => Snapshot::from_bytes(b)?,
            Some(Err(e)) => return Err(WorldError::Mundo(e.to_string())),
            None => return Err(WorldError::Mundo("snapshot do histórico perdido".into())),
        };
        world.restore(&snap)?;
        let mut k = self.entradas.partition_point(|(p, _)| *p < passo_snap);
        while world.sim.step_index < alvo {
            while k < self.entradas.len() && self.entradas[k].0 == world.sim.step_index {
                let e = self.entradas[k].1.clone();
                world.apply_input(&e)?;
                k += 1;
            }
            world.step();
        }
        self.snaps.retain(|(p, _)| *p <= alvo);
        self.entradas.retain(|(p, _)| *p < alvo);
        Ok(world.sim.step_index)
    }

    /// Passos que têm snapshot guardado.
    pub fn steps(&self) -> Vec<u64> {
        self.snaps.iter().map(|(p, _)| *p).collect()
    }

    /// Memória usada pelos snapshots já comprimidos, bytes.
    pub fn memory_bytes(&self) -> usize {
        self.snaps
            .iter()
            .filter_map(|(_, t)| t.ver()?.as_ref().ok())
            .map(Vec::len)
            .sum()
    }

    /// Esvazia.
    pub fn clear(&mut self) {
        self.snaps.clear();
        self.entradas.clear();
    }
}
