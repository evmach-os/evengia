//! Tipos públicos da física rígida, iguais em 2D e 3D (em 2D tudo fica no plano `plano_z` e só há
//! rotação em Z).

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Corpo do mundo rígido. O número nunca é reaproveitado, então serve de ordem determinística.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct CorpoId(pub u64);

/// Junta entre dois corpos.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct JuntaId(pub u64);

/// Quantidade de dimensões do mundo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dimensao {
    /// Plano XY.
    D2,
    /// Espaço.
    #[default]
    D3,
}

/// Movimento do corpo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Movimento {
    /// Não se move.
    #[default]
    Estatico,
    /// Movido por forças e contatos.
    Dinamico,
    /// Movido por alvo ([`crate::MundoRigido::mover_para`]); empurra os dinâmicos.
    Cinematico,
}

/// Camadas de colisão: dois corpos colidem se cada um está numa camada que o outro aceita.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Camadas {
    /// Camadas em que o corpo está (bits).
    pub membro: u32,
    /// Camadas com que ele colide (bits).
    pub aceita: u32,
}

impl Camadas {
    /// Objetos e cenário comuns.
    pub const COMUM: u32 = 1;
    /// Personagens.
    pub const PERSONAGEM: u32 = 1 << 1;
    /// Projéteis.
    pub const PROJETIL: u32 = 1 << 2;
    /// Sensores.
    pub const SENSOR: u32 = 1 << 3;
    /// Colisores refeitos do terreno e das partículas do `Sim`.
    pub const PARTICULAS: u32 = 1 << 4;
    /// Peças que caíram de um modelo: veículo passa por elas, e roda não sobe nelas.
    pub const DESTROCO: u32 = 1 << 5;
    /// Todas.
    pub const TODAS: u32 = u32::MAX;
}

impl Default for Camadas {
    fn default() -> Self {
        Self {
            membro: Self::COMUM,
            aceita: Self::TODAS,
        }
    }
}

/// Forma de colisor, com o centro na origem e os eixos do corpo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Forma {
    /// Caixa (meias medidas).
    Caixa(Vec3),
    /// Esfera (disco em 2D).
    Esfera(f32),
    /// Cápsula em Y.
    Capsula {
        /// Meia altura do trecho reto.
        meia_altura: f32,
        /// Raio.
        raio: f32,
    },
    /// Cilindro em Y (retângulo em 2D).
    Cilindro {
        /// Meia altura.
        meia_altura: f32,
        /// Raio.
        raio: f32,
    },
    /// Cone em Y com a ponta para cima (triângulo em 2D).
    Cone {
        /// Meia altura.
        meia_altura: f32,
        /// Raio da base.
        raio: f32,
    },
    /// Casco convexo dos pontos.
    Casco(Vec<Vec3>),
    /// Vários cascos convexos que aproximam a malha. Em 2D, os da silhueta, com os vãos dela.
    Decomposta {
        /// Vértices.
        pontos: Vec<Vec3>,
        /// Triângulos.
        triangulos: Vec<[u32; 3]>,
    },
    /// Triângulos (sem volume: só para corpos estáticos e cinemáticos). Em 2D, a silhueta.
    Malha {
        /// Vértices.
        pontos: Vec<Vec3>,
        /// Triângulos.
        triangulos: Vec<[u32; 3]>,
    },
    /// Mapa de alturas no plano XZ, a partir do canto mínimo (origem do corpo). Em 2D, `nz` = 1.
    Alturas {
        /// Lado da célula, m.
        celula: f32,
        /// Amostras em X.
        nx: u32,
        /// Amostras em Z.
        nz: u32,
        /// `nx * nz` alturas, X mais rápido.
        alturas: Vec<f32>,
    },
    /// Tudo que está abaixo do plano que passa pela origem do corpo.
    Semiespaco {
        /// Normal para fora.
        normal: Vec3,
    },
    /// Várias formas num corpo só: posição, rotação e forma (sem composta dentro de composta).
    Composta(Vec<(Vec3, Quat, Forma)>),
}

