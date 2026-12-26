//! Banco de assets de um projeto: importação sob demanda, cache binário e observador de
//! arquivos (docs/CONTRACTS.md §6).
//!
//! - Origens aceitas: `.glb`/`.gltf` (voxelizados), `.osim` (corpo do OpenSim), `.mhm`
//!   (parâmetros do MPFB num `BodyDef` sem ossos, para o gerador de corpos do `bodies`),
//!   `*.sdf.ron` ([`generators::SdfSpec`]) e `*.gen.ron` ([`generators::GeneratorSpec`]).
//! - Cache: `<projeto>/.evengia/cache/particles/<blake3>.evpart` = `EVPA` + versão do cache
//!   (u32 LE) + versão do asset (u32 LE) + `zstd(postcard(ParticleAsset))`. A chave é o blake3
//!   do conteúdo da origem (e dos buffers externos de um `.gltf`) + versão do importador +
//!   versões de formato + opções de importação; mudar qualquer um invalida o cache. Quando a
//!   chave de um caminho muda, o arquivo de cache antigo é apagado.
//! - Observador: [`AssetWatcher`] (notify + debounce) produz [`AssetChanged`] para quem tem
//!   cenas abertas recarregar ([`AssetDatabase::reload_changed`]).

use crate::error::ImportError;
use crate::mhm::load_mhm;
use crate::osim::{OsimOptions, load_osim};
use crate::scene::import_gltf;
use crate::voxel::VoxelOptions;
use bodies::BodyDef;
use generators::{GeneratorSpec, ParticleAsset, SdfSpec};
use notify::Watcher;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Versão do importador (entra na chave do cache). 2 = glTF com a frente em -Z, sem colisores nem níveis
/// de detalhe, igual ao [`crate::modelo`].
pub const IMPORTER_VERSION: u32 = 2;
/// Cabeçalho do arquivo de cache.
pub const CACHE_MAGIC: [u8; 4] = *b"EVPA";
/// Versão do layout do arquivo de cache.
pub const CACHE_FORMAT_VERSION: u32 = 1;
/// Pasta do cache relativa ao projeto.
pub const CACHE_DIR: &str = ".evengia/cache/particles";
/// Extensões observadas.
pub const WATCHED_EXTENSIONS: [&str; 13] = [
    "glb", "gltf", "bin", "osim", "mhm", "ron", "fbx", "obj", "mtl", "blend", "png", "jpg", "jpeg",
];

/// Opções de importação (entram na chave do cache).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportOptions {
    /// Voxelização de malhas.
    pub voxel: VoxelOptions,
    /// Conversão de modelos OpenSim.
    pub osim: OsimOptions,
}

/// Tipo de origem pela extensão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// `.glb` ou `.gltf`.
    Gltf,
    /// `.osim`.
    Osim,
    /// `.mhm`.
    Mhm,
    /// `*.sdf.ron`.
    Sdf,
    /// `*.gen.ron`.
    Generator,
}

/// Tipo de origem de um caminho (`None` = sem importador).
pub fn source_kind(path: &Path) -> Option<SourceKind> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    if name.ends_with(".glb") || name.ends_with(".gltf") {
        Some(SourceKind::Gltf)
    } else if name.ends_with(".osim") {
        Some(SourceKind::Osim)
    } else if name.ends_with(".mhm") {
        Some(SourceKind::Mhm)
    } else if name.ends_with(".sdf.ron") {
        Some(SourceKind::Sdf)
    } else if name.ends_with(".gen.ron") {
        Some(SourceKind::Generator)
    } else {
        None
    }
}

fn asset_name(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let lower = name.to_lowercase();
    for ext in [".sdf.ron", ".gen.ron", ".glb", ".gltf", ".osim", ".mhm"] {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name
}

/// Arquivos externos (buffers não embutidos) de um `.gltf`, relativos à pasta dele.
fn gltf_external_files(json: &[u8]) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for key in ["buffers", "images"] {
        if let Some(arr) = v.get(key).and_then(|b| b.as_array()) {
            for b in arr {
                if let Some(uri) = b.get("uri").and_then(|u| u.as_str())
                    && !uri.starts_with("data:")
                {
                    out.push(uri.replace("%20", " "));
                }
            }
        }
    }
    out
}

