//! Projeto portátil: uma pasta com cenas, materiais, prefabs, scripts, assets e configurações,
//! que pode ser copiada ou empacotada e aberta em outra máquina com a engine instalada.
//!
//! - Todos os caminhos são relativos à pasta do projeto ([`paths::ProjectPaths`] recusa sair dela).
//! - O manifesto `projeto.evengia.ron` ([`ProjectManifest`]) lista a versão da engine, as versões
//!   dos formatos e as dependências externas usadas (Blender, MPFB, OpenSim, Claude Code).
//! - [`Project::open`] avisa diferenças de versão ([`AvisoDeVersao`]) e reconstrói os caches;
//!   [`Project::migrate`] reescreve arquivos de formato antigo (com cópia de segurança).
//! - [`pack::pack`] gera um `.evpack` (zip deflate) sem `.evengia/`, caches nem temporários;
//!   [`pack::unpack`] abre o pacote noutra pasta.

pub mod linguagem;
pub mod pack;
pub mod paths;
pub mod template;

pub use pack::{PackReport, UnpackReport, pack, unpack};
pub use paths::{PathError, ProjectPaths, check_relative};

use crate::diag::{Diagnostic, has_errors};
use crate::error::{WorldError, WorldResult};
use crate::format::{from_ron_str, read_text, to_ron_pretty, write_text};
use crate::prefab::PrefabLibrary;
use crate::scene::migracao::{migrar_texto, trocar_numero};
use crate::scene::{
    SCENE_FORMAT_VERSION, Scene, SceneGame, ValidationContext, read_scene_version,
    validate_scene_text,
};
use crate::value::{Value, ValueMap};
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Nome do arquivo de manifesto.
pub const MANIFEST_FILE: &str = "projeto.evengia.ron";
/// Versão do formato do manifesto.
pub const MANIFEST_FORMAT_VERSION: u32 = 1;
/// Versão do formato de UI conhecida por esta engine (os arquivos `*.ui.ron` são do `game`).
pub const UI_FORMAT_VERSION: u32 = 1;
/// Pasta de estado gerado (fora do git e do pacote).
pub const STATE_DIR: &str = ".evengia";

/// Versões dos formatos de arquivo usados pelo projeto.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormatVersions {
    /// Cenas e prefabs.
    pub cena: u32,
    /// Materiais.
    pub material: u32,
    /// Snapshots.
    pub snapshot: u32,
    /// Replays.
    pub replay: u32,
    /// Telas de jogo.
    pub ui: u32,
    /// Definições de corpo.
    pub corpo: u32,
    /// Pacote `.evpack`.
    pub pacote: u32,
}

impl FormatVersions {
    /// Versões desta engine.
    pub fn current() -> Self {
        Self {
            cena: SCENE_FORMAT_VERSION,
            material: materials::MATERIAL_FORMAT_VERSION,
            snapshot: crate::snapshot::SNAPSHOT_FORMAT_VERSION,
            replay: crate::replay::REPLAY_FORMAT_VERSION,
            ui: UI_FORMAT_VERSION,
            corpo: bodies::BODY_FORMAT_VERSION,
            pacote: pack::PACK_FORMAT_VERSION,
        }
    }

    /// Pares (nome, versão), em ordem fixa.
    pub fn entries(&self) -> [(&'static str, u32); 7] {
        [
            ("cena", self.cena),
            ("material", self.material),
            ("snapshot", self.snapshot),
            ("replay", self.replay),
            ("ui", self.ui),
            ("corpo", self.corpo),
            ("pacote", self.pacote),
        ]
    }
}

/// Dependência externa usada pelo projeto (nenhuma é necessária para abrir e rodar).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalDependency {
    /// O projeto usa.
    pub usada: bool,
    /// Para quê.
    pub uso: String,
    /// Versão usada, se importa.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versao: Option<String>,
}

