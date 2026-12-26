//! Scripts do projeto numa engine headless. A `api` só os liga sozinha nos modos Editor e Runtime; aqui eles rodam
//! dentro deste processo, um tick por passo, em qualquer velocidade.

use std::path::Path;
use std::time::Duration;

use api::EngineHandle;
use world::project::linguagem::arquivos_de_script;

/// Tempo para a primeira compilação.
const ESPERA: Duration = Duration::from_secs(60);

/// Scripts ligados numa engine headless. Soltar chama a parada deles.
#[derive(Debug)]
pub struct HostScripts {
    engine: EngineHandle,
}

/// O projeto tem algum script.
pub fn tem_scripts(projeto: &Path) -> bool {
    !arquivos_de_script(&projeto.join("scripts")).is_empty()
}

impl HostScripts {
    /// Liga os scripts e espera a primeira carga. Projeto sem scripts: `Ok(None)`. Bloqueia.
    pub fn ligar(engine: &EngineHandle, projeto: &Path) -> Result<Option<Self>, String> {
        if !tem_scripts(projeto) {
            return Ok(None);
        }
        ::scripts::registrar();
        if !engine.iniciar_scripts(None) {
            let s = engine.with(|e| e.script_status());
            return Err(s
                .diagnosticos
                .first()
                .map_or("os scripts não ligaram; veja o log".into(), |d| {
                    d.mensagem.clone()
                }));
        }
        let ligado = Self {
            engine: engine.clone(),
        };
        if !engine.esperar_scripts(ESPERA) {
            return Err(format!(
                "os scripts não compilaram em {} s",
                ESPERA.as_secs()
            ));
        }
        Ok(Some(ligado))
    }
}

impl Drop for HostScripts {
    fn drop(&mut self) {
        self.engine.with_mut(|e| e.parar_scripts());
    }
}
