//! Validação de esquema dos arquivos de dados da engine, com diagnósticos
//! `arquivo:linha:coluna: erro[código]: mensagem`.
//!
//! Usada pela ferramenta MCP `projeto_validar` e pelo `evengia validar` (CI). Cobre:
//!
//! - projetos (pasta com `projeto.evengia.ron`): manifesto e versões, cenas, prefabs e materiais
//!   do projeto (validador do `world`), telas `ui/` juntas (alvos entre arquivos, imagens) e,
//!   arquivo a arquivo, o resto: corpos, geradores, SDF, assets de partículas, regras de
//!   transição, compostos e regras de música;
//! - pastas soltas (`assets/`, `examples/`): cada projeto encontrado é validado como projeto; os
//!   demais arquivos, um a um, pelo tipo (sufixo);
//! - arquivos soltos, pelo tipo.
//!
//! Também roda a verificação dos scripts C# (`evengia-scripthost --check`) e devolve os erros
//! com arquivo e linha ([`validar_scripts`]).

use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

/// Manifesto do projeto.
const MANIFESTO: &str = "projeto.evengia.ron";

/// Gravidade de um diagnóstico.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severidade {
    /// Informação.
    Info,
    /// Aviso: carrega, mas provavelmente há um engano.
    Aviso,
    /// Erro: não carrega.
    Erro,
}

impl Severidade {
    /// Nome em português (`erro`, `aviso`, `info`).
    pub fn nome(self) -> &'static str {
        match self {
            Severidade::Info => "info",
            Severidade::Aviso => "aviso",
            Severidade::Erro => "erro",
        }
    }
}

/// Um problema encontrado num arquivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostico {
    /// Arquivo (relativo à base de exibição, com `/`).
    pub arquivo: String,
    /// Linha, a partir de 1 (0 = arquivo inteiro).
    pub linha: u32,
    /// Coluna, a partir de 1 (0 = linha inteira).
    pub coluna: u32,
    /// Gravidade.
    pub severidade: Severidade,
    /// Código estável (`id-duplicado`, `ron`, `CS0103`...).
    pub codigo: String,
    /// Mensagem.
    pub mensagem: String,
}

impl Diagnostico {
    /// Novo diagnóstico.
    pub fn new(
        arquivo: impl Into<String>,
        (linha, coluna): (u32, u32),
        severidade: Severidade,
        codigo: impl Into<String>,
        mensagem: impl Into<String>,
    ) -> Self {
        Self {
            arquivo: arquivo.into(),
            linha,
            coluna,
            severidade,
            codigo: codigo.into(),
            mensagem: mensagem.into(),
        }
    }

    /// `true` se é erro.
    pub fn eh_erro(&self) -> bool {
        self.severidade == Severidade::Erro
    }
}

impl fmt::Display for Diagnostico {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.linha, self.coluna) {
            (0, _) => write!(f, "{}", self.arquivo)?,
            (l, 0) => write!(f, "{}:{l}", self.arquivo)?,
            (l, c) => write!(f, "{}:{l}:{c}", self.arquivo)?,
        }
        write!(
            f,
            ": {}[{}]: {}",
            self.severidade.nome(),
            self.codigo,
            self.mensagem.replace('\n', " ")
        )
    }
}

/// Resultado de uma validação.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Relatorio {
    /// Diagnósticos (erros primeiro, depois por arquivo e posição).
    pub diagnosticos: Vec<Diagnostico>,
    /// Arquivos verificados.
    pub arquivos: usize,
    /// Projetos verificados.
    pub projetos: usize,
    /// Arquivos `.ron` de tipo desconhecido (não verificados).
    pub ignorados: Vec<String>,
}

impl Relatorio {
    /// Quantidade de erros.
    pub fn erros(&self) -> usize {
        self.diagnosticos.iter().filter(|d| d.eh_erro()).count()
    }

    /// Quantidade de avisos.
    pub fn avisos(&self) -> usize {
        self.diagnosticos
            .iter()
            .filter(|d| d.severidade == Severidade::Aviso)
            .count()
    }

    /// Sem erros.
    pub fn ok(&self) -> bool {
        self.erros() == 0
    }