/// Descrição de um corpo novo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CorpoDesc {
    /// Movimento.
    pub movimento: Movimento,
    /// Forma.
    pub forma: Forma,
    /// Centro da forma no espaço do corpo.
    pub centro: Vec3,
    /// Posição.
    pub posicao: Vec3,
    /// Rotação.
    pub rotacao: Quat,
    /// Velocidade inicial, m/s.
    pub velocidade: Vec3,
    /// Velocidade angular inicial, rad/s.
    pub angular: Vec3,
    /// Massa, kg. `None` = volume × `densidade`.
    pub massa: Option<f32>,
    /// Densidade, kg/m³ (em 2D, com 1 m de espessura).
    pub densidade: f32,
    /// Atrito.
    pub atrito: f32,
    /// Restituição, 0..1.
    pub quique: f32,
    /// Amortecimento linear, 1/s.
    pub amortecimento: f32,
    /// Amortecimento angular, 1/s.
    pub amortecimento_angular: f32,
    /// Multiplica a gravidade.
    pub gravidade: f32,
    /// Trava a rotação.
    pub sem_rotacao: bool,
    /// Só detecta.
    pub sensor: bool,
    /// Projétil: quando anda mais que a antecipação num passo, é varrido contra tudo, e não só contra o fixo.
    pub continua: bool,
    /// Quanto do caminho à frente o contato antecipa num passo, m, até a menor medida do corpo: numa batida, ele
    /// freia ao encostar em vez de entrar no outro e ser expulso. Além disso, a detecção contínua assume.
    pub previsao: f32,
    /// Camadas.
    pub camadas: Camadas,
    /// Gera eventos de contato e de sensor.
    pub eventos: bool,
}

impl Default for CorpoDesc {
    fn default() -> Self {
        Self {
            movimento: Movimento::Estatico,
            forma: Forma::Caixa(Vec3::splat(0.5)),
            centro: Vec3::ZERO,
            posicao: Vec3::ZERO,
            rotacao: Quat::IDENTITY,
            velocidade: Vec3::ZERO,
            angular: Vec3::ZERO,
            massa: None,
            densidade: 1000.0,
            atrito: 0.5,
            quique: 0.0,
            amortecimento: 0.0,
            amortecimento_angular: 0.0,
            gravidade: 1.0,
            sem_rotacao: false,
            sensor: false,
            continua: false,
            previsao: 0.0,
            camadas: Camadas::default(),
            eventos: true,
        }
    }
}

/// Estado de um corpo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EstadoCorpo {
    /// Posição da origem.
    pub posicao: Vec3,
    /// Rotação.
    pub rotacao: Quat,
    /// Velocidade do centro de massa, m/s.
    pub velocidade: Vec3,
    /// Velocidade angular, rad/s.
    pub angular: Vec3,
    /// Centro de massa no mundo.
    pub centro_de_massa: Vec3,
    /// Massa, kg (0 = não dinâmico).
    pub massa: f32,
    /// Dormindo.
    pub dormindo: bool,
}

/// O que uma consulta considera.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filtro {
    /// Só corpos destas camadas (bits).
    pub camadas: u32,
    /// Corpos ignorados.
    pub ignorar: Vec<CorpoId>,
    /// Também acerta sensores.
    pub sensores: bool,
}

impl Default for Filtro {
    fn default() -> Self {
        Self {
            camadas: Camadas::TODAS,
            ignorar: Vec::new(),
            sensores: false,
        }
    }
}

impl Filtro {
    /// Tudo, menos um corpo.
    pub fn sem(corpo: CorpoId) -> Self {
        Self {
            ignorar: vec![corpo],
            ..Self::default()
        }
    }

    /// Só as camadas dadas.
    pub fn com_camadas(mut self, camadas: u32) -> Self {
        self.camadas = camadas;
        self
    }
}

