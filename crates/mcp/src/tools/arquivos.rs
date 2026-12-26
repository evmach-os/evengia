//! Ferramentas do grupo "Código e arquivos": listar, ler, escrever, editar e remover arquivos,
//! sempre dentro da pasta do projeto (via [`ProjectSandbox`]).

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use walkdir::WalkDir;

use crate::desfazer::{Desfazer, ErroDesfazer};
use crate::glob::Glob;
use crate::history::AUTOR_CLAUDE_ID;
use crate::permissions::Permissao;
use crate::sandbox::ProjectSandbox;
use crate::tool::{Content, ToolDef, ToolError, ToolGroup, ToolOutput, ToolProvider, ToolResult};
use crate::tools::{booleano, inteiro_opcional, texto, texto_opcional};

/// Pastas puladas na listagem (em qualquer profundidade).
pub const PASTAS_IGNORADAS: &[&str] = &[".evengia", "bin", "obj", ".git", ".vs"];
/// Itens listados por padrão.
const LIMITE_LISTAGEM: u64 = 500;
/// Máximo de itens numa listagem.
const LIMITE_LISTAGEM_MAX: u64 = 5000;
/// Maior arquivo de texto lido.
const LER_MAX_BYTES: u64 = 20 * 1024 * 1024;
/// Linhas devolvidas sem faixa explícita.
const LER_LINHAS_PADRAO: usize = 2000;
/// Maior imagem devolvida.
const IMAGEM_MAX_BYTES: u64 = 10 * 1024 * 1024;

/// Provedor `arquivos`: `arquivo_listar`, `arquivo_ler`, `arquivo_escrever`, `arquivo_editar` e
/// `arquivo_remover`.
#[derive(Debug, Clone)]
pub struct FileToolsProvider {
    disco: Disco,
}

/// Onde as operações agem e o desfazer em que entram.
#[derive(Debug, Clone)]
struct Disco {
    sandbox: Arc<ProjectSandbox>,
    desfazer: Desfazer,
}

impl std::ops::Deref for Disco {
    type Target = ProjectSandbox;

    fn deref(&self) -> &ProjectSandbox {
        &self.sandbox
    }
}

impl From<ErroDesfazer> for ToolError {
    fn from(e: ErroDesfazer) -> Self {
        ToolError::new(e.to_string())
    }
}

impl FileToolsProvider {
    /// Cria o provedor sobre a sandbox do projeto.
    pub fn new(sandbox: Arc<ProjectSandbox>) -> Self {
        Self {
            disco: Disco {
                desfazer: Desfazer::new(sandbox.clone()),
                sandbox,
            },
        }
    }

    /// Usa este histórico de desfazer (o do servidor).
    pub fn com_desfazer(mut self, desfazer: Desfazer) -> Self {
        self.disco.desfazer = desfazer;
        self
    }
}