/// Manifesto `projeto.evengia.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectManifest {
    /// Versão do formato do manifesto.
    pub version: u32,
    /// Nome do projeto.
    pub nome: String,
    /// Versão da engine que gravou o projeto.
    pub versao_engine: String,
    /// Versões dos formatos.
    pub formatos: FormatVersions,
    /// Dependências externas (`blender`, `mpfb`, `opensim`, `claude_code`).
    #[serde(default)]
    pub dependencias_externas: BTreeMap<String, ExternalDependency>,
    /// Cena aberta ao iniciar.
    pub cena_inicial: String,
    /// Configurações livres.
    #[serde(default)]
    pub configuracoes: ValueMap,
}

impl ProjectManifest {
    /// Manifesto novo nesta versão da engine.
    pub fn new(nome: &str) -> Self {
        let dep = |usada: bool, uso: &str| ExternalDependency {
            usada,
            uso: uso.to_string(),
            versao: None,
        };
        let mut deps = BTreeMap::new();
        deps.insert(
            "blender".into(),
            dep(
                false,
                "Modelagem e exportação glTF com materiais mb:* (opcional)",
            ),
        );
        deps.insert(
            "claude_code".into(),
            dep(
                true,
                "Edição assistida pelo servidor MCP da engine (.mcp.json)",
            ),
        );
        deps.insert(
            "mpfb".into(),
            dep(
                false,
                "Personagens humanos (.mhm) importados como corpos (opcional)",
            ),
        );
        deps.insert(
            "opensim".into(),
            dep(
                false,
                "Modelos musculoesqueléticos (.osim) importados como corpos (opcional)",
            ),
        );
        Self {
            version: MANIFEST_FORMAT_VERSION,
            nome: nome.to_string(),
            versao_engine: crate::ENGINE_VERSION.to_string(),
            formatos: FormatVersions::current(),
            dependencias_externas: deps,
            cena_inicial: "cenas/inicial.scene.ron".into(),
            configuracoes: ValueMap::new(),
        }
    }

    /// Lê de texto.
    pub fn from_ron_str(texto: &str) -> WorldResult<Self> {
        let m: Self = from_ron_str(texto, MANIFEST_FILE)?;
        if m.version > MANIFEST_FORMAT_VERSION {
            return Err(WorldError::Versao {
                formato: "manifesto",
                versao: m.version,
                suportada: MANIFEST_FORMAT_VERSION,
            });
        }
        Ok(m)
    }

    /// Texto RON.
    pub fn to_ron_string(&self) -> WorldResult<String> {
        Ok(format!(
            "// Manifesto do projeto Evengia. Todos os caminhos são relativos a esta pasta.\n{}",
            to_ron_pretty(self)?
        ))
    }
}

/// Aviso ao abrir um projeto de outra versão.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AvisoDeVersao {
    /// O projeto foi gravado por outra versão da engine.
    EngineDiferente {
        /// Versão no manifesto.
        projeto: String,
        /// Versão desta engine.
        engine: String,
    },
    /// O manifesto declara um formato mais antigo: há migração.
    FormatoAntigo {
        /// Formato.
        formato: String,
        /// Versão do projeto.
        projeto: u32,
        /// Versão desta engine.
        engine: u32,
    },
    /// O projeto usa um formato mais novo que esta engine conhece: atualize a engine.
    FormatoMaisNovo {
        /// Formato.
        formato: String,
        /// Versão do projeto.
        projeto: u32,
        /// Versão desta engine.
        engine: u32,
    },
    /// Um arquivo está num formato antigo (migrável).
    ArquivoAntigo {
        /// Caminho relativo.
        caminho: String,
        /// Formato.
        formato: String,
        /// Versão do arquivo.
        versao: u32,
        /// Versão atual.
        atual: u32,
    },
}

impl AvisoDeVersao {
    /// [`Project::migrate`] resolve este aviso.
    pub fn migravel(&self) -> bool {
        match self {
            AvisoDeVersao::EngineDiferente { .. } | AvisoDeVersao::FormatoAntigo { .. } => true,
            AvisoDeVersao::ArquivoAntigo { formato, .. } => {
                formato == "cena" || formato == "prefab"
            }
            AvisoDeVersao::FormatoMaisNovo { .. } => false,
        }
    }
}

