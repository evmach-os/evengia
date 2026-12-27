//! Biblioteca de materiais: registro + compostos + regras + pastas de origem, com recarga a
//! quente.
//!
//! As pastas são lidas em ordem de prioridade (a última vence): a biblioteca padrão (embutida
//! ou `assets/`) e depois a pasta do projeto, que substitui materiais, compostos e regras de
//! mesmo nome. Na recarga, os ids existentes nunca mudam (material novo entra no fim) e um
//! arquivo com erro de validação não derruba o que estava carregado: a versão anterior fica e
//! o diagnóstico volta em [`Change::Rejected`].

use crate::builtin::{BUILTIN_PREFIX, BUILTIN_SOURCES};
use crate::composite::{Composite, check_composite, parse_composite};
use crate::def::MaterialDef;
use crate::diag::{Diagnostic, Severity, has_errors};
use crate::error::MaterialError;
use crate::format::{parse_material, parse_material_full};
use crate::ligante::LiganteDef;
use crate::registry::MaterialRegistry;
use crate::rules::{RuleSet, check_rules, parse_rules};
use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use sim_core::{MaterialId, Sim};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Tipo de arquivo de dados reconhecido pela biblioteca.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FileKind {
    /// `*.material.ron`.
    Material,
    /// `*.composite.ron`.
    Composite,
    /// `*.rules.ron` ou `*.ron` dentro de uma pasta `rules`/`regras`.
    Rules,
}

/// Classifica um caminho pelo nome (None = não é arquivo da biblioteca).
pub fn classify(path: &Path) -> Option<FileKind> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if name.ends_with(".material.ron") {
        Some(FileKind::Material)
    } else if name.ends_with(".composite.ron") {
        Some(FileKind::Composite)
    } else if name.ends_with(".rules.ron") {
        Some(FileKind::Rules)
    } else if name.ends_with(".ron") {
        let parent = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|p| p.to_str())
            .map(|p| p.to_ascii_lowercase());
        match parent.as_deref() {
            Some("rules") | Some("regras") => Some(FileKind::Rules),
            _ => None,
        }
    } else {
        None
    }
}

/// O texto é de outro formato que só divide a extensão (ex.: `musica.rules.ron` do áudio):
/// estrutura de topo com outro nome, ou regras anônimas sem o campo `rules`.
pub fn is_foreign(kind: FileKind, text: &str) -> bool {
    let name = crate::diag::top_struct_name(text);
    let expected = match kind {
        FileKind::Material => "Material",
        FileKind::Composite => "Composite",
        FileKind::Rules => "RuleSet",
    };
    match name {
        Some(n) => n != expected,
        None => {
            let fields = crate::diag::top_fields(text);
            match kind {
                FileKind::Rules => {
                    !fields.iter().any(|f| f == "rules") && fields.iter().any(|f| f != "version")
                }
                FileKind::Material => !fields.iter().any(|f| f == "name") && !fields.is_empty(),
                FileKind::Composite => !fields.iter().any(|f| f == "layers") && !fields.is_empty(),
            }
        }
    }
}

/// O que mudou numa recarga.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Material novo (id no fim da tabela).
    MaterialAdded {
        /// Nome.
        name: String,
        /// Id novo.
        id: MaterialId,
    },
    /// Material alterado (mesmo id).
    MaterialUpdated {
        /// Nome.
        name: String,
        /// Id.
        id: MaterialId,
    },
    /// O arquivo do material sumiu; a definição fica em memória para manter os ids.
    MaterialRemoved {
        /// Nome.
        name: String,
        /// Id mantido.
        id: MaterialId,
    },
    /// Composto novo.
    CompositeAdded {
        /// Nome.
        name: String,
    },
    /// Composto alterado.
    CompositeUpdated {
        /// Nome.
        name: String,
    },
    /// Composto removido.
    CompositeRemoved {
        /// Nome.
        name: String,
    },
    /// Regras de transição mudaram (recrie ou atualize o `TransitionEngine`).
    RulesUpdated {
        /// Quantidade de regras.
        count: usize,
    },
    /// Arquivo recusado pelo validador; a versão anterior continua valendo.
    Rejected {
        /// Arquivo.
        path: PathBuf,
        /// Diagnósticos.
        diagnostics: Vec<Diagnostic>,
    },
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Change::MaterialAdded { name, id } => write!(f, "material novo `{name}` (id {})", id.0),
            Change::MaterialUpdated { name, id } => {
                write!(f, "material `{name}` atualizado (id {})", id.0)
            }
            Change::MaterialRemoved { name, id } => write!(
                f,
                "arquivo do material `{name}` removido (id {} mantido em memória)",
                id.0
            ),
            Change::CompositeAdded { name } => write!(f, "composto novo `{name}`"),
            Change::CompositeUpdated { name } => write!(f, "composto `{name}` atualizado"),
            Change::CompositeRemoved { name } => write!(f, "composto `{name}` removido"),
            Change::RulesUpdated { count } => write!(f, "regras atualizadas ({count} regras)"),
            Change::Rejected { path, diagnostics } => {
                write!(
                    f,
                    "`{}` recusado ({} problema(s)); versão anterior mantida",
                    path.display(),
                    diagnostics.len()
                )
            }
        }
    }
}

