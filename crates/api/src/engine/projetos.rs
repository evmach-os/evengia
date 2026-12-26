//! Projetos: criar (vazio ou de um modelo de jogo), abrir outro na mesma sessão, e editar arquivos
//! do projeto no mesmo desfazer da cena.

use super::{ApplyResult, Engine, EngineInfo, build_world};
use crate::config::EngineMode;
use crate::error::{ApiError, ApiResult};
use game::GameRules;
use std::path::{Path, PathBuf};
use world::edit::SceneEditor;
use world::project::MANIFEST_FILE;
use world::{Author, EdicaoArquivo, Project, ProjectManifest, Scene};

/// Pasta dos modelos de jogo, relativa à instalação da engine.
const PASTA_MODELOS: &str = "templates/jogos";
/// Variável de ambiente com a pasta dos modelos de jogo.
pub const ENV_MODELOS: &str = "EVENGIA_MODELOS";

/// Modelo de jogo (`templates/jogos/<nome>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeloDeJogo {
    /// Nome (o da pasta).
    pub nome: String,
    /// Título.
    pub titulo: String,
    /// Do que é o jogo: o primeiro parágrafo do `CLAUDE.md`, sem o recado de ler o roteiro.
    pub descricao: String,
    /// Pasta.
    pub pasta: PathBuf,
}

/// Projeto criado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjetoCriado {
    /// Pasta.
    pub pasta: PathBuf,
    /// Nome.
    pub nome: String,
    /// Cena inicial.
    pub cena_inicial: String,
    /// Modelo usado.
    pub modelo: Option<String>,
}

/// Pasta dos modelos: `EVENGIA_MODELOS`, ao lado do executável (ou acima dele) ou no repositório.
fn pasta_modelos() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(ENV_MODELOS).map(PathBuf::from)
        && p.is_dir()
    {
        return Some(p);
    }
    let exe = std::env::current_exe().ok();
    exe.iter()
        .flat_map(|e| e.ancestors().skip(1))
        .map(Path::to_path_buf)
        .chain(pastas::desenvolvimento::repositorio())
        .map(|a| a.join(PASTA_MODELOS))
        .find(|p| p.is_dir())
}

/// Modelos de jogo instalados, em ordem de nome.
pub fn modelos_de_jogo() -> Vec<ModeloDeJogo> {
    let Some(dir) = pasta_modelos().and_then(|p| std::fs::read_dir(p).ok()) else {
        return Vec::new();
    };
    let mut v: Vec<ModeloDeJogo> = dir
        .flatten()
        .filter_map(|e| {
            let pasta = e.path();
            let texto = std::fs::read_to_string(pasta.join(MANIFEST_FILE)).ok()?;
            let nome = e.file_name().to_string_lossy().into_owned();
            let titulo = ProjectManifest::from_ron_str(&texto)
                .map(|m| m.nome)
                .ok()
                .filter(|n| !n.contains("{{") && !n.trim().is_empty())
                .unwrap_or_else(|| nome.replace('-', " "));
            let descricao = std::fs::read_to_string(pasta.join("CLAUDE.md"))
                .map(|t| sobre_o_jogo(&t))
                .unwrap_or_default();
            Some(ModeloDeJogo {
                nome,
                titulo,
                descricao,
                pasta,
            })
        })
        .collect();
    v.sort_by(|a, b| a.nome.cmp(&b.nome));
    v
}

