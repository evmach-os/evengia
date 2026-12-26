//! `dados.evpack`: escolha do que entra, escrita e extração segura. É um pacote de projeto comum
//! (`world::unpack` também abre), sem o que só interessa ao autor.

use crate::autor::{Autor, caminho_absoluto};
use crate::nomes::caminho_seguro;
use crate::{Acompanhar, DADOS, ErroExportar, MANIFESTO_JOGO, avancar, cancelada, io, procedencia};
use std::collections::BTreeSet;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use world::project::pack::{PACK_FORMAT_VERSION, PACK_MANIFEST, PackManifest};
use world::project::{MANIFEST_FILE, ProjectManifest, is_generated_path};

const TEXTOS: &[&str] = &[
    "ron", "json", "toml", "yaml", "yml", "txt", "md", "csv", "tsv", "xml", "ini", "cfg", "wgsl",
    "glsl", "hlsl", "svg", "srt", "vtt", "html", "css", "js", "ts", "lua", "py",
];
const COMPRIMIDOS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "ogg", "mp3", "flac", "opus", "mp4", "webm", "zip", "evmodelo",
    "ktx2",
];
/// Documentos do autor e do assistente, em qualquer pasta.
const DOCUMENTOS: &[&str] = &[
    "claude.md",
    "claude.local.md",
    "agents.md",
    "gemini.md",
    "roteiro.md",
    "readme.md",
    "leia-me.md",
    "leiame.md",
];
/// Além delas, ficam de fora as partidas de teste (`*.partida.ron`).
/// Fontes C#, símbolos, cópias do Blender e chaves.
const EXTENSOES_FORA: &[&str] = &[
    "cs", "csproj", "sln", "slnx", "user", "pdb", "blend1", "blend2", "pem", "key", "pfx", "p12",
];

/// Um arquivo que entra no pacote.
#[derive(Clone, Debug)]
pub struct Item {
    /// Nome no pacote, com `/`.
    pub nome: String,
    /// Arquivo de origem.
    pub origem: PathBuf,
    /// Tamanho, bytes.
    pub bytes: u64,
}

/// O que entra e o que fica de fora.
#[derive(Clone, Debug, Default)]
pub struct Selecao {
    /// Entram, em ordem.
    pub itens: Vec<Item>,
    /// Arquivos do autor deixados de fora (sem caches e pastas ocultas, que nunca entram).
    pub fora: Vec<String>,
    /// Avisos.
    pub avisos: Vec<String>,
}

