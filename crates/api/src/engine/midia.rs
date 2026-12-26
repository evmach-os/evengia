//! Leituras e serviços: métricas, partículas (gRPC e memória compartilhada), captura de tela,
//! scripts C# (estado reportado e processo do host) e projeto (validar, empacotar).

use super::{Engine, ParticleBatch, SimMetrics};
use crate::config::{CaptureRequest, EngineMode, Png, ScriptHostMode};
use crate::error::{ApiError, ApiResult};
use crate::scripts::{ScriptHostProcess, ScriptStatus, find_script_host};
use crate::shm::{SharedMemoryInfo, SharedMemoryWriter};
use glam::Vec3;
use sim_core::Aabb;
use std::path::{Path, PathBuf};
use std::time::Duration;
use world::Diagnostic;
use world::project::pack::PackReport;

/// Caminho da memória compartilhada, relativo ao projeto.
pub const SHM_REL_PATH: &str = ".evengia/shm/particles.bin";

impl Engine {
    /// Métricas da simulação (massa, energias, custo do passo, regiões dos níveis de detalhe).
    pub fn metrics(&self) -> SimMetrics {
        let m = self.world.sim.metrics();
        let lod = self.world.lod_metrics();
        let r = self.rhythm_metrics();
        SimMetrics {
            massa_total: m.total_mass,
            energia_cinetica: m.kinetic_energy,
            energia_potencial: m.potential_energy,
            energia_termica: m.thermal_energy,
            passo_ms: self.tempos.ultimo_ms,
            passo_ms_medio: self.tempos.medio_ms,
            particulas: m.particles,
            regioes_ativas: lod.as_ref().map_or(0, |l| l.ativas as u32),
            regioes_reduzidas: lod.as_ref().map_or(0, |l| l.reduzidas as u32),
            regioes_agregadas: lod.as_ref().map_or(0, |l| l.agregadas as u32),
            passos_descartados: self.exec.descartados,
            dt_ms: r.dt_ms,
            passo_livre: r.is_free(),
            adaptativo: r.modo == super::Ritmo::Adaptativo,
            subpassos: r.subpassos,
            custo_p50_ms: r.custo_p50_ms,
            custo_p99_ms: r.custo_p99_ms,
            passos_por_s: r.passos_por_s,
            latencia_entrada_ms: r.latencia_entrada_ms,
            latencia_entrada_max_ms: r.latencia_entrada_max_ms,
            scripts_ms: self.tempos_scripts.ultimo_ms,
            scripts_ms_medio: self.tempos_scripts.medio_ms,
            scripts_ms_maximo: self.scripts_recentes.iter().copied().fold(0.0, f64::max),
        }
    }

    /// Liga ou desliga a medição por fase de cada passo do mundo (zera ao ligar): leia com
    /// `world().profile()`.
    pub fn medir_fases(&mut self, ligado: bool) {
        self.world.set_profiling(ligado);
    }

    /// Fixa o motor da simulação (CPU ou placa), para comparar os dois: na CPU o perfil separa as fases
    /// do solver.
    pub fn definir_motor(&mut self, motor: sim_core::Motor) {
        self.world.sim.definir_motor(motor);
    }

    /// Partículas vivas dentro da caixa (ou todas), até `limite` (0 = sem limite).
    pub fn read_particles(&self, caixa: Option<(Vec3, Vec3)>, limite: usize) -> ParticleBatch {
        let p = &self.world.sim.particles;
        let ids: Vec<u32> = match caixa {
            Some((a, b)) => self.world.sim.particles_in(&Aabb {
                min: a.min(b),
                max: a.max(b),
            }),
            None => p.alive().collect(),
        };
        let n = if limite == 0 {
            ids.len()
        } else {
            ids.len().min(limite)
        };
        let mut lote = ParticleBatch {
            ids: Vec::with_capacity(n),
            posicoes: Vec::with_capacity(3 * n),
            materiais: Vec::with_capacity(n),
            temperaturas: Vec::with_capacity(n),
            umidades: Vec::with_capacity(n),
        };
        for &i in ids.iter().take(n) {
            let k = i as usize;
            let pos = p.pos[k];
            lote.ids.push(i);
            lote.posicoes.extend([pos.x, pos.y, pos.z]);
            lote.materiais
                .push(self.world.materiais.name(p.material[k]).to_string());
            lote.temperaturas.push(p.temperature[k]);
            lote.umidades.push(p.moisture[k]);
        }
        lote
    }

