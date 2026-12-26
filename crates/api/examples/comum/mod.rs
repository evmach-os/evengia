//! Utilidades dos exemplos da `api`: projeto temporário criado do modelo embutido
//! (`templates/projeto`), apagado ao sair.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// Projeto numa pasta temporária (apagada no `drop`).
pub struct ProjetoTemporario {
    raiz: PathBuf,
}

impl ProjetoTemporario {
    /// Cria `<temp>/evengia-api-<nome>-<pid>` a partir do modelo de projeto.
    pub fn novo(nome: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let raiz = std::env::temp_dir().join(format!("evengia-api-{nome}-{}", std::process::id()));
        if raiz.exists() {
            std::fs::remove_dir_all(&raiz)?;
        }
        world::Project::create(&raiz, nome)?;
        Ok(Self { raiz })
    }

    /// Pasta do projeto.
    pub fn raiz(&self) -> &Path {
        &self.raiz
    }
}

impl Drop for ProjetoTemporario {
    fn drop(&mut self) {
        // O host de scripts e a memória compartilhada podem segurar arquivos por um instante.
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.raiz).is_ok() || !self.raiz.exists() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        eprintln!("aviso: não foi possível apagar {}", self.raiz.display());
    }
}

/// Valor de uma opção `--nome valor` da linha de comando.
pub fn opcao(nome: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == nome)
        .and_then(|i| args.get(i + 1).cloned())
}

/// A opção `--nome` está presente.
pub fn tem(nome: &str) -> bool {
    std::env::args().any(|a| a == nome)
}

/// Média, p50 e p99 de amostras em microssegundos.
pub fn estatisticas(amostras: &mut [f64]) -> (f64, f64, f64) {
    if amostras.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    amostras.sort_by(f64::total_cmp);
    let media = amostras.iter().sum::<f64>() / amostras.len() as f64;
    let p = |q: f64| amostras[((amostras.len() - 1) as f64 * q).round() as usize];
    (media, p(0.5), p(0.99))
}
