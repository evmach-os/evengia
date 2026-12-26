//! Tipos de resposta da API em processo (espelham as mensagens do `engine.proto`).

use crate::config::EngineMode;
use sim_core::Transform;
use std::path::PathBuf;
use world::{EraReport, ReplayReport, ValueMap};

/// Versão do contrato da API (`EngineInfo.api_version`).
pub const API_VERSION: u32 = 1;

/// Informações da sessão.
#[derive(Clone, Debug, PartialEq)]
pub struct EngineInfo {
    /// Versão da engine.
    pub versao_engine: String,
    /// Versão do contrato da API.
    pub versao_api: u32,
    /// Nome do projeto.
    pub projeto: String,
    /// Pasta do projeto.
    pub pasta_projeto: PathBuf,
    /// Cena aberta (caminho relativo ao projeto).
    pub cena: String,
    /// `"2d"` | `"3d"`.
    pub dim: &'static str,
    /// Modo.
    pub modo: EngineMode,
    /// Capacidades (`events`, `scripts`, `shared_memory`, `rewind`, `screenshot`...).
    pub capacidades: Vec<String>,
}

/// Estado da simulação.
#[derive(Clone, Debug, PartialEq)]
pub struct SimState {
    /// Tocando (avançando em tempo real × velocidade).
    pub tocando: bool,
    /// Passo atual.
    pub passo: u64,
    /// Tempo simulado, s.
    pub tempo_s: f64,
    /// Multiplicador de tempo.
    pub velocidade: f32,
    /// Partículas vivas.
    pub particulas: u32,
    /// Restrições.
    pub restricoes: u32,
    /// Corpos articulados.
    pub corpos: u32,
    /// Hash do estado do mundo.
    pub hash: u64,
    /// Tempo do mundo nas eras, anos.
    pub anos_mundo: f64,
    /// Hora do dia, 0..24.
    pub hora_do_dia: f32,
    /// Dia do ano, 0..365.
    pub dia_do_ano: f32,
    /// Passo atual da simulação, ms (ver `engine::ritmo`).
    pub dt_ms: f32,
}

/// Métricas da simulação.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimMetrics {
    /// Massa total das partículas móveis, kg.
    pub massa_total: f64,
    /// Energia cinética, J.
    pub energia_cinetica: f64,
    /// Energia potencial gravitacional, J.
    pub energia_potencial: f64,
    /// Energia térmica, J.
    pub energia_termica: f64,
    /// Duração do último passo, ms.
    pub passo_ms: f64,
    /// Duração média dos passos (média móvel), ms.
    pub passo_ms_medio: f64,
    /// Partículas vivas.
    pub particulas: u32,
    /// Regiões ativas (níveis de detalhe).
    pub regioes_ativas: u32,
    /// Regiões reduzidas.
    pub regioes_reduzidas: u32,
    /// Regiões agregadas.
    pub regioes_agregadas: u32,
    /// Passos que caberiam no tempo em que a simulação ficou parada (ver `EngineHandle::paradas`) e não
    /// foram recuperados: o jogo continua de onde estava, sem correr atrás. Nenhum passo do jogo se perde.
    pub passos_descartados: u64,
    /// Passo atual da simulação, ms.
    pub dt_ms: f32,
    /// O passo atual está fora das predefinições (passo livre, abaixo de 10 ms).
    pub passo_livre: bool,
    /// Ritmo adaptativo (o governador escolhe o passo).
    pub adaptativo: bool,
    /// Subpassos do solver no passo atual.
    pub subpassos: u32,
    /// Custo de parede dos passos na janela do governador: mediana, ms.
    pub custo_p50_ms: f64,
    /// Custo de parede dos passos na janela do governador: p99, ms.
    pub custo_p99_ms: f64,
    /// Passos por segundo de parede (último segundo).
    pub passos_por_s: f64,
    /// Latência média das entradas da fila (chegada → fim do passo que as aplicou), ms.
    pub latencia_entrada_ms: f64,
    /// Latência máxima das entradas da fila na janela, ms.
    pub latencia_entrada_max_ms: f64,
    /// Tempo dos scripts no último passo, ms (o passo espera por eles).
    pub scripts_ms: f64,
    /// Tempo médio dos scripts por passo (média móvel), ms.
    pub scripts_ms_medio: f64,
    /// Maior tempo dos scripts nos últimos 120 passos, ms.
    pub scripts_ms_maximo: f64,
}