    /// Resumo de uma linha.
    pub fn resumo(&self) -> String {
        format!(
            "{} erro(s), {} aviso(s) em {} arquivo(s){}{}",
            self.erros(),
            self.avisos(),
            self.arquivos,
            if self.projetos > 0 {
                format!(" de {} projeto(s)", self.projetos)
            } else {
                String::new()
            },
            if self.ignorados.is_empty() {
                String::new()
            } else {
                format!(
                    "; {} arquivo(s) .ron de tipo desconhecido não verificados",
                    self.ignorados.len()
                )
            }
        )
    }

    fn ordenar(&mut self) {
        self.diagnosticos.sort_by(|a, b| {
            b.severidade
                .cmp(&a.severidade)
                .then_with(|| a.arquivo.cmp(&b.arquivo))
                .then_with(|| (a.linha, a.coluna).cmp(&(b.linha, b.coluna)))
        });
        self.diagnosticos.dedup();
    }
}

/// Valida os caminhos dados (projetos, pastas ou arquivos). Os caminhos dos diagnósticos saem
/// relativos a `base` quando possível.
pub fn validar(caminhos: &[PathBuf], base: &Path) -> Relatorio {
    let mut r = Relatorio::default();
    for c in caminhos {
        if c.is_dir() {
            validar_pasta(c, base, &mut r);
        } else if c.is_file() {
            validar_arquivo(c, base, None, &mut r);
        } else {
            r.diagnosticos.push(Diagnostico::new(
                exibir(c, base),
                (0, 0),
                Severidade::Erro,
                "caminho-inexistente",
                "o caminho não existe",
            ));
        }
    }
    r.ordenar();
    r
}

/// Valida um projeto (pasta com `projeto.evengia.ron`).
pub fn validar_projeto(raiz: &Path, base: &Path) -> Relatorio {
    let mut r = Relatorio::default();
    projeto(raiz, base, &mut r);
    r.ordenar();
    r
}

/// Caminho para exibição: relativo à base, com `/`.
fn exibir(caminho: &Path, base: &Path) -> String {
    let abs = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (c, b) = (abs(caminho), abs(base));
    let rel = c.strip_prefix(&b).map(Path::to_path_buf).unwrap_or(c);
    let texto = rel
        .components()
        .filter(|x| !matches!(x, Component::CurDir))
        .map(|x| x.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    crate::sandbox::caminho_exibicao(Path::new(&texto)).replace('\\', "/")
}

fn juntar(prefixo: &str, rel: &str) -> String {
    let rel = rel.replace('\\', "/");
    if prefixo.is_empty() || prefixo == "." {
        rel
    } else if rel.is_empty() {
        prefixo.to_string()
    } else {
        format!("{prefixo}/{rel}")
    }
}

fn validar_pasta(pasta: &Path, base: &Path, r: &mut Relatorio) {
    if pasta.join(MANIFESTO).is_file() {
        projeto(pasta, base, r);
        return;
    }
    let mut it = walkdir::WalkDir::new(pasta)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter();
    while let Some(item) = it.next() {
        let Ok(item) = item else {
            continue;
        };
        let nome = item.file_name().to_string_lossy().to_lowercase();
        if item.file_type().is_dir() {
            if item.depth() > 0
                && (matches!(
                    nome.as_str(),
                    ".evengia" | ".git" | "bin" | "obj" | "target"
                ))
            {
                it.skip_current_dir();
                continue;
            }
            if item.depth() > 0 && item.path().join(MANIFESTO).is_file() {
                projeto(item.path(), base, r);
                it.skip_current_dir();
            }
            continue;
        }
        if item.file_type().is_file() {
            validar_arquivo(item.path(), base, None, r);
        }
    }
}

/// Contexto de um projeto para validar os arquivos dele.
struct ContextoProjeto<'a> {
    raiz: &'a Path,
    registro: &'a materials::MaterialRegistry,
}

