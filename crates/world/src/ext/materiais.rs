//! Extensão `"materiais"`: a biblioteca de materiais do crate `materials` no mundo.
//!
//! - Carga: biblioteca padrão embutida no binário, depois a pasta da biblioteca da engine
//!   (`WorldOptions::biblioteca_materiais`, ex. `assets/materials`, com `assets/rules` ao lado),
//!   depois `<projeto>/materiais/` — materiais, compostos e regras de mesmo nome substituem os
//!   anteriores. Arquivos `Material(...)` e `(...)` (v0/v1) são lidos pelo carregador do
//!   `materials`, com diagnósticos `arquivo:linha:coluna`.
//! - Transições: [`materials::TransitionEngine`] roda depois de cada `Sim::step` (gelo ↔ água,
//!   terra + umidade → lama, madeira + calor → brasa + fumaça...). As regiões reduzidas dos
//!   níveis de detalhe têm motores próprios (extensão `lod`), com as mesmas regras.
//! - Recarga a quente (`WorldOptions::recarga_a_quente` ou [`World::reload_materials`]):
//!   `reload_if_changed` + `sync_table`; ids existentes não mudam, materiais novos entram no
//!   fim, arquivos com erro são recusados e a versão anterior continua valendo. Os diagnósticos
//!   ficam em [`MaterialsExtension::diagnostics`] e o mundo emite `materials.reloaded`.
//! - Snapshot: o estado do motor de transições (progresso por partícula, emissões pendentes,
//!   sorteios, regras em uso).

use crate::diag::{Diagnostic, Severity};
use crate::ext::hash_bytes;
use crate::ext::lod::LodExtension;
use crate::scene::SceneGame;
use crate::snapshot::EstadoAdiado;
use crate::value::Value;
use crate::world::{World, WorldEvent, WorldExtension};
use materials::{Change, Composite, Encolhida, MaterialLibrary, TransitionEngine, TransitionStats};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Nome da extensão (chave do blob no snapshot).
pub const NAME: &str = "materiais";

/// Pastas da biblioteca de um mundo, em ordem de prioridade crescente: a biblioteca da engine
/// (e a pasta `rules` irmã de uma pasta `materials`), `<projeto>/materiais` e
/// `<projeto>/regras` (regras de transição `*.rules.ron`).
pub fn library_roots(raiz: Option<&Path>, biblioteca: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(b) = biblioteca
        && b.is_dir()
    {
        v.push(b.to_path_buf());
        if b.file_name().is_some_and(|n| n == "materials")
            && let Some(pai) = b.parent()
            && pai.join("rules").is_dir()
        {
            v.push(pai.join("rules"));
        }
    }
    if let Some(r) = raiz {
        for pasta in ["materiais", "regras"] {
            let m = r.join(pasta);
            if m.is_dir() {
                v.push(m);
            }
        }
    }
    v
}

/// Carrega a biblioteca de materiais de um mundo (embutida + pastas de [`library_roots`]).
pub fn load_library(raiz: Option<&Path>, biblioteca: Option<&Path>) -> MaterialLibrary {
    let roots = library_roots(raiz, biblioteca);
    MaterialLibrary::load_with_builtin(&roots)
}

/// Código do diagnóstico de um campo de material que a engine não conhece: aviso, com o resto do arquivo valendo,
/// ou erro, se o nome é quase o de um campo que existe.
pub const CAMPO_DESCONHECIDO: &str = "material-campo-desconhecido";

/// Converte um diagnóstico do `materials` para o formato do `world` (caminho relativo ao
/// projeto quando possível).
pub fn convert_diagnostic(d: &materials::Diagnostic, raiz: Option<&Path>) -> Diagnostic {
    let arquivo = raiz
        .and_then(|r| {
            let r = std::path::absolute(r).unwrap_or_else(|_| r.to_path_buf());
            d.path.strip_prefix(&r).ok().map(Path::to_path_buf)
        })
        .unwrap_or_else(|| d.path.clone())
        .to_string_lossy()
        .replace('\\', "/");
    Diagnostic {
        arquivo,
        linha: d.line as u32,
        coluna: d.column as u32,
        severidade: if d.is_error() {
            Severity::Erro
        } else {
            Severity::Aviso
        },
        codigo: if d.unknown_field.is_some() {
            CAMPO_DESCONHECIDO.into()
        } else {
            "material".into()
        },
        mensagem: d.message.clone(),
    }
}

/// Diagnósticos atuais de uma biblioteca, no formato do `world`.
pub fn library_diagnostics(lib: &MaterialLibrary, raiz: Option<&Path>) -> Vec<Diagnostic> {
    lib.diagnostics()
        .iter()
        .map(|d| convert_diagnostic(d, raiz))
        .collect()
}

/// Estado salvo no snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Estado {
    motor: TransitionEngine,
    acumulado_s: f32,
    encolhidas: BTreeMap<u32, Encolhida>,
}