impl std::fmt::Display for AvisoDeVersao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AvisoDeVersao::EngineDiferente { projeto, engine } => write!(
                f,
                "projeto gravado pela engine {projeto}; esta é a {engine} (migrar atualiza o manifesto)"
            ),
            AvisoDeVersao::FormatoAntigo {
                formato,
                projeto,
                engine,
            } => write!(
                f,
                "formato '{formato}' do projeto é v{projeto}; esta engine usa v{engine} (migração disponível)"
            ),
            AvisoDeVersao::FormatoMaisNovo {
                formato,
                projeto,
                engine,
            } => write!(
                f,
                "formato '{formato}' do projeto é v{projeto}, mais novo que o desta engine (v{engine}): atualize a engine"
            ),
            AvisoDeVersao::ArquivoAntigo {
                caminho,
                formato,
                versao,
                atual,
            } => write!(
                f,
                "'{caminho}' ({formato}) está na versão {versao}; a atual é {atual}"
            ),
        }
    }
}

/// Resultado de uma migração.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Arquivos reescritos.
    pub migrados: Vec<String>,
    /// Cópias de segurança (relativas ao projeto).
    pub copias: Vec<String>,
    /// Arquivos que esta etapa não sabe migrar.
    pub pendentes: Vec<String>,
    /// O manifesto foi atualizado.
    pub manifesto_atualizado: bool,
}

/// Índice dos arquivos do projeto (cache em `.evengia/cache/indice.ron`): tamanho e hash de
/// cada arquivo, usado para detectar mudanças e invalidar caches derivados.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectIndex {
    /// Versão da engine que gerou.
    pub versao_engine: String,
    /// Caminho relativo → (bytes, blake3 em hexadecimal).
    pub arquivos: BTreeMap<String, (u64, String)>,
}

/// Projeto aberto.
#[derive(Clone, Debug)]
pub struct Project {
    /// Pasta do projeto.
    pub raiz: PathBuf,
    /// Manifesto.
    pub manifesto: ProjectManifest,
    /// Caminhos seguros.
    pub paths: ProjectPaths,
}

/// O caminho relativo (com `/`) deve ficar fora de pacotes e índices: estado gerado, caches,
/// saídas de compilação, controle de versão e temporários.
pub fn is_generated_path(rel: &str) -> bool {
    const PASTAS: &[&str] = &[
        STATE_DIR,
        "bin",
        "obj",
        "target",
        ".git",
        ".vs",
        ".idea",
        "cache",
        "__pycache__",
    ];
    const SUFIXOS: &[&str] = &[".tmp", ".tmp-evengia", "~", ".swp", ".bak", ".evpack"];
    const NOMES: &[&str] = &[".DS_Store", "Thumbs.db", "desktop.ini"];
    let partes: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    if partes.iter().any(|p| PASTAS.contains(p)) {
        return true;
    }
    let nome = partes.last().copied().unwrap_or_default();
    NOMES.contains(&nome) || SUFIXOS.iter().any(|s| nome.ends_with(s))
}

impl Project {
    /// Cria um projeto novo em `dir` (vazia ou inexistente) a partir do modelo embutido.
    pub fn create(dir: &Path, nome: &str) -> WorldResult<Project> {
        prepare_empty_dir(dir)?;
        let versao = crate::ENGINE_VERSION;
        for d in template::PROJECT_DIRS {
            std::fs::create_dir_all(dir.join(d)).map_err(|e| WorldError::io(dir.join(d), e))?;
        }
        for (rel, conteudo) in template::TEMPLATE_FILES {
            let texto = no_formato_atual(rel, template::fill(conteudo, nome, versao));
            write_text(&dir.join(rel), &texto)?;
        }
        for (rel, bytes) in template::TEMPLATE_BINARY_FILES {
            crate::format::write_bytes(&dir.join(rel), bytes)?;
        }
        let (p, _) = Project::open(dir)?;
        Ok(p)
    }