/// Acerto de raio ou de varredura.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Acerto {
    /// Corpo atingido.
    pub corpo: CorpoId,
    /// Distância percorrida, m.
    pub distancia: f32,
    /// Ponto de contato.
    pub ponto: Vec3,
    /// Normal da superfície atingida.
    pub normal: Vec3,
}

/// Dois corpos encostados no fim do passo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Contato {
    /// Corpo de número menor.
    pub a: CorpoId,
    /// Corpo de número maior.
    pub b: CorpoId,
    /// Ponto mais fundo.
    pub ponto: Vec3,
    /// Normal, de `a` para `b`.
    pub normal: Vec3,
    /// Velocidade com que `a` escorrega sobre `b`, sem a parte normal, m/s.
    pub deslize: Vec3,
    /// Impulso normal do último passo, N·s.
    pub impulso: f32,
}

/// Um choque forte do último passo ([`crate::MundoRigido::choques`]), com a área em que os corpos se tocaram.
///
/// Um passo dividido em partes, ou uma batida freada em dois passos pela antecipação, dá mais de um choque do
/// mesmo par: os impulsos somam.
#[derive(Clone, Debug, PartialEq)]
pub struct Choque {
    /// Corpo de número menor.
    pub a: CorpoId,
    /// Corpo de número maior.
    pub b: CorpoId,
    /// Normal, de `a` para `b`, do lado que recebeu mais.
    pub normal: Vec3,
    /// Onde encostaram, no mundo, e o impulso normal em cada ponto, N·s. Até quatro por face.
    pub pontos: Vec<(Vec3, f32)>,
    /// Soma dos impulsos normais, N·s.
    pub impulso: f32,
    /// Quanto o choque mudou a velocidade de um corpo em relação ao outro, m/s, sem contar o giro: a de
    /// aproximação, quando ele os para.
    pub velocidade: f32,
}

/// Evento do passo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum EventoRigido {
    /// Dois corpos encostaram.
    ContatoInicio {
        /// Corpo de número menor.
        a: CorpoId,
        /// Corpo de número maior.
        b: CorpoId,
        /// Ponto.
        ponto: Vec3,
        /// Normal, de `a` para `b`.
        normal: Vec3,
        /// Velocidade de aproximação, m/s.
        velocidade: f32,
        /// Impulso que a batida pede, N·s: massa reduzida dos dois × aproximação.
        impulso: f32,
    },
    /// Dois corpos se separaram (ou um deles saiu do mundo).
    ContatoFim {
        /// Corpo de número menor.
        a: CorpoId,
        /// Corpo de número maior.
        b: CorpoId,
    },
    /// Um corpo entrou num sensor.
    SensorEntrou {
        /// Sensor.
        sensor: CorpoId,
        /// Quem entrou.
        outro: CorpoId,
    },
    /// Um corpo saiu de um sensor.
    SensorSaiu {
        /// Sensor.
        sensor: CorpoId,
        /// Quem saiu.
        outro: CorpoId,
    },
}

impl EventoRigido {
    /// Chave de ordenação: tipo e corpos.
    pub(crate) fn chave(&self) -> (u8, CorpoId, CorpoId) {
        match *self {
            Self::ContatoInicio { a, b, .. } => (0, a, b),
            Self::ContatoFim { a, b } => (1, a, b),
            Self::SensorEntrou { sensor, outro } => (2, sensor, outro),
            Self::SensorSaiu { sensor, outro } => (3, sensor, outro),
        }
    }
}

/// Quanto o motor corrige do erro de velocidade, 1/s: firme o bastante para segurar o peso, até a força máxima.
pub(crate) const FIRMEZA_MOTOR: f32 = 1000.0;

/// Motor de junta.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotorJunta {
    /// Velocidade alvo, rad/s ou m/s.
    pub velocidade: f32,
    /// Força ou torque máximo.
    pub forca_max: f32,
}