/// Lote de partículas.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParticleBatch {
    /// Ids (índices no `Sim`).
    pub ids: Vec<u32>,
    /// x, y, z intercalados.
    pub posicoes: Vec<f32>,
    /// Nomes dos materiais.
    pub materiais: Vec<String>,
    /// Temperaturas, °C.
    pub temperaturas: Vec<f32>,
    /// Umidades, 0..1.
    pub umidades: Vec<f32>,
}

/// Entidade vista pela API.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityView {
    /// Id.
    pub id: String,
    /// Nome para exibir.
    pub nome: String,
    /// Tipo no contrato (`body`, `asset`, `generator`, `sdf`, `prefab`, `camera`, `spawn`,
    /// `source`, `npc`, `player`, `marker`, `light`, `paint`, `region`).
    pub tipo: String,
    /// Tipo no `world` (`corpo`, `asset`, `gerador`...).
    pub tipo_mundo: String,
    /// Transformação: posição atual (centro das partículas, quando há), rotação e escala de
    /// origem.
    pub transform: Transform,
    /// Viva.
    pub vivo: bool,
    /// Vida (propriedade `vida`, ou 100/0 pelo estado).
    pub vida: f64,
    /// Etiquetas.
    pub tags: Vec<String>,
    /// Propriedades de jogo (as do mundo vivo e as do marcador na cena), mais `origem` (posição
    /// de origem).
    pub props: ValueMap,
    /// Instância ou região dona.
    pub grupo: Option<String>,
    /// Está na cena autoral (de topo).
    pub autoral: bool,
}

/// Resultado de aplicar operações de cena.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyResult {
    /// Ids criados/alterados, na ordem das operações.
    pub ids: Vec<String>,
    /// Tamanho do histórico depois de aplicar.
    pub tamanho_historico: u64,
    /// Operações que só valeram no mundo vivo (sem desfazer): entidades criadas em jogo.
    pub so_no_mundo_vivo: u32,
}

/// Câmera vista pela API.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraView {
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// JSON de `world::CameraMode`.
    pub modo_json: String,
    /// Campo de visão vertical, graus.
    pub fov_deg: f32,
    /// É a ativa.
    pub ativa: bool,
}

/// Snapshot gravado.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotInfo {
    /// Nome.
    pub nome: String,
    /// Caminho do arquivo.
    pub caminho: PathBuf,
    /// Passo.
    pub passo: u64,
    /// Tempo do mundo, anos.
    pub anos_mundo: f64,
    /// Tamanho, bytes.
    pub tamanho: u64,
    /// Versão do formato.
    pub versao_formato: u32,
}

/// Replay gravado ou reproduzido.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayInfo {
    /// Caminho do arquivo.
    pub caminho: PathBuf,
    /// Semente da cena.
    pub seed: u64,
    /// Passos.
    pub passos: u64,
    /// Hash final do mundo.
    pub hash_final: u64,
}

/// Resultado de uma reprodução.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayOutcome {
    /// Replay (com o hash final obtido).
    pub info: ReplayInfo,
    /// Relatório (hashes conferidos, divergência).
    pub relatorio: ReplayReport,
}

/// Resultado do avanço de eras.
#[derive(Clone, Debug, PartialEq)]
pub struct FastForwardResult {
    /// Estado depois.
    pub estado: SimState,
    /// Tempo de parede gasto, s.
    pub segundos_parede: f64,
    /// Snapshot gravado ao fim, se pedido.
    pub snapshot: Option<PathBuf>,
    /// Relatório da era.
    pub relatorio: EraReport,
}