/// Conteúdo já validado de um arquivo.
#[derive(Clone, Debug)]
enum Parsed {
    Material(Box<MaterialDef>, Option<LiganteDef>),
    Composite(Composite),
    Rules(RuleSet),
    Invalid,
}

#[derive(Clone, Debug)]
struct FileEntry {
    priority: usize,
    kind: FileKind,
    hash: u64,
    text: String,
    parsed: Parsed,
    modified: Option<SystemTime>,
    len: u64,
}

fn hash_text(t: &str) -> u64 {
    let mut h = sim_core::hash::StateHasher::default();
    h.write(t.as_bytes());
    h.finish()
}

/// Biblioteca de materiais com recarga a quente.
pub struct MaterialLibrary {
    registry: MaterialRegistry,
    composites: BTreeMap<String, Composite>,
    rules: RuleSet,
    rules_revision: u64,
    roots: Vec<PathBuf>,
    with_builtin: bool,
    files: BTreeMap<PathBuf, FileEntry>,
    diagnostics: BTreeMap<PathBuf, Vec<Diagnostic>>,
    removed: BTreeSet<String>,
    watcher: Option<notify::RecommendedWatcher>,
    dirty: Arc<Mutex<BTreeSet<PathBuf>>>,
}

impl fmt::Debug for MaterialLibrary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MaterialLibrary")
            .field("materiais", &self.registry.len())
            .field("compostos", &self.composites.len())
            .field("regras", &self.rules.rules.len())
            .field("pastas", &self.roots)
            .field("embutida", &self.with_builtin)
            .field("observando", &self.watcher.is_some())
            .finish()
    }
}

/// Lista recursiva (ordenada) dos arquivos reconhecidos numa pasta. Pula pastas ocultas e de
/// build (`.evengia`, `.git`, `target`).
fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in entries {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if p.is_dir() {
            if name.starts_with('.') || name == "target" {
                continue;
            }
            walk(&p, out)?;
        } else if classify(&p).is_some() {
            out.push(p);
        }
    }
    Ok(())
}

fn parse_kind(kind: FileKind, text: &str, path: &Path) -> (Parsed, Vec<Diagnostic>) {
    match kind {
        FileKind::Material => {
            let r = parse_material_full(text, path);
            (
                r.value
                    .map(|(d, l)| Parsed::Material(Box::new(d), l))
                    .unwrap_or(Parsed::Invalid),
                r.diagnostics,
            )
        }
        FileKind::Composite => {
            let r = parse_composite(text, path, None);
            (
                r.value.map(Parsed::Composite).unwrap_or(Parsed::Invalid),
                r.diagnostics,
            )
        }
        FileKind::Rules => {
            let r = parse_rules(text, path, None);
            (
                r.value.map(Parsed::Rules).unwrap_or(Parsed::Invalid),
                r.diagnostics,
            )
        }
    }
}

impl MaterialLibrary {
    fn empty(roots: Vec<PathBuf>, with_builtin: bool) -> Self {
        Self {
            registry: MaterialRegistry::new(),
            composites: BTreeMap::new(),
            rules: RuleSet::new(),
            rules_revision: 0,
            roots,
            with_builtin,
            files: BTreeMap::new(),
            diagnostics: BTreeMap::new(),
            removed: BTreeSet::new(),
            watcher: None,
            dirty: Arc::new(Mutex::new(BTreeSet::new())),
        }
    }