fn extensao(rel: &str) -> String {
    Path::new(rel)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Caches, saídas de compilação e tudo o que começa com ponto (`.evengia`, `.mcp.json`, `.claude`,
/// `.git`, `.env`).
fn nunca_entra(rel: &str) -> bool {
    is_generated_path(rel) || rel.split('/').any(|p| p.starts_with('.'))
}

fn do_autor(rel: &str) -> bool {
    let nome = rel.rsplit('/').next().unwrap_or(rel).to_lowercase();
    rel == procedencia::ARQUIVO
        || rel == PACK_MANIFEST
        || nome.ends_with(".partida.ron")
        || DOCUMENTOS.contains(&nome.as_str())
        || EXTENSOES_FORA.contains(&extensao(rel).as_str())
}

/// Peças do kit que vieram para o projeto e que nada cita: colocadas para experimentar e tiradas da cena.
/// Um script que monta o caminho (`"assets/kit/" + nome`) segura todas.
fn tirar_pecas_sem_uso(raiz: &Path, s: &mut Selecao) {
    const KIT: &str = "assets/kit/";
    if !s.itens.iter().any(|i| i.nome.starts_with(KIT)) {
        return;
    }
    let scripts = ["cs", "lua", "js", "ts"];
    let nomes = s.itens.iter().map(|i| &i.nome).chain(&s.fora);
    let mut citados = String::new();
    for nome in nomes.filter(|n| !n.starts_with(KIT)) {
        let ext = extensao(nome);
        let script = scripts.contains(&ext.as_str());
        if (!script && (do_autor(nome) || !TEXTOS.contains(&ext.as_str())))
            || nome.ends_with(".partida.ron")
        {
            continue;
        }
        // o que não se lê como texto não cita peça nenhuma
        let Ok(t) = std::fs::read_to_string(raiz.join(nome)) else {
            continue;
        };
        let monta = ["assets/kit/\"", "assets/kit/{", "assets/kit/$"];
        if script && monta.iter().any(|m| t.contains(m)) {
            return;
        }
        citados.push_str(&t);
        citados.push('\n');
    }
    let (mut ficam, sobra): (Vec<Item>, Vec<Item>) = std::mem::take(&mut s.itens)
        .into_iter()
        .partition(|i| !i.nome.starts_with(KIT) || citados.contains(&i.nome));
    // a textura que várias peças dividem é citada dentro do GLB
    let modelos: Vec<Vec<u8>> = ficam
        .iter()
        .filter(|i| i.nome.starts_with(KIT) && extensao(&i.nome) == "glb")
        .filter_map(|i| std::fs::read(&i.origem).ok())
        .collect();
    let (juntas, saem): (Vec<Item>, Vec<Item>) = sobra.into_iter().partition(|i| {
        let nome = &i.nome.as_bytes()[KIT.len()..];
        extensao(&i.nome) != "glb"
            && modelos
                .iter()
                .any(|m| m.windows(nome.len()).any(|w| w == nome))
    });
    ficam.extend(juntas);
    ficam.sort_by(|a, b| a.nome.cmp(&b.nome));
    s.itens = ficam;
    if !saem.is_empty() {
        let nomes: Vec<String> = saem.into_iter().map(|i| i.nome).collect();
        s.avisos.push(format!(
            "peças do kit que o jogo não usa ficaram de fora: {}",
            resumir(&nomes)
        ));
    }
}

/// Escolhe os arquivos do projeto. `evitar` são as saídas desta exportação, se caírem dentro dele.
pub fn selecionar(projeto: &Path, evitar: &[PathBuf]) -> Result<Selecao, ErroExportar> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let raiz = real(projeto);
    let evitar: Vec<PathBuf> = evitar.iter().map(|p| real(p)).collect();
    let mut s = Selecao::default();
    let mut convertidos = BTreeSet::new();
    let mut sem_conversao = Vec::new();
    let mut it = walkdir::WalkDir::new(&raiz)
        .min_depth(1)
        .sort_by_file_name()
        .follow_links(false)
        .into_iter();
    while let Some(e) = it.next() {
        let e = e.map_err(|e| io(projeto)(e.into()))?;
        let rel = e
            .path()
            .strip_prefix(&raiz)
            .unwrap_or(e.path())
            .to_string_lossy()
            .replace('\\', "/");
        let pasta = e.file_type().is_dir();
        let outra_exportacao =
            pasta && e.path().join(MANIFESTO_JOGO).is_file() && e.path().join(DADOS).is_file();
        if nunca_entra(&rel) || outra_exportacao || evitar.iter().any(|p| p == e.path()) {
            if pasta {
                it.skip_current_dir();
            }
            continue;
        }
        if e.file_type().is_symlink() {
            s.avisos
                .push(format!("`{rel}` é um link e ficou fora do jogo"));
            continue;
        }
        if pasta {
            continue;
        }
        if do_autor(&rel) {
            s.fora.push(rel);
            continue;
        }
        if caminho_seguro(&rel).is_none() {
            s.avisos.push(format!(
                "`{rel}`: nome que o Windows não aceita; ficou fora do jogo"
            ));
            continue;
        }
        // sem a conversão pronta, a máquina do jogador precisaria do Blender. É a única exceção ao
        // que começa com ponto
        if import::modelo::EXTENSOES_BLENDER.contains(&extensao(&rel).as_str()) {
            match import::modelo::caminho_cache(&raiz, &rel) {
                Ok(Some(c)) if c.is_file() => {
                    convertidos.insert(c);
                }
                Ok(_) => sem_conversao.push(format!("`{rel}`")),
                Err(e) => sem_conversao.push(format!("`{rel}` ({e})")),
            }
        }
        s.itens.push(Item {
            nome: rel,
            bytes: e.metadata().map_err(|e| io(projeto)(e.into()))?.len(),
            origem: e.into_path(),
        });
    }
    for c in convertidos {
        let c = real(&c);
        let rel = c.strip_prefix(&raiz).map_err(|_| {
            ErroExportar::Projeto(format!("cache fora do projeto: {}", c.display()))
        })?;
        s.itens.push(Item {
            nome: rel.to_string_lossy().replace('\\', "/"),
            bytes: std::fs::metadata(&c).map_err(io(&c))?.len(),
            origem: c,
        });
    }
    if !sem_conversao.is_empty() {
        s.avisos.push(format!(
            "modelos sem conversão pronta, que não vão aparecer para o jogador (abra a cena no \
             editor, com o Blender instalado, e exporte de novo): {}",
            resumir(&sem_conversao)
        ));
    }
    tirar_pecas_sem_uso(&raiz, &mut s);
    Ok(s)
}

pub(crate) fn opcoes_do_zip(nome: &str, bytes: u64) -> zip::write::SimpleFileOptions {
    let metodo = if COMPRIMIDOS.contains(&extensao(nome).as_str()) {
        zip::CompressionMethod::Stored
    } else {
        zip::CompressionMethod::Deflated
    };
    zip::write::SimpleFileOptions::default()
        .compression_method(metodo)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644)
        .large_file(bytes >= u64::from(u32::MAX) - 1024 * 1024)
}