/// Tipo de junta. Eixos no espaço do primeiro corpo.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TipoJunta {
    /// Solda os dois corpos na pose relativa em que estão.
    Fixa,
    /// Gira num eixo (em 2D, sempre Z).
    Dobradica {
        /// Eixo.
        eixo: Vec3,
        /// Ângulos mínimo e máximo, rad.
        limites: Option<(f32, f32)>,
        /// Motor.
        motor: Option<MotorJunta>,
    },
    /// Desliza num eixo.
    Trilho {
        /// Eixo.
        eixo: Vec3,
        /// Posições mínima e máxima, m.
        limites: Option<(f32, f32)>,
        /// Motor.
        motor: Option<MotorJunta>,
    },
    /// Distância máxima entre as âncoras.
    Corda {
        /// Comprimento, m.
        comprimento: f32,
    },
}

/// Junta nova.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct JuntaDesc {
    /// Primeiro corpo.
    pub a: CorpoId,
    /// Segundo corpo.
    pub b: CorpoId,
    /// Âncora no espaço do primeiro.
    pub ancora_a: Vec3,
    /// Âncora no espaço do segundo.
    pub ancora_b: Vec3,
    /// Tipo.
    pub tipo: TipoJunta,
    /// Os dois corpos continuam colidindo entre si.
    pub colidem: bool,
}

/// Como uma força de fora muda com o corpo: o empuxo cai quando ele sobe, o arrasto cresce com a velocidade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reacao {
    /// Quanto a força vertical cai por metro que o corpo sobe, N/m.
    pub rigidez: f32,
    /// O mesmo para o giro, N·m/rad. Negativa num eixo = o corpo tomba sozinho nele.
    pub rigidez_giro: glam::Mat3,
    /// Quanto a força cai por m/s, N·s/m.
    pub amortecimento: glam::Mat3,
    /// Quanto o torque cai por rad/s, N·m·s.
    pub amortecimento_giro: glam::Mat3,
}

impl Default for Reacao {
    /// Força constante. (O padrão de `Mat3` é a identidade, não zero.)
    fn default() -> Self {
        Self {
            rigidez: 0.0,
            rigidez_giro: glam::Mat3::ZERO,
            amortecimento: glam::Mat3::ZERO,
            amortecimento_giro: glam::Mat3::ZERO,
        }
    }
}

/// Como o personagem se move num passo ([`crate::MundoRigido::deslizar`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Deslize {
    /// Maior rampa que sobe, rad.
    pub rampa_max: f32,
    /// Maior degrau, m.
    pub degrau: f32,
    /// Distância em que gruda no chão ao descer, m (0 = solto).
    pub colar: f32,
    /// Folga entre a forma e as superfícies, m.
    pub folga: f32,
    /// Massa usada nos empurrões, kg (0 = não empurra).
    pub massa: f32,
    /// Corpo em que pisa, que não atrapalha o arrasto.
    pub apoio: Option<CorpoId>,
    /// Quanto o corpo em que pisa o leva neste passo ([`crate::MundoRigido::arrasto`]).
    pub arrasto: Vec3,
}

/// Resultado de um deslize.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResultadoDeslize {
    /// Quanto se moveu.
    pub deslocamento: Vec3,
    /// Terminou no chão.
    pub no_chao: bool,
    /// Escorrega por uma rampa íngreme demais.
    pub escorregando: bool,
    /// Corpo em que pisa.
    pub apoio: Option<CorpoId>,
    /// Normal do chão (para cima se não há).
    pub normal: Vec3,
    /// Superfícies tocadas no caminho.
    pub toques: Vec<Acerto>,
}

/// Erro da física rígida.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ErroRigido {
    /// O corpo não existe.
    #[error("o corpo rígido {0:?} não existe")]
    CorpoInexistente(CorpoId),
    /// A forma não pôde ser montada.
    #[error("forma inválida: {0}")]
    FormaInvalida(String),
    /// Valor não finito.
    #[error("valor não finito em {0}")]
    NaoFinito(&'static str),
}

/// Resultado do crate.
pub type Resultado<T> = Result<T, ErroRigido>;