    /// Só a biblioteca padrão embutida no binário.
    pub fn builtin() -> Self {
        Self::load_impl::<&Path>(&[], true)
    }

    /// Carrega as pastas dadas (em ordem de prioridade crescente), sem a biblioteca embutida.
    /// Problemas viram diagnósticos ([`Self::diagnostics`]); arquivos com erro são pulados.
    pub fn load<P: AsRef<Path>>(roots: &[P]) -> Self {
        Self::load_impl(roots, false)
    }

    /// Biblioteca embutida como base e as pastas dadas por cima (ex.: `<projeto>/materiais`).
    pub fn load_with_builtin<P: AsRef<Path>>(roots: &[P]) -> Self {
        Self::load_impl(roots, true)
    }

    fn load_impl<P: AsRef<Path>>(roots: &[P], with_builtin: bool) -> Self {
        let roots: Vec<PathBuf> = roots
            .iter()
            .map(|r| std::path::absolute(r.as_ref()).unwrap_or_else(|_| r.as_ref().to_path_buf()))
            .collect();
        let mut lib = Self::empty(roots.clone(), with_builtin);
        if with_builtin {
            for (rel, text) in BUILTIN_SOURCES {
                let path = PathBuf::from(format!("{BUILTIN_PREFIX}{rel}"));
                if let Some(kind) = classify(&path) {
                    lib.ingest(path, 0, kind, text.to_string(), None, 0);
                }
            }
        }
        for (k, root) in roots.iter().enumerate() {
            let mut found = Vec::new();
            if let Err(e) = walk(root, &mut found) {
                lib.diagnostics.insert(
                    root.clone(),
                    vec![Diagnostic::new(
                        root,
                        0,
                        0,
                        Severity::Warning,
                        format!("pasta de materiais ilegível ou inexistente: {e}"),
                    )],
                );
                continue;
            }
            for path in found {
                let Some(kind) = classify(&path) else {
                    continue;
                };
                match std::fs::read_to_string(&path) {
                    Ok(text) if is_foreign(kind, &text) => {
                        tracing::debug!("ignorando {} (outro formato)", path.display());
                    }
                    Ok(text) => {
                        let meta = std::fs::metadata(&path).ok();
                        let modified = meta.as_ref().and_then(|m| m.modified().ok());
                        let len = meta.map(|m| m.len()).unwrap_or(0);
                        lib.ingest(path, k + 1, kind, text, modified, len);
                    }
                    Err(e) => {
                        lib.diagnostics.insert(
                            path.clone(),
                            vec![Diagnostic::new(
                                &path,
                                0,
                                0,
                                Severity::Error,
                                format!("não foi possível ler: {e}"),
                            )],
                        );
                    }
                }
            }
        }
        lib.recompute();
        lib.removed.clear();
        lib
    }

    fn ingest(
        &mut self,
        path: PathBuf,
        priority: usize,
        kind: FileKind,
        text: String,
        modified: Option<SystemTime>,
        len: u64,
    ) {
        let (parsed, diags) = parse_kind(kind, &text, &path);
        if diags.is_empty() {
            self.diagnostics.remove(&path);
        } else {
            self.diagnostics.insert(path.clone(), diags);
        }
        self.files.insert(
            path,
            FileEntry {
                priority,
                kind,
                hash: hash_text(&text),
                text,
                parsed,
                modified,
                len,
            },
        );
    }

    /// Arquivos em ordem de aplicação (prioridade, caminho).
    fn ordered(&self) -> Vec<(&PathBuf, &FileEntry)> {
        let mut v: Vec<(&PathBuf, &FileEntry)> = self.files.iter().collect();
        v.sort_by(|a, b| a.1.priority.cmp(&b.1.priority).then(a.0.cmp(b.0)));
        v
    }

