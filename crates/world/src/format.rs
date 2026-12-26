//! Formatos comuns: RON legível (cenas, prefabs, manifesto, linha do tempo) e contêiner binário
//! versionado (snapshot `EVSN`, replay `EVRP`).
//!
//! Contêiner binário:
//!
//! ```text
//! mágica [4 bytes] | versão u32 LE | tamanho do cabeçalho u32 LE | cabeçalho (postcard) | corpo (zstd(postcard))
//! ```
//!
//! O cabeçalho fica sem compressão para listar arquivos (linha do tempo, replays) sem abrir o corpo.

use crate::diag::Diagnostic;
use crate::error::{WorldError, WorldResult};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Opções RON da engine: RON padrão, sem extensões (o que qualquer leitor RON entende). Variantes
/// que embrulham uma estrutura levam parênteses duplos — `Camera((id: "c1", ...))` — e opções
/// de estrutura são `Some((min: ..., max: ...))`.
pub fn ron_options() -> ron::Options {
    ron::Options::default()
}

/// Configuração de escrita legível: `\n` em qualquer sistema (diffs iguais no git), quatro
/// espaços, estruturas profundas numa linha só.
pub fn pretty_config() -> ron::ser::PrettyConfig {
    ron::ser::PrettyConfig::new()
        .new_line("\n".to_string())
        .indentor("    ".to_string())
        .depth_limit(4)
        .struct_names(false)
}

/// Serializa em RON legível.
pub fn to_ron_pretty<T: Serialize>(valor: &T) -> WorldResult<String> {
    let mut s = ron_options()
        .to_string_pretty(valor, pretty_config())
        .map_err(|e| WorldError::Formato(format!("falha ao escrever RON: {e}")))?;
    if !s.ends_with('\n') {
        s.push('\n');
    }
    Ok(s)
}

/// Lê RON com diagnóstico de arquivo:linha:coluna em caso de erro.
pub fn from_ron_str<T: DeserializeOwned>(texto: &str, arquivo: &str) -> WorldResult<T> {
    ron_options()
        .from_str(texto)
        .map_err(|e| WorldError::Ron(Diagnostic::from_ron(arquivo, &e)))
}

/// Lê um arquivo de texto.
pub fn read_text(caminho: &Path) -> WorldResult<String> {
    std::fs::read_to_string(caminho).map_err(|e| WorldError::io(caminho, e))
}

/// Escreve um arquivo de texto, criando as pastas e trocando o arquivo de forma atômica
/// (escreve ao lado e renomeia).
pub fn write_text(caminho: &Path, texto: &str) -> WorldResult<()> {
    write_bytes(caminho, texto.as_bytes())
}

/// Escreve bytes de forma atômica (arquivo temporário ao lado + renomear). Vários processos podem gravar o
/// mesmo arquivo ao mesmo tempo, como o Studio e o jogo abertos no mesmo projeto: fica o de um deles, inteiro.
///
/// Se outro programa está com o arquivo, insiste por uns 50 ms e falha: muita gente chama isto com a engine
/// travada, e o jogo pararia. Fora da trava, prefira [`write_bytes_patient`].
pub fn write_bytes(caminho: &Path, bytes: &[u8]) -> WorldResult<()> {
    write_bytes_for(caminho, bytes, Duration::from_millis(50))
}

/// Como [`write_bytes`], insistindo por até 1 s. Só para quem não segura a engine.
pub fn write_bytes_patient(caminho: &Path, bytes: &[u8]) -> WorldResult<()> {
    write_bytes_for(caminho, bytes, Duration::from_secs(1))
}