fn projeto(raiz: &Path, base: &Path, r: &mut Relatorio) {
    r.projetos += 1;
    let prefixo = exibir(raiz, base);
    let (proj, avisos) = match world::Project::open(raiz) {
        Ok(p) => p,
        Err(e) => {
            r.diagnosticos.push(Diagnostico::new(
                juntar(&prefixo, MANIFESTO),
                (0, 0),
                Severidade::Erro,
                "projeto",
                e.to_string(),
            ));
            return;
        }
    };
    for a in avisos {
        r.diagnosticos.push(Diagnostico::new(
            juntar(&prefixo, MANIFESTO),
            (0, 0),
            Severidade::Aviso,
            "versao",
            format!("{a:?}"),
        ));
    }
    // Cenas, prefabs e materiais do projeto (validador do `world`).
    let mut cobertos: BTreeSet<String> = BTreeSet::new();
    for d in proj.validate::<game::GameRules>() {
        cobertos.insert(d.arquivo.replace('\\', "/"));
        r.diagnosticos.push(de_world(&prefixo, &d));
    }
    // Telas de UI juntas (alvos de AbrirTela entre arquivos, imagens existentes).
    let pasta_ui = raiz.join("ui");
    if pasta_ui.is_dir() {
        for d in ui::validate::validar_pasta(&pasta_ui) {
            let arquivo = d.arquivo.replace('\\', "/");
            let rel = if arquivo.starts_with("ui/") || Path::new(&arquivo).is_absolute() {
                exibir_rel(raiz, &arquivo)
            } else {
                format!("ui/{arquivo}")
            };
            let mut d2 = d.clone();
            d2.arquivo = rel;
            r.diagnosticos.push(de_world(&prefixo, &d2));
        }
    }
    if let Some(t) = crate::materiais::aviso(crate::materiais::levantar(raiz).len()) {
        // informação, e não aviso: o projeto está certo como está, e `--estrito` não deve falhar por isto
        r.diagnosticos.push(Diagnostico::new(
            juntar(&prefixo, "materiais"),
            (0, 0),
            Severidade::Info,
            "material-versao-nova",
            format!("{t}: veja com `evengia materiais atualizar`"),
        ));
    }
    let (registro, _) = proj.materials(None);
    let ctx = ContextoProjeto {
        raiz,
        registro: &registro,
    };
    for rel in proj.list_files() {
        let minusculo = rel.to_lowercase();
        let ja_validado = minusculo.ends_with(".scene.ron")
            || minusculo.ends_with(".prefab.ron")
            || minusculo.ends_with(".ui.ron")
            || minusculo == MANIFESTO
            || (minusculo.starts_with("materiais/")
                && materials::classify(Path::new(&rel)).is_some());
        if minusculo.ends_with(".scene.ron") {
            jogador_simples(raiz, &rel, &prefixo, r);
        }
        if minusculo.ends_with(".glb") || minusculo.ends_with(".gltf") {
            r.arquivos += 1;
            validar_modelo(raiz, &rel, &prefixo, r);
            continue;
        }
        if ja_validado {
            if minusculo.ends_with(".ron") {
                r.arquivos += 1;
            }
            continue;
        }
        validar_arquivo(&raiz.join(&rel), base, Some(&ctx), r);
    }
}

/// O jogador que ainda é uma cápsula ou caixa: funciona, mas o jogo parece um rascunho.
fn jogador_simples(raiz: &Path, rel: &str, prefixo: &str, r: &mut Relatorio) {
    let Ok(texto) = std::fs::read_to_string(raiz.join(rel)) else {
        return;
    };
    let Ok((cena, _)) = world::scene::migrate_scene_text::<game::GameRules>(&texto, rel) else {
        return;
    };
    for e in &cena.entidades {
        let world::scene::EntityKind::Modelo(m) = &e.kind else {
            continue;
        };
        if m.personagem.is_some()
            && m.caminho.starts_with("forma:")
            && e.tags.iter().any(|t| t == "jogador")
        {
            r.diagnosticos.push(Diagnostico::new(
                juntar(prefixo, rel),
                (0, 0),
                Severidade::Aviso,
                "jogador-forma-simples",
                format!(
                    "o jogador '{}' é uma forma simples (`{}`), sem corpo nem animação; o kit tem personagens prontos (`kit_listar`)",
                    e.id, m.caminho
                ),
            ));
        }
    }
}