    /// Recalcula o efetivo (materiais, compostos, regras) a partir dos arquivos e devolve o que
    /// mudou. Ids existentes ficam; nomes novos entram no fim em ordem alfabética.
    fn recompute(&mut self) -> Vec<Change> {
        let mut changes = Vec::new();
        let mut mats: BTreeMap<String, MaterialDef> = BTreeMap::new();
        let mut ligantes: BTreeMap<String, LiganteDef> = BTreeMap::new();
        let mut comps: BTreeMap<String, Composite> = BTreeMap::new();
        let mut rules = RuleSet::new();
        for (_, e) in self.ordered() {
            match &e.parsed {
                Parsed::Material(d, l) => {
                    mats.insert(d.name.clone(), (**d).clone());
                    // o arquivo de maior prioridade decide se o material é ligante
                    match l {
                        Some(l) => ligantes.insert(d.name.clone(), *l),
                        None => ligantes.remove(&d.name),
                    };
                }
                Parsed::Composite(c) => {
                    comps.insert(c.name.clone(), c.clone());
                }
                Parsed::Rules(r) => rules.merge(r.clone()),
                Parsed::Invalid => {}
            }
        }
        // materiais: atualiza os existentes, acrescenta os novos
        let mut fresh = Vec::new();
        for (name, def) in &mats {
            match self.registry.try_id(name) {
                Some(id) => {
                    self.removed.remove(name);
                    if self.registry.get(id) != def {
                        self.registry.insert(def.clone());
                        changes.push(Change::MaterialUpdated {
                            name: name.clone(),
                            id,
                        });
                    }
                }
                None => fresh.push(def.clone()),
            }
        }
        for def in fresh {
            let name = def.name.clone();
            let id = self.registry.insert(def);
            changes.push(Change::MaterialAdded { name, id });
        }
        // propriedades de ligação dos ligantes (fora do `MaterialDef`)
        self.registry.set_ligantes(ligantes);
        let gone: Vec<(String, MaterialId)> = self
            .registry
            .names()
            .enumerate()
            .filter(|(_, n)| *n != crate::UNKNOWN_MATERIAL && !mats.contains_key(*n))
            .map(|(i, n)| (n.to_string(), MaterialId(i as u16)))
            .collect();
        for (name, id) in gone {
            if self.removed.insert(name.clone()) {
                changes.push(Change::MaterialRemoved { name, id });
            }
        }
        // compostos
        for (name, c) in &comps {
            match self.composites.get(name) {
                None => changes.push(Change::CompositeAdded { name: name.clone() }),
                Some(old) if old != c => {
                    changes.push(Change::CompositeUpdated { name: name.clone() })
                }
                _ => {}
            }
        }
        for name in self.composites.keys() {
            if !comps.contains_key(name) {
                changes.push(Change::CompositeRemoved { name: name.clone() });
            }
        }
        self.composites = comps;
        // regras
        rules.fumaca_dos_materiais(mats.values());
        if rules != self.rules {
            self.rules = rules;
            self.rules_revision += 1;
            changes.push(Change::RulesUpdated {
                count: self.rules.rules.len(),
            });
        }
        self.cross_check();
        changes
    }

    /// Avisos de referência (materiais citados por compostos e regras que não existem).
    fn cross_check(&mut self) {
        let mut extra: Vec<(PathBuf, Vec<Diagnostic>)> = Vec::new();
        for (path, e) in &self.files {
            let mut d = Vec::new();
            match &e.parsed {
                Parsed::Composite(c) => {
                    check_composite(c, &e.text, path, Some(&self.registry), &mut d)
                }
                Parsed::Rules(r) => check_rules(r, &e.text, path, Some(&self.registry), &mut d),
                Parsed::Material(..) | Parsed::Invalid => continue,
            }
            extra.push((path.clone(), d));
        }
        for (path, d) in extra {
            if d.is_empty() {
                self.diagnostics.remove(&path);
            } else {
                self.diagnostics.insert(path, d);
            }
        }
    }

