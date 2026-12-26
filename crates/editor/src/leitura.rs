//! Leituras da interface a cada quadro. Estado, HUD, som, hierarquia e desenho vêm do que a
//! simulação publica (`EngineHandle::quadro` e `painel`). Só os músculos do corpo selecionado, que
//! o quadro não traz, passam por [`tentar`], que nunca espera o passo: com a simulação ocupada,
//! quem chama fica com o que leu antes.

use api::{Engine, EngineHandle};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use world::Project;

/// Lê a engine sem esperar. `None` = a simulação está no meio de um passo: use a leitura anterior.
pub fn tentar<R>(h: &EngineHandle, f: impl FnOnce(&Engine) -> R) -> Option<R> {
    h.try_with(f)
}

/// Intervalo entre releituras do disco.
const INTERVALO: Duration = Duration::from_secs(1);

/// Arquivos do projeto que os menus e seletores mostram, relidos no máximo uma vez por segundo e
/// só enquanto alguém os mostra.
#[derive(Default)]
pub struct Cadastro {
    projeto: Option<Project>,
    arquivos: Vec<String>,
    cenas: Vec<String>,
    arquivos_em: Option<Instant>,
}

/// Materiais da biblioteca do mundo aberto.
pub fn materiais(h: &EngineHandle) -> Vec<String> {
    h.quadro()
        .atual
        .materiais
        .names()
        .map(str::to_string)
        .collect()
}

impl Cadastro {
    /// Cadastro do projeto aberto.
    pub fn do_projeto(p: Project) -> Self {
        Self {
            projeto: Some(p),
            ..Self::default()
        }
    }

    fn reler_arquivos(&mut self) {
        if self.arquivos_em.is_some_and(|t| t.elapsed() < INTERVALO) {
            return;
        }
        if let Some(p) = &self.projeto {
            self.arquivos = p.list_files();
            self.cenas = p.scenes();
            self.arquivos_em = Some(Instant::now());
        }
    }

    /// Arquivos do projeto, relativos.
    pub fn arquivos(&mut self) -> &[String] {
        self.reler_arquivos();
        &self.arquivos
    }

    /// Cenas do projeto.
    pub fn cenas(&mut self) -> &[String] {
        self.reler_arquivos();
        &self.cenas
    }

    /// Relê os arquivos na próxima consulta (algo entrou no projeto).
    pub fn esquecer_arquivos(&mut self) {
        self.arquivos_em = None;
    }

    /// Arquivos com uma das extensões (com o ponto, minúsculas).
    pub fn com_extensao(&mut self, extensoes: &[&str]) -> Vec<String> {
        self.arquivos()
            .iter()
            .filter(|a| {
                let a = a.to_lowercase();
                extensoes.iter().any(|x| a.ends_with(x))
            })
            .cloned()
            .collect()
    }

    /// Caminho absoluto de um arquivo do projeto, se existir.
    pub fn absoluto(&self, rel: &str) -> Option<PathBuf> {
        let p = self.projeto.as_ref()?.resolve(rel).ok()?;
        p.is_file().then_some(p)
    }
}