/// Modelo visual: o que a importação corrigiu e as malhas abertas, uma linha por assunto.
fn validar_modelo(raiz: &Path, rel: &str, prefixo: &str, r: &mut Relatorio) {
    let arquivo = juntar(prefixo, rel);
    let mut aviso = |sev, codigo: &str, msg: String| {
        r.diagnosticos
            .push(Diagnostico::new(&arquivo, (0, 0), sev, codigo, msg));
    };
    let m = match import::modelo::importar(raiz, rel) {
        Ok(m) => m,
        Err(e) => return aviso(Severidade::Erro, "modelo", e.to_string()),
    };
    for a in &m.avisos {
        aviso(Severidade::Aviso, "modelo", a.clone());
    }
    let mut abertas: Vec<&str> = Vec::new();
    for no in m.modelo.nos.iter().filter(|n| !n.e_colisor()) {
        let Some(malha) = no.malha.and_then(|i| m.modelo.malhas.get(i as usize)) else {
            continue;
        };
        let decide_a_engine = malha
            .niveis
            .first()
            .iter()
            .flat_map(|n| &n.partes)
            .any(|p| {
                let lados = p
                    .material
                    .and_then(|i| m.modelo.materiais.get(i as usize))
                    .map(|x| x.dois_lados)
                    .unwrap_or_default();
                p.aberta && lados == visual::Lados::Automatico
            });
        if decide_a_engine {
            abertas.push(&no.nome);
        }
    }
    if !abertas.is_empty() {
        let quais = abertas
            .iter()
            .take(6)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        let mais = if abertas.len() > 6 { ", ..." } else { "" };
        aviso(
            Severidade::Aviso,
            "malha-aberta",
            format!(
                "{} malha(s) aberta(s), com o avesso à vista ({quais}{mais}): a engine desenha os dois lados; para espessura de verdade, feche a malha",
                abertas.len()
            ),
        );
    }
}

fn exibir_rel(raiz: &Path, arquivo: &str) -> String {
    let p = Path::new(arquivo);
    if p.is_absolute() {
        exibir(p, raiz)
    } else {
        arquivo.to_string()
    }
}

fn de_world(prefixo: &str, d: &world::Diagnostic) -> Diagnostico {
    Diagnostico {
        arquivo: juntar(prefixo, &d.arquivo),
        linha: d.linha,
        coluna: d.coluna,
        severidade: if d.is_error() {
            Severidade::Erro
        } else {
            Severidade::Aviso
        },
        codigo: d.codigo.clone(),
        mensagem: d.mensagem.clone(),
    }
}

fn de_material(arquivo: &str, d: &materials::Diagnostic) -> Diagnostico {
    Diagnostico {
        arquivo: arquivo.to_string(),
        linha: d.line as u32,
        coluna: d.column as u32,
        severidade: match d.severity {
            materials::Severity::Error => Severidade::Erro,
            materials::Severity::Warning => Severidade::Aviso,
            materials::Severity::Info => Severidade::Info,
        },
        codigo: if d.unknown_field.is_some() {
            world::ext::materiais::CAMPO_DESCONHECIDO.into()
        } else {
            "material".into()
        },
        mensagem: d.message.clone(),
    }
}

/// Linha e coluna de um erro do RON.
fn posicao_ron(e: &ron::error::SpannedError) -> (u32, u32) {
    (e.span.start.line as u32, e.span.start.col as u32)
}