    /// Dos `arquivos` do projeto em `dir` (relativos, com `/`), os que não são iguais aos de um projeto
    /// recém-criado por [`Self::create`] com o mesmo nome: é o que a pessoa fez. Na dúvida (arquivo que não se
    /// lê, criado por outra versão da engine), é dela. Fim de linha não conta.
    pub fn changed_since_creation(dir: &Path, arquivos: &[String]) -> Vec<String> {
        let sem_cr = |b: &[u8]| -> Vec<u8> { b.iter().copied().filter(|c| *c != b'\r').collect() };
        let nome = read_text(&dir.join(MANIFEST_FILE))
            .and_then(|t| ProjectManifest::from_ron_str(&t))
            .map(|m| m.nome)
            .unwrap_or_default();
        let igual = |rel: &String| {
            let Ok(atual) = std::fs::read(dir.join(rel)) else {
                return false;
            };
            if let Some((_, b)) = template::TEMPLATE_BINARY_FILES
                .iter()
                .find(|(r, _)| r == rel)
            {
                return atual == *b;
            }
            template::TEMPLATE_FILES
                .iter()
                .find(|(r, _)| r == rel)
                .is_some_and(|(_, texto)| {
                    let novo =
                        no_formato_atual(rel, template::fill(texto, &nome, crate::ENGINE_VERSION));
                    sem_cr(&atual) == sem_cr(novo.as_bytes())
                })
        };
        arquivos.iter().filter(|a| !igual(a)).cloned().collect()
    }

