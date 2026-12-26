//! Tempo: snapshots nomeados (`<projeto>/.evengia/snapshots/`), replays (gravar e reproduzir
//! conferindo os hashes), voltar no tempo (anel de snapshots automáticos) e eras (avanço rápido
//! do mundo agregado, com a linha do tempo de `.evengia/eras/`).

use super::{
    Engine, FastForwardResult, Gravacao, ReplayInfo, ReplayOutcome, SimState, SnapshotInfo,
};
use crate::error::{ApiError, ApiResult};
use crate::events::EngineEvent;
use crate::ext::comando_eras;
use std::path::PathBuf;
use std::time::Instant;
use world::{
    EraEntry, EraReport, InputEvent, Replay, ReplayPlayer, ReplayRecorder, ReplayReport, Snapshot,
    Timeline, Value, ValueMap,
};

/// Pasta dos snapshots nomeados, relativa ao projeto.
pub const SNAPSHOTS_DIR: &str = ".evengia/snapshots";
/// Pasta padrão dos replays, relativa ao projeto.
pub const REPLAYS_DIR: &str = ".evengia/replays";

/// Confere um nome de snapshot (letras, dígitos, `_`, `-`, `.`; sem começar com `.`).
fn check_name(nome: &str) -> ApiResult<&str> {
    let n = nome.trim();
    let ok = !n.is_empty()
        && n.len() <= 120
        && !n.starts_with('.')
        && n.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(n)
    } else {
        Err(ApiError::invalid(format!(
            "nome de snapshot inválido '{nome}' (use letras, dígitos, '_', '-' ou '.')"
        )))
    }
}

/// Estado copiado da engine e ainda não gravado (ver [`Engine::capturar_snapshot`]).
pub struct SnapshotCapturado {
    nome: String,
    caminho: PathBuf,
    captura: world::Captura<game::GameRules>,
}

impl SnapshotCapturado {
    /// Comprime e grava em disco, em qualquer thread.
    pub fn gravar(self) -> ApiResult<SnapshotInfo> {
        // uma gravação por vez: duas com o mesmo nome disputariam o arquivo temporário
        static GRAVANDO: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let snap = self.captura.finalizar()?;
        let _uma = GRAVANDO.lock();
        let tamanho = snap.save(&self.caminho)?;
        tracing::info!(
            "snapshot '{}' gravado no passo {} ({} bytes)",
            self.nome,
            snap.cabecalho.passo,
            tamanho
        );
        Ok(SnapshotInfo {
            nome: self.nome,
            caminho: self.caminho,
            passo: snap.cabecalho.passo,
            anos_mundo: snap.cabecalho.anos_mundo,
            tamanho,
            versao_formato: snap.cabecalho.versao,
        })
    }
}

impl Engine {
    fn require_not_recording(&self, acao: &str) -> ApiResult<()> {
        if self.gravacao.is_some() {
            Err(ApiError::precondition(format!(
                "gravando replay: pare a gravação antes de {acao}"
            )))
        } else {
            Ok(())
        }
    }

    /// Depois de o mundo pular de estado (voltar no tempo, snapshot, replay): base dos ticks,
    /// memória compartilhada e cache do hash.
    fn after_jump(&mut self) {
        self.revisao += 1;
        self.exec.acumulador_s = 0.0;
        self.saltar_publicacao();
        self.hub.reset_ticks(self.world.sim.time);
        self.write_shm();
    }

    /// Pasta dos snapshots nomeados.
    pub fn snapshots_dir(&self) -> PathBuf {
        SNAPSHOTS_DIR
            .split('/')
            .fold(self.projeto.raiz.clone(), |p, c| p.join(c))
    }

    fn snapshot_path(&self, nome: &str) -> ApiResult<PathBuf> {
        Ok(self
            .snapshots_dir()
            .join(format!("{}.evsnap", check_name(nome)?)))
    }