fn write_bytes_for(caminho: &Path, bytes: &[u8], insistir: Duration) -> WorldResult<()> {
    if let Some(pai) = caminho.parent()
        && !pai.as_os_str().is_empty()
    {
        std::fs::create_dir_all(pai).map_err(|e| WorldError::io(pai, e))?;
    }
    // com um nome só, um processo renomearia o temporário que o outro ainda escreve
    static N: AtomicU32 = AtomicU32::new(0);
    let mut tmp = caminho.as_os_str().to_owned();
    tmp.push(format!(
        ".{}-{}.tmp-evengia",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = std::path::PathBuf::from(tmp);
    let r = std::fs::write(&tmp, bytes)
        .map_err(|e| WorldError::io(&tmp, e))
        .and_then(|()| trocar(&tmp, caminho, insistir).map_err(|e| WorldError::io(caminho, e)));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Tira de `pasta` os temporários de [`write_bytes`] que uma queda deixou. Só os de mais de um dia: um novo pode
/// ser de outro programa que está gravando agora.
pub fn remove_stale_temporaries(pasta: &Path) {
    const VALIDADE: Duration = Duration::from_secs(24 * 60 * 60);
    for e in std::fs::read_dir(pasta).into_iter().flatten().flatten() {
        let velho = e.file_name().to_string_lossy().ends_with(".tmp-evengia")
            && e.metadata().is_ok_and(|m| {
                m.is_file()
                    && m.modified()
                        .is_ok_and(|t| t.elapsed().is_ok_and(|d| d > VALIDADE))
            });
        if velho && let Err(erro) = std::fs::remove_file(e.path()) {
            tracing::debug!("{} não saiu: {erro}", e.path().display());
        }
    }
}

/// Renomeia por cima. No Windows a troca é negada enquanto outro programa troca ou lê o mesmo arquivo: tenta de
/// novo durante `insistir`.
fn trocar(de: &Path, para: &Path, insistir: Duration) -> std::io::Result<()> {
    let inicio = Instant::now();
    loop {
        match std::fs::rename(de, para) {
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    && inicio.elapsed() < insistir =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            r => return r,
        }
    }
}

/// Monta um contêiner binário.
pub fn encode_container<H: Serialize, B: Serialize>(
    magica: &[u8; 4],
    versao: u32,
    cabecalho: &H,
    corpo: &B,
    nivel_zstd: i32,
) -> WorldResult<Vec<u8>> {
    let cab = postcard::to_allocvec(cabecalho)
        .map_err(|e| WorldError::Formato(format!("cabeçalho: {e}")))?;
    let corpo =
        postcard::to_allocvec(corpo).map_err(|e| WorldError::Formato(format!("corpo: {e}")))?;
    let comprimido = zstd::encode_all(corpo.as_slice(), nivel_zstd)
        .map_err(|e| WorldError::Formato(format!("compressão: {e}")))?;
    let mut out = Vec::with_capacity(12 + cab.len() + comprimido.len());
    out.extend_from_slice(magica);
    out.extend_from_slice(&versao.to_le_bytes());
    out.extend_from_slice(&(cab.len() as u32).to_le_bytes());
    out.extend_from_slice(&cab);
    out.extend_from_slice(&comprimido);
    Ok(out)
}

/// Lê mágica, versão e cabeçalho; devolve também o corpo ainda comprimido.
pub fn decode_header<'a, H: DeserializeOwned>(
    magica: &[u8; 4],
    nome_formato: &str,
    bytes: &'a [u8],
) -> WorldResult<(u32, H, &'a [u8])> {
    if bytes.len() < 12 || &bytes[0..4] != magica {
        return Err(WorldError::Formato(format!(
            "não é um arquivo {nome_formato} (cabeçalho '{}' esperado)",
            String::from_utf8_lossy(magica)
        )));
    }
    let versao = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let n = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if bytes.len() < 12 + n {
        return Err(WorldError::Formato(format!(
            "{nome_formato}: cabeçalho truncado"
        )));
    }
    let cab: H = postcard::from_bytes(&bytes[12..12 + n])
        .map_err(|e| WorldError::Formato(format!("{nome_formato}: cabeçalho inválido: {e}")))?;
    Ok((versao, cab, &bytes[12 + n..]))
}

/// Descomprime e lê o corpo de um contêiner.
pub fn decode_body<B: DeserializeOwned>(nome_formato: &str, corpo: &[u8]) -> WorldResult<B> {
    let raw = zstd::decode_all(corpo)
        .map_err(|e| WorldError::Formato(format!("{nome_formato}: corpo corrompido: {e}")))?;
    postcard::from_bytes(&raw)
        .map_err(|e| WorldError::Formato(format!("{nome_formato}: corpo inválido: {e}")))
}

/// Campo serializado como texto RON dentro de formatos binários. Usado para tipos de autor
/// (entidades de cena, seção de jogo) que omitem campos vazios no RON e, por isso, não podem ir
/// direto para postcard.
pub mod ron_text {
    use serde::de::DeserializeOwned;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    /// Serializa como texto RON.
    pub fn serialize<T: Serialize, S: Serializer>(v: &T, s: S) -> Result<S::Ok, S::Error> {
        let texto = super::ron_options()
            .to_string(v)
            .map_err(serde::ser::Error::custom)?;
        texto.serialize(s)
    }

    /// Lê de texto RON.
    pub fn deserialize<'de, T: DeserializeOwned, D: Deserializer<'de>>(
        d: D,
    ) -> Result<T, D::Error> {
        let texto = String::deserialize(d)?;
        super::ron_options()
            .from_str(&texto)
            .map_err(serde::de::Error::custom)
    }
}

/// Hash de 64 bits de bytes (blake3 truncado), estável entre máquinas.
pub fn hash64(bytes: &[u8]) -> u64 {
    let h = blake3::hash(bytes);
    let b = h.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}