fn primeiro_paragrafo(t: &str) -> String {
    t.lines()
        .map(str::trim)
        .skip_while(|l| l.is_empty() || l.starts_with('#'))
        .take_while(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn sobre_o_jogo(t: &str) -> String {
    let p = primeiro_paragrafo(t).replace("**", "");
    let p = p.strip_prefix("Projeto Evengia autônomo: ").unwrap_or(&p);
    let frases: Vec<&str> = p
        .split_inclusive(". ")
        .filter(|f| !f.contains("ROTEIRO.md"))
        .collect();
    frases.concat().trim().to_string()
}

/// Os modelos de jogo têm nome próprio no manifesto e no título do menu: troca pelo que foi pedido.
fn dar_nome(pasta: &Path, antigo: &str, novo: &str) {
    for (arquivo, campo) in [(MANIFEST_FILE, "nome"), ("ui/tema.ui.ron", "\"titulo\"")] {
        let caminho = pasta.join(arquivo);
        let Ok(t) = std::fs::read_to_string(&caminho) else {
            continue;
        };
        let trocado = t.replacen(
            &format!("{campo}: {antigo:?}"),
            &format!("{campo}: {novo:?}"),
            1,
        );
        if trocado != t
            && let Err(e) = std::fs::write(&caminho, trocado)
        {
            tracing::warn!("nome do jogo não gravado em {}: {e}", caminho.display());
        }
    }
}

/// Cria um projeto em `pasta` (vazia ou inexistente), do modelo básico ou de um modelo de jogo.
/// Não troca o projeto aberto: use [`Engine::abrir_projeto`] em seguida.
pub fn criar_projeto(pasta: &Path, nome: &str, modelo: Option<&str>) -> ApiResult<ProjetoCriado> {
    let nome = nome.trim();
    if nome.is_empty() {
        return Err(ApiError::invalid("projeto sem nome"));
    }
    if !pasta.is_absolute() {
        return Err(ApiError::invalid(format!(
            "a pasta '{}' precisa ser um caminho completo",
            pasta.display()
        )));
    }
    let modelo = modelo.map(str::trim).filter(|m| !m.is_empty());
    let p = match modelo {
        None => Project::create(pasta, nome)?,
        Some(m) => {
            let modelos = modelos_de_jogo();
            let achado = modelos.iter().find(|x| x.nome == m).ok_or_else(|| {
                let nomes: Vec<&str> = modelos.iter().map(|x| x.nome.as_str()).collect();
                ApiError::not_found(format!(
                    "modelo de jogo '{m}' não existe (há: {})",
                    if nomes.is_empty() {
                        "nenhum".to_string()
                    } else {
                        nomes.join(", ")
                    }
                ))
            })?;
            let mut p = Project::create_from_template(pasta, nome, &achado.pasta)?;
            dar_nome(pasta, &achado.titulo, nome);
            p.manifesto.nome = nome.to_string();
            p
        }
    };
    tracing::info!("projeto '{nome}' criado em {}", pasta.display());
    Ok(ProjetoCriado {
        pasta: p.raiz.clone(),
        nome: p.manifesto.nome.clone(),
        cena_inicial: p.manifesto.cena_inicial.clone(),
        modelo: modelo.map(str::to_string),
    })
}

impl Engine {
    /// Fecha o projeto atual e abre outro na mesma sessão, na cena dada (ou na inicial). A central
    /// de eventos, os logs, a fila de entradas e a vitrine de quadros continuam as mesmas. Se o
    /// projeto novo tiver erro, o atual segue aberto. Com a cena atual por salvar, recusa, a menos
    /// que `descartar`.
    ///
    /// Atrás de um [`crate::EngineHandle`], use [`crate::EngineHandle::abrir_projeto`], que também
    /// troca o host de scripts fora da trava.
    pub fn abrir_projeto(
        &mut self,
        pasta: &Path,
        cena: Option<&str>,
        descartar: bool,
    ) -> ApiResult<EngineInfo> {
        if self.gravacao.is_some() {
            return Err(ApiError::precondition(
                "gravando replay: pare a gravação antes de trocar de projeto",
            ));
        }
        if self.editor.is_dirty() && !descartar {
            return Err(ApiError::precondition(
                "a cena aberta tem mudanças não salvas: salve, ou peça para descartar",
            ));
        }
        let (projeto, avisos) = Project::open(pasta)?;
        for a in &avisos {
            tracing::warn!("projeto: {a:?}");
        }
        let rel = cena
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .unwrap_or(&projeto.manifesto.cena_inicial)
            .replace('\\', "/");
        let abs = projeto
            .resolve(&rel)
            .map_err(|e| ApiError::denied(e.to_string()))?;
        let cena: Scene<GameRules> = Scene::load(&abs)?;
        let world = build_world(
            &projeto.raiz,
            cena.clone(),
            &rel,
            self.seed,
            self.padrao,
            self.recarga,
            self.navegacao.as_ref(),
            self.extras(),
        )?;
        self.parar_scripts();
        self.exec.tocando = self.modo == EngineMode::Runtime;
        self.world = world;
        self.editor = SceneEditor::new(cena)
            .with_prefabs(projeto.prefab_library())
            .with_files(&projeto.raiz);
        self.projeto = projeto;
        self.cena_caminho = rel;
        self.scripts = Default::default();
        // a memória compartilhada mora na pasta do projeto
        self.shm = None;
        self.after_world_rebuilt();
        tracing::info!(
            "projeto aberto: \"{}\", cena \"{}\"",
            self.projeto.manifesto.nome,
            self.cena_caminho
        );
        Ok(self.info())
    }

    /// Escreve, troca ou apaga arquivos do projeto num passo de desfazer: tudo ou nada. A cena
    /// aberta não entra por aqui (use as operações de cena).
    pub fn editar_arquivos(
        &mut self,
        edicoes: Vec<EdicaoArquivo>,
        autor: Author,
        descricao: &str,
    ) -> ApiResult<ApplyResult> {
        self.recusar_cena_aberta(&edicoes)?;
        let ids = self.editor.apply_files(edicoes, autor, descricao)?;
        Ok(self.arquivos_editados(ids, autor))
    }

    /// Põe no histórico arquivos que outro programa já gravou (Blender, gerador de assets): cada
    /// item traz o conteúdo anterior (`None` = não existia).
    pub fn registrar_arquivos(
        &mut self,
        anteriores: Vec<EdicaoArquivo>,
        autor: Author,
        descricao: &str,
    ) -> ApiResult<ApplyResult> {
        self.recusar_cena_aberta(&anteriores)?;
        let ids = self.editor.record_files(anteriores, autor, descricao)?;
        Ok(self.arquivos_editados(ids, autor))
    }

    /// Começa um passo de desfazer que junta o que vier (cena e arquivos) até
    /// [`Engine::encerrar_grupo`]. Aninhável.
    pub fn iniciar_grupo(&mut self, descricao: &str, autor: Author) {
        self.editor.begin_group(descricao, autor);
    }

    /// Fecha o grupo aberto. Devolve o tamanho do histórico.
    pub fn encerrar_grupo(&mut self) -> u64 {
        self.editor.end_group();
        self.editor.history().len() as u64
    }

    fn recusar_cena_aberta(&self, edicoes: &[EdicaoArquivo]) -> ApiResult<()> {
        let aberta = &self.cena_caminho;
        match edicoes.iter().find(|e| {
            world::project::check_relative(&e.caminho).is_ok_and(|c| c.eq_ignore_ascii_case(aberta))
        }) {
            Some(e) => Err(ApiError::invalid(format!(
                "'{}' é a cena aberta: edite pelas operações de cena",
                e.caminho
            ))),
            None => Ok(()),
        }
    }

    fn arquivos_editados(&mut self, ids: Vec<String>, autor: Author) -> ApplyResult {
        if !ids.is_empty() {
            tracing::info!("arquivos ({autor}): {}", ids.join(", "));
        }
        self.arquivos_mudaram(&ids);
        ApplyResult {
            ids,
            tamanho_historico: self.editor.history().len() as u64,
            so_no_mundo_vivo: 0,
        }
    }

    /// Leva ao mundo vivo arquivos que mudaram. Com a recarga a quente ligada, os observadores de
    /// arquivo fazem isso.
    pub(super) fn arquivos_mudaram(&mut self, arquivos: &[String]) {
        if arquivos.is_empty() {
            return;
        }
        let com = |s: &str| arquivos.iter().any(|a| a.ends_with(s));
        if com(".prefab.ron") {
            self.world.prefab_library().invalidate();
            if let Some(l) = self.editor.prefabs_mut() {
                l.invalidate();
            }
            if let Err(e) = self.world.refresh_prefabs() {
                tracing::warn!("prefabs: {e}");
            }
        }
        if !self.recarga {
            if com(".material.ron") || com(".rules.ron") || com(".composite.ron") {
                self.world.reload_materials();
            }
            for a in arquivos.iter().filter(|a| !a.ends_with(".prefab.ron")) {
                self.world.reload_asset(a);
            }
        }
        self.revisao += 1;
    }
}

#[cfg(test)]
mod testes {
    #[test]
    fn o_projeto_leva_o_nome_pedido() {
        let pasta = std::env::temp_dir().join(format!("evengia-nome-{}", std::process::id()));
        for m in super::modelos_de_jogo() {
            let _ = std::fs::remove_dir_all(&pasta);
            let c = super::criar_projeto(&pasta, "Meu \"Jogo\" é", Some(&m.nome)).unwrap();
            assert_eq!(c.nome, "Meu \"Jogo\" é", "{}", m.nome);
            let (p, _) = super::Project::open(&pasta).unwrap();
            assert_eq!(p.manifesto.nome, c.nome, "{}", m.nome);
            let tema = std::fs::read_to_string(pasta.join("ui/tema.ui.ron")).unwrap();
            assert!(tema.contains(r#""titulo": "Meu \"Jogo\" é""#), "{}", m.nome);
        }
        let _ = std::fs::remove_dir_all(&pasta);
    }

    /// É por este texto que se escolhe o modelo.
    #[test]
    fn a_descricao_do_modelo_diz_do_que_e_o_jogo() {
        let l = super::modelos_de_jogo();
        assert!(l.len() >= 5, "{l:?}");
        for m in l {
            let d = &m.descricao;
            assert!((40..=400).contains(&d.len()), "{}: {d:?}", m.nome);
            assert!(
                !["|", "ROTEIRO", "**", "IA (ou"]
                    .iter()
                    .any(|x| d.contains(x)),
                "{}: {d}",
                m.nome
            );
        }
    }
}