/// Importa um arquivo para asset de partículas, sem cache.
pub fn import_file(path: &Path, opts: &ImportOptions) -> Result<ParticleAsset, ImportError> {
    let kind = source_kind(path).ok_or_else(|| ImportError::UnsupportedFormat(path.into()))?;
    let name = asset_name(path);
    let read_text = || std::fs::read_to_string(path).map_err(|e| ImportError::io(path, e));
    let mut asset = match kind {
        SourceKind::Gltf => import_gltf(path)?.to_particle_asset(&name, &opts.voxel)?,
        SourceKind::Osim => {
            let model = load_osim(path)?;
            let mut a = ParticleAsset::new(&name);
            a.bodies.push(model.to_body_def(&opts.osim)?);
            a
        }
        SourceKind::Mhm => {
            let mhm = load_mhm(path)?;
            let mut a = ParticleAsset::new(&name);
            a.bodies.push(BodyDef {
                version: bodies::BODY_FORMAT_VERSION,
                name: if mhm.name.is_empty() {
                    name.clone()
                } else {
                    mhm.name.clone()
                },
                params: mhm.to_body_params(),
                ..BodyDef::default()
            });
            a
        }
        SourceKind::Sdf => SdfSpec::from_ron(&read_text()?)?.build()?,
        SourceKind::Generator => GeneratorSpec::from_ron(&read_text()?)?.build()?,
    };
    if asset.name.is_empty() {
        asset.name = name;
    }
    asset.version = generators::ASSET_FORMAT_VERSION;
    asset.validate()?;
    Ok(asset)
}

/// Chave de cache (hex do blake3).
pub fn cache_key(sources: &[&[u8]], opts: &ImportOptions) -> Result<String, ImportError> {
    let mut h = blake3::Hasher::new();
    h.update(b"evengia-import");
    h.update(&IMPORTER_VERSION.to_le_bytes());
    h.update(&CACHE_FORMAT_VERSION.to_le_bytes());
    h.update(&generators::ASSET_FORMAT_VERSION.to_le_bytes());
    let o = postcard::to_allocvec(opts).map_err(|e| ImportError::Cache(e.to_string()))?;
    h.update(&(o.len() as u64).to_le_bytes());
    h.update(&o);
    for s in sources {
        h.update(&(s.len() as u64).to_le_bytes());
        h.update(s);
    }
    Ok(h.finalize().to_hex().to_string())
}

/// Codifica um asset no formato do cache.
pub fn encode_asset(asset: &ParticleAsset) -> Result<Vec<u8>, ImportError> {
    let body = postcard::to_allocvec(asset).map_err(|e| ImportError::Cache(e.to_string()))?;
    let packed =
        zstd::encode_all(body.as_slice(), 3).map_err(|e| ImportError::Cache(e.to_string()))?;
    let mut out = Vec::with_capacity(12 + packed.len());
    out.extend_from_slice(&CACHE_MAGIC);
    out.extend_from_slice(&CACHE_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&generators::ASSET_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&packed);
    Ok(out)
}

/// Decodifica um arquivo de cache.
pub fn decode_asset(bytes: &[u8]) -> Result<ParticleAsset, ImportError> {
    if bytes.len() < 12 || bytes[..4] != CACHE_MAGIC {
        return Err(ImportError::Cache("cabeçalho EVPA ausente".into()));
    }
    let word = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let (cv, av) = (word(4), word(8));
    if cv != CACHE_FORMAT_VERSION || av != generators::ASSET_FORMAT_VERSION {
        return Err(ImportError::Cache(format!(
            "versão {cv}/{av} diferente da atual {CACHE_FORMAT_VERSION}/{}",
            generators::ASSET_FORMAT_VERSION
        )));
    }
    let body = zstd::decode_all(&bytes[12..]).map_err(|e| ImportError::Cache(e.to_string()))?;
    postcard::from_bytes(&body).map_err(|e| ImportError::Cache(e.to_string()))
}

/// De onde veio o asset devolvido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadOrigin {
    /// Já estava na memória com a mesma chave.
    Memoria,
    /// Lido do cache em disco.
    CacheDisco,
    /// Importado da origem (e gravado no cache).
    Importado,
}