pub(crate) fn erro_zip(caminho: &Path) -> impl Fn(zip::result::ZipError) -> ErroExportar + '_ {
    move |e| io(caminho)(std::io::Error::other(e))
}

/// Escreve o pacote. `manifesto` entra no lugar do arquivo do projeto. Devolve os avisos.
pub fn escrever(
    selecao: &Selecao,
    manifesto: &ProjectManifest,
    destino: &Path,
    autor: &Autor,
    ac: &Acompanhar<'_>,
    (de, ate): (f32, f32),
) -> Result<Vec<String>, ErroExportar> {
    let total: u64 = selecao.itens.iter().map(|i| i.bytes).sum::<u64>().max(1);
    let f = std::fs::File::create(destino).map_err(io(destino))?;
    let mut z = zip::ZipWriter::new(BufWriter::new(f));
    let (mut trocados, mut com_autor, mut absolutos) = (Vec::new(), Vec::new(), Vec::new());
    let mut feito = 0u64;
    for item in &selecao.itens {
        let andamento = |feito: u64| {
            let f = (feito as f64 / total as f64).min(1.0) as f32;
            avancar(ac, de + (ate - de) * f, "Empacotando os dados")
        };
        andamento(feito)?;
        z.start_file(item.nome.as_str(), opcoes_do_zip(&item.nome, item.bytes))
            .map_err(erro_zip(destino))?;
        if item.nome == MANIFEST_FILE {
            let texto = manifesto
                .to_ron_string()
                .map_err(|e| ErroExportar::Projeto(e.to_string()))?;
            let texto = autor.limpar_texto(&texto).unwrap_or(texto);
            z.write_all(texto.as_bytes()).map_err(io(destino))?;
        } else if TEXTOS.contains(&extensao(&item.nome).as_str()) {
            let bytes = std::fs::read(&item.origem).map_err(io(&item.origem))?;
            match std::str::from_utf8(&bytes) {
                Ok(t) => {
                    let limpo = autor.limpar_texto(t);
                    let t = limpo.as_deref().unwrap_or(t);
                    if let Some(c) = caminho_absoluto(t) {
                        absolutos.push(format!("`{}` ({c})", item.nome));
                    }
                    z.write_all(t.as_bytes()).map_err(io(destino))?;
                    if limpo.is_some() {
                        trocados.push(format!("`{}`", item.nome));
                    }
                }
                Err(_) => {
                    if autor.aparece(&bytes) {
                        com_autor.push(format!("`{}`", item.nome));
                    }
                    z.write_all(&bytes).map_err(io(destino))?;
                }
            }
        } else {
            let mut r = std::fs::File::open(&item.origem).map_err(io(&item.origem))?;
            let sobra = autor.sobreposicao();
            let mut janela: Vec<u8> = Vec::new();
            let mut pedaco = vec![0u8; 1 << 20];
            let mut achou = false;
            let mut lido = 0u64;
            loop {
                andamento(feito + lido)?;
                let n = r.read(&mut pedaco).map_err(io(&item.origem))?;
                if n == 0 {
                    break;
                }
                lido += n as u64;
                z.write_all(&pedaco[..n]).map_err(io(destino))?;
                if !achou {
                    let fica = janela.len().min(sobra);
                    janela.drain(..janela.len() - fica);
                    janela.extend(&pedaco[..n]);
                    achou = autor.aparece(&janela);
                }
            }
            if achou {
                com_autor.push(format!("`{}`", item.nome));
            }
        }
        feito += item.bytes;
    }
    let pm = PackManifest {
        formato_pacote: PACK_FORMAT_VERSION,
        versao_engine: world::ENGINE_VERSION.to_string(),
        projeto: manifesto.nome.clone(),
        arquivos: selecao.itens.iter().map(|i| i.nome.clone()).collect(),
        bytes: selecao.itens.iter().map(|i| i.bytes).sum(),
    };
    let texto = ron::ser::to_string_pretty(&pm, ron::ser::PrettyConfig::new())
        .map_err(|e| ErroExportar::Projeto(e.to_string()))?;
    z.start_file(PACK_MANIFEST, opcoes_do_zip(PACK_MANIFEST, 0))
        .map_err(erro_zip(destino))?;
    z.write_all(texto.as_bytes()).map_err(io(destino))?;
    z.finish()
        .map_err(erro_zip(destino))?
        .flush()
        .map_err(io(destino))?;

    let mut avisos = Vec::new();
    for (lista, texto) in [
        (
            trocados,
            "caminhos da sua máquina trocados por relativos em",
        ),
        (
            com_autor,
            "caminhos da sua máquina dentro de arquivo binário ou de modelo (exporte-o de novo sem \
             eles)",
        ),
        (
            absolutos,
            "caminhos absolutos que não vão existir na máquina do jogador em",
        ),
    ] {
        if !lista.is_empty() {
            avisos.push(format!("{texto}: {}", resumir(&lista)));
        }
    }
    Ok(avisos)
}