/// Valida um arquivo pelo tipo (sufixo do nome).
fn validar_arquivo(
    caminho: &Path,
    base: &Path,
    ctx: Option<&ContextoProjeto<'_>>,
    r: &mut Relatorio,
) {
    let nome = caminho
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !nome.ends_with(".ron") {
        return;
    }
    let arquivo = exibir(caminho, base);
    let texto = match std::fs::read_to_string(caminho) {
        Ok(t) => t,
        Err(e) => {
            r.arquivos += 1;
            r.diagnosticos.push(Diagnostico::new(
                &arquivo,
                (0, 0),
                Severidade::Erro,
                "leitura",
                e.to_string(),
            ));
            return;
        }
    };
    let em_audio = caminho.components().any(|c| {
        c.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case("audio")
    });
    let erro = |codigo: &str, pos: (u32, u32), msg: String| {
        Diagnostico::new(&arquivo, pos, Severidade::Erro, codigo, msg)
    };
    let mut novos: Vec<Diagnostico> = Vec::new();
    if nome == MANIFESTO {
        if let Err(e) = world::ProjectManifest::from_ron_str(&texto) {
            novos.push(erro("manifesto", (0, 0), e.to_string()));
        }
    } else if nome.ends_with(".scene.ron") {
        let rel = arquivo.clone();
        let mut ctx_cena = world::scene::ValidationContext::<game::GameRules>::new(&rel);
        let (_, ds) = world::scene::validate_scene_text::<game::GameRules>(&texto, &mut ctx_cena);
        novos.extend(ds.iter().map(|d| de_world("", d)));
    } else if nome.ends_with(".prefab.ron") {
        let raiz = caminho.parent().unwrap_or(Path::new("."));
        let registro = materials::MaterialRegistry::builtin();
        let mut lib = world::prefab::PrefabLibrary::<game::GameRules>::new(None);
        let ds = world::project::validate_prefab_text::<game::GameRules>(
            &texto, &arquivo, raiz, &registro, &mut lib,
        );
        novos.extend(ds.iter().map(|d| de_world("", d)));
    } else if nome.ends_with(".ui.ron") {
        novos.extend(
            ui::validate::validar_texto(&texto, &arquivo)
                .iter()
                .map(|d| de_world("", d)),
        );
    } else if nome == "musica.rules.ron" || (em_audio && nome.ends_with(".rules.ron")) {
        if let Err(e) = audio::MusicRules::de_ron(&texto, caminho) {
            novos.push(erro("musica", (0, 0), e.to_string()));
        }
    } else if materials::classify(caminho).is_some() {
        let ds = match ctx {
            Some(c) => materials::validate_file_with(caminho, Some(c.registro)),
            None => materials::validate_file(caminho),
        };
        novos.extend(ds.iter().map(|d| de_material(&arquivo, d)));
    } else if nome.ends_with(".body.ron") {
        match bodies::file::body_from_ron(&texto) {
            Ok(def) => novos.extend(
                bodies::file::body_problems(&def)
                    .into_iter()
                    .map(|p| erro("corpo", (0, 0), p)),
            ),
            Err(e) => novos.push(erro("corpo", (0, 0), e.to_string())),
        }
    } else if nome.ends_with(".gen.ron") {
        if let Err(e) = generators::GeneratorSpec::from_ron(&texto) {
            novos.push(erro("gerador", (0, 0), e.to_string()));
        }
    } else if nome.ends_with(".sdf.ron") {
        if let Err(e) = generators::SdfSpec::from_ron(&texto) {
            novos.push(erro("sdf", (0, 0), e.to_string()));
        }
    } else if nome.ends_with(".asset.ron") {
        match ron::from_str::<generators::ParticleAsset>(&texto) {
            Ok(a) => {
                if let Err(e) = a.validate() {
                    novos.push(erro("asset", (0, 0), e.to_string()));
                }
            }
            Err(e) => novos.push(erro("ron", posicao_ron(&e), e.code.to_string())),
        }
    } else if nome == game::input::ARQUIVO_CONTROLES {
        novos.extend(erro_de_ron::<game::input::ArquivoControles>(
            &texto,
            "controles",
            &arquivo,
        ));
        if novos.is_empty()
            && let Err(e) = game::input::ActionMap::from_ron_str("validacao", &texto, &arquivo)
        {
            novos.push(erro("controles", (0, 0), e.to_string()));
        }
    } else if nome.ends_with(".visual.ron") {
        novos.extend(erro_de_ron::<visual::ArquivoVisual>(
            &texto, "visual", &arquivo,
        ));
    } else if nome.ends_with(".anim.ron") {
        if let Err(e) = bodies::anim::AnimationClip::from_ron(&texto) {
            novos.push(erro("animacao", (0, 0), e.to_string()));
        }
    } else if nome == "procedencia.ron" {
        novos.extend(erro_de_ron::<exportar::procedencia::Procedencia>(
            &texto,
            "procedencia",
            &arquivo,
        ));
    } else if nome.ends_with(".partida.ron") {
        novos.extend(validar_partida(&texto, &arquivo, ctx));
    } else {
        r.ignorados.push(arquivo);
        return;
    }
    let _ = ctx.map(|c| c.raiz);
    r.arquivos += 1;
    r.diagnosticos.extend(novos);
}

/// Erro de sintaxe ou de campo, com a posição.
fn erro_de_ron<T: serde::de::DeserializeOwned>(
    texto: &str,
    codigo: &str,
    arquivo: &str,
) -> Option<Diagnostico> {
    let e = world::format::ron_options().from_str::<T>(texto).err()?;
    Some(Diagnostico::new(
        arquivo,
        posicao_ron(&e),
        Severidade::Erro,
        codigo,
        e.code.to_string(),
    ))
}

