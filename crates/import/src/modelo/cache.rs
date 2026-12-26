//! Cache em disco e em memória dos modelos importados.

use super::{
    EXTENSOES_BLENDER, EXTENSOES_DIRETAS, Importado, PASTA_CACHE, PREFIXO_FORMA, VERSAO_IMPORTADOR,
    documento, extensao, formas, gltf, ler_limitado, limites, relativo_seguro,
};
use crate::{ImportError, LoadOrigin};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use visual::{Modelo, VERSAO_FORMATO};

const MAGICA: [u8; 4] = *b"EVMO";
/// Teto do cache aberto na memória, bytes.
const ABERTO_MAX: u64 = 4 * 1024 * 1024 * 1024;

type Vivo = (Weak<Modelo>, Vec<String>);

/// Modelos vivos por chave: quem pede o mesmo conteúdo divide o mesmo `Arc`.
static VIVOS: Mutex<BTreeMap<String, Vivo>> = Mutex::new(BTreeMap::new());
/// Chaves em importação: a segunda thread espera em vez de repetir o trabalho.
static EM_CURSO: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
static TERMINOU: Condvar = Condvar::new();

struct Vez(String);

impl Vez {
    fn pegar(chave: &str) -> Self {
        let mut c = EM_CURSO.lock().unwrap_or_else(PoisonError::into_inner);
        while !c.insert(chave.to_string()) {
            c = TERMINOU.wait(c).unwrap_or_else(PoisonError::into_inner);
        }
        Self(chave.to_string())
    }
}

impl Drop for Vez {
    fn drop(&mut self) {
        EM_CURSO
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
        TERMINOU.notify_all();
    }
}

fn vivo(chave: &str) -> Option<(Arc<Modelo>, Vec<String>)> {
    let v = VIVOS.lock().unwrap_or_else(PoisonError::into_inner);
    let (fraco, avisos) = v.get(chave)?;
    Some((fraco.upgrade()?, avisos.clone()))
}

fn guardar_vivo(chave: &str, m: &Arc<Modelo>, avisos: &[String]) {
    let mut v = VIVOS.lock().unwrap_or_else(PoisonError::into_inner);
    v.retain(|_, (f, _)| f.strong_count() > 0);
    v.insert(chave.to_string(), (Arc::downgrade(m), avisos.to_vec()));
}

/// Grava num temporário ao lado e troca de uma vez.
pub(super) fn gravar_atomico(p: &Path, bytes: &[u8]) -> Result<(), ImportError> {
    static SERIE: AtomicU64 = AtomicU64::new(0);
    if let Some(pasta) = p.parent() {
        std::fs::create_dir_all(pasta).map_err(|e| ImportError::io(pasta, e))?;
    }
    let mut nome = p.file_name().unwrap_or_default().to_os_string();
    nome.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        SERIE.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = p.with_file_name(nome);
    std::fs::write(&tmp, bytes).map_err(|e| ImportError::io(&tmp, e))?;
    std::fs::rename(&tmp, p).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        ImportError::io(p, e)
    })
}

/// Origem lida e identificada.
struct Origem {
    rel: String,
    ext: String,
    bytes: Vec<u8>,
    chave: String,
    dependencias: Vec<String>,
}

/// Arquivos citados por um OBJ: `.mtl` e as texturas dele, relativos à pasta do OBJ.
fn citados_por_obj(abs: &Path, bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let texto = String::from_utf8_lossy(bytes);
    for mtl in texto
        .lines()
        .filter_map(|l| l.trim().strip_prefix("mtllib "))
        .map(|m| m.trim().to_string())
    {
        let lido = abs
            .parent()
            .map(|p| p.join(&mtl))
            .and_then(|p| ler_limitado(&p, limites::JSON as u64).ok());
        out.push(mtl);
        let Some(m) = lido else { continue };
        for l in String::from_utf8_lossy(&m).lines() {
            let l = l.trim();
            let mapa = l.starts_with("map_") || l.starts_with("bump ") || l.starts_with("norm ");
            if let Some(ultimo) = l.split_whitespace().next_back().filter(|_| mapa) {
                out.push(ultimo.to_string());
            }
        }
    }
    out
}

