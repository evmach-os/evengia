//! Estado das regras de jogabilidade ([`EstadoJog`]), que vai no snapshot e no hash. Os instantes
//! são o tempo de simulação, que não volta com o checkpoint.

use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Golpe corpo a corpo em andamento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Golpe {
    pub arma: String,
    pub inicio: f64,
    pub direcao: Vec3,
    pub atingidos: BTreeSet<String>,
}

/// Recarga em andamento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Recarga {
    pub arma: String,
    pub inicio: f64,
    pub fim: f64,
}

/// O que feriu por último.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct GolpeSofrido {
    pub arma: String,
    pub tipo: String,
    pub ponto: Vec3,
    /// Direção e velocidade que ele dá ao corpo, m/s.
    pub velocidade: Vec3,
    pub critico: bool,
}

/// Estado de quem luta.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoLuta {
    /// Arma empunhada (`None` = a primeira disponível).
    pub arma: Option<String>,
    /// Armas ganhas durante o jogo.
    pub ganhas: Vec<String>,
    /// Tiros no pente por arma.
    pub pentes: BTreeMap<String, u32>,
    pub pronto_em: f64,
    pub recarga: Option<Recarga>,
    pub golpe: Option<Golpe>,
    pub invulneravel_ate: f64,
    pub ultimo_dano: Option<f64>,
    pub ultimo_autor: String,
    /// Aperto do botão que ainda não virou ataque.
    pub pedido: Option<PedidoAtaque>,
    pub sumir_em: Option<f64>,
    /// Quando morreu, se o corpo ficou no chão.
    pub morto_em: Option<f64>,
    /// O corpo já caiu e deixou de barrar quem passa.
    pub deitado: bool,
    /// Último golpe sofrido, para a queda ir na direção dele.
    pub golpe_sofrido: Option<GolpeSofrido>,
    /// Começou a defender (a ação está segurada).
    pub defende_desde: Option<f64>,
    pub esquiva_ate: f64,
    pub esquiva_dir: Vec3,
    pub esquiva_pronta: f64,
    pub cansou_em: Option<f64>,
}

/// Mira de um ataque pedido.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PedidoAtaque {
    pub alvo: String,
    pub origem: Option<Vec3>,
    pub direcao: Option<Vec3>,
}

/// Projétil no ar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ProjetilVivo {
    pub serial: u64,
    pub projetil: String,
    pub arma: String,
    pub dono: String,
    pub pos: Vec3,
    pub vel: Vec3,
    pub morre_em: f64,
    pub atingidos: BTreeSet<String>,
    pub entidade: Option<String>,
}

/// O que um inimigo está fazendo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ModoInimigo {
    #[default]
    Patrulha,
    Procurar,
    Perseguir,
    Atacar,
    Cobertura,
    Recuar,
    Voltar,
}

impl ModoInimigo {
    pub fn nome(self) -> &'static str {
        match self {
            ModoInimigo::Patrulha => "patrulha",
            ModoInimigo::Procurar => "procurar",
            ModoInimigo::Perseguir => "perseguir",
            ModoInimigo::Atacar => "atacar",
            ModoInimigo::Cobertura => "cobertura",
            ModoInimigo::Recuar => "recuar",
            ModoInimigo::Voltar => "voltar",
        }
    }
}

/// Estado de um inimigo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoInimigo {
    pub modo: ModoInimigo,
    pub desde: f64,
    pub posto: Vec3,
    pub ponto: usize,
    pub espera_ate: f64,
    pub alvo: String,
    /// Última posição conhecida do alvo.
    pub visto: Vec3,
    pub visto_em: f64,
    pub vendo_desde: Option<f64>,
    pub vendo: bool,
    pub percebe_em: f64,
    pub ataca_em: f64,
    pub recuou: bool,
    pub fases: usize,
    pub destino: Option<Vec3>,
    pub ordem_em: f64,
    pub avisou: bool,
}

/// Fabricação em andamento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Fabricando {
    pub receita: String,
    pub fim: f64,
}

/// Situação de um corredor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoCorredor {
    /// Pontos já passados desde a largada.
    pub passados: u32,
    pub inicio_volta: f64,
    pub melhor: Option<f64>,
    pub chegada: Option<f64>,
    pub parado_desde: Option<f64>,
    /// Piloto automático: habilidade, 0..1.
    pub piloto: Option<f32>,
}

/// Situação de uma corrida.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoCorrida {
    pub largada: f64,
    pub largou: bool,
    pub aviso: u32,
    pub estourou: bool,
    pub corredores: BTreeMap<String, EstadoCorredor>,
}

/// Situação de um sensor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoSensor {
    pub ativo: bool,
    pub desde: Option<f64>,
    pub valor: f32,
}

/// Entidade deslizando até um ponto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Deslize {
    pub de: Vec3,
    pub ate: Vec3,
    pub inicio: f64,
    pub segundos: f32,
}

/// Tudo o que as regras de jogabilidade guardam.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoJog {
    pub lutas: BTreeMap<String, EstadoLuta>,
    pub projeteis: Vec<ProjetilVivo>,
    pub serial: u64,
    pub olhares: BTreeMap<String, Vec3>,
    pub empurroes: BTreeMap<String, Vec3>,
    pub inimigos: BTreeMap<String, EstadoInimigo>,
    pub fabricando: BTreeMap<String, Fabricando>,
    /// Estoque que sobra por `loja|item`.
    pub estoques: BTreeMap<String, u32>,
    pub necessidades_zeradas: BTreeSet<String>,
    pub corridas: BTreeMap<String, EstadoCorrida>,
    pub sensores: BTreeMap<String, EstadoSensor>,
    pub deslizes: BTreeMap<String, Deslize>,
    pub de_dia: Option<bool>,
    pub passos: BTreeMap<String, (Vec3, f32)>,
    /// Último acelerador que cada veículo recebeu de fora: a largada devolve o que a contagem segurou
    /// (o jogo só reenvia uma ação quando ela muda).
    pub pedais: BTreeMap<String, f32>,
    /// Estados por entidade: id → fim.
    pub estados: BTreeMap<String, BTreeMap<String, f64>>,
    /// Turbo por entidade: (aceleração, fim).
    pub turbos: BTreeMap<String, (f32, f64)>,
    /// Última interação de cada ator: passo, interação, alvo e se veio por comando. O mesmo aperto que
    /// chega por dois caminhos (a tela e a simulação) vale uma vez; dois apertos pelo mesmo caminho, dois.
    pub interagiu: BTreeMap<String, (u64, String, String, bool)>,
    /// Marcador fixo em que os corpos no chão ficam presos, sem colisão.
    pub cova: Option<String>,
    /// Coletáveis que voltam: entidade → quando.
    pub voltam: BTreeMap<String, f64>,
}