/// `a, b, c e mais N`.
pub(crate) fn resumir(lista: &[String]) -> String {
    const MOSTRA: usize = 10;
    let mut t = lista[..lista.len().min(MOSTRA)].join(", ");
    if lista.len() > MOSTRA {
        t.push_str(&format!(" e mais {}", lista.len() - MOSTRA));
    }
    t
}

/// blake3 de um arquivo, em hexadecimal.
pub fn resumo_do_arquivo(caminho: &Path, cancelar: &AtomicBool) -> Result<String, ErroExportar> {
    let mut r = std::fs::File::open(caminho).map_err(io(caminho))?;
    let mut h = blake3::Hasher::new();
    let mut b = vec![0u8; 1 << 20];
    loop {
        cancelada(cancelar)?;
        let n = r.read(&mut b).map_err(io(caminho))?;
        if n == 0 {
            return Ok(h.finalize().to_hex().to_string());
        }
        h.update(&b[..n]);
    }
}

type Arquivo = zip::ZipArchive<BufReader<std::fs::File>>;

fn abrir(pacote: &Path) -> Result<Arquivo, ErroExportar> {
    let f = std::fs::File::open(pacote).map_err(io(pacote))?;
    zip::ZipArchive::new(BufReader::new(f)).map_err(|e| ErroExportar::Dados(e.to_string()))
}

