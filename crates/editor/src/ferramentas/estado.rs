//! Estado persistido das ferramentas externas em `%APPDATA%/Evengia/ferramentas.ron`: primeira
//! abertura concluída, ferramentas puladas, "lembrar depois" (adiado até uma data) e caminhos
//! configurados manualmente.

use super::deteccao::{CaminhosManuais, Ferramenta};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Versão do formato do arquivo.
pub const VERSAO_ESTADO: u32 = 1;

/// Quanto tempo o "lembrar depois" adia o aviso, s (3 dias).
pub const ADIAMENTO_S: u64 = 3 * 24 * 3600;

/// Escolhas do usuário para uma ferramenta.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EscolhaFerramenta {
    /// Pulada: o assistente não pergunta mais por ela.
    pub pulada: bool,
    /// Lembrar depois: não perguntar até este instante (s desde a época Unix).
    pub lembrar_depois_ate: Option<u64>,
    /// Caminho configurado manualmente.
    pub caminho_manual: Option<PathBuf>,
}

/// Conteúdo de `ferramentas.ron`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoFerramentas {
    /// Versão do formato.
    pub versao: u32,
    /// O assistente da primeira abertura já foi concluído.
    pub primeira_abertura_concluida: bool,
    /// Escolhas por ferramenta (chave estável: `blender`, `mpfb`, `opensim`, `claude`).
    pub ferramentas: BTreeMap<String, EscolhaFerramenta>,
}

impl Default for EstadoFerramentas {
    fn default() -> Self {
        Self {
            versao: VERSAO_ESTADO,
            primeira_abertura_concluida: false,
            ferramentas: BTreeMap::new(),
        }
    }
}

/// Instante atual, s desde a época Unix.
pub fn agora_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Pasta de configuração da Evengia do usuário (ver [`pastas`]).
pub fn pasta_config() -> Option<PathBuf> {
    pastas::dados()
}

impl EstadoFerramentas {
    /// Caminho do arquivo.
    pub fn caminho() -> Option<PathBuf> {
        pasta_config().map(|p| p.join("ferramentas.ron"))
    }

    /// Lê o arquivo (ausente ou inválido = estado novo, com aviso no log).
    pub fn carregar() -> Self {
        let Some(c) = pastas::para_ler("ferramentas.ron") else {
            return Self::default();
        };
        match std::fs::read_to_string(&c) {
            Ok(t) => match ron::from_str::<EstadoFerramentas>(&t) {
                Ok(e) => e,
                Err(e) => {
                    tracing::warn!(
                        "ferramentas: {} inválido ({e}); começando do zero",
                        c.display()
                    );
                    Self::default()
                }
            },
            Err(_) => Self::default(),
        }
    }

    /// Grava o arquivo.
    pub fn salvar(&self) -> Result<(), String> {
        let c = Self::caminho().ok_or("pasta de configuração do usuário desconhecida")?;
        if let Some(p) = c.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let texto = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::new())
            .map_err(|e| e.to_string())?;
        let cabecalho = "// Ferramentas externas da Evengia (editado pelo editor).\n";
        std::fs::write(&c, format!("{cabecalho}{texto}\n")).map_err(|e| e.to_string())
    }

    /// Escolhas de uma ferramenta.
    pub fn escolha(&self, f: Ferramenta) -> EscolhaFerramenta {
        self.ferramentas.get(f.chave()).cloned().unwrap_or_default()
    }

    /// Escolhas de uma ferramenta (para alterar).
    pub fn escolha_mut(&mut self, f: Ferramenta) -> &mut EscolhaFerramenta {
        self.ferramentas.entry(f.chave().to_string()).or_default()
    }

    /// A ferramenta está adiada ("lembrar depois") neste momento.
    pub fn adiada(&self, f: Ferramenta) -> bool {
        self.escolha(f)
            .lembrar_depois_ate
            .is_some_and(|ate| agora_s() < ate)
    }

    /// Caminhos manuais para a detecção.
    pub fn caminhos_manuais(&self) -> CaminhosManuais {
        CaminhosManuais {
            blender: self.escolha(Ferramenta::Blender).caminho_manual,
            mpfb: self.escolha(Ferramenta::Mpfb).caminho_manual,
            opensim: self.escolha(Ferramenta::OpenSim).caminho_manual,
            claude: self.escolha(Ferramenta::ClaudeCode).caminho_manual,
        }
    }
}