    /// Cria um projeto copiando um modelo do disco (ex.: `templates/projeto` ou um modelo do
    /// usuário). Os marcadores `{{nome}}` e `{{versao_engine}}` são trocados nos textos.
    pub fn create_from_template(dir: &Path, nome: &str, modelo: &Path) -> WorldResult<Project> {
        if !modelo.join(MANIFEST_FILE).is_file() {
            return Err(WorldError::Projeto(format!(
                "'{}' não é um modelo de projeto (falta {MANIFEST_FILE})",
                modelo.display()
            )));
        }
        prepare_empty_dir(dir)?;
        for ent in walkdir::WalkDir::new(modelo)
            .sort_by_file_name()
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            let rel = ent
                .path()
                .strip_prefix(modelo)
                .unwrap_or(ent.path())
                .to_string_lossy()
                .replace('\\', "/");
            if rel.is_empty() || is_generated_path(&rel) {
                continue;
            }
            let alvo = dir.join(&rel);
            if ent.file_type().is_dir() {
                std::fs::create_dir_all(&alvo).map_err(|e| WorldError::io(&alvo, e))?;
            } else if ent.file_type().is_file() {
                let bytes = std::fs::read(ent.path()).map_err(|e| WorldError::io(ent.path(), e))?;
                match String::from_utf8(bytes) {
                    Ok(t) => {
                        let t = template::fill(&t, nome, crate::ENGINE_VERSION);
                        write_text(&alvo, &no_formato_atual(&rel, t))?
                    }
                    Err(e) => crate::format::write_bytes(&alvo, e.as_bytes())?,
                }
            }
        }
        let (p, _) = Project::open(dir)?;
        Ok(p)
    }

    /// Abre um projeto: lê o manifesto, compara versões (avisos), confere arquivos de formato
    /// antigo e reconstrói os caches em `.evengia/`.
    pub fn open(dir: &Path) -> WorldResult<(Project, Vec<AvisoDeVersao>)> {
        let arquivo = dir.join(MANIFEST_FILE);
        if !arquivo.is_file() {
            return Err(WorldError::Projeto(format!(
                "'{}' não é um projeto Evengia (falta {MANIFEST_FILE})",
                dir.display()
            )));
        }
        let manifesto = ProjectManifest::from_ron_str(&read_text(&arquivo)?)?;
        let p = Project {
            raiz: dir.to_path_buf(),
            paths: ProjectPaths::new(dir),
            manifesto,
        };
        check_relative(&p.manifesto.cena_inicial)?;
        let avisos = p.version_warnings();
        p.rebuild_caches()?;
        Ok((p, avisos))
    }

    /// Diferenças de versão entre o projeto e esta engine.
    pub fn version_warnings(&self) -> Vec<AvisoDeVersao> {
        let mut out = Vec::new();
        if self.manifesto.versao_engine != crate::ENGINE_VERSION {
            out.push(AvisoDeVersao::EngineDiferente {
                projeto: self.manifesto.versao_engine.clone(),
                engine: crate::ENGINE_VERSION.to_string(),
            });
        }
        let atual = FormatVersions::current();
        for ((nome, v), (_, a)) in self
            .manifesto
            .formatos
            .entries()
            .into_iter()
            .zip(atual.entries())
        {
            if v < a {
                out.push(AvisoDeVersao::FormatoAntigo {
                    formato: nome.into(),
                    projeto: v,
                    engine: a,
                });
            } else if v > a {
                out.push(AvisoDeVersao::FormatoMaisNovo {
                    formato: nome.into(),
                    projeto: v,
                    engine: a,
                });
            }
        }
        for rel in self.files_with_suffix(&[".scene.ron", ".prefab.ron", ".material.ron"]) {
            let Ok(abs) = self.paths.resolve(&rel) else {
                continue;
            };
            let Ok(texto) = read_text(&abs) else {
                continue;
            };
            let (formato, atual) = if rel.ends_with(".material.ron") {
                ("material", materials::MATERIAL_FORMAT_VERSION)
            } else if rel.ends_with(".prefab.ron") {
                ("prefab", SCENE_FORMAT_VERSION)
            } else {
                ("cena", SCENE_FORMAT_VERSION)
            };
            let versao = if formato == "material" {
                ron::from_str::<SoVersaoLeniente>(&texto)
                    .map(|v| v.version)
                    .ok()
            } else {
                read_scene_version(&texto, &rel).ok()
            };
            if let Some(v) = versao
                && v < atual
            {
                out.push(AvisoDeVersao::ArquivoAntigo {
                    caminho: rel,
                    formato: formato.into(),
                    versao: v,
                    atual,
                });
            }
        }
        out
    }

    /// Caminho absoluto seguro de um caminho do projeto.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, PathError> {
        self.paths.resolve(rel)
    }

    /// Pasta de estado gerado (`.evengia/`).
    pub fn state_dir(&self) -> PathBuf {
        self.raiz.join(STATE_DIR)
    }

    /// Grava o manifesto.
    pub fn save_manifest(&self) -> WorldResult<()> {
        write_text(
            &self.raiz.join(MANIFEST_FILE),
            &self.manifesto.to_ron_string()?,
        )
    }

    /// Arquivos do projeto (relativos, com `/`, em ordem), sem estado gerado nem temporários.
    pub fn list_files(&self) -> Vec<String> {
        project_files(&self.raiz)
    }

    fn files_with_suffix(&self, sufixos: &[&str]) -> Vec<String> {
        self.list_files()
            .into_iter()
            .filter(|f| sufixos.iter().any(|s| f.ends_with(s)))
            .collect()
    }

    /// Cenas do projeto.
    pub fn scenes(&self) -> Vec<String> {
        self.files_with_suffix(&[".scene.ron"])
    }

    /// Prefabs do projeto.
    pub fn prefabs(&self) -> Vec<String> {
        self.files_with_suffix(&[".prefab.ron"])
    }

    /// Biblioteca de prefabs do projeto.
    pub fn prefab_library<G: SceneGame>(&self) -> PrefabLibrary<G> {
        PrefabLibrary::new(Some(&self.raiz))
    }

    /// Materiais do projeto (básicos + biblioteca dada + `materiais/`).
    pub fn materials(&self, biblioteca: Option<&Path>) -> (MaterialRegistry, Vec<Diagnostic>) {
        crate::build::load_materials(Some(&self.raiz), biblioteca)
    }

    /// Recria `.evengia/` (cache, eras, snapshots, replays, shm) e o índice de arquivos.
    pub fn rebuild_caches(&self) -> WorldResult<ProjectIndex> {
        let estado = self.state_dir();
        for d in ["cache", "eras", "snapshots", "replays", "shm"] {
            let p = estado.join(d);
            std::fs::create_dir_all(&p).map_err(|e| WorldError::io(&p, e))?;
            crate::format::remove_stale_temporaries(&p);
        }
        let mut indice = ProjectIndex {
            versao_engine: crate::ENGINE_VERSION.to_string(),
            arquivos: BTreeMap::new(),
        };
        for rel in self.list_files() {
            let abs = self.raiz.join(&rel);
            let bytes = match std::fs::read(&abs) {
                Ok(b) => b,
                // apagado ou renomeado por outro programa depois de listado
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(WorldError::io(&abs, e)),
            };
            indice.arquivos.insert(
                rel,
                (
                    bytes.len() as u64,
                    blake3::hash(&bytes).to_hex().to_string(),
                ),
            );
        }
        // é um cache: quem não o acha o refaz, então não gravar não impede o projeto de abrir
        let caminho = estado.join("cache").join("indice.ron");
        let texto = to_ron_pretty(&indice)?;
        if let Err(e) = crate::format::write_bytes_patient(&caminho, texto.as_bytes()) {
            tracing::warn!("índice de arquivos do projeto não gravado: {e}");
        }
        Ok(indice)
    }

    /// Valida cenas e prefabs do projeto (sintaxe, esquema, ids, caminhos, parâmetros,
    /// câmeras, materiais). Diagnósticos com arquivo:linha:coluna.
    pub fn validate<G: SceneGame>(&self) -> Vec<Diagnostic> {
        let (reg, mut diags) = self.materials(None);
        let mut lib = self.prefab_library::<G>();
        for rel in self.scenes().into_iter().chain(self.prefabs()) {
            let Ok(abs) = self.paths.resolve(&rel) else {
                continue;
            };
            let texto = match read_text(&abs) {
                Ok(t) => t,
                Err(e) => {
                    diags.push(Diagnostic::erro(&rel, (0, 0), "leitura", e.to_string()));
                    continue;
                }
            };
            if rel.ends_with(".prefab.ron") {
                diags.extend(validate_prefab_text::<G>(
                    &texto, &rel, &self.raiz, &reg, &mut lib,
                ));
            } else {
                let mut ctx = ValidationContext::new(&rel)
                    .with_root(&self.raiz)
                    .with_materials(&reg)
                    .with_prefabs(&mut lib);
                let (cena, achados) = validate_scene_text::<G>(&texto, &mut ctx);
                let com_erro = achados.iter().any(Diagnostic::is_error);
                diags.extend(achados);
                if let Some(cena) = cena.filter(|_| !com_erro) {
                    diags.extend(crate::scene::colocacao::conferir_personagens(
                        &cena,
                        Some(&texto),
                        &rel,
                        Some(&self.raiz),
                        &reg,
                        &mut lib,
                    ));
                }
            }
        }
        if self
            .paths
            .resolve(&self.manifesto.cena_inicial)
            .map(|p| !p.is_file())
            .unwrap_or(true)
        {
            diags.push(Diagnostic::erro(
                MANIFEST_FILE,
                (0, 0),
                "cena-inicial",
                format!("cena inicial '{}' não existe", self.manifesto.cena_inicial),
            ));
        }
        diags
    }

    /// Reescreve no formato atual os arquivos antigos (cenas e prefabs), com cópia de segurança
    /// em `.evengia/migracao/`, e atualiza o manifesto (versão da engine e formatos). `G` é o
    /// tipo da seção de jogo das cenas (o do crate `game`; `()` sem regras de jogo).
    pub fn migrate<G: SceneGame>(&mut self) -> WorldResult<MigrationReport> {
        let mut rel_out = MigrationReport::default();
        for aviso in self.version_warnings() {
            let AvisoDeVersao::ArquivoAntigo {
                caminho,
                formato,
                versao,
                ..
            } = aviso
            else {
                continue;
            };
            let abs = self.paths.resolve(&caminho)?;
            let texto = read_text(&abs)?;
            match formato.as_str() {
                "cena" => {
                    let s: Scene<G> = Scene::from_ron_str(&texto, &caminho)?;
                    let copia = format!("{STATE_DIR}/migracao/v{versao}/{caminho}");
                    write_text(&self.raiz.join(&copia), &texto)?;
                    if versao == 0 {
                        s.save(&abs)?;
                    } else {
                        // só os trechos que mudam: comentários e formatação ficam
                        write_text(&abs, &migrar_texto(&texto, &caminho)?.0)?;
                    }
                    rel_out.copias.push(copia);
                    rel_out.migrados.push(caminho);
                }
                "prefab" => {
                    crate::prefab::PrefabDef::<G>::from_ron_str(&texto, &caminho)?;
                    let copia = format!("{STATE_DIR}/migracao/v{versao}/{caminho}");
                    write_text(&self.raiz.join(&copia), &texto)?;
                    write_text(&abs, &migrar_texto(&texto, &caminho)?.0)?;
                    rel_out.copias.push(copia);
                    rel_out.migrados.push(caminho);
                }
                _ => rel_out.pendentes.push(caminho),
            }
        }
        let novo = FormatVersions::current();
        if self.manifesto.formatos != novo
            || self.manifesto.versao_engine != crate::ENGINE_VERSION
            || self.manifesto.version != MANIFEST_FORMAT_VERSION
        {
            let mut f = novo;
            // Formatos mais novos que a engine não são rebaixados.
            let antigo = &self.manifesto.formatos;
            f.cena = f.cena.max(antigo.cena);
            f.material = f.material.max(antigo.material);
            f.snapshot = f.snapshot.max(antigo.snapshot);
            f.replay = f.replay.max(antigo.replay);
            f.ui = f.ui.max(antigo.ui);
            f.corpo = f.corpo.max(antigo.corpo);
            f.pacote = f.pacote.max(antigo.pacote);
            self.manifesto.formatos = f;
            self.manifesto.versao_engine = crate::ENGINE_VERSION.to_string();
            self.manifesto.version = MANIFEST_FORMAT_VERSION;
            self.save_manifest()?;
            rel_out.manifesto_atualizado = true;
        }
        self.rebuild_caches()?;
        Ok(rel_out)
    }

    /// Valor de uma configuração do manifesto.
    pub fn setting(&self, nome: &str) -> Option<&Value> {
        self.manifesto.configuracoes.get(nome)
    }
}