/// Resultado de [`AssetDatabase::load_info`].
#[derive(Clone, Debug)]
pub struct LoadedAsset {
    /// Asset.
    pub asset: Arc<ParticleAsset>,
    /// Origem.
    pub origin: LoadOrigin,
    /// Chave do cache.
    pub key: String,
    /// Caminho relativo normalizado (`/`).
    pub path: String,
}

#[derive(Clone, Debug)]
struct Entry {
    key: String,
    asset: Arc<ParticleAsset>,
    deps: Vec<String>,
}

/// Banco de assets de uma pasta de projeto.
#[derive(Debug)]
pub struct AssetDatabase {
    root: PathBuf,
    cache_dir: PathBuf,
    options: ImportOptions,
    entries: Mutex<BTreeMap<String, Entry>>,
}

/// Normaliza um caminho relativo (`\` → `/`, sem `./`).
pub fn normalize_rel(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    s.trim_start_matches("./").to_string()
}

impl AssetDatabase {
    /// Abre o banco na pasta do projeto, com opções padrão.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, ImportError> {
        Self::with_options(root, ImportOptions::default())
    }

    /// Abre o banco com opções de importação.
    pub fn with_options(
        root: impl AsRef<Path>,
        options: ImportOptions,
    ) -> Result<Self, ImportError> {
        let root =
            std::path::absolute(root.as_ref()).map_err(|e| ImportError::io(root.as_ref(), e))?;
        if !root.is_dir() {
            return Err(ImportError::io(
                &root,
                std::io::Error::new(std::io::ErrorKind::NotFound, "pasta do projeto não existe"),
            ));
        }
        let cache_dir = CACHE_DIR.split('/').fold(root.clone(), |p, c| p.join(c));
        Ok(Self {
            root,
            cache_dir,
            options,
            entries: Mutex::new(BTreeMap::new()),
        })
    }

    /// Pasta do projeto.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Pasta do cache.
    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Opções de importação.
    pub fn options(&self) -> &ImportOptions {
        &self.options
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Caminho do arquivo de cache de uma chave.
    pub fn cache_path(&self, key: &str) -> PathBuf {
        self.cache_dir.join(format!("{key}.evpart"))
    }

    /// Lê a origem e as dependências; devolve (bytes por arquivo, dependências relativas).
    fn read_sources(&self, rel: &str) -> Result<(Vec<Vec<u8>>, Vec<String>), ImportError> {
        let path = self.root.join(rel);
        let main = std::fs::read(&path).map_err(|e| ImportError::io(&path, e))?;
        let mut deps = Vec::new();
        let mut all = vec![main];
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gltf"))
        {
            let dir = Path::new(rel).parent().unwrap_or(Path::new(""));
            for f in gltf_external_files(&all[0]) {
                let dep_rel = normalize_rel(&dir.join(&f));
                let dp = self.root.join(&dep_rel);
                let bytes = std::fs::read(&dp).map_err(|e| ImportError::io(&dp, e))?;
                all.push(bytes);
                deps.push(dep_rel);
            }
        }
        Ok((all, deps))
    }

    /// Carrega um asset (importa sob demanda; usa memória e cache em disco).
    pub fn load(&self, rel_path: impl AsRef<Path>) -> Result<Arc<ParticleAsset>, ImportError> {
        self.load_info(rel_path).map(|l| l.asset)
    }

    /// Carrega e informa de onde veio.
    pub fn load_info(&self, rel_path: impl AsRef<Path>) -> Result<LoadedAsset, ImportError> {
        let rel = normalize_rel(rel_path.as_ref());
        let (sources, deps) = self.read_sources(&rel)?;
        let refs: Vec<&[u8]> = sources.iter().map(Vec::as_slice).collect();
        let key = cache_key(&refs, &self.options)?;
        let old_key = {
            let entries = self.entries();
            match entries.get(&rel) {
                Some(e) if e.key == key => {
                    return Ok(LoadedAsset {
                        asset: e.asset.clone(),
                        origin: LoadOrigin::Memoria,
                        key,
                        path: rel,
                    });
                }
                Some(e) => Some(e.key.clone()),
                None => None,
            }
        };
        let cache_file = self.cache_path(&key);
        let mut origin = LoadOrigin::CacheDisco;
        let cached = match std::fs::read(&cache_file) {
            Ok(bytes) => match decode_asset(&bytes) {
                Ok(a) => Some(a),
                Err(e) => {
                    tracing::warn!("cache {} descartado: {e}", cache_file.display());
                    None
                }
            },
            Err(_) => None,
        };
        let asset = match cached {
            Some(a) => a,
            None => {
                origin = LoadOrigin::Importado;
                let a = import_file(&self.root.join(&rel), &self.options)?;
                self.write_cache(&cache_file, &a)?;
                a
            }
        };
        if let Some(old) = old_key
            && old != key
        {
            let _ = std::fs::remove_file(self.cache_path(&old));
        }
        let asset = Arc::new(asset);
        self.entries().insert(
            rel.clone(),
            Entry {
                key: key.clone(),
                asset: asset.clone(),
                deps,
            },
        );
        Ok(LoadedAsset {
            asset,
            origin,
            key,
            path: rel,
        })
    }

    fn write_cache(&self, file: &Path, asset: &ParticleAsset) -> Result<(), ImportError> {
        std::fs::create_dir_all(&self.cache_dir)
            .map_err(|e| ImportError::io(&self.cache_dir, e))?;
        let bytes = encode_asset(asset)?;
        let tmp = file.with_extension("evpart.tmp");
        std::fs::write(&tmp, &bytes).map_err(|e| ImportError::io(&tmp, e))?;
        std::fs::rename(&tmp, file).map_err(|e| ImportError::io(file, e))?;
        Ok(())
    }

    /// O caminho está carregado na memória.
    pub fn is_loaded(&self, rel_path: impl AsRef<Path>) -> bool {
        self.entries()
            .contains_key(&normalize_rel(rel_path.as_ref()))
    }

    /// Caminhos carregados, em ordem.
    pub fn loaded_paths(&self) -> Vec<String> {
        self.entries().keys().cloned().collect()
    }

    /// Tira um caminho da memória (o cache em disco continua válido para a mesma origem).
    pub fn invalidate(&self, rel_path: impl AsRef<Path>) {
        self.entries().remove(&normalize_rel(rel_path.as_ref()));
    }

    /// Apaga todos os arquivos de cache; devolve quantos.
    pub fn clear_cache(&self) -> Result<usize, ImportError> {
        let mut n = 0;
        let Ok(rd) = std::fs::read_dir(&self.cache_dir) else {
            return Ok(0);
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "evpart") {
                std::fs::remove_file(&p).map_err(|err| ImportError::io(&p, err))?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// Caminhos carregados afetados por uma mudança em `rel` (ele mesmo ou um `.gltf` que usa
    /// `rel` como buffer externo).
    pub fn dependents(&self, rel_path: impl AsRef<Path>) -> Vec<String> {
        let rel = normalize_rel(rel_path.as_ref());
        self.entries()
            .iter()
            .filter(|(k, e)| **k == rel || e.deps.contains(&rel))
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// Reage a um evento do observador: recarrega os assets carregados afetados (ou tira da
    /// memória se a origem foi removida). Devolve `(caminho, resultado)` por asset afetado.
    pub fn reload_changed(
        &self,
        ev: &AssetChanged,
    ) -> Vec<(String, Result<Arc<ParticleAsset>, ImportError>)> {
        let affected = self.dependents(&ev.path);
        let mut out = Vec::new();
        for rel in affected {
            if ev.kind == ChangeKind::Removido && normalize_rel(&ev.path) == rel {
                self.invalidate(&rel);
                continue;
            }
            let r = self.load(&rel);
            out.push((rel, r));
        }
        out
    }

    /// Começa a observar a pasta do projeto.
    pub fn watch(&self, debounce: Duration) -> Result<AssetWatcher, ImportError> {
        AssetWatcher::new(&self.root, debounce)
    }
}

/// Tipo de mudança.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Criado ou alterado.
    Alterado,
    /// Removido.
    Removido,
}

/// Arquivo de asset criado, alterado ou removido (caminho relativo ao projeto, com `/`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetChanged {
    /// Caminho relativo.
    pub path: PathBuf,
    /// Tipo de mudança.
    pub kind: ChangeKind,
}

/// Observador da pasta do projeto com debounce.
pub struct AssetWatcher {
    rx: Receiver<AssetChanged>,
    _watcher: notify::RecommendedWatcher,
}

impl std::fmt::Debug for AssetWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetWatcher").finish_non_exhaustive()
    }
}

