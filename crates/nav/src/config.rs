//! Configuração do campo de navegação (tamanho de célula, limiares e custos globais).

use serde::{Deserialize, Serialize};
use sim_core::BodyId;
use std::collections::BTreeSet;

/// Configuração de construção e de custo do [`crate::NavWorld`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavConfig {
    /// Lado desejado da célula, m. O valor efetivo divide o lado da região num número inteiro de
    /// células ([`crate::NavWorld::celula`]).
    pub celula: f32,
    /// Vãos verticais menores que isso entre dois sólidos são fundidos ao sólido (ninguém cabe),
    /// m.
    pub vao_minimo: f32,
    /// Sólidos soltos mais leves que isso (caixas, galhos) não viram obstáculo, kg. Partículas
    /// fixas, cinemáticas e granulares (terra, areia, neve) sempre contam.
    pub massa_minima_obstaculo: f32,
    /// Profundidade de líquido abaixo da qual a célula é tratada como seca (poças), m.
    pub agua_minima: f32,
    /// Altura acima do piso examinada para calor, fogo e gás quente, m.
    pub altura_calor: f32,
    /// Raio da vizinhança perigosa em volta de células em chamas ou quentes, m.
    pub raio_calor: f32,
    /// Gás acima desta temperatura conta como gás quente (fumaça de incêndio, vapor), °C.
    pub limiar_gas_quente: f32,
    /// Fator extra do custo na inclinação máxima (cresce com o quadrado da inclinação).
    pub custo_inclinacao: f32,
    /// Somado ao multiplicador de custo em células em chamas ou acima da tolerância do agente.
    pub custo_fogo: f32,
    /// Somado ao multiplicador de custo perto do fogo (dentro de `raio_calor`).
    pub custo_vizinhanca_fogo: f32,
    /// Somado ao multiplicador de custo em células com gás quente.
    pub custo_gas_quente: f32,
    /// Multiplicador do custo ao nadar.
    pub custo_nado: f32,
    /// Multiplicador do custo de um pulo (modo 2D).
    pub custo_pulo: f32,
    /// Custo fixo somado a cada pulo (modo 2D), em metros equivalentes.
    pub custo_pulo_fixo: f32,
    /// Máximo de camadas (pisos) por coluna; as mais baixas ficam.
    pub max_camadas: usize,
    /// Profundidade do plano do modo 2D (`SimConfig::plane_z`).
    pub plane_z: f32,
    /// Corpos que não viram obstáculo (personagens, o próprio agente).
    pub ignorar_corpos: BTreeSet<BodyId>,
    /// Corpos em que se anda por mais leve que seja cada partícula: uma ponte de tábuas.
    pub corpos_de_apoio: BTreeSet<BodyId>,
    /// Limite de nós expandidos por busca.
    pub max_nos: u32,
    /// Raio de procura da célula passável mais próxima quando a partida ou o destino caem numa
    /// célula bloqueada, m.
    pub raio_encaixe: f32,
    /// Suaviza o caminho por linha de visada (3D) e funde trechos colineares (2D).
    pub suavizar: bool,
}

impl Default for NavConfig {
    fn default() -> Self {
        Self {
            celula: 0.5,
            vao_minimo: 0.45,
            massa_minima_obstaculo: 25.0,
            agua_minima: 0.05,
            altura_calor: 2.0,
            raio_calor: 1.5,
            limiar_gas_quente: 70.0,
            custo_inclinacao: 1.5,
            custo_fogo: 60.0,
            custo_vizinhanca_fogo: 8.0,
            custo_gas_quente: 25.0,
            custo_nado: 3.0,
            custo_pulo: 1.5,
            custo_pulo_fixo: 1.0,
            max_camadas: 16,
            plane_z: 0.0,
            ignorar_corpos: BTreeSet::new(),
            corpos_de_apoio: BTreeSet::new(),
            max_nos: 4_000_000,
            raio_encaixe: 2.0,
            suavizar: true,
        }
    }
}

/// Limite de trabalho de uma atualização incremental ([`crate::NavWorld::update_from_sim`]).
///
/// `colunas_max` é determinístico (o mesmo estado dá o mesmo resultado em qualquer máquina);
/// `tempo_max` depende do relógio e deve ficar fora de lógica que precisa ser reproduzível.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Orcamento {
    /// Máximo de colunas reconstruídas na varredura automática (`None` = sem limite).
    pub colunas_max: Option<usize>,
    /// Tempo máximo da varredura automática (`None` = sem limite).
    pub tempo_max: Option<std::time::Duration>,
}

impl Orcamento {
    /// Sem limite: varre todas as regiões carregadas.
    pub fn ilimitado() -> Self {
        Self::default()
    }

    /// Limite determinístico por quantidade de colunas.
    pub fn colunas(n: usize) -> Self {
        Self {
            colunas_max: Some(n),
            tempo_max: None,
        }
    }

    /// Limite por tempo de relógio.
    pub fn tempo(d: std::time::Duration) -> Self {
        Self {
            colunas_max: None,
            tempo_max: Some(d),
        }
    }
}
