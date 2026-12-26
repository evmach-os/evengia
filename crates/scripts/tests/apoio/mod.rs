//! Projeto temporário com scripts, aberto no modo do jogo e parado: os testes dão os passos.

#![allow(dead_code)]

use api::{EngineConfig, EngineHandle, EngineMode, ScriptStatus};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use world::{Project, Value, ValueMap};

pub struct Jogo {
    pub handle: EngineHandle,
    pub raiz: PathBuf,
}

impl Jogo {
    pub fn abrir(arquivos: &[(&str, &str)]) -> Self {
        Self::no_ritmo(api::engine::Ritmo::Fixo(1.0 / 60.0), arquivos)
    }

    pub fn no_ritmo(ritmo: api::engine::Ritmo, arquivos: &[(&str, &str)]) -> Self {
        Self::com_tempo_maximo(None, ritmo, arquivos)
    }

    /// `ms` troca o tempo máximo de uma chamada, neste projeto só: com a máquina cheia, o de 50 ms corta até quem
    /// calcula pouco.
    pub fn com_tempo_maximo(
        ms: Option<i64>,
        ritmo: api::engine::Ritmo,
        arquivos: &[(&str, &str)],
    ) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        scripts::registrar();
        let raiz = std::env::temp_dir().join(format!(
            "evengia-scripts-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&raiz);
        let mut p = Project::create(&raiz, "teste").expect("projeto");
        let pasta = p.raiz.join("scripts");
        let _ = std::fs::remove_dir_all(&pasta);
        std::fs::create_dir_all(&pasta).expect("pasta");
        for (nome, texto) in arquivos {
            std::fs::write(pasta.join(nome), texto).expect("script");
        }
        if let Some(ms) = ms {
            let ajuste: ValueMap = [("tempo_maximo_ms".to_string(), Value::Int(ms))].into();
            p.manifesto
                .configuracoes
                .insert("scripts".into(), Value::Map(ajuste));
            p.save_manifest().expect("manifesto");
        }
        let mut cfg = EngineConfig::new(&raiz, EngineMode::Runtime);
        cfg.tocando = Some(false);
        cfg.navegacao = None;
        cfg.ritmo = Some(ritmo);
        let handle = EngineHandle::open(cfg).expect("engine");
        handle.iniciar_scripts(None);
        assert!(
            handle.esperar_scripts(Duration::from_secs(60)),
            "os scripts não carregaram"
        );
        Self { handle, raiz }
    }

    pub fn passos(&self, n: u32) {
        self.handle.with_mut(|e| e.step(n));
    }

    /// Toca em tempo real até este passo e para.
    pub fn tocar_ate(&self, passo: u64) {
        self.handle.with_mut(|e| {
            e.play();
        });
        let chegou = self.esperar(|j| j.passo() >= passo);
        self.handle.with_mut(|e| {
            e.pause();
        });
        assert!(chegou, "parou no passo {}", self.passo());
    }

    pub fn tempo(&self) -> f64 {
        self.handle.with(|e| e.state().tempo_s)
    }

    pub fn inteiro(&self, nome: &str) -> i64 {
        self.var(nome).and_then(|v| v.as_i64()).unwrap_or(0)
    }

    pub fn numero(&self, nome: &str) -> f64 {
        self.var(nome).and_then(|v| v.as_f64()).unwrap_or(0.0)
    }

    pub fn passo(&self) -> u64 {
        self.handle.with(|e| e.state().passo)
    }

    pub fn evento(&self, tipo: &str, numero: i64) {
        let dados: ValueMap = [("numero".to_string(), Value::Int(numero))].into();
        self.handle
            .with_mut(|e| e.fire_event(tipo, "", "", dados))
            .expect("evento");
    }

    pub fn var(&self, nome: &str) -> Option<Value> {
        self.handle.with(|e| e.var(nome))
    }

    pub fn estado(&self) -> ScriptStatus {
        self.handle.with(|e| e.script_status())
    }

    pub fn escrever(&self, nome: &str, texto: &str) {
        std::fs::write(self.raiz.join("scripts").join(nome), texto).expect("script");
    }

    /// Espera a condição, com o jogo parado (a recarga acontece fora do passo).
    pub fn esperar(&self, f: impl Fn(&Self) -> bool) -> bool {
        for _ in 0..600 {
            if f(self) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}

impl Drop for Jogo {
    fn drop(&mut self) {
        self.handle.shutdown();
        let _ = std::fs::remove_dir_all(&self.raiz);
    }
}
