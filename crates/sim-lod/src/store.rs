//! Streaming de regiões em disco: `region_<x>_<y>_<z>.evreg` = cabeçalho `EVRG` + versão (u32
//! LE) + tamanho sem compressão (u64 LE) + corpo postcard comprimido com zstd.

use crate::error::LodError;
use crate::region::RegionCoord;
use crate::summary::{REGION_FORMAT_VERSION, RegionSummary};
use std::path::{Path, PathBuf};

/// Assinatura dos arquivos de região.
pub const REGION_MAGIC: [u8; 4] = *b"EVRG";
/// Tamanho do cabeçalho, bytes.
pub const REGION_HEADER_LEN: usize = 16;

/// Codifica um resumo no formato `.evreg`.
pub fn encode_region(s: &RegionSummary, level: i32) -> Result<Vec<u8>, LodError> {
    let body = postcard::to_allocvec(s).map_err(|e| LodError::Encode(e.to_string()))?;
    let packed = zstd::encode_all(&body[..], level).map_err(|e| LodError::Encode(e.to_string()))?;
    let mut out = Vec::with_capacity(REGION_HEADER_LEN + packed.len());
    out.extend_from_slice(&REGION_MAGIC);
    out.extend_from_slice(&REGION_FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(body.len() as u64).to_le_bytes());
    out.extend_from_slice(&packed);
    Ok(out)
}

/// Decodifica um `.evreg` (com migração de versões antigas quando houver).
pub fn decode_region(bytes: &[u8]) -> Result<RegionSummary, LodError> {
    if bytes.len() < REGION_HEADER_LEN || bytes[..4] != REGION_MAGIC {
        return Err(LodError::BadMagic);
    }
    let mut v = [0u8; 4];
    v.copy_from_slice(&bytes[4..8]);
    let version = u32::from_le_bytes(v);
    let mut l = [0u8; 8];
    l.copy_from_slice(&bytes[8..16]);
    let len = u64::from_le_bytes(l) as usize;
    let body = zstd::decode_all(&bytes[REGION_HEADER_LEN..])
        .map_err(|e| LodError::Decode(e.to_string()))?;
    if body.len() != len {
        return Err(LodError::Decode(format!(
            "tamanho do corpo {} difere do cabeçalho {len}",
            body.len()
        )));
    }
    migrate_region(version, &body)
}

/// Converte o corpo de uma versão do formato para o [`RegionSummary`] atual.
pub fn migrate_region(version: u32, body: &[u8]) -> Result<RegionSummary, LodError> {
    match version {
        REGION_FORMAT_VERSION => {
            let mut s: RegionSummary =
                postcard::from_bytes(body).map_err(|e| LodError::Decode(e.to_string()))?;
            s.version = REGION_FORMAT_VERSION;
            Ok(s)
        }
        v => Err(LodError::UnsupportedVersion {
            found: v,
            supported: REGION_FORMAT_VERSION,
        }),
    }
}

/// Pasta de regiões salvas.
#[derive(Clone, Debug)]
pub struct RegionStore {
    dir: PathBuf,
    /// Nível de compressão zstd (1..19).
    pub level: i32,
}

impl RegionStore {
    /// Abre (e cria, se preciso) a pasta.
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self, LodError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir).map_err(|e| LodError::Io {
            path: dir.clone(),
            source: e,
        })?;
        Ok(Self { dir, level: 3 })
    }

    /// Pasta.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Caminho do arquivo da região.
    pub fn path_of(&self, c: RegionCoord) -> PathBuf {
        self.dir.join(c.file_name())
    }

    /// Há arquivo salvo para a região.
    pub fn exists(&self, c: RegionCoord) -> bool {
        self.path_of(c).is_file()
    }

    /// Salva (escreve num temporário e renomeia, para não deixar arquivo pela metade).
    pub fn save(&self, s: &RegionSummary) -> Result<PathBuf, LodError> {
        let bytes = encode_region(s, self.level)?;
        let path = self.path_of(s.coord);
        let tmp = path.with_extension("evreg.tmp");
        std::fs::write(&tmp, &bytes).map_err(|e| LodError::Io {
            path: tmp.clone(),
            source: e,
        })?;
        std::fs::rename(&tmp, &path).map_err(|e| LodError::Io {
            path: path.clone(),
            source: e,
        })?;
        Ok(path)
    }

    /// Carrega a região (None se não houver arquivo).
    pub fn load(&self, c: RegionCoord) -> Result<Option<RegionSummary>, LodError> {
        let path = self.path_of(c);
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = std::fs::read(&path).map_err(|e| LodError::Io {
            path: path.clone(),
            source: e,
        })?;
        decode_region(&bytes)
            .map(Some)
            .map_err(|e| LodError::InFile {
                path,
                source: Box::new(e),
            })
    }

    /// Apaga o arquivo da região (se existir).
    pub fn remove(&self, c: RegionCoord) -> Result<(), LodError> {
        let path = self.path_of(c);
        if path.is_file() {
            std::fs::remove_file(&path).map_err(|e| LodError::Io { path, source: e })?;
        }
        Ok(())
    }

    /// Regiões salvas, ordenadas.
    pub fn list(&self) -> Result<Vec<RegionCoord>, LodError> {
        let rd = std::fs::read_dir(&self.dir).map_err(|e| LodError::Io {
            path: self.dir.clone(),
            source: e,
        })?;
        let mut out: Vec<RegionCoord> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().to_str().and_then(RegionCoord::from_file_name))
            .collect();
        out.sort();
        Ok(out)
    }

    /// Tamanho do arquivo da região, bytes.
    pub fn file_size(&self, c: RegionCoord) -> Option<u64> {
        std::fs::metadata(self.path_of(c)).ok().map(|m| m.len())
    }
}