/// Estado de antes de a absorção ter gota mínima.
#[derive(Deserialize)]
struct EstadoV2 {
    motor: TransitionEngine,
    acumulado_s: f32,
}

/// Estado de antes do ritmo próprio das transições.
#[derive(Deserialize)]
struct EstadoV1 {
    motor: TransitionEngine,
}

/// Extensão de materiais: biblioteca, transições e recarga a quente.
pub struct MaterialsExtension {
    biblioteca: MaterialLibrary,
    motor: TransitionEngine,
    /// Tempo de simulação à espera da próxima passada, s.
    acumulado_s: f32,
    /// Save de antes da gota mínima: as minúsculas que ele traz são juntadas ao voltar.
    antigo: bool,
    raiz: Option<PathBuf>,
    recarga: bool,
    intervalo_recarga: u32,
    passos: u64,
    ultimas_mudancas: Vec<String>,
    recargas: u64,
}

impl std::fmt::Debug for MaterialsExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaterialsExtension")
            .field("biblioteca", &self.biblioteca)
            .field("regras", &self.motor.rules().rules.len())
            .field("recarga", &self.recarga)
            .finish()
    }
}

impl MaterialsExtension {
    /// Extensão com a biblioteca dada. Com `recarga`, observa as pastas e confere mudanças a
    /// cada [`MaterialsExtension::set_reload_interval`] passos.
    pub fn new(mut biblioteca: MaterialLibrary, raiz: Option<&Path>, recarga: bool) -> Self {
        if recarga && let Err(e) = biblioteca.watch() {
            tracing::warn!("materiais: observador de arquivos indisponível: {e}");
        }
        let motor = TransitionEngine::from_library(&biblioteca);
        Self {
            biblioteca,
            motor,
            acumulado_s: 0.0,
            antigo: false,
            raiz: raiz.map(Path::to_path_buf),
            recarga,
            intervalo_recarga: 30,
            passos: 0,
            ultimas_mudancas: Vec::new(),
            recargas: 0,
        }
    }

    /// Biblioteca de materiais (registro, compostos, regras, arquivos).
    pub fn library(&self) -> &MaterialLibrary {
        &self.biblioteca
    }

    /// Compostos por nome.
    pub fn composites(&self) -> &BTreeMap<String, Composite> {
        self.biblioteca.composites()
    }

    /// Motor de transições do `Sim` principal.
    pub fn engine(&self) -> &TransitionEngine {
        &self.motor
    }

    /// Contadores das transições: (último passo, acumulado).
    pub fn stats(&self) -> (&TransitionStats, &TransitionStats) {
        (&self.motor.last, &self.motor.total)
    }

    /// Diagnósticos atuais da biblioteca (arquivos recusados ficam aqui até serem corrigidos).
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        library_diagnostics(&self.biblioteca, self.raiz.as_deref())
    }

    /// O que a pessoa precisa saber agora: arquivos recusados (o material deles não vale, ou vale o que havia
    /// antes) e campos que a engine não conhece.
    pub fn problemas(&self) -> Vec<Diagnostic> {
        self.diagnostics()
            .into_iter()
            .filter(|d| d.severidade == Severity::Erro || d.codigo == CAMPO_DESCONHECIDO)
            .collect()
    }

    /// Mudanças da última recarga, em texto.
    pub fn last_changes(&self) -> &[String] {
        &self.ultimas_mudancas
    }

    /// Recargas que mudaram algo.
    pub fn reload_count(&self) -> u64 {
        self.recargas
    }

    /// Liga ou desliga a recarga a quente automática.
    pub fn set_hot_reload(&mut self, ligado: bool) {
        if ligado
            && !self.biblioteca.is_watching()
            && let Err(e) = self.biblioteca.watch()
        {
            tracing::warn!("materiais: observador de arquivos indisponível: {e}");
        }
        self.recarga = ligado;
    }

    /// A cada quantos passos a recarga automática confere as pastas (mínimo 1).
    pub fn set_reload_interval(&mut self, passos: u32) {
        self.intervalo_recarga = passos.max(1);
    }

    /// Recarrega o que mudou nas pastas e leva ao mundo: materiais novos ou alterados entram no
    /// registro do mundo pelo nome (ids estáveis) e nas tabelas de todos os `Sim` (principal e
    /// reduzidos), regras novas trocam as do motor. Devolve as mudanças.
    pub fn reload<G: SceneGame>(&mut self, world: &mut World<G>) -> Vec<Change> {
        let mudancas = self.biblioteca.reload_if_changed();
        if mudancas.is_empty() {
            return mudancas;
        }
        let mut tabela = false;
        let mut regras = false;
        for c in &mudancas {
            match c {
                Change::MaterialAdded { .. } | Change::MaterialUpdated { .. } => tabela = true,
                Change::RulesUpdated { .. } => regras = true,
                _ => {}
            }
        }
        if tabela {
            for d in self.biblioteca.registry().defs() {
                if d.name != materials::UNKNOWN_MATERIAL {
                    world.materiais.insert(d.clone());
                }
            }
            world.sim.materials = world.materiais.table();
            world.descartar_preparos();
            world.with_extension::<LodExtension, _>(|lod, w| lod.sync_materials(&w.materiais));
        }
        if regras {
            self.motor.set_rules(self.biblioteca.rules().clone());
            let r = self.biblioteca.rules().clone();
            world.with_extension::<LodExtension, _>(|lod, _| lod.set_rules(&r));
        }
        self.ultimas_mudancas = mudancas.iter().map(ToString::to_string).collect();
        self.recargas += 1;
        let lista = Value::List(
            self.ultimas_mudancas
                .iter()
                .map(|s| Value::Text(s.clone()))
                .collect(),
        );
        let recusados = mudancas
            .iter()
            .filter(|c| matches!(c, Change::Rejected { .. }))
            .count();
        world.emit(
            WorldEvent::new("materials.reloaded", NAME, "")
                .with("mudancas", lista)
                .with("recusados", recusados as i64),
        );
        mudancas
    }
}