    /// Começa a observar as pastas (notify). Sem observador, [`Self::reload_if_changed`]
    /// compara datas e tamanhos dos arquivos a cada chamada.
    pub fn watch(&mut self) -> Result<(), MaterialError> {
        if self.watcher.is_some() {
            return Ok(());
        }
        let dirty = Arc::clone(&self.dirty);
        let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                let mut set = dirty.lock().unwrap_or_else(|e| e.into_inner());
                for p in ev.paths {
                    if classify(&p).is_some() {
                        set.insert(p);
                    }
                }
            }
        })?;
        for root in &self.roots {
            if root.is_dir() {
                w.watch(root, RecursiveMode::Recursive)?;
            }
        }
        self.watcher = Some(w);
        Ok(())
    }

    /// Há um observador de arquivos ativo.
    pub fn is_watching(&self) -> bool {
        self.watcher.is_some()
    }

    /// Marca um arquivo como alterado (ex.: o editor salvou por dentro da engine).
    pub fn mark_dirty(&self, path: impl Into<PathBuf>) {
        self.dirty
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.into());
    }

    /// Prioridade (1 + índice da pasta) do caminho, se ele estiver numa das pastas.
    fn priority_of(&self, path: &Path) -> Option<usize> {
        self.roots
            .iter()
            .enumerate()
            .filter(|(_, r)| path.starts_with(r))
            .map(|(k, _)| k + 1)
            .max()
    }

    /// Arquivos que mudaram de data/tamanho, novos ou apagados (varredura sem observador).
    fn scan_changes(&self) -> BTreeSet<PathBuf> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for root in &self.roots {
            let mut found = Vec::new();
            if walk(root, &mut found).is_err() {
                continue;
            }
            for p in found {
                let meta = std::fs::metadata(&p).ok();
                let modified = meta.as_ref().and_then(|m| m.modified().ok());
                let len = meta.map(|m| m.len()).unwrap_or(0);
                match self.files.get(&p) {
                    Some(e) if e.modified == modified && e.len == len => {}
                    _ => {
                        out.insert(p.clone());
                    }
                }
                seen.insert(p);
            }
        }
        for (p, e) in &self.files {
            if e.priority > 0 && !seen.contains(p) {
                out.insert(p.clone());
            }
        }
        out
    }

    /// Recarrega o que mudou desde a última chamada e devolve as mudanças. Ids existentes ficam
    /// estáveis; arquivos com erro são recusados e a versão anterior continua valendo. Depois,
    /// chame [`Self::sync_table`] para levar a tabela nova ao `Sim`.
    pub fn reload_if_changed(&mut self) -> Vec<Change> {
        let mut paths: BTreeSet<PathBuf> = {
            let mut set = self.dirty.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *set)
        };
        if self.watcher.is_none() {
            paths.extend(self.scan_changes());
        }
        let mut changes = Vec::new();
        let mut any = false;
        for path in paths {
            let Some(kind) = classify(&path) else {
                continue;
            };
            let Some(priority) = self.priority_of(&path) else {
                continue;
            };
            let meta = std::fs::metadata(&path).ok();
            if meta.as_ref().map(|m| m.is_file()) != Some(true) {
                if self.files.remove(&path).is_some() {
                    self.diagnostics.remove(&path);
                    any = true;
                }
                continue;
            }
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let len = meta.map(|m| m.len()).unwrap_or(0);
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) => {
                    changes.push(Change::Rejected {
                        diagnostics: vec![Diagnostic::new(
                            &path,
                            0,
                            0,
                            Severity::Error,
                            format!("não foi possível ler: {e}"),
                        )],
                        path,
                    });
                    continue;
                }
            };
            if is_foreign(kind, &text) {
                if self.files.remove(&path).is_some() {
                    self.diagnostics.remove(&path);
                    any = true;
                }
                continue;
            }
            let hash = hash_text(&text);
            if let Some(e) = self.files.get_mut(&path)
                && e.hash == hash
            {
                e.modified = modified;
                e.len = len;
                continue;
            }
            let (parsed, diags) = parse_kind(kind, &text, &path);
            if matches!(parsed, Parsed::Invalid) || has_errors(&diags) {
                // recusado: mantém o conteúdo anterior, mas lembra o hash para não repetir
                let entry = self.files.entry(path.clone()).or_insert(FileEntry {
                    priority,
                    kind,
                    hash,
                    text: String::new(),
                    parsed: Parsed::Invalid,
                    modified,
                    len,
                });
                entry.hash = hash;
                entry.modified = modified;
                entry.len = len;
                self.diagnostics.insert(path.clone(), diags.clone());
                changes.push(Change::Rejected {
                    path,
                    diagnostics: diags,
                });
                continue;
            }
            if diags.is_empty() {
                self.diagnostics.remove(&path);
            } else {
                self.diagnostics.insert(path.clone(), diags);
            }
            self.files.insert(
                path,
                FileEntry {
                    priority,
                    kind,
                    hash,
                    text,
                    parsed,
                    modified,
                    len,
                },
            );
            any = true;
        }
        if any {
            changes.extend(self.recompute());
        }
        for c in &changes {
            tracing::info!("materiais: {c}");
        }
        changes
    }

    /// Leva a tabela física atual ao `Sim` (ids estáveis: partículas existentes continuam
    /// apontando para o mesmo material).
    pub fn sync_table(&self, sim: &mut Sim) {
        sim.materials = self.registry.table();
    }

    /// Registro de materiais.
    pub fn registry(&self) -> &MaterialRegistry {
        &self.registry
    }

    /// Id pelo nome (aceita `mb:`; sem tabela → `desconhecido`).
    pub fn id(&self, name: &str) -> MaterialId {
        self.registry.id(name)
    }

    /// Compostos por nome.
    pub fn composites(&self) -> &BTreeMap<String, Composite> {
        &self.composites
    }

    /// Composto pelo nome.
    pub fn composite(&self, name: &str) -> Option<&Composite> {
        self.composites.get(crate::strip_mb_prefix(name))
    }

    /// Regras de transição efetivas.
    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    /// Contador que sobe a cada mudança de regras.
    pub fn rules_revision(&self) -> u64 {
        self.rules_revision
    }

    /// Pastas de origem (absolutas), em ordem de prioridade.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Usa a biblioteca embutida como base.
    pub fn has_builtin(&self) -> bool {
        self.with_builtin
    }

    /// Arquivos carregados (caminho, tipo), em ordem de caminho. Embutidos começam com
    /// `embutido:/`.
    pub fn files(&self) -> Vec<(PathBuf, FileKind)> {
        self.files
            .iter()
            .map(|(p, e)| (p.clone(), e.kind))
            .collect()
    }

    /// Todos os diagnósticos atuais (por arquivo).
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics.values().flatten().cloned().collect()
    }

    /// Algum arquivo com erro.
    pub fn has_errors(&self) -> bool {
        self.diagnostics.values().any(|d| has_errors(d))
    }
}