impl ToolProvider for FileToolsProvider {
    fn nome(&self) -> &str {
        "arquivos"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        vec![
            ToolDef::new(
                "arquivo_listar",
                ToolGroup::Codigo,
                "Listar arquivos do projeto",
                "Lista arquivos do projeto. `glob`: sem `/` compara o nome (`*.cs`); com `/`, o caminho (`scripts/**/*.cs`); `{a,b}` dá alternativas.",
                json!({
                    "type": "object",
                    "properties": {
                        "caminho": { "type": "string", "description": "Pasta relativa ao projeto (padrão: \".\")." },
                        "padrao": { "type": "string", "description": "Glob opcional, ex.: \"*.cs\", \"cenas/**/*.scene.ron\"." },
                        "recursivo": { "type": "boolean", "description": "Inclui subpastas (padrão: true). Com false, lista só o primeiro nível, incluindo as pastas." },
                        "limite": { "type": "integer", "minimum": 1, "maximum": LIMITE_LISTAGEM_MAX, "description": "Máximo de itens (padrão: 500)." }
                    },
                    "additionalProperties": false
                }),
                bloqueante(&self.disco, listar),
            )
            .somente_leitura(),
            ToolDef::new(
                "arquivo_ler",
                ToolGroup::Codigo,
                "Ler arquivo do projeto",
                "Lê um arquivo de texto do projeto (até 2000 linhas; para o resto, `linha_inicial` e `linha_final`) ou uma imagem, que volta como imagem.",
                json!({
                    "type": "object",
                    "properties": {
                        "caminho": { "type": "string", "description": "Arquivo relativo ao projeto." },
                        "linha_inicial": { "type": "integer", "minimum": 1, "description": "Primeira linha (padrão: 1)." },
                        "linha_final": { "type": "integer", "minimum": 1, "description": "Última linha, inclusive." }
                    },
                    "required": ["caminho"],
                    "additionalProperties": false
                }),
                bloqueante(&self.disco, ler),
            )
            .somente_leitura(),
            ToolDef::new(
                "arquivo_escrever",
                ToolGroup::Codigo,
                "Escrever arquivo do projeto",
                "Cria ou troca um arquivo de texto do projeto e devolve os problemas do que ficou (cena, regras, telas...). Para mudar um trecho, `arquivo_editar`.",
                json!({
                    "type": "object",
                    "properties": {
                        "caminho": { "type": "string", "description": "Arquivo relativo ao projeto." },
                        "conteudo": { "type": "string", "description": "Conteúdo completo do arquivo." },
                        "criar_pastas": { "type": "boolean", "description": "Cria as pastas que faltarem (padrão: true)." },
                        "sobrescrever": { "type": "boolean", "description": "Permite substituir um arquivo existente (padrão: true)." }
                    },
                    "required": ["caminho", "conteudo"],
                    "additionalProperties": false
                }),
                bloqueante(&self.disco, escrever),
            )
            .destrutiva()
            .idempotente(),
            ToolDef::new(
                "arquivo_editar",
                ToolGroup::Codigo,
                "Editar trecho de arquivo",
                "Troca um trecho exato de um arquivo do projeto e devolve os problemas do que ficou. `antigo` precisa aparecer uma vez só, a não ser com `substituir_todas`.",
                json!({
                    "type": "object",
                    "properties": {
                        "caminho": { "type": "string", "description": "Arquivo relativo ao projeto." },
                        "antigo": { "type": "string", "minLength": 1, "description": "Trecho atual, exato." },
                        "novo": { "type": "string", "description": "Trecho novo." },
                        "substituir_todas": { "type": "boolean", "description": "Troca todas as ocorrências (padrão: false)." }
                    },
                    "required": ["caminho", "antigo", "novo"],
                    "additionalProperties": false
                }),
                bloqueante(&self.disco, editar),
            )
            .destrutiva(),
            ToolDef::new(
                "arquivo_remover",
                ToolGroup::Codigo,
                "Remover arquivo ou pasta",
                "Remove um arquivo, um link ou uma pasta vazia do projeto; pastas com conteúdo só com \
`recursivo: true`. Pede confirmação do usuário por padrão.",
                json!({
                    "type": "object",
                    "properties": {
                        "caminho": { "type": "string", "description": "Arquivo ou pasta relativo ao projeto." },
                        "recursivo": { "type": "boolean", "description": "Remove a pasta com tudo dentro (padrão: false)." }
                    },
                    "required": ["caminho"],
                    "additionalProperties": false
                }),
                bloqueante(&self.disco, remover),
            )
            .destrutiva()
            .com_permissao_padrao(Permissao::Confirmar),
        ]
    }
}

type Operacao = fn(&Disco, &Value) -> ToolResult;

/// Embrulha uma operação de arquivo síncrona num manipulador que roda fora das threads do tokio.
fn bloqueante(
    disco: &Disco,
    operacao: Operacao,
) -> impl Fn(Value, crate::tool::ToolContext) -> crate::tool::BoxFuture<'static, ToolResult>
+ Send
+ Sync
+ 'static {
    let disco = disco.clone();
    move |args, _ctx| {
        let disco = disco.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || operacao(&disco, &args))
                .await
                .map_err(|e| ToolError::new(format!("falha interna na operação de arquivo: {e}")))?
        })
    }
}

/// Erro de E/S legível, com o caminho relativo.
fn erro_io(acao: &str, rel: &str, e: &io::Error) -> ToolError {
    match e.kind() {
        io::ErrorKind::NotFound => ToolError::new(format!("`{rel}` não existe")),
        io::ErrorKind::PermissionDenied => {
            ToolError::new(format!("sem permissão para {acao} `{rel}` ({e})"))
        }
        _ => ToolError::new(format!("falha ao {acao} `{rel}`: {e}")),
    }
}