fn identificar(raiz: &Path, caminho: &str) -> Result<Origem, ImportError> {
    let rel = relativo_seguro(caminho)?;
    let ext = extensao(&rel)
        .filter(|e| {
            EXTENSOES_DIRETAS.contains(&e.as_str()) || EXTENSOES_BLENDER.contains(&e.as_str())
        })
        .ok_or_else(|| ImportError::UnsupportedFormat(PathBuf::from(caminho)))?;
    let abs = raiz.join(&rel);
    let bytes = ler_limitado(&abs, limites::ARQUIVO)?;
    let citados = match ext.as_str() {
        "glb" | "gltf" => documento::arquivos_externos(&rel, &bytes)?,
        "obj" => citados_por_obj(&abs, &bytes),
        _ => Vec::new(),
    };
    let mut h = blake3::Hasher::new();
    h.update(b"evengia-modelo");
    h.update(&VERSAO_IMPORTADOR.to_le_bytes());
    h.update(&VERSAO_FORMATO.to_le_bytes());
    // o nome entra no modelo e a extensão decide o importador
    h.update(&(rel.len() as u64).to_le_bytes());
    h.update(rel.as_bytes());
    h.update(blake3::hash(&bytes).as_bytes());
    let mut dependencias = vec![rel.clone()];
    let pasta = Path::new(&rel).parent().unwrap_or(Path::new(""));
    for c in citados {
        // fora do projeto não é lido; o importador explica o erro
        let Ok(d) = relativo_seguro(&pasta.join(&c).to_string_lossy()) else {
            continue;
        };
        if dependencias.contains(&d) {
            continue;
        }
        h.update(&(d.len() as u64).to_le_bytes());
        h.update(d.as_bytes());
        match ler_limitado(&raiz.join(&d), limites::ARQUIVO) {
            Ok(b) => h.update(blake3::hash(&b).as_bytes()),
            Err(_) => h.update(b"ausente"),
        };
        dependencias.push(d);
    }
    Ok(Origem {
        rel,
        ext,
        bytes,
        chave: h.finalize().to_hex().to_string(),
        dependencias,
    })
}

fn arquivo(raiz: &Path, chave: &str) -> PathBuf {
    raiz.join(PASTA_CACHE).join(format!("{chave}.evmodelo"))
}

pub(super) fn caminho(raiz: &Path, caminho: &str) -> Result<Option<PathBuf>, ImportError> {
    if caminho.starts_with(PREFIXO_FORMA) {
        return Ok(None);
    }
    identificar(raiz, caminho).map(|o| Some(arquivo(raiz, &o.chave)))
}

/// Modelo e avisos → bytes do `.evmodelo`.
pub(super) fn codificar(m: &Modelo, avisos: &[String]) -> Result<Vec<u8>, ImportError> {
    let erro = |e: &dyn std::fmt::Display| ImportError::Cache(e.to_string());
    let corpo = postcard::to_allocvec(&(avisos, m)).map_err(|e| erro(&e))?;
    let mut out = MAGICA.to_vec();
    out.extend(VERSAO_FORMATO.to_le_bytes());
    out.extend(zstd::encode_all(corpo.as_slice(), 3).map_err(|e| erro(&e))?);
    Ok(out)
}

pub(super) fn decodificar(bytes: &[u8]) -> Result<(Modelo, Vec<String>), ImportError> {
    let erro = |m: String| ImportError::Cache(m);
    let corpo = bytes
        .strip_prefix(&MAGICA)
        .ok_or_else(|| erro("cabeçalho errado".into()))?;
    let (versao, corpo) = corpo
        .split_first_chunk::<4>()
        .ok_or_else(|| erro("truncado".into()))?;
    if u32::from_le_bytes(*versao) != VERSAO_FORMATO {
        return Err(erro("versão diferente".into()));
    }
    let mut aberto = Vec::new();
    zstd::Decoder::new(corpo)
        .map_err(|e| erro(e.to_string()))?
        .take(ABERTO_MAX)
        .read_to_end(&mut aberto)
        .map_err(|e| erro(e.to_string()))?;
    let (avisos, m): (Vec<String>, Modelo) =
        postcard::from_bytes(&aberto).map_err(|e| erro(e.to_string()))?;
    m.validar().map_err(erro)?;
    Ok((m, avisos))
}