/// Entrada → caminho relativo no destino e tamanho; `None` = pasta ou manifesto do pacote.
fn destino_da_entrada(z: &mut Arquivo, i: usize) -> Result<Option<(PathBuf, u64)>, ErroExportar> {
    let e = z
        .by_index(i)
        .map_err(|e| ErroExportar::Dados(e.to_string()))?;
    let nome = e
        .name()
        .map_err(|e| ErroExportar::Dados(e.to_string()))?
        .into_owned();
    let recusar = || ErroExportar::Dados(format!("entrada recusada no pacote: {nome:?}"));
    let rel = caminho_seguro(nome.strip_suffix('/').unwrap_or(&nome)).ok_or_else(recusar)?;
    if e.is_symlink() {
        return Err(recusar());
    }
    if e.is_dir() || nome == PACK_MANIFEST {
        return Ok(None);
    }
    Ok(Some((rel, e.size())))
}

/// Extrai o pacote numa pasta que ainda não existe. Entrada que sai da pasta, link, nome repetido
/// ou reservado recusa o pacote inteiro.
pub fn extrair(pacote: &Path, destino: &Path, ac: &Acompanhar<'_>) -> Result<usize, ErroExportar> {
    let mut z = abrir(pacote)?;
    let n = z.len();
    // confere tudo antes de escrever o primeiro arquivo
    let mut entradas = Vec::with_capacity(n);
    let mut vistos = BTreeSet::new();
    for i in 0..n {
        if let Some((rel, bytes)) = destino_da_entrada(&mut z, i)? {
            if !vistos.insert(rel.to_string_lossy().to_lowercase()) {
                return Err(ErroExportar::Dados(format!(
                    "entrada repetida no pacote: {}",
                    rel.display()
                )));
            }
            entradas.push((i, rel, bytes));
        }
    }
    if !vistos.contains(MANIFEST_FILE) {
        return Err(ErroExportar::Dados(format!("falta {MANIFEST_FILE}")));
    }
    std::fs::create_dir(destino).map_err(io(destino))?;
    let total: u64 = entradas.iter().map(|e| e.2).sum::<u64>().max(1);
    let mut feito = 0u64;
    for (i, rel, bytes) in &entradas {
        let alvo = destino.join(rel);
        if let Some(p) = alvo.parent() {
            std::fs::create_dir_all(p).map_err(io(p))?;
        }
        let e = z
            .by_index(*i)
            .map_err(|e| ErroExportar::Dados(e.to_string()))?;
        // um byte a mais denuncia tamanho declarado falso
        let mut e = e.take(bytes + 1);
        let mut f = std::fs::File::create(&alvo).map_err(io(&alvo))?;
        let mut b = vec![0u8; 1 << 18];
        let mut escrito = 0u64;
        loop {
            let fracao = ((feito + escrito) as f64 / total as f64).min(1.0) as f32;
            avancar(ac, fracao, "Preparando os dados do jogo")?;
            let n = e
                .read(&mut b)
                .map_err(|e| ErroExportar::Dados(format!("{}: {e}", rel.display())))?;
            if n == 0 {
                break;
            }
            f.write_all(&b[..n]).map_err(io(&alvo))?;
            escrito += n as u64;
        }
        if escrito != *bytes {
            return Err(ErroExportar::Dados(format!(
                "{}: tamanho diferente do declarado",
                rel.display()
            )));
        }
        feito += bytes;
    }
    Ok(entradas.len())
}

/// A pasta extraída tem todos os arquivos do pacote, com o mesmo tamanho.
pub fn extraido_inteiro(pacote: &Path, pasta: &Path) -> Result<bool, ErroExportar> {
    let mut z = abrir(pacote)?;
    for i in 0..z.len() {
        if let Some((rel, bytes)) = destino_da_entrada(&mut z, i)?
            && !std::fs::metadata(pasta.join(&rel)).is_ok_and(|m| m.is_file() && m.len() == bytes)
        {
            return Ok(false);
        }
    }
    Ok(true)
}