fn pasta_ignorada(nome: &std::ffi::OsStr) -> bool {
    let nome = nome.to_string_lossy();
    PASTAS_IGNORADAS.iter().any(|i| {
        if cfg!(windows) {
            nome.eq_ignore_ascii_case(i)
        } else {
            nome == *i
        }
    })
}

fn relativo_a(base: &Path, caminho: &Path) -> String {
    caminho
        .strip_prefix(base)
        .map(|r| {
            r.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

fn listar(sandbox: &Disco, args: &Value) -> ToolResult {
    let base = sandbox.resolver(texto_opcional(args, "caminho").unwrap_or("."))?;
    let rel_base = sandbox.relativo(&base);
    let meta = fs::metadata(&base).map_err(|e| erro_io("listar", &rel_base, &e))?;
    if !meta.is_dir() {
        return Err(ToolError::new(format!(
            "`{rel_base}` não é uma pasta; use `arquivo_ler` para ler um arquivo"
        )));
    }
    let padrao_texto = texto_opcional(args, "padrao");
    let padrao = padrao_texto
        .map(Glob::new)
        .transpose()
        .map_err(|e| ToolError::new(format!("padrão inválido: {e}")))?;
    let recursivo = booleano(args, "recursivo", true);
    let limite = inteiro_opcional(args, "limite")
        .unwrap_or(LIMITE_LISTAGEM)
        .clamp(1, LIMITE_LISTAGEM_MAX) as usize;

    let andarilho = WalkDir::new(&base)
        .min_depth(1)
        .max_depth(if recursivo { usize::MAX } else { 1 })
        .follow_links(false)
        .sort_by_file_name();
    let mut entradas = Vec::new();
    let mut linhas = Vec::new();
    let mut truncado = false;
    for item in andarilho
        .into_iter()
        .filter_entry(|e| !(e.file_type().is_dir() && pasta_ignorada(e.file_name())))
    {
        let item = match item {
            Ok(i) => i,
            Err(e) => {
                tracing::debug!("arquivo_listar: item ilegível: {e}");
                continue;
            }
        };
        let tipo_arquivo = item.file_type();
        let tipo = if tipo_arquivo.is_symlink() {
            "link"
        } else if tipo_arquivo.is_dir() {
            "pasta"
        } else {
            "arquivo"
        };
        if recursivo && tipo == "pasta" {
            continue;
        }
        if let Some(g) = &padrao {
            let alvo = if g.tem_pastas() {
                relativo_a(&base, item.path())
            } else {
                item.file_name().to_string_lossy().into_owned()
            };
            if !g.casa(&alvo) {
                continue;
            }
        }
        if entradas.len() >= limite {
            truncado = true;
            break;
        }
        let tamanho = if tipo == "arquivo" {
            item.metadata().map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        let caminho = sandbox.relativo(item.path());
        linhas.push(match tipo {
            "arquivo" => format!("{caminho} ({tamanho} bytes)"),
            "pasta" => format!("{caminho}/"),
            _ => format!("{caminho} (link)"),
        });
        entradas.push(json!({ "caminho": caminho, "tipo": tipo, "tamanho": tamanho }));
    }

    let filtro = padrao_texto
        .map(|p| format!(" com o padrão `{p}`"))
        .unwrap_or_default();
    let mut texto = if entradas.is_empty() {
        format!("Nenhum item em `{rel_base}`{filtro}.")
    } else {
        format!(
            "{} {} em `{rel_base}`{filtro}:\n{}",
            entradas.len(),
            if entradas.len() == 1 { "item" } else { "itens" },
            linhas.join("\n")
        )
    };
    if truncado {
        let _ = write!(
            texto,
            "\n(lista cortada em {limite} itens; use `limite`, `padrao` ou uma subpasta)"
        );
    }
    Ok(ToolOutput::texto_e_json(
        texto,
        json!({ "pasta": rel_base, "entradas": entradas, "truncado": truncado }),
    ))
}

/// Fim de linha predominante de um texto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FimDeLinha {
    Lf,
    Crlf,
    Misto,
    Nenhum,
}

impl FimDeLinha {
    fn nome(self) -> &'static str {
        match self {
            FimDeLinha::Lf => "LF",
            FimDeLinha::Crlf => "CRLF",
            FimDeLinha::Misto => "misto (LF e CRLF)",
            FimDeLinha::Nenhum => "nenhum",
        }
    }

    fn chave(self) -> &'static str {
        match self {
            FimDeLinha::Lf => "lf",
            FimDeLinha::Crlf => "crlf",
            FimDeLinha::Misto => "misto",
            FimDeLinha::Nenhum => "nenhum",
        }
    }
}

/// Texto decodificado de um arquivo (sem BOM).
struct TextoArquivo {
    texto: String,
    bom: bool,
    fim: FimDeLinha,
}

fn decodificar(bytes: Vec<u8>, rel: &str) -> Result<TextoArquivo, ToolError> {
    if bytes[..bytes.len().min(8000)].contains(&0) {
        return Err(ToolError::new(format!(
            "`{rel}` parece binário (contém bytes nulos); só arquivos de texto UTF-8 e imagens (png, jpg, gif, webp) podem ser lidos"
        )));
    }
    let mut texto = String::from_utf8(bytes).map_err(|_| {
        ToolError::new(format!(
            "`{rel}` não é texto UTF-8; converta o arquivo para UTF-8 antes de editar"
        ))
    })?;
    let bom = texto.starts_with('\u{feff}');
    if bom {
        texto.remove(0);
    }
    let crlf = texto.matches("\r\n").count();
    let lf = texto.matches('\n').count();
    let fim = if lf == 0 {
        FimDeLinha::Nenhum
    } else if crlf == lf {
        FimDeLinha::Crlf
    } else if crlf == 0 {
        FimDeLinha::Lf
    } else {
        FimDeLinha::Misto
    };
    Ok(TextoArquivo { texto, bom, fim })
}

fn mime_imagem(caminho: &Path) -> Option<&'static str> {
    let ext = caminho.extension()?.to_string_lossy().to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    })
}