/// Partida gravada: formato, condições e a cena que ela joga.
#[cfg(feature = "ia")]
fn validar_partida(
    texto: &str,
    arquivo: &str,
    ctx: Option<&ContextoProjeto<'_>>,
) -> Vec<Diagnostico> {
    use agents::partida::Partida;
    if let Some(d) = erro_de_ron::<Partida>(texto, "partida", arquivo) {
        return vec![d];
    }
    match Partida::de_texto(texto) {
        Err(e) => {
            let m = format!("{e:#}");
            // a mensagem cita a condição entre aspas simples: acha a linha dela
            let linha = m
                .strip_prefix("condição '")
                .and_then(|r| r.split("':").next())
                .and_then(|c| {
                    let escapada = c.replace('"', "\\\"");
                    texto
                        .lines()
                        .position(|l| l.contains(c) || l.contains(&escapada))
                })
                .map_or(0, |i| i as u32 + 1);
            vec![Diagnostico::new(
                arquivo,
                (linha, 0),
                Severidade::Erro,
                "partida",
                m,
            )]
        }
        Ok(p) => match (&p.cena, ctx) {
            (Some(c), Some(ctx)) if !ctx.raiz.join(c).is_file() => {
                let linha = texto
                    .lines()
                    .position(|l| l.contains(c.as_str()))
                    .map_or(0, |i| i as u32 + 1);
                vec![Diagnostico::new(
                    arquivo,
                    (linha, 0),
                    Severidade::Erro,
                    "partida",
                    format!("a cena `{c}` não existe no projeto"),
                )]
            }
            _ => Vec::new(),
        },
    }
}

#[cfg(not(feature = "ia"))]
fn validar_partida(_: &str, _: &str, _: Option<&ContextoProjeto<'_>>) -> Vec<Diagnostico> {
    Vec::new()
}

/// Problemas de um arquivo do projeto recém-gravado, no contexto do projeto (materiais, prefabs e telas
/// dele). Vazio se não é um arquivo de dados.
pub fn validar_gravado(raiz: &Path, rel: &str) -> Vec<Diagnostico> {
    if !rel.to_lowercase().ends_with(".ron") {
        return Vec::new();
    }
    if !raiz.join(MANIFESTO).is_file() {
        return validar(&[raiz.join(rel)], raiz).diagnosticos;
    }
    validar_projeto(raiz, raiz)
        .diagnosticos
        .into_iter()
        .filter(|d| d.arquivo.eq_ignore_ascii_case(rel))
        .collect()
}

/// Resultado da verificação dos scripts C#.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct VerificacaoScripts {
    /// Diagnósticos (arquivo relativo ao projeto, `scripts/...`).
    pub diagnosticos: Vec<Diagnostico>,
    /// Arquivos `.cs` verificados.
    pub arquivos: usize,
    /// Resumo impresso pelo host.
    pub resumo: String,
    /// Código de saída do host.
    pub codigo_saida: i32,
    /// Duração, ms.
    pub duracao_ms: u64,
}

impl VerificacaoScripts {
    /// Sem erros.
    pub fn ok(&self) -> bool {
        !self.diagnosticos.iter().any(Diagnostico::eh_erro)
    }
}

/// Executável do host de scripts (`EVENGIA_SCRIPTHOST`, ao lado do executável atual ou a saída
/// de compilação em `scripting/`).
pub fn host_de_scripts() -> Option<PathBuf> {
    api::scripts::find_script_host()
}

/// Compila os scripts C# de `<projeto>/scripts` com `evengia-scripthost --check` e devolve os
/// diagnósticos com arquivo e linha. Sem scripts, devolve vazio sem chamar o host.
pub fn validar_scripts(projeto: &Path) -> Result<VerificacaoScripts, String> {
    let pasta = projeto.join("scripts");
    let fontes = walkdir::WalkDir::new(&pasta)
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            e.depth() == 0 || !(n == "bin" || n == "obj" || n.starts_with('.'))
        })
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type().is_file()
                && e.path()
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("cs"))
        })
        .count();
    if fontes == 0 {
        return Ok(VerificacaoScripts {
            resumo: "nenhum script C# em scripts/".into(),
            ..Default::default()
        });
    }
    let exe = host_de_scripts().ok_or_else(|| {
        format!(
            "host de scripts (evengia-scripthost) não encontrado: defina {} ou compile scripting/",
            api::scripts::ENV_SCRIPTHOST
        )
    })?;
    let mut cmd = if exe
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
    {
        let mut c = Command::new("dotnet");
        c.arg(&exe);
        c
    } else {
        Command::new(&exe)
    };
    cmd.arg("--check")
        .arg("--scripts")
        .arg(&pasta)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    esconder_janela(&mut cmd);
    let inicio = Instant::now();
    let saida = executar_com_prazo(cmd, Duration::from_secs(180))
        .map_err(|e| format!("não foi possível executar {}: {e}", exe.display()))?;
    let mut diagnosticos = Vec::new();
    for linha in saida.stdout.lines() {
        if let Some(d) = diagnostico_csharp(linha) {
            diagnosticos.push(d);
        }
    }
    Ok(VerificacaoScripts {
        diagnosticos,
        arquivos: fontes,
        resumo: saida.stderr.trim().to_string(),
        codigo_saida: saida.codigo,
        duracao_ms: inicio.elapsed().as_millis() as u64,
    })
}

