//! Replay passo a passo no editor (inclusive das partidas do teste automático): restaura o
//! estado inicial gravado pela API, aplica as entradas de cada passo (`Engine::apply_input`),
//! avança um passo (`Engine::step_once`) e confere os hashes gravados, com o mundo visível no
//! viewport a cada passo. Voltar usa o anel de voltar no tempo da engine.

use api::EngineHandle;
use std::path::{Path, PathBuf};
use world::{InputEvent, Replay, Snapshot};

/// Replay aberto para reprodução passo a passo.
pub struct ReplayPassoAPasso {
    /// Arquivo.
    pub caminho: PathBuf,
    /// Passo inicial gravado.
    pub passo_inicial: u64,
    /// Passos gravados.
    pub passos: u64,
    /// Hash final gravado.
    pub hash_final: u64,
    /// Semente.
    pub seed: u64,
    /// Cena do replay.
    pub cena: String,
    entradas: Vec<(u64, InputEvent)>,
    verificacoes: Vec<(u64, u64)>,
    /// Hashes conferidos até agora.
    pub conferidos: u32,
    /// Primeira divergência (passo, esperado, obtido).
    pub divergencia: Option<(u64, u64, u64)>,
    /// Por que não está no motor da gravação (`None` = está nele).
    pub outro_motor: Option<String>,
    /// Por que a física não é a da gravação (`None` = é a mesma).
    pub outra_fisica: Option<String>,
    /// Entradas aplicadas no último avanço (descrições).
    pub ultimas_entradas: Vec<String>,
}

fn descrever(e: &InputEvent) -> String {
    let t = format!("{e:?}");
    if t.chars().count() > 140 {
        t.chars().take(140).collect::<String>() + "…"
    } else {
        t
    }
}

impl ReplayPassoAPasso {
    /// Abre o replay e prepara o mundo vivo no estado inicial dele (pausado).
    pub fn abrir(h: &EngineHandle, caminho: &Path) -> Result<Self, String> {
        let replay = Replay::load(caminho).map_err(|e| e.to_string())?;
        let c = replay.cabecalho.clone();
        let snap = match &replay.dados.snapshot_inicial {
            Some(b) => Some(Snapshot::from_bytes(b).map_err(|e| e.to_string())?),
            None => None,
        };
        h.with_mut(|e| -> Result<(), String> {
            e.pause();
            if e.is_recording() {
                return Err("pare a gravação de replay antes de abrir outro".into());
            }
            match &snap {
                Some(s) => e.restore_snapshot(s).map_err(|x| x.to_string())?,
                None => {
                    if !c.cena_caminho.is_empty() && e.scene_path() != c.cena_caminho {
                        e.load_scene(&c.cena_caminho).map_err(|x| x.to_string())?;
                    } else {
                        e.load_scene("").map_err(|x| x.to_string())?;
                    }
                    let hash = e.world().scene_hash().map_err(|x| x.to_string())?;
                    // a abertura mediu de novo; vale o motor da gravação
                    e.definir_motor(replay.dados.motor);
                    if hash != c.cena_hash {
                        return Err(format!(
                            "a cena aberta não é a do replay ('{}'): o conteúdo mudou desde a gravação",
                            c.cena_caminho
                        ));
                    }
                }
            }
            let passo = e.world().sim.step_index;
            if passo != c.passo_inicial {
                return Err(format!(
                    "o mundo ficou no passo {passo}, mas o replay começa no {}",
                    c.passo_inicial
                ));
            }
            Ok(())
        })?;
        let outra_fisica = world::outra_fisica(&c);
        if let Some(m) = &outra_fisica {
            tracing::warn!("replay {m}");
        }
        tracing::info!(
            "replay aberto passo a passo: {} ({} passos a partir do {})",
            caminho.display(),
            c.passos,
            c.passo_inicial
        );
        Ok(Self {
            caminho: caminho.to_path_buf(),
            passo_inicial: c.passo_inicial,
            passos: c.passos,
            hash_final: c.hash_final,
            seed: c.seed,
            cena: c.cena_caminho,
            entradas: replay.dados.entradas,
            verificacoes: replay.dados.verificacoes,
            conferidos: 0,
            divergencia: None,
            outro_motor: None,
            outra_fisica,
            ultimas_entradas: Vec::new(),
        })
    }

    /// Último passo do replay.
    pub fn passo_final(&self) -> u64 {
        self.passo_inicial + self.passos
    }

    /// Entradas gravadas num passo.
    pub fn entradas_do_passo(&self, passo: u64) -> impl Iterator<Item = &InputEvent> {
        self.entradas
            .iter()
            .filter(move |(p, _)| *p == passo)
            .map(|(_, e)| e)
    }

    /// Avança `n` passos (aplica as entradas gravadas de cada passo e confere os hashes).
    pub fn avancar(&mut self, h: &EngineHandle, n: u32) -> Result<(), String> {
        let fim = self.passo_final();
        let entradas = &self.entradas;
        let verificacoes = &self.verificacoes;
        let mut aplicadas = Vec::new();
        let mut conferidos = 0;
        let mut divergencia = None;
        let mut outro = None;
        h.with_mut(|e| -> Result<(), String> {
            e.pause();
            for _ in 0..n.max(1) {
                let passo = e.world().sim.step_index;
                if passo >= fim {
                    break;
                }
                if passo < self.passo_inicial {
                    return Err(format!(
                        "o mundo está no passo {passo}, antes do início do replay"
                    ));
                }
                for (_, ent) in entradas.iter().filter(|(p, _)| *p == passo) {
                    aplicadas.push(descrever(ent));
                    e.apply_input(ent.clone()).map_err(|x| x.to_string())?;
                }
                e.step_once();
                if outro.is_none() {
                    outro = world::outro_motor(&e.world().sim);
                }
                let agora = e.world().sim.step_index;
                if let Some((_, esperado)) = verificacoes.iter().find(|(p, _)| *p == agora) {
                    let obtido = e.state_hash();
                    conferidos += 1;
                    if obtido != *esperado && divergencia.is_none() {
                        divergencia = Some((agora, *esperado, obtido));
                    }
                }
            }
            Ok(())
        })?;
        self.conferidos += conferidos;
        if self.outro_motor.is_none()
            && let Some(m) = outro
        {
            tracing::warn!("replay {m}");
            self.outro_motor = Some(m);
        }
        if divergencia.is_some() && self.divergencia.is_none() {
            self.divergencia = divergencia;
            if let Some((p, a, b)) = divergencia {
                tracing::warn!("replay divergiu no passo {p}: esperado {a:016x}, obtido {b:016x}");
            }
        }
        self.ultimas_entradas = aplicadas;
        Ok(())
    }
}