fn ler(sandbox: &Disco, args: &Value) -> ToolResult {
    let real = sandbox.resolver(texto(args, "caminho")?)?;
    let rel = sandbox.relativo(&real);
    let meta = fs::metadata(&real).map_err(|e| erro_io("ler", &rel, &e))?;
    if meta.is_dir() {
        return Err(ToolError::new(format!(
            "`{rel}` é uma pasta; use `arquivo_listar`"
        )));
    }
    if let Some(mime) = mime_imagem(&real) {
        if meta.len() > IMAGEM_MAX_BYTES {
            return Err(ToolError::new(format!(
                "a imagem `{rel}` tem {} bytes; o limite é {IMAGEM_MAX_BYTES}",
                meta.len()
            )));
        }
        let bytes = fs::read(&real).map_err(|e| erro_io("ler", &rel, &e))?;
        return Ok(ToolOutput {
            conteudo: vec![
                Content::texto(format!("Imagem `{rel}` ({} bytes, {mime}).", bytes.len())),
                Content::imagem(&bytes, mime),
            ],
            estruturado: None,
        });
    }
    if meta.len() > LER_MAX_BYTES {
        return Err(ToolError::new(format!(
            "`{rel}` tem {} bytes; o limite de leitura é {LER_MAX_BYTES}",
            meta.len()
        )));
    }
    let bytes = fs::read(&real).map_err(|e| erro_io("ler", &rel, &e))?;
    let tamanho = bytes.len();
    let arquivo = decodificar(bytes, &rel)?;
    let normal = arquivo.texto.replace("\r\n", "\n");
    if normal.is_empty() {
        return Ok(ToolOutput::texto_e_json(
            format!("`{rel}` está vazio."),
            json!({ "caminho": rel, "linhas_total": 0, "bytes": tamanho }),
        ));
    }
    let termina_com_quebra = normal.ends_with('\n');
    let corpo = normal.strip_suffix('\n').unwrap_or(&normal);
    let linhas: Vec<&str> = corpo.split('\n').collect();
    let total = linhas.len();

    let inicial = inteiro_opcional(args, "linha_inicial").unwrap_or(1).max(1) as usize;
    if inicial > total {
        return Err(ToolError::new(format!(
            "`{rel}` tem {total} linhas; `linha_inicial` {inicial} está além do fim"
        )));
    }
    let pedida_final = inteiro_opcional(args, "linha_final").map(|f| f as usize);
    let final_ = match pedida_final {
        Some(f) if f < inicial => {
            return Err(ToolError::new(format!(
                "`linha_final` ({f}) é menor que `linha_inicial` ({inicial})"
            )));
        }
        Some(f) => f.min(total),
        None => total.min(inicial + LER_LINHAS_PADRAO - 1),
    };
    let truncado = pedida_final.is_none() && final_ < total;
    let mut trecho = linhas[inicial - 1..final_].join("\n");
    if final_ == total && termina_com_quebra {
        trecho.push('\n');
    }

    let mut cabecalho = format!(
        "`{rel}` · linhas {inicial}–{final_} de {total} · UTF-8{} · fim de linha {}",
        if arquivo.bom { " com BOM" } else { "" },
        arquivo.fim.nome()
    );
    if truncado {
        let _ = write!(
            cabecalho,
            " · mostrando {LER_LINHAS_PADRAO} linhas; use `linha_inicial`/`linha_final` para o restante"
        );
    }
    Ok(ToolOutput {
        conteudo: vec![Content::texto(cabecalho), Content::texto(trecho)],
        estruturado: None,
    })
}