    /// Caminho do arquivo de memória compartilhada.
    pub fn shared_memory_path(&self) -> PathBuf {
        SHM_REL_PATH
            .split('/')
            .fold(self.projeto.raiz.clone(), |p, c| p.join(c))
    }

    /// Liga a memória compartilhada (escrita a cada passo daqui em diante), escreve o quadro
    /// atual e devolve caminho, tamanho e versão do layout (docs/CONTRACTS.md §8.2).
    pub fn open_shared_memory(&mut self) -> ApiResult<SharedMemoryInfo> {
        self.shm_ativa = true;
        if self.shm.is_none() {
            let w = SharedMemoryWriter::create(
                &self.shared_memory_path(),
                self.world.sim.particles.len(),
            )
            .map_err(|e| {
                ApiError::internal(format!(
                    "não foi possível criar a memória compartilhada: {e}"
                ))
            })?;
            tracing::info!(
                "memória compartilhada em {} ({} partículas de capacidade)",
                w.info().caminho.display(),
                w.capacity()
            );
            self.shm = Some(w);
        }
        self.write_shm();
        self.shm
            .as_ref()
            .map(SharedMemoryWriter::info)
            .ok_or_else(|| ApiError::internal("memória compartilhada indisponível"))
    }

    /// Reescreve o quadro da memória compartilhada (se ligada).
    pub(crate) fn write_shm(&mut self) {
        if !self.shm_ativa {
            return;
        }
        if self.shm.is_none() {
            match SharedMemoryWriter::create(
                &self.shared_memory_path(),
                self.world.sim.particles.len(),
            ) {
                Ok(w) => self.shm = Some(w),
                Err(e) => {
                    tracing::warn!("memória compartilhada desligada: {e}");
                    self.shm_ativa = false;
                    return;
                }
            }
        }
        let tempo = self.world.sim.time;
        if let Some(w) = &mut self.shm
            && let Err(e) = w.write(&self.world.sim, tempo)
        {
            tracing::warn!("memória compartilhada desligada: {e}");
            self.shm = None;
            self.shm_ativa = false;
        }
    }

    // -----------------------------------------------------------------------------------------
    // Captura de tela
    // -----------------------------------------------------------------------------------------

    /// Captura a tela pelo capturador injetado (editor, runtime, cli).
    pub fn screenshot(&self, req: CaptureRequest) -> ApiResult<Png> {
        self.capturador(&req)?
            .capture(req, &self.world)
            .map_err(|e| ApiError::internal(format!("captura de tela: {e}")))
    }

    /// Como [`Engine::screenshot`], em pixels BGRA sem compactar (captura contínua): largura, altura
    /// e bytes.
    pub fn capturar_bgra(&self, req: CaptureRequest) -> ApiResult<(u32, u32, Vec<u8>)> {
        self.capturador(&req)?
            .capture_bgra(req, &self.world)
            .map_err(|e| ApiError::internal(format!("captura de tela: {e}")))
    }

    /// Confere o pedido e devolve o capturador.
    fn capturador(&self, req: &CaptureRequest) -> ApiResult<&dyn crate::FrameCapture> {
        let Some(c) = &self.captura else {
            return Err(ApiError::precondition(
                "esta sessão não tem capturador de tela (sem render): abra pelo editor ou pelo runtime",
            ));
        };
        if req.largura > 8192 || req.altura > 8192 {
            return Err(ApiError::invalid(format!(
                "tamanho {}×{} acima de 8192",
                req.largura, req.altura
            )));
        }
        if !matches!(
            req.visualizacao.as_str(),
            "" | "temperature" | "moisture" | "tension" | "wind" | "lod"
        ) {
            return Err(ApiError::invalid(format!(
                "visualização '{}' desconhecida (temperature, moisture, tension, wind, lod)",
                req.visualizacao
            )));
        }
        match req.camera.as_str() {
            "" | "editor" => {}
            c if c.starts_with("head:") => {
                let id = &c["head:".len()..];
                if self.world.entity(id).is_none() {
                    return Err(ApiError::not_found(format!("entidade '{id}' não existe")));
                }
                if world::head_eye_pose(&self.world, id).is_none() {
                    return Err(ApiError::precondition(format!(
                        "'{id}' não tem cabeça (corpo articulado)"
                    )));
                }
            }
            id => {
                if self.world.camera(id).is_none() {
                    return Err(ApiError::not_found(format!("câmera '{id}' não existe")));
                }
            }
        }
        Ok(c.as_ref())
    }

    /// Há capturador de tela.
    pub fn has_capture(&self) -> bool {
        self.captura.is_some()
    }