    /// Copia o estado atual para um snapshot nomeado. É a parte que precisa da engine;
    /// [`SnapshotCapturado::gravar`] comprime e grava em disco sem ela.
    pub fn capturar_snapshot(&self, nome: &str) -> ApiResult<SnapshotCapturado> {
        Ok(SnapshotCapturado {
            caminho: self.snapshot_path(nome)?,
            captura: self.world.capturar(nome.trim()),
            nome: nome.trim().to_string(),
        })
    }

    /// Grava o estado atual como snapshot nomeado. Segura a engine até o disco terminar: com o jogo
    /// rodando, prefira [`Engine::capturar_snapshot`].
    pub fn save_snapshot(&mut self, nome: &str) -> ApiResult<SnapshotInfo> {
        self.capturar_snapshot(nome)?.gravar()
    }
    /// Volta o mundo vivo ao snapshot nomeado (a cena autoral do editor não muda).
    pub fn load_snapshot(&mut self, nome: &str) -> ApiResult<SimState> {
        self.require_not_recording("carregar um snapshot")?;
        let caminho = self.snapshot_path(nome)?;
        if !caminho.is_file() {
            return Err(ApiError::not_found(format!(
                "snapshot '{}' não existe",
                nome.trim()
            )));
        }
        let snap = Snapshot::load(&caminho)?;
        self.restore_snapshot(&snap)?;
        tracing::info!(
            "snapshot '{}' carregado (passo {})",
            nome.trim(),
            snap.cabecalho.passo
        );
        Ok(self.state())
    }

    /// Restaura um snapshot em memória no mundo vivo.
    pub fn restore_snapshot(&mut self, snap: &Snapshot) -> ApiResult<()> {
        self.restore_snapshot_com_avisos(snap).map(|_| ())
    }

    /// Como [`Engine::restore_snapshot`], devolvendo o que não pôde ser lido: quem abre o jogo salvo de
    /// alguém precisa avisar e guardar o arquivo antes de gravar por cima.
    pub fn restore_snapshot_com_avisos(&mut self, snap: &Snapshot) -> ApiResult<Vec<String>> {
        self.require_not_recording("restaurar um snapshot")?;
        let avisos = self.world.restore(snap)?;
        for a in &avisos {
            tracing::warn!("snapshot: {a}");
        }
        if let Some(rb) = &mut self.rewind {
            rb.clear();
        }
        self.edicoes_autorais.clear();
        self.capture_rewind();
        self.after_jump();
        Ok(avisos)
    }

    /// Snapshot do estado atual, em memória.
    pub fn snapshot(&self, nome: &str) -> ApiResult<Snapshot> {
        Ok(self.world.snapshot(nome)?)
    }

    /// Snapshots nomeados guardados na memória do mundo (checkpoints do jogo, pedidos de
    /// extensões), em ordem.
    pub fn memory_snapshots(&self) -> Vec<String> {
        self.world.named_snapshot_names()
    }