/// Arquivo de um modelo de projeto no formato atual: um projeto recém-criado não nasce com aviso de
/// formato antigo. O que não dá para migrar fica como está e aparece na validação.
fn no_formato_atual(rel: &str, texto: String) -> String {
    let novo = if rel == MANIFEST_FILE {
        let mut t = texto.clone();
        for (nome, v) in FormatVersions::current().entries() {
            t = trocar_numero(&t, &["formatos", nome], v).unwrap_or(t);
        }
        Some(t)
    } else if rel.ends_with(".scene.ron") || rel.ends_with(".prefab.ron") {
        let versao = read_scene_version(&texto, rel).ok();
        // cena no formato 0 tem outros campos; prefab sem versão é o formato 1
        let migravel = versao == Some(1) || (versao == Some(0) && rel.ends_with(".prefab.ron"));
        migravel
            .then(|| migrar_texto(&texto, rel).ok().map(|(t, _)| t))
            .flatten()
    } else {
        None
    };
    novo.unwrap_or(texto)
}

/// Valida um prefab (como cena de prefab: `quando`/`chance` permitidos).
pub fn validate_prefab_text<G: SceneGame>(
    texto: &str,
    arquivo: &str,
    raiz: &Path,
    reg: &MaterialRegistry,
    lib: &mut PrefabLibrary<G>,
) -> Vec<Diagnostic> {
    let def = match crate::prefab::PrefabDef::<G>::from_ron_str(texto, arquivo) {
        Ok(d) => d,
        Err(WorldError::Ron(d)) => return vec![d],
        Err(e) => return vec![Diagnostic::erro(arquivo, (0, 0), "prefab", e.to_string())],
    };
    let mut diags = Vec::new();
    for (nome, p) in &def.params {
        if let Err(m) = p.check(nome, &p.padrao) {
            let pos = crate::diag::SourceLocator::new(texto)
                .string(nome)
                .unwrap_or((0, 0));
            diags.push(Diagnostic::erro(arquivo, pos, "param-padrao", m));
        }
    }
    // Valida as entidades como uma cena, com os textos `${...}` aceitos.
    let mut cena = Scene::<G>::new(&def.nome, sim_core::Dim::D3);
    cena.entidades = def.entidades.clone();
    let mut ctx = ValidationContext::new(arquivo)
        .with_root(raiz)
        .with_materials(reg)
        .with_prefabs(lib);
    ctx.eh_prefab = true;
    diags.extend(
        crate::scene::validate_scene(&cena, Some(texto), &mut ctx)
            .into_iter()
            .filter(|d| d.codigo != "nome-vazio"),
    );
    for e in &def.entidades {
        if let Some(q) = &e.quando {
            let mut vals: ValueMap = def
                .params
                .iter()
                .map(|(k, p)| (k.clone(), p.padrao.clone()))
                .collect();
            vals.insert("seed".into(), Value::Int(0));
            vals.insert("id".into(), Value::Text("x".into()));
            if let Err(m) = crate::prefab::expr::eval_condition(q, &vals) {
                let pos = crate::diag::SourceLocator::new(texto)
                    .string(q)
                    .unwrap_or((0, 0));
                diags.push(Diagnostic::erro(arquivo, pos, "condicao", m));
            }
        }
    }
    // recursos citados pela seção de jogo do prefab (só com a pasta de um projeto de verdade)
    if raiz.join(MANIFEST_FILE).is_file() {
        let loc = crate::diag::SourceLocator::new(texto);
        let campo = loc.field("game").unwrap_or((0, 0));
        for (citado, msg) in def.game.check_resources(raiz) {
            let pos = loc.string(&citado).unwrap_or(campo);
            diags.push(Diagnostic::aviso(arquivo, pos, "jogo-recurso", msg));
        }
    }
    diags
}