    // -----------------------------------------------------------------------------------------
    // Scripts
    // -----------------------------------------------------------------------------------------

    /// Registra o estado reportado pelo host de scripts.
    pub fn report_script_status(&mut self, mut s: ScriptStatus) {
        if self.scripts_pasta.as_deref() == Some(self.projeto.raiz.join("scripts").as_path()) {
            for d in &mut s.diagnosticos {
                if !d.arquivo.is_empty() && !d.arquivo.starts_with("scripts/") {
                    d.arquivo = format!("scripts/{}", d.arquivo.replace('\\', "/"));
                }
            }
        }
        let mudou = s.estado != self.scripts.estado || s.diagnosticos != self.scripts.diagnosticos;
        if mudou {
            if s.has_errors() {
                tracing::warn!(
                    "scripts com erro ({}): {}",
                    s.host,
                    s.diagnosticos
                        .iter()
                        .filter(|d| d.severidade == "error")
                        .map(|d| d.to_string())
                        .collect::<Vec<_>>()
                        .join(" | ")
                );
            } else {
                tracing::info!(
                    "scripts ok ({}): {} carregado(s) em {} ms, recarga {}",
                    s.host,
                    s.scripts.len(),
                    s.ultima_recarga_ms,
                    s.recargas
                );
            }
        }
        self.scripts = s;
    }

    /// Último estado reportado pelo host de scripts.
    pub fn script_status(&self) -> ScriptStatus {
        self.scripts.clone()
    }

    /// Sobe o host C# separado (depuração; o normal é [`crate::EngineHandle::iniciar_scripts`]) apontando para `<projeto>/scripts` e para a API gRPC dada
    /// ([`crate::GrpcServer::acesso`]). Nos modos Editor e Runtime, com o host em `Auto` ou
    /// `Exe`; sem executável, avisa e segue. Devolve o pid.
    pub fn start_script_host(&mut self, acesso: &crate::Acesso) -> ApiResult<Option<u32>> {
        if self.modo == EngineMode::Headless {
            return Ok(None);
        }
        let exe = match &self.host_modo {
            ScriptHostMode::Off => return Ok(None),
            ScriptHostMode::Exe(p) => Some(p.clone()),
            ScriptHostMode::Auto => find_script_host(),
        };
        let Some(exe) = exe else {
            tracing::warn!(
                "host de scripts (evengia-scripthost) não encontrado: defina {} ou compile scripting/; seguindo sem scripts",
                crate::scripts::ENV_SCRIPTHOST
            );
            return Ok(None);
        };
        self.stop_script_host();
        let pasta = self.projeto.raiz.join("scripts");
        let h = ScriptHostProcess::spawn(&exe, acesso, &pasta).map_err(|e| {
            ApiError::internal(format!("não foi possível iniciar {}: {e}", exe.display()))
        })?;
        let pid = h.pid();
        self.scripts_pasta = Some(pasta);
        self.host = Some(h);
        Ok(Some(pid))
    }

    /// Encerra o host de scripts (se a engine o subiu). Com a engine atrás de um lock, prefira
    /// [`Engine::take_script_host`] e pare o processo fora do lock: o host pode estar no meio de
    /// uma chamada que espera a engine.
    pub fn stop_script_host(&mut self) {
        if let Some(mut h) = self.host.take() {
            h.stop(Duration::from_secs(3));
        }
    }

    /// Entrega o processo do host de scripts (para encerrá-lo fora do lock da engine).
    pub fn take_script_host(&mut self) -> Option<ScriptHostProcess> {
        self.host.take()
    }

    /// O host de scripts subido pela engine está rodando.
    pub fn script_host_running(&mut self) -> bool {
        self.host
            .as_mut()
            .is_some_and(ScriptHostProcess::is_running)
    }

    /// Pid do host de scripts subido pela engine.
    pub fn script_host_pid(&self) -> Option<u32> {
        self.host.as_ref().map(ScriptHostProcess::pid)
    }

    // -----------------------------------------------------------------------------------------
    // Projeto
    // -----------------------------------------------------------------------------------------

    /// Valida cenas e prefabs do projeto (diagnósticos com arquivo:linha:coluna).
    pub fn validate_project(&self) -> Vec<Diagnostic> {
        self.projeto.validate::<game::GameRules>()
    }

    /// Empacota o projeto num `*.evpack` (sem `.evengia/`, caches e temporários).
    pub fn pack_project(&self, saida: &Path) -> ApiResult<PackReport> {
        Ok(world::pack(&self.projeto.raiz, saida)?)
    }
}