fn accept_path(root: &Path, p: &Path) -> bool {
    if let Ok(rel) = p.strip_prefix(root)
        && rel
            .components()
            .next()
            .is_some_and(|c| c.as_os_str() == ".evengia")
    {
        return false;
    }
    let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
        return false;
    };
    if name.starts_with('.') || name.ends_with('~') || name.ends_with(".tmp") {
        return false;
    }
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| WATCHED_EXTENSIONS.contains(&e.as_str()))
}

fn debounce_loop(
    raw: Receiver<notify::Result<notify::Event>>,
    tx: Sender<AssetChanged>,
    root: PathBuf,
    debounce: Duration,
) {
    let mut pending: BTreeMap<PathBuf, Instant> = BTreeMap::new();
    loop {
        let now = Instant::now();
        let timeout = pending
            .values()
            .map(|t| debounce.saturating_sub(now.duration_since(*t)))
            .min()
            .unwrap_or(Duration::from_millis(250))
            .max(Duration::from_millis(5));
        let disconnected = match raw.recv_timeout(timeout) {
            Ok(Ok(ev)) => {
                use notify::EventKind;
                if matches!(
                    ev.kind,
                    EventKind::Create(_)
                        | EventKind::Modify(_)
                        | EventKind::Remove(_)
                        | EventKind::Any
                ) {
                    for p in ev.paths {
                        if accept_path(&root, &p) {
                            pending.insert(p, Instant::now());
                        }
                    }
                }
                false
            }
            Ok(Err(e)) => {
                tracing::warn!("observador de arquivos: {e}");
                false
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => true,
        };
        let now = Instant::now();
        let ready: Vec<PathBuf> = pending
            .iter()
            .filter(|(_, t)| disconnected || now.duration_since(**t) >= debounce)
            .map(|(p, _)| p.clone())
            .collect();
        for p in ready {
            pending.remove(&p);
            let kind = if p.exists() {
                ChangeKind::Alterado
            } else {
                ChangeKind::Removido
            };
            let rel = p.strip_prefix(&root).map(Path::to_path_buf).unwrap_or(p);
            let path = PathBuf::from(normalize_rel(&rel));
            if tx.send(AssetChanged { path, kind }).is_err() {
                return;
            }
        }
        if disconnected {
            return;
        }
    }
}

impl AssetWatcher {
    /// Observa `root` recursivamente (exceto `.evengia/`), juntando eventos do mesmo arquivo
    /// que chegam com menos de `debounce` de intervalo.
    pub fn new(root: &Path, debounce: Duration) -> Result<Self, ImportError> {
        let root = std::path::absolute(root).map_err(|e| ImportError::io(root, e))?;
        let (raw_tx, raw_rx) = channel::<notify::Result<notify::Event>>();
        let mut watcher =
            notify::recommended_watcher(raw_tx).map_err(|e| ImportError::Watch(e.to_string()))?;
        watcher
            .watch(&root, notify::RecursiveMode::Recursive)
            .map_err(|e| ImportError::Watch(e.to_string()))?;
        let (tx, rx) = channel();
        let r = root.clone();
        std::thread::Builder::new()
            .name("evengia-watcher".into())
            .spawn(move || debounce_loop(raw_rx, tx, r, debounce))
            .map_err(|e| ImportError::Watch(e.to_string()))?;
        Ok(Self {
            rx,
            _watcher: watcher,
        })
    }

    /// Espera o próximo evento até `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<AssetChanged> {
        self.rx.recv_timeout(timeout).ok()
    }

    /// Próximo evento, se já houver.
    pub fn try_recv(&self) -> Option<AssetChanged> {
        self.rx.try_recv().ok()
    }

    /// Todos os eventos pendentes.
    pub fn drain(&self) -> Vec<AssetChanged> {
        self.rx.try_iter().collect()
    }
}