/// Escreve via arquivo temporário + troca (a recarga a quente nunca vê o arquivo pela metade).
pub(crate) fn escrita_atomica(destino: &Path, dados: &[u8]) -> io::Result<()> {
    static CONTADOR: AtomicU64 = AtomicU64::new(0);
    let nome = destino
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temporario = destino.with_file_name(format!(
        ".{nome}.evengia-tmp-{}-{}",
        std::process::id(),
        CONTADOR.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temporario, dados)?;
    match fs::rename(&temporario, destino) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Ex.: destino aberto por outro programa que impede a troca; escreve direto.
            let _ = fs::remove_file(&temporario);
            fs::write(destino, dados)
        }
    }
}

fn escrever(sandbox: &Disco, args: &Value) -> ToolResult {
    let real = sandbox.resolver_escrita(texto(args, "caminho")?)?;
    let rel = sandbox.relativo(&real);
    let conteudo = texto(args, "conteudo")?;
    let criar_pastas = booleano(args, "criar_pastas", true);
    let sobrescrever = booleano(args, "sobrescrever", true);
    if real == sandbox.raiz() {
        return Err(ToolError::new("informe um arquivo, não a pasta do projeto"));
    }
    let existia = match fs::metadata(&real) {
        Ok(m) if m.is_dir() => {
            return Err(ToolError::new(format!("`{rel}` é uma pasta")));
        }
        Ok(_) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(erro_io("acessar", &rel, &e)),
    };
    if existia && !sobrescrever {
        return Err(ToolError::new(format!(
            "`{rel}` já existe; use `sobrescrever: true` para substituir ou `arquivo_editar` para mudar um trecho"
        )));
    }
    let antes = fs::metadata(&real).map_or(0, |m| m.len());
    if existia && fs::read(&real).is_ok_and(|b| b == conteudo.as_bytes()) {
        return Ok(com_validacao(
            sandbox,
            &rel,
            format!("Nada mudou: `{rel}` já tinha este conteúdo ({antes} bytes)."),
            json!({ "caminho": rel, "bytes": antes, "criado": false, "mudou": false }),
        ));
    }
    let mut edicao = sandbox
        .desfazer
        .abrir(AUTOR_CLAUDE_ID, format!("escrever {rel}"));
    edicao.antes(&real)?;
    if let Some(pasta) = real.parent()
        && !pasta.exists()
    {
        if !criar_pastas {
            return Err(ToolError::new(format!(
                "a pasta `{}` não existe; use `criar_pastas: true`",
                sandbox.relativo(pasta)
            )));
        }
        fs::create_dir_all(pasta)
            .map_err(|e| erro_io("criar a pasta", &sandbox.relativo(pasta), &e))?;
    }
    escrita_atomica(&real, conteudo.as_bytes()).map_err(|e| erro_io("escrever", &rel, &e))?;
    let copia = edicao.copia();
    edicao.concluir();
    let bytes = conteudo.len();
    Ok(com_validacao(
        sandbox,
        &rel,
        format!(
            "Arquivo {} `{rel}` ({}{bytes} bytes).{}",
            if existia { "sobrescrito:" } else { "criado:" },
            if existia {
                format!("{antes} → ")
            } else {
                String::new()
            },
            onde_ficou(sandbox, copia, &rel)
        ),
        json!({ "caminho": rel, "bytes": bytes, "criado": !existia, "mudou": true }),
    ))
}