/// Valida um arquivo (`*.material.ron`, `*.composite.ron`, `*.rules.ron` ou `rules/*.ron`):
/// sintaxe, esquema, versão e faixas, conferindo os materiais citados contra a biblioteca
/// padrão. Usado pelo comando `evengia validate`.
pub fn validate_file(path: impl AsRef<Path>) -> Vec<Diagnostic> {
    let reg = MaterialRegistry::builtin();
    validate_file_with(path, Some(&reg))
}

/// Como [`validate_file`], com um registro próprio para conferir referências (`None` = não
/// confere).
pub fn validate_file_with(
    path: impl AsRef<Path>,
    registry: Option<&MaterialRegistry>,
) -> Vec<Diagnostic> {
    let path = path.as_ref();
    let Some(kind) = classify(path) else {
        return vec![Diagnostic::new(
            path,
            0,
            0,
            Severity::Error,
            "tipo de arquivo não reconhecido (esperava *.material.ron, *.composite.ron ou \
             *.rules.ron)",
        )];
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            return vec![Diagnostic::new(
                path,
                0,
                0,
                Severity::Error,
                format!("não foi possível ler: {e}"),
            )];
        }
    };
    if is_foreign(kind, &text) {
        return vec![Diagnostic::new(
            path,
            1,
            1,
            Severity::Info,
            "não é um arquivo de materiais, compostos ou regras de transição (outro formato com a \
             mesma extensão); ignorado",
        )];
    }
    validate_text(kind, &text, path, registry)
}

/// Valida um texto já lido como se fosse o arquivo `path`.
pub fn validate_text(
    kind: FileKind,
    text: &str,
    path: &Path,
    registry: Option<&MaterialRegistry>,
) -> Vec<Diagnostic> {
    match kind {
        FileKind::Material => parse_material(text, path).diagnostics,
        FileKind::Composite => parse_composite(text, path, registry).diagnostics,
        FileKind::Rules => parse_rules(text, path, registry).diagnostics,
    }
}

/// Valida todos os arquivos de uma pasta (recursivo) por cima da biblioteca padrão, inclusive
/// referências cruzadas entre eles. Devolve só os diagnósticos dos arquivos da pasta.
pub fn validate_dir(dir: impl AsRef<Path>) -> Vec<Diagnostic> {
    let lib = MaterialLibrary::load_with_builtin(&[dir.as_ref()]);
    lib.diagnostics()
        .into_iter()
        .filter(|d| !d.path.to_string_lossy().starts_with(BUILTIN_PREFIX))
        .collect()
}
