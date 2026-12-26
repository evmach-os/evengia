//! Modelos visuais: arquivo do projeto → [`visual::Modelo`] pronto para desenhar e colidir.
//!
//! - GLB e glTF são lidos aqui; FBX, OBJ e `.blend` passam pelo crate `blender`; `forma:<nome>` é
//!   gerada.
//! - Nada se perde: texturas, PBR, UV, cores, tangentes, pele, formas de expressão, clipes, luzes e
//!   hierarquia. O que o formato da engine não guarda vira aviso em [`Importado::avisos`].
//! - A frente do glTF (+Z) vira a da engine (-Z) em tudo ([`visual::Modelo::girar_frente`]).
//! - Cache em `<projeto>/.evengia/cache/modelos/<blake3>.evmodelo` (postcard + zstd).

mod banco;
mod cache;
mod casca;
mod clipes;
pub(crate) mod documento;
mod formas;
pub(crate) mod gltf;
mod malha;
mod material;
mod textura;

pub use banco::BancoModelos;
pub use clipes::{carregar_clipes, com_clipes, redirecionar_clipes};
pub use formas::{FORMAS, forma};
pub use material::{VisualCarregado, aplicar_visual, carregar_visual, ler_visual, salvar_visual};
pub use textura::carregar_textura;

use crate::{ImportError, LoadOrigin};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use visual::Modelo;

/// Versão do importador de modelos (entra na chave do cache).
pub const VERSAO_IMPORTADOR: u32 = 4;
/// Pasta do cache, relativa ao projeto.
pub const PASTA_CACHE: &str = ".evengia/cache/modelos";
/// Prefixo das formas prontas.
pub const PREFIXO_FORMA: &str = "forma:";
/// Propriedades que marcam um nó como marcador ou volume de gatilho da engine: a malha dele não é
/// desenhada. As chaves genéricas de [`crate::scene::MARKER_KEYS`] não contam aqui, porque arquivos de
/// terceiros as usam para outra coisa.
pub const CHAVES_MARCADOR: [&str; 2] = ["evengia_tipo", "evengia_type"];
/// Formatos lidos direto.
pub const EXTENSOES_DIRETAS: [&str; 2] = ["glb", "gltf"];
/// Formatos convertidos pelo Blender.
pub const EXTENSOES_BLENDER: [&str; 3] = ["fbx", "obj", "blend"];

/// Limites contra arquivos defeituosos ou maliciosos.
pub mod limites {
    /// Maior arquivo de origem, bytes.
    pub const ARQUIVO: u64 = 1024 * 1024 * 1024;
    /// Maior total de dados binários de um modelo, bytes.
    pub const DADOS: u64 = 1024 * 1024 * 1024;
    /// Maior JSON de glTF, bytes.
    pub const JSON: usize = 64 * 1024 * 1024;
    /// Nós.
    pub const NOS: usize = 65_536;
    /// Vértices de um modelo.
    pub const VERTICES: usize = 16_000_000;
    /// Índices de um modelo.
    pub const INDICES: usize = 48_000_000;
    /// Lado de uma textura, px.
    pub const LADO_TEXTURA: u32 = 16_384;
    /// Total de pixels das texturas de um modelo.
    pub const PIXELS: u64 = 512 * 1024 * 1024;
    /// Deslocamentos lidos das formas de expressão de um modelo (vértices x formas).
    pub const DESLOCAMENTOS: usize = 128_000_000;
    /// Luzes de um modelo.
    pub const LUZES: usize = 1024;
    /// Chaves de animação de um modelo.
    pub const CHAVES: usize = 32_000_000;
}

/// Resultado da importação.
#[derive(Clone, Debug)]
pub struct Importado {
    /// Modelo.
    pub modelo: Arc<Modelo>,
    /// O que não coube no formato da engine ou precisou de ajuste.
    pub avisos: Vec<String>,
    /// Chave de conteúdo (blake3 da origem, das dependências e da versão).
    pub chave: String,
    /// De onde veio.
    pub origem: LoadOrigin,
    /// Arquivos lidos, relativos ao projeto e com `/`; mudou um, o modelo recarrega.
    pub dependencias: Vec<String>,
}

/// Carrega um modelo do projeto. `caminho` é relativo a `raiz`, ou `forma:<nome>`. Quem pede o mesmo
/// conteúdo recebe o mesmo `Arc` enquanto alguém o mantiver vivo.
pub fn carregar(raiz: &Path, caminho: &str) -> Result<Arc<Modelo>, ImportError> {
    importar(raiz, caminho).map(|i| i.modelo)
}

/// Como [`carregar`], com avisos, chave e dependências.
pub fn importar(raiz: &Path, caminho: &str) -> Result<Importado, ImportError> {
    cache::importar(raiz, caminho)
}

/// Lê um GLB ou glTF da memória, sem cache. `base` é a pasta dos arquivos externos (`None` recusa
/// referências externas); eles não podem sair de `raiz`.
pub fn importar_glb(
    bytes: &[u8],
    nome: &str,
    base: Option<&Path>,
    raiz: Option<&Path>,
) -> Result<(Modelo, Vec<String>), ImportError> {
    gltf::importar(bytes, nome, base, raiz.or(base)).map(|r| (r.modelo, r.avisos))
}

/// Arquivo de cache do estado atual da origem (exista ou não). A exportação leva este arquivo para o
/// jogo pronto não depender do Blender. Formas prontas não têm cache.
pub fn caminho_cache(raiz: &Path, caminho: &str) -> Result<Option<PathBuf>, ImportError> {
    cache::caminho(raiz, caminho)
}

/// O arquivo tem importador de modelo.
pub fn e_modelo(caminho: &str) -> bool {
    if caminho.starts_with(PREFIXO_FORMA) {
        return true;
    }
    extensao(caminho).is_some_and(|e| {
        EXTENSOES_DIRETAS.contains(&e.as_str()) || EXTENSOES_BLENDER.contains(&e.as_str())
    })
}

pub(crate) fn extensao(caminho: &str) -> Option<String> {
    Path::new(caminho)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
}

/// Caminho do projeto → caminho normalizado (`a/b.glb`) sem sair da raiz.
pub(crate) fn relativo_seguro(caminho: &str) -> Result<String, ImportError> {
    let mut partes: Vec<String> = Vec::new();
    for c in Path::new(&caminho.replace('\\', "/")).components() {
        match c {
            Component::Normal(p) => partes.push(p.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir if partes.pop().is_some() => {}
            _ => {
                return Err(ImportError::modelo(
                    caminho,
                    "o caminho precisa ficar dentro do projeto",
                ));
            }
        }
    }
    if partes.is_empty() {
        return Err(ImportError::modelo(caminho, "caminho vazio"));
    }
    Ok(partes.join("/"))
}

/// Lê um arquivo com teto de tamanho.
pub(crate) fn ler_limitado(p: &Path, maximo: u64) -> Result<Vec<u8>, ImportError> {
    let tamanho = std::fs::metadata(p)
        .map_err(|e| ImportError::io(p, e))?
        .len();
    if tamanho > maximo {
        return Err(ImportError::modelo(
            p.display().to_string(),
            format!("arquivo com {tamanho} bytes passa do limite de {maximo}"),
        ));
    }
    std::fs::read(p).map_err(|e| ImportError::io(p, e))
}