/// Onde está em disco o que havia em `rel`, se foi guardado agora.
fn onde_ficou(sandbox: &Disco, copia: Option<PathBuf>, rel: &str) -> String {
    copia.map_or(String::new(), |p| {
        format!(
            " A versão anterior ficou em `{}/arquivos/{rel}`.",
            sandbox.relativo(&p)
        )
    })
}

/// Resposta de uma gravação, com os problemas do arquivo de dados que ficou: quem escreveu corrige na
/// hora, em vez de descobrir quando o jogo não abrir.
fn com_validacao(sandbox: &Disco, rel: &str, mut texto: String, mut dados: Value) -> ToolOutput {
    if rel.to_lowercase().ends_with(".cs") {
        texto.push_str(" Compile com `scripts_validar`.");
    }
    let d = crate::validacao::validar_gravado(sandbox.raiz(), rel);
    if !d.is_empty() {
        texto.push_str(&format!("\n{} problema(s) no arquivo:", d.len()));
        for x in d.iter().take(30) {
            texto.push_str(&format!("\n- {x}"));
        }
        dados["diagnosticos"] = json!(d);
    }
    ToolOutput::texto_e_json(texto, dados)
}

fn editar(sandbox: &Disco, args: &Value) -> ToolResult {
    let real = sandbox.resolver_escrita(texto(args, "caminho")?)?;
    let rel = sandbox.relativo(&real);
    let antigo = texto(args, "antigo")?;
    let novo = texto(args, "novo")?;
    let todas = booleano(args, "substituir_todas", false);
    if antigo.is_empty() {
        return Err(ToolError::new(
            "`antigo` não pode ser vazio; para criar ou reescrever o arquivo inteiro use `arquivo_escrever`",
        ));
    }
    if antigo == novo {
        return Err(ToolError::new("`antigo` e `novo` são iguais; nada a fazer"));
    }
    let meta = fs::metadata(&real).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => ToolError::new(format!(
            "`{rel}` não existe; para criar use `arquivo_escrever`"
        )),
        _ => erro_io("acessar", &rel, &e),
    })?;
    if meta.is_dir() {
        return Err(ToolError::new(format!("`{rel}` é uma pasta")));
    }
    if meta.len() > LER_MAX_BYTES {
        return Err(ToolError::new(format!(
            "`{rel}` tem {} bytes; o limite de edição é {LER_MAX_BYTES}",
            meta.len()
        )));
    }
    let bytes = fs::read(&real).map_err(|e| erro_io("ler", &rel, &e))?;
    let arquivo = decodificar(bytes, &rel)?;

    // Arquivo CRLF: compara em LF e volta para CRLF no fim (o Claude manda trechos com \n).
    let em_lf = arquivo.fim == FimDeLinha::Crlf;
    let (base, mut alvo, mut troca) = if em_lf {
        (
            arquivo.texto.replace("\r\n", "\n"),
            antigo.replace("\r\n", "\n"),
            novo.replace("\r\n", "\n"),
        )
    } else {
        (arquivo.texto.clone(), antigo.to_string(), novo.to_string())
    };
    let mut ocorrencias = base.matches(alvo.as_str()).count();
    if ocorrencias == 0 && arquivo.fim == FimDeLinha::Misto && alvo.contains('\n') {
        let alvo_crlf = alvo.replace("\r\n", "\n").replace('\n', "\r\n");
        let n = base.matches(alvo_crlf.as_str()).count();
        if n > 0 {
            alvo = alvo_crlf;
            troca = troca.replace("\r\n", "\n").replace('\n', "\r\n");
            ocorrencias = n;
        }
    }
    if ocorrencias == 0 {
        return Err(ToolError::new(format!(
            "o trecho `antigo` não foi encontrado em `{rel}`; a comparação é exata (espaços, indentação e acentos contam). Leia o arquivo com `arquivo_ler` e copie o trecho"
        )));
    }
    if ocorrencias > 1 && !todas {
        return Err(ToolError::new(format!(
            "o trecho `antigo` aparece {ocorrencias} vezes em `{rel}`; inclua mais contexto para torná-lo único ou use `substituir_todas: true`"
        )));
    }
    let linha = base
        .find(alvo.as_str())
        .map(|pos| base[..pos].matches('\n').count() + 1)
        .unwrap_or(1);
    let substituido = if todas {
        base.replace(alvo.as_str(), &troca)
    } else {
        base.replacen(alvo.as_str(), &troca, 1)
    };
    let mut resultado = if em_lf {
        substituido.replace('\n', "\r\n")
    } else {
        substituido
    };
    if arquivo.bom {
        resultado.insert(0, '\u{feff}');
    }
    let mut edicao = sandbox
        .desfazer
        .abrir(AUTOR_CLAUDE_ID, format!("editar {rel}"));
    edicao.antes(&real)?;
    escrita_atomica(&real, resultado.as_bytes()).map_err(|e| erro_io("escrever", &rel, &e))?;
    let copia = edicao.copia();
    edicao.concluir();
    let n = if todas { ocorrencias } else { 1 };
    Ok(com_validacao(
        sandbox,
        &rel,
        format!(
            "Arquivo `{rel}` editado: {n} {} a partir da linha {linha}.{}",
            if n == 1 {
                "substituição"
            } else {
                "substituições"
            },
            onde_ficou(sandbox, copia, &rel)
        ),
        json!({
            "caminho": rel,
            "substituicoes": n,
            "linha": linha,
            "bytes": resultado.len(),
            "fim_de_linha": arquivo.fim.chave(),
        }),
    ))
}