    /// Snapshots nomeados existentes, em ordem de nome.
    pub fn snapshots(&self) -> ApiResult<Vec<SnapshotInfo>> {
        let pasta = self.snapshots_dir();
        let Ok(dir) = std::fs::read_dir(&pasta) else {
            return Ok(Vec::new());
        };
        let mut v = Vec::new();
        for ent in dir.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("evsnap") {
                continue;
            }
            match Snapshot::load_header(&p) {
                Ok((versao, cab)) => v.push(SnapshotInfo {
                    nome: p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_string(),
                    tamanho: ent.metadata().map(|m| m.len()).unwrap_or(0),
                    caminho: p,
                    passo: cab.passo,
                    anos_mundo: cab.anos_mundo,
                    versao_formato: versao,
                }),
                Err(e) => tracing::warn!("snapshot ilegível {}: {e}", p.display()),
            }
        }
        v.sort_by(|a, b| a.nome.cmp(&b.nome));
        Ok(v)
    }

    // -----------------------------------------------------------------------------------------
    // Replays
    // -----------------------------------------------------------------------------------------

    /// Caminho de um replay: vazio = `.evengia/replays/replay_<passo>.evreplay`; só o nome =
    /// dentro de `.evengia/replays/`; senão, relativo ao projeto (não pode sair dele). Ganha a
    /// extensão `.evreplay` se faltar.
    pub fn replay_path(&self, caminho: &str) -> ApiResult<PathBuf> {
        let c = caminho.trim().replace('\\', "/");
        let mut rel = if c.is_empty() {
            format!("{REPLAYS_DIR}/replay_{}", self.world.sim.step_index)
        } else if !c.contains('/') {
            format!("{REPLAYS_DIR}/{c}")
        } else {
            c
        };
        if !rel.ends_with(".evreplay") {
            rel.push_str(".evreplay");
        }
        self.projeto
            .resolve(&rel)
            .map_err(|e| ApiError::denied(e.to_string()))
    }

    /// Está gravando replay.
    pub fn is_recording(&self) -> bool {
        self.gravacao.is_some()
    }

    /// Começa a gravar um replay (com o estado inicial junto, para reproduzir sem reabrir a
    /// cena). Devolve o caminho do arquivo.
    pub fn start_replay_recording(&mut self, caminho: &str) -> ApiResult<PathBuf> {
        self.require_not_recording("começar outra")?;
        let caminho = self.replay_path(caminho)?;
        let recorder = ReplayRecorder::start(&self.world, true, self.replay_intervalo)?;
        tracing::info!(
            "gravando replay em {} a partir do passo {}",
            caminho.display(),
            self.world.sim.step_index
        );
        self.gravacao = Some(Gravacao {
            recorder,
            caminho: caminho.clone(),
            inicio: self.world.sim.step_index,
        });
        Ok(caminho)
    }

    /// Termina a gravação e salva o arquivo.
    pub fn stop_replay_recording(&mut self) -> ApiResult<ReplayInfo> {
        let g = self
            .gravacao
            .take()
            .ok_or_else(|| ApiError::precondition("nenhum replay sendo gravado"))?;
        let replay = g.recorder.finish(&self.world);
        replay.save(&g.caminho)?;
        tracing::info!(
            "replay salvo: {} ({} passos, hash final {:016x})",
            g.caminho.display(),
            replay.cabecalho.passos,
            replay.cabecalho.hash_final
        );
        Ok(ReplayInfo {
            caminho: g.caminho,
            seed: replay.cabecalho.seed,
            passos: replay.cabecalho.passos,
            hash_final: replay.cabecalho.hash_final,
        })
    }

    /// Reproduz um replay no mundo vivo (pausado): restaura o estado inicial gravado, aplica as
    /// entradas passo a passo e confere os hashes. O mundo fica no estado final. Divergência =
    /// relatório com `divergencia` preenchida.
    pub fn play_replay(&mut self, caminho: &str) -> ApiResult<ReplayOutcome> {
        self.require_not_recording("reproduzir um replay")?;
        let caminho = self.replay_path(caminho)?;
        if !caminho.is_file() {
            return Err(ApiError::not_found(format!(
                "replay '{}' não existe",
                caminho.display()
            )));
        }
        let replay = Replay::load(&caminho)?;
        let seed = replay.cabecalho.seed;
        let esperado = replay.cabecalho.hash_final;
        self.pause();
        let t0 = Instant::now();
        let mut player = ReplayPlayer::new(replay);
        player.prepare(&mut self.world)?;
        let inicio = self.world.sim.step_index;
        let mut divergencia = None;
        while !player.finished(&self.world) {
            if let Some(d) = player.step(&mut self.world)? {
                divergencia = Some(d);
                break;
            }
        }
        let fim = self.world.sim.step_index;
        let verificacoes = player
            .replay()
            .dados
            .verificacoes
            .iter()
            .filter(|(p, _)| *p > inicio && *p <= fim)
            .count() as u32;
        let relatorio = ReplayReport {
            passos: fim - inicio,
            verificacoes,
            hash_final: self.world.state_hash(),
            hash_esperado: esperado,
            divergencia,
            outro_motor: player.outro_motor().map(str::to_string),
            outra_fisica: world::outra_fisica(&player.replay().cabecalho),
        };
        if let Some(rb) = &mut self.rewind {
            rb.clear();
        }
        self.edicoes_autorais.clear();
        self.capture_rewind();
        self.after_jump();
        let ok = relatorio.ok();
        let mut dados = ValueMap::new();
        dados.insert("caminho".into(), Value::Text(caminho.display().to_string()));
        dados.insert("passos".into(), Value::Int(relatorio.passos as i64));
        dados.insert("ok".into(), Value::Bool(ok));
        if let Some(m) = &relatorio.outro_motor {
            dados.insert("outro_motor".into(), Value::Text(m.clone()));
        }
        if let Some(m) = &relatorio.outra_fisica {
            dados.insert("outra_fisica".into(), Value::Text(m.clone()));
        }
        self.hub.publish(EngineEvent::custom(
            "replay.played",
            self.world.sim.step_index,
            self.world.sim.time,
            dados,
        ));
        let (r, s) = (relatorio.resumo(), t0.elapsed().as_secs_f64());
        if ok && relatorio.outro_motor.is_none() && relatorio.outra_fisica.is_none() {
            tracing::info!("replay {r} ({s:.2} s)");
        } else {
            tracing::warn!("replay {r} ({s:.2} s)");
        }
        Ok(ReplayOutcome {
            info: ReplayInfo {
                caminho,
                seed,
                passos: relatorio.passos,
                hash_final: relatorio.hash_final,
            },
            relatorio,
        })
    }

    // -----------------------------------------------------------------------------------------
    // Voltar no tempo
    // -----------------------------------------------------------------------------------------

    /// Passos com snapshot no anel de voltar no tempo.
    pub fn rewind_steps(&self) -> Vec<u64> {
        self.rewind.as_ref().map(|r| r.steps()).unwrap_or_default()
    }

    /// Registra uma operação de cena autoral já aplicada no mundo vivo (pela cena autoral, com
    /// desfazer: editor, MCP, IA, desfazer/refazer) para o voltar no tempo preservá-la.
    pub(crate) fn record_authored_edit(&mut self, entrada: InputEvent) {
        let Some(rb) = &self.rewind else {
            return;
        };
        let passo = self.world.sim.step_index;
        let mais_antigo = rb.steps().first().copied().unwrap_or(passo);
        self.edicoes_autorais.retain(|(p, _)| *p >= mais_antigo);
        self.edicoes_autorais.push((passo, entrada));
    }

    /// Volta `passos` passos (pausa antes): restaura o snapshot automático mais próximo e
    /// simula de novo, com as mesmas entradas, até o passo pedido.
    ///
    /// Voltar no tempo volta a simulação, não as edições de cena: as operações autorais (as
    /// que entraram na cena autoral, com desfazer — editor, MCP, IA, desfazer/refazer) feitas
    /// no passo alcançado ou depois, inclusive com a simulação parada, são aplicadas de novo,
    /// na ordem, sobre o estado restaurado; o mundo vivo continua batendo com a cena autoral
    /// atual. As entradas do jogo depois do ponto (ações do jogador, mudanças só no mundo vivo
    /// feitas por scripts, comandos `api.*`) são descartadas, como sempre.
    pub fn rewind(&mut self, passos: u32) -> ApiResult<SimState> {
        self.require_not_recording("voltar no tempo")?;
        if self.rewind.is_none() {
            return Err(ApiError::precondition(
                "voltar no tempo está desligado nesta sessão (modo editor liga)",
            ));
        }
        self.pause();
        let alvo = self.world.sim.step_index.saturating_sub(passos as u64);
        let r = match self.rewind.as_mut() {
            Some(rb) => rb.rewind(&mut self.world, passos as u64),
            None => return Err(ApiError::precondition("voltar no tempo desligado")),
        };
        let alcancado = match r {
            Ok(p) => p,
            Err(e) => {
                return Err(ApiError::precondition(format!(
                    "não dá para voltar {passos} passos: {e}"
                )));
            }
        };
        // O anel refaz as entradas de antes do passo alcançado; as edições autorais desse passo
        // em diante voltam aqui (e ficam gravadas no anel no passo alcançado).
        let (antes, depois): (Vec<_>, Vec<_>) = std::mem::take(&mut self.edicoes_autorais)
            .into_iter()
            .partition(|(p, _)| *p < alcancado);
        self.edicoes_autorais = antes;
        let mut reaplicadas = 0;
        for (_, entrada) in depois {
            match self.apply_input(entrada.clone()) {
                Ok(()) => {
                    self.edicoes_autorais.push((alcancado, entrada));
                    reaplicadas += 1;
                }
                Err(e) => tracing::warn!(
                    "voltar no tempo: uma edição de cena não pôde ser reaplicada no passo {alcancado}: {e}"
                ),
            }
        }
        tracing::info!(
            "voltou ao passo {alcancado} (pedido {alvo}); {reaplicadas} edição(ões) de cena reaplicada(s)"
        );
        self.after_jump();
        Ok(self.state())
    }

    // -----------------------------------------------------------------------------------------
    // Eras
    // -----------------------------------------------------------------------------------------

    /// Linha do tempo das eras do projeto.
    pub fn timeline(&self) -> ApiResult<Vec<EraEntry>> {
        Ok(Timeline::open(&self.projeto.raiz)?.eras)
    }

    /// Avança `anos` do mundo agregado (eras). Com `snapshot`, grava ao fim um snapshot nomeado
    /// e a era na linha do tempo. O avanço é um comando gravado no replay.
    pub fn fast_forward(
        &mut self,
        anos: f64,
        snapshot: Option<&str>,
    ) -> ApiResult<FastForwardResult> {
        if !(anos.is_finite() && anos > 0.0 && anos <= 1.0e6) {
            return Err(ApiError::invalid(format!(
                "anos inválidos: {anos} (use 0 < anos ≤ 1 000 000)"
            )));
        }
        if let Some(n) = snapshot {
            check_name(n)?;
        }
        self.pause();
        let t0 = Instant::now();
        let v = self.api_command(comando_eras(anos))?;
        let relatorio: EraReport = v.deserialize_into().unwrap_or_default();
        let segundos = t0.elapsed().as_secs_f64();
        if let Some(rb) = &mut self.rewind {
            rb.clear();
        }
        self.edicoes_autorais.clear();
        self.capture_rewind();
        self.after_jump();
        let mut gravado = None;
        if let Some(nome) = snapshot {
            let info = self.save_snapshot(nome)?;
            let mut tl = Timeline::open(&self.projeto.raiz)?;
            tl.record_era(
                &self.world,
                nome.trim(),
                &format!("{anos} anos depois (avanço rápido)"),
            )?;
            gravado = Some(info.caminho);
        }
        tracing::info!(
            "eras: {anos} anos em {segundos:.2} s ({} blocos, {})",
            relatorio.blocos,
            relatorio.relogio
        );
        Ok(FastForwardResult {
            estado: self.state(),
            segundos_parede: segundos,
            snapshot: gravado,
            relatorio,
        })
    }

    /// Abre o mundo no ponto de uma era da linha do tempo.
    pub fn open_era(&mut self, nome: &str) -> ApiResult<SimState> {
        let tl = Timeline::open(&self.projeto.raiz)?;
        let snap = tl.load_era(nome)?;
        self.restore_snapshot(&snap)?;
        Ok(self.state())
    }
}