/// `Pasta/Arquivo.cs(3,5): error CS0103: mensagem` → diagnóstico com `scripts/` na frente.
fn diagnostico_csharp(linha: &str) -> Option<Diagnostico> {
    let linha = linha.trim();
    let abre = linha.find(".cs(")? + 3;
    let fecha = abre + linha[abre..].find(')')?;
    let arquivo = &linha[..abre];
    let mut pos = linha[abre + 1..fecha].split(',');
    let l: u32 = pos.next()?.trim().parse().ok()?;
    let c: u32 = pos.next().and_then(|x| x.trim().parse().ok()).unwrap_or(0);
    let resto = linha[fecha + 1..].trim_start_matches(':').trim();
    let (cabeca, mensagem) = resto.split_once(':')?;
    let mut partes = cabeca.split_whitespace();
    let severidade = match partes.next()? {
        "error" => Severidade::Erro,
        "warning" => Severidade::Aviso,
        _ => Severidade::Info,
    };
    let codigo = partes.next().unwrap_or("").to_string();
    let arquivo = arquivo.replace('\\', "/");
    let arquivo = if arquivo.starts_with("scripts/") {
        arquivo
    } else {
        format!("scripts/{arquivo}")
    };
    Some(Diagnostico::new(
        arquivo,
        (l, c),
        severidade,
        codigo,
        mensagem.trim(),
    ))
}

/// Saída de um processo externo.
#[derive(Debug, Clone, Default)]
pub struct SaidaProcesso {
    /// Código de saída (-1 = morto pelo prazo).
    pub codigo: i32,
    /// Saída padrão.
    pub stdout: String,
    /// Saída de erro.
    pub stderr: String,
}

/// Executa um comando com prazo, lendo as duas saídas em paralelo.
pub fn executar_com_prazo(mut cmd: Command, prazo: Duration) -> std::io::Result<SaidaProcesso> {
    let mut filho = cmd.spawn()?;
    let ler = |s: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut texto = String::new();
            if let Some(mut s) = s {
                let mut bytes = Vec::new();
                let _ = s.read_to_end(&mut bytes);
                texto = String::from_utf8_lossy(&bytes).into_owned();
            }
            texto
        })
    };
    let out = ler(filho
        .stdout
        .take()
        .map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = ler(filho
        .stderr
        .take()
        .map(|s| Box::new(s) as Box<dyn Read + Send>));
    let inicio = Instant::now();
    let codigo = loop {
        if let Some(st) = filho.try_wait()? {
            break st.code().unwrap_or(-1);
        }
        if inicio.elapsed() > prazo {
            let _ = filho.kill();
            let _ = filho.wait();
            break -1;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Ok(SaidaProcesso {
        codigo,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

/// No Windows, não abre janela de console para processos auxiliares.
pub fn esconder_janela(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Formata os scripts com `dotnet format` quando o projeto tem um `.csproj` (em `scripts/` ou na
/// raiz). `aplicar = false` só confere (`--verify-no-changes`).
pub fn formatar_scripts(projeto: &Path, aplicar: bool) -> Result<SaidaProcesso, String> {
    let csproj = [projeto.join("scripts"), projeto.to_path_buf()]
        .iter()
        .filter_map(|p| std::fs::read_dir(p).ok())
        .flat_map(|d| d.flatten())
        .map(|e| e.path())
        .find(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("csproj"))
        })
        .ok_or_else(|| {
            "o projeto não tem .csproj (os scripts são compilados pelo host Roslyn); não há o que formatar com dotnet format".to_string()
        })?;
    let mut cmd = Command::new("dotnet");
    cmd.arg("format").arg(&csproj);
    if !aplicar {
        cmd.arg("--verify-no-changes");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    esconder_janela(&mut cmd);
    executar_com_prazo(cmd, Duration::from_secs(300))
        .map_err(|e| format!("não foi possível executar dotnet format: {e}"))
}