impl<G: SceneGame> WorldExtension<G> for MaterialsExtension {
    fn name(&self) -> &str {
        NAME
    }

    fn on_build(&mut self, world: &mut World<G>) -> crate::WorldResult<()> {
        world.sim.materials = world.materiais.table();
        Ok(())
    }

    fn on_step(&mut self, world: &mut World<G>) {
        // só pelo passo da simulação: replay e snapshot repetem as mesmas passadas. O tempo à espera é de saves
        // de quando a passada não era a cada passo
        let dt = world.sim.config.dt + std::mem::take(&mut self.acumulado_s);
        let passo = world.sim.step_index;
        self.motor
            .apply_no_passo(&mut world.sim, &world.materiais, dt, passo);
        self.passos += 1;
        if self.recarga && self.passos.is_multiple_of(self.intervalo_recarga as u64) {
            self.reload(world);
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        let e = Estado {
            motor: self.motor.clone(),
            acumulado_s: self.acumulado_s,
            encolhidas: self.motor.encolhidas().clone(),
        };
        postcard::to_allocvec(&e).map_err(|e| e.to_string())
    }

    fn capturar(&self) -> EstadoAdiado {
        let e = Estado {
            motor: self.motor.clone(),
            acumulado_s: self.acumulado_s,
            encolhidas: self.motor.encolhidas().clone(),
        };
        EstadoAdiado::depois(move || {
            let b = postcard::to_allocvec(&e).map_err(|e| e.to_string());
            let h = hash_bytes(b.as_deref().unwrap_or_default());
            (b, Some(h))
        })
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (e, antigo) = match postcard::from_bytes::<Estado>(bytes) {
            Ok(e) => (e, false),
            Err(e) => {
                let v2 = postcard::from_bytes::<EstadoV2>(bytes)
                    .or_else(|_| {
                        postcard::from_bytes::<EstadoV1>(bytes).map(|v1| EstadoV2 {
                            motor: v1.motor,
                            acumulado_s: 0.0,
                        })
                    })
                    .map_err(|_| e.to_string())?;
                let e = Estado {
                    motor: v2.motor,
                    acumulado_s: v2.acumulado_s,
                    encolhidas: BTreeMap::new(),
                };
                (e, true)
            }
        };
        self.motor = e.motor;
        self.motor.restaurar_encolhidas(e.encolhidas);
        self.acumulado_s = e.acumulado_s;
        self.antigo = antigo;
        Ok(())
    }

    fn on_restore(&mut self, world: &mut World<G>) {
        if std::mem::take(&mut self.antigo) {
            let n = materials::juntar_minusculas(&mut world.sim);
            if n > 0 {
                tracing::info!("materiais: {n} gotas minúsculas do save juntadas às vizinhas");
            }
        }
    }

    fn state_hash(&self) -> Option<u64> {
        let e = Estado {
            motor: self.motor.clone(),
            acumulado_s: self.acumulado_s,
            encolhidas: self.motor.encolhidas().clone(),
        };
        Some(hash_bytes(&postcard::to_allocvec(&e).ok()?))
    }
}

impl<G: SceneGame> World<G> {
    /// Extensão de materiais, se instalada.
    pub fn materials_extension(&self) -> Option<&MaterialsExtension> {
        self.extension::<MaterialsExtension>()
    }

    /// Recarrega agora os materiais que mudaram em disco (ver
    /// [`MaterialsExtension::reload`]) e devolve as mudanças em texto.
    pub fn reload_materials(&mut self) -> Vec<String> {
        self.with_extension::<MaterialsExtension, _>(|m, w| {
            m.reload(w).iter().map(ToString::to_string).collect()
        })
        .unwrap_or_default()
    }

    /// Diagnósticos da biblioteca de materiais.
    pub fn material_diagnostics(&self) -> Vec<Diagnostic> {
        self.materials_extension()
            .map(MaterialsExtension::diagnostics)
            .unwrap_or_default()
    }
}
