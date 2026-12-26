//! Histórico de ações do Claude: toda chamada de ferramenta vira uma [`HistoryEntry`] marcada com
//! o autor "Claude" e vai para os [`HistorySink`] registrados (o editor mostra; por padrão grava
//! em `<projeto>/.evengia/mcp-historico.log`, uma linha JSON por ação).

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::tool::ToolGroup;

/// Autor das ações feitas pelo MCP, como aparece no histórico.
pub const AUTOR_CLAUDE: &str = "Claude";

/// Identificador do autor no histórico de edição do `world` (`claude`).
pub const AUTOR_CLAUDE_ID: &str = "claude";

/// Nome do arquivo de histórico dentro de `<projeto>/.evengia/`.
pub const ARQUIVO_HISTORICO: &str = "mcp-historico.log";

/// Tamanho a partir do qual o arquivo de histórico é rodado (`.1.log`).
const TAMANHO_ROTACAO: u64 = 10 * 1024 * 1024;

/// Como terminou uma ação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "estado", rename_all = "snake_case")]
pub enum ResultadoAcao {
    /// Executou com sucesso.
    Sucesso,
    /// A ferramenta executou e falhou (ou os argumentos eram inválidos).
    Erro {
        /// Mensagem de erro.
        mensagem: String,
    },
    /// Recusada por permissão (bloqueio ou confirmação negada).
    Recusado {
        /// Motivo.
        motivo: String,
    },
}

/// Uma ação do Claude.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Autor ("Claude").
    pub autor: String,
    /// Ferramenta chamada.
    pub ferramenta: String,
    /// Grupo de permissão.
    pub grupo: ToolGroup,
    /// Resumo dos argumentos (textos longos abreviados).
    pub resumo_argumentos: String,
    /// Resultado.
    pub resultado: ResultadoAcao,
    /// Início da chamada em ISO 8601 UTC.
    pub horario: String,
    /// Início da chamada em milissegundos desde a época Unix.
    pub horario_unix_ms: u64,
    /// Duração em milissegundos (inclui a espera por confirmação).
    pub duracao_ms: f64,
    /// Sessão MCP.
    pub sessao: String,
    /// Cliente (nome e versão informados no `initialize`), se conhecido.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cliente: Option<String>,
}

impl HistoryEntry {
    /// `true` se a ação teve sucesso.
    pub fn sucesso(&self) -> bool {
        self.resultado == ResultadoAcao::Sucesso
    }

    /// Linha legível (`[horário] Claude · ferramenta (grupo) · resultado · duração · argumentos`).
    pub fn linha_legivel(&self) -> String {
        let resultado = match &self.resultado {
            ResultadoAcao::Sucesso => "sucesso".to_string(),
            ResultadoAcao::Erro { mensagem } => format!("erro: {}", primeira_linha(mensagem)),
            ResultadoAcao::Recusado { motivo } => format!(
                "recusado: {}",
                primeira_linha(motivo.trim_start_matches("Recusado: "))
            ),
        };
        format!(
            "[{}] {} · {} ({}) · {} · {:.0} ms · {}",
            self.horario,
            self.autor,
            self.ferramenta,
            self.grupo.nome_exibicao(),
            resultado,
            self.duracao_ms,
            self.resumo_argumentos
        )
    }
}

fn primeira_linha(texto: &str) -> String {
    let linha = texto.lines().next().unwrap_or("");
    if linha.chars().count() > 160 {
        linha.chars().take(160).collect::<String>() + "…"
    } else {
        linha.to_string()
    }
}

/// Instante em ISO 8601 UTC com milissegundos (`2026-12-20T14:03:12.345Z`).
pub fn horario_iso(instante: std::time::SystemTime) -> String {
    crate::util::iso_utc(crate::util::unix_ms(instante))
}

/// Destino das entradas do histórico (o editor implementa para mostrar na interface).
pub trait HistorySink: Send + Sync {
    /// Registra uma entrada. Não deve bloquear por muito tempo nem entrar em pânico.
    fn registrar(&self, entrada: &HistoryEntry);
}

/// Grava o histórico em arquivo, uma linha JSON por ação, rodando em 10 MiB.
#[derive(Debug)]
pub struct FileHistorySink {
    caminho: PathBuf,
    arquivo: Mutex<Option<File>>,
}

impl FileHistorySink {
    /// Caminho padrão no projeto (`<projeto>/.evengia/mcp-historico.log`).
    pub fn caminho_no_projeto(projeto: &Path) -> PathBuf {
        projeto.join(".evengia").join(ARQUIVO_HISTORICO)
    }

    /// Grava em `caminho` (a pasta é criada na primeira escrita).
    pub fn new(caminho: impl Into<PathBuf>) -> Self {
        Self {
            caminho: caminho.into(),
            arquivo: Mutex::new(None),
        }
    }

    /// Caminho do arquivo.
    pub fn caminho(&self) -> &Path {
        &self.caminho
    }

    fn escrever(&self, linha: &str) -> std::io::Result<()> {
        let mut guarda = self.arquivo.lock();
        let precisa_rodar = fs::metadata(&self.caminho)
            .map(|m| m.len() >= TAMANHO_ROTACAO)
            .unwrap_or(false);
        if precisa_rodar {
            *guarda = None;
            let antigo = self.caminho.with_extension("1.log");
            let _ = fs::remove_file(&antigo);
            fs::rename(&self.caminho, &antigo)?;
        }
        if guarda.is_none() {
            if let Some(pasta) = self.caminho.parent() {
                fs::create_dir_all(pasta)?;
            }
            *guarda = Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.caminho)?,
            );
        }
        if let Some(arquivo) = guarda.as_mut() {
            arquivo.write_all(linha.as_bytes())?;
            arquivo.write_all(b"\n")?;
            arquivo.flush()?;
        }
        Ok(())
    }
}

impl HistorySink for FileHistorySink {
    fn registrar(&self, entrada: &HistoryEntry) {
        let linha = match serde_json::to_string(entrada) {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("não foi possível serializar a entrada do histórico: {e}");
                return;
            }
        };
        if let Err(e) = self.escrever(&linha) {
            tracing::warn!(
                "não foi possível gravar o histórico do MCP em {}: {e}",
                self.caminho.display()
            );
        }
    }
}

/// Últimas entradas em memória (consultadas pelo editor e pela ferramenta `mcp_historico`).
#[derive(Debug)]
pub struct RecentHistory {
    capacidade: usize,
    entradas: Mutex<VecDeque<HistoryEntry>>,
}

impl RecentHistory {
    /// Guarda até `capacidade` entradas.
    pub fn new(capacidade: usize) -> Self {
        Self {
            capacidade: capacidade.max(1),
            entradas: Mutex::new(VecDeque::new()),
        }
    }

    /// Últimas `n` entradas, da mais antiga para a mais nova.
    pub fn ultimas(&self, n: usize) -> Vec<HistoryEntry> {
        let entradas = self.entradas.lock();
        let inicio = entradas.len().saturating_sub(n);
        entradas.iter().skip(inicio).cloned().collect()
    }
}

impl HistorySink for RecentHistory {
    fn registrar(&self, entrada: &HistoryEntry) {
        let mut entradas = self.entradas.lock();
        if entradas.len() == self.capacidade {
            entradas.pop_front();
        }
        entradas.push_back(entrada.clone());
    }
}