#[derive(Deserialize)]
struct SoVersaoLeniente {
    #[serde(default)]
    version: u32,
}

/// Arquivos de uma pasta de projeto (relativos, com `/`, ordenados), sem estado gerado, caches,
/// temporários e links simbólicos.
pub fn project_files(raiz: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let it = walkdir::WalkDir::new(raiz)
        .sort_by_file_name()
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            let rel = e
                .path()
                .strip_prefix(raiz)
                .unwrap_or(e.path())
                .to_string_lossy()
                .replace('\\', "/");
            rel.is_empty() || !is_generated_path(&rel)
        });
    for ent in it.filter_map(Result::ok) {
        if !ent.file_type().is_file() {
            continue;
        }
        let rel = ent
            .path()
            .strip_prefix(raiz)
            .unwrap_or(ent.path())
            .to_string_lossy()
            .replace('\\', "/");
        out.push(rel);
    }
    out
}

fn prepare_empty_dir(dir: &Path) -> WorldResult<()> {
    if dir.exists() {
        let mut it = std::fs::read_dir(dir).map_err(|e| WorldError::io(dir, e))?;
        if it.next().is_some() {
            return Err(WorldError::Projeto(format!(
                "a pasta '{}' não está vazia",
                dir.display()
            )));
        }
    } else {
        std::fs::create_dir_all(dir).map_err(|e| WorldError::io(dir, e))?;
    }
    Ok(())
}

/// Resumo de validação: diagnósticos e se há erros.
pub fn summarize(diags: &[Diagnostic]) -> (usize, usize, bool) {
    let erros = diags.iter().filter(|d| d.is_error()).count();
    (erros, diags.len() - erros, has_errors(diags))
}