fn remover(sandbox: &Disco, args: &Value) -> ToolResult {
    let real = sandbox.resolver_sem_seguir_folha(texto(args, "caminho")?)?;
    let rel = sandbox.relativo(&real);
    if real == sandbox.raiz() {
        return Err(ToolError::recusa(
            "não é possível remover a própria pasta do projeto",
        ));
    }
    sandbox.verificar_escrita(&real)?;
    let recursivo = booleano(args, "recursivo", false);
    let meta = fs::symlink_metadata(&real).map_err(|e| erro_io("remover", &rel, &e))?;
    let tipo = meta.file_type();
    // antes de copiar o que não vai sair
    if tipo.is_dir() && !recursivo && fs::read_dir(&real).is_ok_and(|mut d| d.next().is_some()) {
        return Err(ToolError::new(format!(
            "a pasta `{rel}` não está vazia; use `recursivo: true` para remover tudo"
        )));
    }
    let mut edicao = sandbox
        .desfazer
        .abrir(AUTOR_CLAUDE_ID, format!("remover {rel}"));
    // um link sai do projeto sem o destino: não há o que guardar
    if !tipo.is_symlink() {
        edicao.antes(&real)?;
    }
    let (descricao, itens) = if tipo.is_symlink() {
        // Remove o link, nunca o destino. No Windows, links de pasta e junções saem com remove_dir.
        fs::remove_file(&real)
            .or_else(|_| fs::remove_dir(&real))
            .map_err(|e| erro_io("remover", &rel, &e))?;
        ("link removido", 1)
    } else if tipo.is_dir() {
        if recursivo {
            let itens = WalkDir::new(&real)
                .follow_links(false)
                .into_iter()
                .filter_map(Result::ok)
                .count();
            fs::remove_dir_all(&real).map_err(|e| erro_io("remover", &rel, &e))?;
            ("pasta removida", itens)
        } else {
            fs::remove_dir(&real).map_err(|e| erro_io("remover", &rel, &e))?;
            ("pasta vazia removida", 1)
        }
    } else {
        fs::remove_file(&real).map_err(|e| erro_io("remover", &rel, &e))?;
        ("arquivo removido", 1)
    };
    let copia = edicao.copia();
    if !tipo.is_symlink() {
        edicao.concluir();
    }
    let mut texto = format!("{}: `{rel}`", primeira_maiuscula(descricao));
    if itens > 1 {
        let _ = write!(texto, " ({itens} itens)");
    }
    texto.push('.');
    texto.push_str(&onde_ficou(sandbox, copia, &rel));
    Ok(ToolOutput::texto_e_json(
        texto,
        json!({ "caminho": rel, "removido": descricao, "itens": itens }),
    ))
}

fn primeira_maiuscula(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(p) => p.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