fn importar_origem(raiz: &Path, o: &Origem) -> Result<(Modelo, Vec<String>), ImportError> {
    let abs = raiz.join(&o.rel);
    if EXTENSOES_DIRETAS.contains(&o.ext.as_str()) {
        let r = gltf::importar(&o.bytes, &o.rel, abs.parent(), Some(raiz))?;
        return Ok((r.modelo, r.avisos));
    }
    let raiz = std::path::absolute(raiz).map_err(|e| ImportError::io(raiz, e))?;
    let destino = raiz
        .join(".evengia/cache/blender")
        .join(format!("{}.glb", o.chave));
    let erro = |erro| ImportError::Blender {
        caminho: o.rel.clone(),
        erro,
    };
    let b = blender::compartilhado(&raiz).map_err(erro)?;
    let resposta = b.converter(&raiz.join(&o.rel), &destino).map_err(erro)?;
    let glb = ler_limitado(&destino, limites::ARQUIVO);
    let _ = std::fs::remove_file(&destino);
    let mut r = gltf::importar(&glb?, &o.rel, None, None)?;
    let vindos = resposta
        .get("avisos")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| a.as_str().map(String::from));
    r.avisos.extend(vindos);
    Ok((r.modelo, r.avisos))
}

pub(super) fn importar(raiz: &Path, caminho: &str) -> Result<Importado, ImportError> {
    if let Some(nome) = caminho.strip_prefix(PREFIXO_FORMA) {
        let chave = caminho.to_string();
        let _vez = Vez::pegar(&chave);
        let (modelo, origem) = match vivo(&chave) {
            Some((m, _)) => (m, LoadOrigin::Memoria),
            None => {
                let m = formas::forma(nome).ok_or_else(|| {
                    ImportError::modelo(
                        caminho,
                        format!("forma desconhecida (há: {})", formas::FORMAS.join(", ")),
                    )
                })?;
                let m = Arc::new(m);
                guardar_vivo(&chave, &m, &[]);
                (m, LoadOrigin::Importado)
            }
        };
        return Ok(Importado {
            modelo,
            avisos: Vec::new(),
            chave,
            origem,
            dependencias: Vec::new(),
        });
    }

    let o = identificar(raiz, caminho)?;
    let _vez = Vez::pegar(&o.chave);
    let pronto = |modelo, avisos, origem| Importado {
        modelo,
        avisos,
        chave: o.chave.clone(),
        origem,
        dependencias: o.dependencias.clone(),
    };
    if let Some((m, avisos)) = vivo(&o.chave) {
        return Ok(pronto(m, avisos, LoadOrigin::Memoria));
    }
    let p = arquivo(raiz, &o.chave);
    if let Ok(bytes) = std::fs::read(&p) {
        match decodificar(&bytes) {
            Ok((m, avisos)) => {
                let m = Arc::new(m);
                guardar_vivo(&o.chave, &m, &avisos);
                return Ok(pronto(m, avisos, LoadOrigin::CacheDisco));
            }
            Err(e) => tracing::warn!("{}: {e}; importando de novo", o.rel),
        }
    }
    let (m, avisos) = importar_origem(raiz, &o)?;
    for a in &avisos {
        tracing::warn!("{}: {a}", o.rel);
    }
    // projeto em pasta só de leitura funciona, só não guarda
    if let Err(e) = codificar(&m, &avisos).and_then(|b| gravar_atomico(&p, &b)) {
        tracing::warn!("cache de {}: {e}", o.rel);
    }
    let m = Arc::new(m);
    guardar_vivo(&o.chave, &m, &avisos);
    Ok(pronto(m, avisos, LoadOrigin::Importado))
}
