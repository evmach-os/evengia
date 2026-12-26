//! Perfil falso do Windows para testar o que um programa cria. Usado pelos testes do runtime e do
//! editor.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// O que os drivers de vídeo e o próprio Windows criam para qualquer programa.
const DO_SISTEMA: [&str; 7] = [
    "NVIDIA",
    "NVIDIA Corporation",
    "AMD",
    "Intel",
    "D3DSCache",
    "Microsoft",
    "Temp",
];

pub struct Perfil {
    /// Pasta temporária do teste, apagada no fim.
    pub raiz: PathBuf,
    /// `EVENGIA_DADOS`.
    pub dados: PathBuf,
}

impl Perfil {
    pub fn novo(nome: &str) -> Self {
        let raiz =
            std::env::temp_dir().join(format!("evengia-dados-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        for p in ["Roaming", "Local", "LocalLow"] {
            std::fs::create_dir_all(raiz.join("perfil/AppData").join(p)).unwrap();
        }
        let dados = raiz.join("Dados do Usuário é aqui");
        Self { raiz, dados }
    }

    /// Roda até o programa fechar sozinho. Devolve o log.
    pub fn rodar(&self, c: &mut Command) -> String {
        let perfil = self.raiz.join("perfil");
        let arquivo = self.raiz.join("saida.log");
        let saida = std::fs::File::create(&arquivo).unwrap();
        // o Windows acha as pastas do usuário por USERPROFILE; APPDATA vale para quem a lê direto
        let mut filho = c
            .env("USERPROFILE", &perfil)
            .env("APPDATA", perfil.join("AppData/Roaming"))
            .env("LOCALAPPDATA", perfil.join("AppData/Local"))
            .env("EVENGIA_DADOS", &self.dados)
            .env("EVENGIA_SEM_SOM", "1")
            .env_remove("RUST_LOG")
            .stdout(Stdio::from(saida.try_clone().unwrap()))
            .stderr(Stdio::from(saida))
            .spawn()
            .unwrap();
        let fim = Instant::now() + Duration::from_secs(180);
        let codigo = loop {
            if let Some(s) = filho.try_wait().unwrap() {
                break Some(s);
            }
            if Instant::now() > fim {
                let _ = filho.kill();
                let _ = filho.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let log = String::from_utf8_lossy(&std::fs::read(&arquivo).unwrap()).into_owned();
        assert!(codigo.is_some_and(|s| s.success()), "{codigo:?}\n{log}");
        log
    }

    /// Falha se algo nosso apareceu no perfil.
    pub fn conferir(&self) {
        let mut achados = Vec::new();
        for p in ["Roaming", "Local", "LocalLow"] {
            listar(
                &self.raiz.join("perfil/AppData").join(p),
                true,
                &mut achados,
            );
        }
        assert!(achados.is_empty(), "criado em AppData: {achados:#?}");
    }
}

impl Drop for Perfil {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.raiz);
    }
}

fn listar(pasta: &Path, topo: bool, v: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(pasta).unwrap().flatten() {
        let nome = e.file_name().to_string_lossy().into_owned();
        if topo && DO_SISTEMA.contains(&nome.as_str()) {
            continue;
        }
        v.push(e.path());
        if e.path().is_dir() {
            listar(&e.path(), false, v);
        }
    }
}
