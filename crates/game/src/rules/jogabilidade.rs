//! Regras de jogabilidade: combate (armas, projéteis, combatentes), inimigos, sons, itens de uso,
//! receitas, lojas, construções, necessidades, corrida e sensores de partículas. São só dados; o
//! comportamento fica em [`crate::runtime`].
//!
//! ```ron
//! armas: [
//!     (id: "espada", dano: 25.0, tipo_dano: "corte", empurrao: 3.0, cadencia_s: 0.6,
//!      modo: CorpoACorpo(alcance: 1.8, arco_graus: 100.0, preparo_s: 0.15, janela_s: 0.2)),
//!     (id: "pistola", dano: 20.0, modo: Raio(alcance: 60.0, dispersao_graus: 1.0),
//!      municao: Some((item: "bala", pente: 12, recarga_s: 1.4))),
//! ],
//! combatentes: [
//!     (id: "jogador", entidade: Some("@jogador"), vida: 100.0, armas: ["espada", "pistola"]),
//!     (id: "bandidos", tag: Some("bandido"), equipe: "bandidos", vida: 40.0, armas: ["pistola"]),
//! ],
//! inimigos: [
//!     (id: "bandidos", tag: Some("bandido"), patrulha: [(0.0, 0.0, 0.0), (6.0, 0.0, 0.0)]),
//! ],
//! ```

use super::effect::{eh_falso, eh_um, eh_verdadeiro, um, um_u32, verdadeiro};
use super::{Effect, Filtro, Modelo, Pilha, Volume};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn moeda() -> String {
    "moeda".into()
}

fn eh_zero(x: &f32) -> bool {
    *x == 0.0
}

// ---- som ------------------------------------------------------------------------------------

/// Canal de mixagem de um som de regra.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanalSom {
    /// Efeitos do mundo.
    #[default]
    Efeitos,
    /// Interface.
    Interface,
    /// Vozes.
    Vozes,
}

/// Som nomeado, citado por armas, efeitos (`TocarSom`) e passos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SomDef {
    /// Id.
    pub id: String,
    /// Arquivos (`audio/...` em WAV ou OGG); com vários, um é sorteado a cada toque.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub arquivos: Vec<String>,
    /// Som sintetizado pela engine quando não há arquivo (`tiro`, `espada`, `explosao`,
    /// `coleta`, `motor`... ver `audio::receitas`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sintese: String,
    /// Volume, 0..1.
    pub volume: f32,
    /// Variação sorteada do tom (0,1 = ±10%).
    pub variacao_tom: f32,
    /// Até onde os inimigos escutam, m (0 = não escutam).
    pub alcance: f32,
    /// Canal.
    pub canal: CanalSom,
    /// Repete até `PararSom`.
    #[serde(skip_serializing_if = "eh_falso")]
    pub repetir: bool,
}

impl Default for SomDef {
    fn default() -> Self {
        Self {
            id: String::new(),
            arquivos: Vec::new(),
            sintese: String::new(),
            volume: 0.8,
            variacao_tom: 0.05,
            alcance: 0.0,
            canal: CanalSom::Efeitos,
            repetir: false,
        }
    }
}

// ---- armas ----------------------------------------------------------------------------------

/// Explosão: dano que cai com a distância e empurra.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExplosaoDef {
    /// Raio, m.
    pub raio: f32,
    /// Dano no centro.
    pub dano: f32,
    /// Tipo de dano.
    pub tipo_dano: String,
    /// Velocidade dada a quem está no centro, m/s.
    pub empurrao: f32,
    /// Calor somado às partículas no raio, °C.
    #[serde(skip_serializing_if = "eh_zero")]
    pub calor: f32,
    /// Som.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som: Option<String>,
}

impl Default for ExplosaoDef {
    fn default() -> Self {
        Self {
            raio: 3.0,
            dano: 50.0,
            tipo_dano: "explosao".into(),
            empurrao: 8.0,
            calor: 0.0,
            som: None,
        }
    }
}

/// Projétil que viaja no mundo (flecha, granada, bola de fogo).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjetilDef {
    /// Id.
    pub id: String,
    /// Aparência (sem ela, o projétil só existe na regra e no efeito visual).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modelo: Option<Modelo>,
    /// Velocidade de saída, m/s.
    pub velocidade: f32,
    /// Raio de contato, m.
    pub raio: f32,
    /// Tempo de vida, s.
    pub vida_s: f32,
    /// Fração da gravidade da cena (0 = reto).
    pub gravidade: f32,
    /// Quantos alvos atravessa antes de sumir.
    pub atravessa: u32,
    /// Quica em vez de sumir ao bater no cenário (fração da velocidade que sobra; 0 = some).
    pub quique: f32,
    /// Explode ao sumir (contato ou fim da vida).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explosao: Option<ExplosaoDef>,
    /// Efeitos ao acertar uma entidade (`@ator` = quem atirou, `@alvo` = atingido).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_acertar: Vec<Effect>,
}

impl Default for ProjetilDef {
    fn default() -> Self {
        Self {
            id: String::new(),
            modelo: None,
            velocidade: 25.0,
            raio: 0.08,
            vida_s: 4.0,
            gravidade: 1.0,
            atravessa: 0,
            quique: 0.0,
            explosao: None,
            ao_acertar: Vec::new(),
        }
    }
}

/// Como a arma acerta.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ModoArma {
    /// Golpe com janela de acerto: preparo → janela (acerta cada alvo uma vez) → recuperação.
    CorpoACorpo {
        /// Alcance a partir do corpo, m.
        alcance: f32,
        /// Arco à frente, graus.
        #[serde(default = "arco_padrao")]
        arco_graus: f32,
        /// Tempo antes de poder acertar, s.
        #[serde(default = "preparo_padrao")]
        preparo_s: f32,
        /// Duração da janela de acerto, s.
        #[serde(default = "janela_padrao")]
        janela_s: f32,
    },
    /// Acerto imediato por raio.
    Raio {
        /// Alcance, m.
        alcance: f32,
        /// Dispersão (meio cone), graus.
        #[serde(default)]
        dispersao_graus: f32,
        /// Raios por disparo (escopeta).
        #[serde(default = "um_u32")]
        chumbos: u32,
    },
    /// Lança um projétil.
    Projetil {
        /// Id em [`super::GameRules::projeteis`].
        projetil: String,
        /// Dispersão (meio cone), graus.
        #[serde(default)]
        dispersao_graus: f32,
        /// Projéteis por disparo.
        #[serde(default = "um_u32")]
        chumbos: u32,
    },
}

fn arco_padrao() -> f32 {
    90.0
}

fn preparo_padrao() -> f32 {
    0.12
}

fn janela_padrao() -> f32 {
    0.2
}

impl Default for ModoArma {
    fn default() -> Self {
        ModoArma::CorpoACorpo {
            alcance: 1.6,
            arco_graus: arco_padrao(),
            preparo_s: preparo_padrao(),
            janela_s: janela_padrao(),
        }
    }
}

/// Munição de uma arma.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MunicaoDef {
    /// Item gasto na recarga (vazio = reserva infinita).
    pub item: String,
    /// Tiros por pente.
    pub pente: u32,
    /// Tempo de recarga, s.
    pub recarga_s: f32,
    /// Recarrega sozinha ao atirar com o pente vazio.
    pub automatica: bool,
}

impl Default for MunicaoDef {
    fn default() -> Self {
        Self {
            item: String::new(),
            pente: 10,
            recarga_s: 1.5,
            automatica: true,
        }
    }
}

/// Arma.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ArmaDef {
    /// Id.
    pub id: String,
    /// Nome para exibir.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Item que precisa estar no inventário para usar (ausente = sempre).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// Como acerta.
    pub modo: ModoArma,
    /// Dano por acerto.
    pub dano: f32,
    /// Tipo de dano (`fisico`, `corte`, `fogo`...), cruzado com as resistências do alvo.
    pub tipo_dano: String,
    /// Velocidade dada ao alvo, m/s.
    pub empurrao: f32,
    /// Tempo mínimo entre ataques, s.
    pub cadencia_s: f32,
    /// O objeto no mundo: é ele que cai da mão de quem morre.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modelo: Option<Modelo>,
    /// Mãos e arma na câmera de primeira pessoa.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visao_em_primeira_pessoa: Option<VisaoArma>,
    /// Multiplicador do dano na cabeça (quinto de cima do corpo), em raio e projétil.
    #[serde(skip_serializing_if = "eh_um")]
    pub cabeca: f32,
    /// Fôlego gasto por ataque; sem ele, não ataca.
    #[serde(skip_serializing_if = "eh_zero")]
    pub folego: f32,
    /// Segurar o botão continua atacando.
    pub automatica: bool,
    /// Munição (ausente = não gasta).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub municao: Option<MunicaoDef>,
    /// Boca da arma no referencial da entidade (x = direita, y = cima, z = frente), m.
    pub boca: Vec3,
    /// Fração da dispersão ao mirar.
    pub mira: f32,
    /// Clipe ao atacar.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub clipe: String,
    /// Clipe ao recarregar.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub clipe_recarga: String,
    /// Som do ataque.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som: Option<String>,
    /// Som ao acertar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som_acerto: Option<String>,
    /// Som da recarga.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som_recarga: Option<String>,
    /// Som do gatilho sem munição.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som_vazia: Option<String>,
    /// Efeitos a cada ataque (`@ator` = quem atacou).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_atacar: Vec<Effect>,
    /// Efeitos por alvo atingido (`@alvo`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_acertar: Vec<Effect>,
}

impl Default for ArmaDef {
    fn default() -> Self {
        Self {
            id: String::new(),
            nome: String::new(),
            item: None,
            modo: ModoArma::default(),
            dano: 10.0,
            tipo_dano: tipo_fisico(),
            empurrao: 2.0,
            cadencia_s: 0.5,
            modelo: None,
            visao_em_primeira_pessoa: None,
            cabeca: 1.0,
            folego: 0.0,
            automatica: false,
            municao: None,
            boca: Vec3::new(0.2, 1.4, 0.4),
            mira: 0.4,
            clipe: String::new(),
            clipe_recarga: String::new(),
            som: None,
            som_acerto: None,
            som_recarga: None,
            som_vazia: None,
            ao_atacar: Vec::new(),
            ao_acertar: Vec::new(),
        }
    }
}

/// Fôlego: gasto por golpe, defesa, esquiva e corrida; volta sozinho. Fica na propriedade `folego`;
/// o do jogador sai também na variável `folego`, de 0 a 100, que a tela do jogo mostra.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FolegoDef {
    /// Máximo.
    pub maximo: f32,
    /// Quanto volta por segundo.
    pub volta: f32,
    /// Espera depois de gastar, s.
    pub espera_s: f32,
    /// Quanto a corrida gasta por segundo (0 = não gasta).
    pub correr: f32,
}

impl Default for FolegoDef {
    fn default() -> Self {
        Self {
            maximo: 100.0,
            volta: 25.0,
            espera_s: 0.8,
            correr: 0.0,
        }
    }
}

/// Defesa segurando a ação `defender`: corta o dano que vem de frente. Nos primeiros instantes, apara: o
/// golpe não fere e o atacante corpo a corpo fica aberto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DefesaDef {
    /// Fração do dano cortada, 0..1.
    pub corta: f32,
    /// Arco protegido, graus.
    pub arco_graus: f32,
    /// Janela em que a defesa apara, s (0 = não apara).
    pub aparar_s: f32,
    /// Quanto tempo o atacante aparado fica sem atacar, s.
    pub abre_s: f32,
    /// Fôlego gasto por golpe defendido.
    pub folego: f32,
    /// Som ao defender.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som: Option<String>,
    /// Som ao aparar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som_aparar: Option<String>,
}

impl Default for DefesaDef {
    fn default() -> Self {
        Self {
            corta: 0.7,
            arco_graus: 140.0,
            aparar_s: 0.18,
            abre_s: 1.2,
            folego: 15.0,
            som: None,
            som_aparar: None,
        }
    }
}

/// Esquiva pela ação `esquivar`: impulso na direção em que anda (ou para trás) com um instante
/// invulnerável.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EsquivaDef {
    /// Velocidade, m/s.
    pub velocidade: f32,
    /// Duração, s.
    pub duracao_s: f32,
    /// Tempo invulnerável, s.
    pub invulneravel_s: f32,
    /// Espera até a próxima, s.
    pub espera_s: f32,
    /// Fôlego gasto.
    pub folego: f32,
    /// Clipe.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub clipe: String,
    /// Som.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som: Option<String>,
}

impl Default for EsquivaDef {
    fn default() -> Self {
        Self {
            velocidade: 9.0,
            duracao_s: 0.28,
            invulneravel_s: 0.3,
            espera_s: 0.6,
            folego: 20.0,
            clipe: String::new(),
            som: None,
        }
    }
}

/// Estado passageiro: queimando, envenenado, lento, protegido. Enquanto dura, a propriedade
/// `estado_<id>` da entidade é verdadeira.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EstadoDef {
    /// Id.
    pub id: String,
    /// Nome para exibir.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Duração, s. Aplicar de novo recomeça a contagem.
    pub duracao_s: f32,
    /// Dano por segundo (negativo = cura).
    pub dano: f32,
    /// Tipo do dano, cruzado com as resistências.
    pub tipo_dano: String,
    /// Multiplicador da velocidade.
    #[serde(skip_serializing_if = "eh_um")]
    pub velocidade: f32,
    /// Multiplicador do dano que recebe.
    #[serde(skip_serializing_if = "eh_um")]
    pub recebe: f32,
    /// Efeitos ao começar (`@ator` = quem tem o estado).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_comecar: Vec<Effect>,
    /// Efeitos ao terminar.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_terminar: Vec<Effect>,
}

impl Default for EstadoDef {
    fn default() -> Self {
        Self {
            id: String::new(),
            nome: String::new(),
            duracao_s: 4.0,
            dano: 0.0,
            tipo_dano: tipo_fisico(),
            velocidade: 1.0,
            recebe: 1.0,
            ao_comecar: Vec::new(),
            ao_terminar: Vec::new(),
        }
    }
}

/// Troca de calor entre dois materiais que se tocam, dentro de um volume. A simulação conduz calor entre
/// partículas, mas uma camada de água fervendo sobre algo quente é fina demais para elas: aqui entra o
/// coeficiente da ebulição. A energia se conserva: o que um perde o outro ganha; fundir, ferver e endurecer
/// continuam por conta das regras de materiais.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrocaCalor {
    /// Id.
    pub id: String,
    /// Onde vale.
    pub volume: Volume,
    /// Materiais quentes, do preferido ao último (`["lava", "pedra"]`).
    pub quentes: Vec<String>,
    /// Material frio.
    pub frio: String,
    /// Coeficiente, W/(m²·K). Ebulição de verdade: 2 mil a 100 mil.
    pub coeficiente: f32,
    /// Folga máxima entre as partículas, m.
    pub alcance: f32,
}

impl Default for TrocaCalor {
    fn default() -> Self {
        Self {
            id: String::new(),
            volume: Volume::Esfera {
                centro: Vec3::ZERO,
                raio: 1.0,
            },
            quentes: Vec::new(),
            frio: "agua".into(),
            coeficiente: 20_000.0,
            alcance: 0.1,
        }
    }
}

/// Coisa que se pega ao encostar: moeda, munição, vida.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Coletavel {
    /// Id da regra.
    pub id: String,
    /// Etiqueta das entidades.
    pub tag: String,
    /// Distância, m.
    pub raio: f32,
    /// Quem pega (vazio = jogador).
    #[serde(skip_serializing_if = "Filtro::is_empty")]
    pub quem: Filtro,
    /// Só com a condição verdadeira (`health('@ator') < 100`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Itens que dá.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub da: Vec<Pilha>,
    /// Efeitos (`@ator` = quem pegou, `@alvo` = a coisa).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
    /// Som.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub som: Option<String>,
    /// Volta ao lugar depois de tanto tempo, s (0 = não volta).
    #[serde(skip_serializing_if = "eh_zero")]
    pub volta_s: f32,
}

impl Default for Coletavel {
    fn default() -> Self {
        Self {
            id: String::new(),
            tag: String::new(),
            raio: 1.0,
            quem: Filtro::default(),
            condicao: None,
            da: Vec::new(),
            efeitos: Vec::new(),
            som: None,
            volta_s: 0.0,
        }
    }
}

fn corpo_padrao(c: &CorpoDef) -> bool {
    *c == CorpoDef::default()
}

/// O que acontece com o corpo de quem morre.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum FicaCorpo {
    /// Fica no chão até a fase acabar (ou até o limite de corpos).
    #[default]
    Sempre,
    /// Fica tantos segundos.
    Segundos(f32),
    /// Some na hora.
    Some,
}

/// Corpo de quem morre. Morto, ele não barra ninguém nem conta para a navegação; saque, sensores e
/// interações continuam valendo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CorpoDef {
    /// Quanto fica.
    pub fica: FicaCorpo,
    /// Corpos no chão ao mesmo tempo; passou disso, os mais antigos somem quando o jogador não os vê.
    pub maximo: u32,
    /// A arma empunhada cai no chão (precisa de `modelo` na arma).
    pub solta_arma: bool,
}

impl Default for CorpoDef {
    fn default() -> Self {
        Self {
            fica: FicaCorpo::Sempre,
            maximo: 12,
            solta_arma: true,
        }
    }
}

/// Quanto sangue aparece.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModoSangue {
    /// Nenhum.
    Desligado,
    /// Marca no corpo e respingo pequeno.
    #[default]
    Reduzido,
    /// Também gotas, respingo na parede e poça.
    Normal,
}

/// Sangue do jogo: o máximo que o projeto permite. O jogador escolhe nas opções e começa em `Reduzido`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SangueDef {
    /// Quanto.
    pub modo: ModoSangue,
    /// Cor linear.
    pub cor: Vec3,
}

impl Default for SangueDef {
    fn default() -> Self {
        Self {
            // é o teto do projeto: quem não diz nada deixa a escolha ao jogador, que começa em `Reduzido`
            modo: ModoSangue::Normal,
            cor: Vec3::new(0.28, 0.015, 0.012),
        }
    }
}

/// Mãos e arma vistas em primeira pessoa. O modelo traz os braços; os clipes são os dele.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct VisaoArma {
    /// Modelo com braços e arma (`assets/maos_rifle.glb`).
    pub modelo: String,
    /// Lugar no referencial da câmera (x = direita, y = cima, z = frente), m.
    pub encaixe: Vec3,
    /// O mesmo, mirando.
    pub encaixe_mirando: Vec3,
    /// Papel → clipe do modelo. Papéis: `parado`, `andar`, `correr`, `atirar`, `recarregar`, `trocar`,
    /// `mirar`, `golpe`. O que faltar fica com o movimento calculado.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub clipes: BTreeMap<String, String>,
    /// Balanço ao andar e ao virar (1 = normal).
    pub balanco: f32,
    /// Recuo de cada tiro: para trás, m, e para cima, graus.
    pub recuo: (f32, f32),
    /// Nó do modelo de onde sai o clarão (vazio = sem clarão).
    pub no_clarao: String,
    /// Nó de onde sai a cápsula (vazio = não ejeta).
    pub no_capsula: String,
}

impl Default for VisaoArma {
    fn default() -> Self {
        Self {
            modelo: String::new(),
            encaixe: Vec3::new(0.18, -0.20, 0.35),
            encaixe_mirando: Vec3::new(0.0, -0.13, 0.28),
            clipes: BTreeMap::new(),
            balanco: 1.0,
            recuo: (0.04, 1.2),
            no_clarao: String::new(),
            no_capsula: String::new(),
        }
    }
}

/// Quem luta: vida, armas, equipe, resistências e o que acontece ao sofrer e ao morrer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Combatente {
    /// Id da regra.
    pub id: String,
    /// Entidade (aceita `@jogador`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entidade: Option<String>,
    /// Etiqueta (todas as entidades com ela).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Equipe: não se fere entre si. Vazia = o id da regra.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub equipe: String,
    /// Vida máxima (e inicial, se a entidade não trouxer `vida`).
    pub vida: f32,
    /// Vida recuperada por segundo depois de `regenera_apos_s` sem sofrer dano.
    #[serde(skip_serializing_if = "eh_zero")]
    pub regenera: f32,
    /// Espera para regenerar, s.
    pub regenera_apos_s: f32,
    /// Tempo invulnerável depois de sofrer dano, s.
    #[serde(skip_serializing_if = "eh_zero")]
    pub invulneravel_s: f32,
    /// Multiplicador por tipo de dano (0 = imune, 2 = frágil).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub resistencias: BTreeMap<String, f32>,
    /// Quanto do empurrão recebe (0 = não sai do lugar).
    #[serde(skip_serializing_if = "eh_um")]
    pub empurravel: f32,
    /// O que acontece com o corpo ao morrer.
    #[serde(skip_serializing_if = "corpo_padrao")]
    pub corpo: CorpoDef,
    /// Fôlego (ausente = não cansa).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folego: Option<FolegoDef>,
    /// Defesa (ausente = não defende).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defesa: Option<DefesaDef>,
    /// Esquiva (ausente = não esquiva).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub esquiva: Option<EsquivaDef>,
    /// Armas, na ordem de troca.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub armas: Vec<String>,
    /// Altura do corpo para mira e acerto, m.
    pub altura: f32,
    /// Raio do corpo para acerto, m.
    pub raio: f32,
    /// Efeitos ao sofrer dano (`@ator` = quem sofreu, `@alvo` = quem causou).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_sofrer: Vec<Effect>,
    /// Efeitos ao morrer (`@ator` = quem morreu, `@alvo` = quem matou).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_morrer: Vec<Effect>,
    /// Itens que vão para quem matou.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub saque: Vec<Pilha>,
    /// Sai do mundo tanto tempo depois de morrer, s (negativo = fica).
    pub sumir_apos_s: f32,
}

impl Default for Combatente {
    fn default() -> Self {
        Self {
            id: String::new(),
            entidade: None,
            tag: None,
            equipe: String::new(),
            vida: 100.0,
            regenera: 0.0,
            regenera_apos_s: 5.0,
            invulneravel_s: 0.0,
            resistencias: BTreeMap::new(),
            empurravel: 1.0,
            corpo: CorpoDef::default(),
            folego: None,
            defesa: None,
            esquiva: None,
            armas: Vec::new(),
            altura: 1.8,
            raio: 0.35,
            ao_sofrer: Vec::new(),
            ao_morrer: Vec::new(),
            saque: Vec::new(),
            sumir_apos_s: -1.0,
        }
    }
}

impl Combatente {
    /// Equipe efetiva.
    pub fn equipe(&self) -> &str {
        if self.equipe.is_empty() {
            &self.id
        } else {
            &self.equipe
        }
    }
}

// ---- inimigos -------------------------------------------------------------------------------

/// Fase de chefe: vale quando a vida cai abaixo da fração.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaseChefe {
    /// Fração da vida (0..1) que ativa.
    pub vida_abaixo: f32,
    /// Arma da fase.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arma: Option<String>,
    /// Multiplicador de velocidade.
    #[serde(default = "um", skip_serializing_if = "eh_um")]
    pub velocidade: f32,
    /// Multiplicador do intervalo entre ataques.
    #[serde(default = "um", skip_serializing_if = "eh_um")]
    pub intervalo: f32,
    /// Efeitos ao entrar (`@ator` = o chefe).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_entrar: Vec<Effect>,
}

/// Comportamento de inimigo sobre a navegação (`andar_ate`): patrulha, percebe por visão e
/// audição, persegue, ataca, recua, usa cobertura e avisa o grupo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InimigoDef {
    /// Id.
    pub id: String,
    /// Entidade.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entidade: Option<String>,
    /// Etiqueta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Pontos de patrulha (vazio = guarda o lugar de nascimento).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub patrulha: Vec<Vec3>,
    /// Espera em cada ponto, s.
    pub espera_s: f32,
    /// Alcance da visão, m.
    pub visao: f32,
    /// Abertura da visão, graus.
    pub campo_graus: f32,
    /// Multiplicador do alcance dos sons (0 = surdo).
    pub audicao: f32,
    /// Tempo vendo o alvo até reagir, s.
    pub reacao_s: f32,
    /// Tempo que procura depois de perder o alvo, s.
    pub memoria_s: f32,
    /// Multiplicador de velocidade na patrulha.
    pub velocidade_patrulha: f32,
    /// Multiplicador de velocidade na perseguição.
    pub velocidade: f32,
    /// Distância em que ataca, m (0 = a da arma).
    #[serde(skip_serializing_if = "eh_zero")]
    pub distancia_ataque: f32,
    /// Distância mínima que tenta manter (atiradores), m.
    #[serde(skip_serializing_if = "eh_zero")]
    pub distancia_minima: f32,
    /// Intervalo entre ataques, s (soma com a cadência da arma).
    pub intervalo_s: f32,
    /// Erro de mira, graus.
    pub erro_graus: f32,
    /// Presa: ao perceber alguém, corre para longe em vez de atacar, e volta ao posto quando se sente segura.
    #[serde(skip_serializing_if = "eh_falso")]
    pub foge: bool,
    /// Recua com a vida abaixo desta fração (0 = nunca).
    #[serde(skip_serializing_if = "eh_zero")]
    pub recuar_abaixo: f32,
    /// Procura cobertura entre ataques.
    #[serde(skip_serializing_if = "eh_falso")]
    pub cobertura: bool,
    /// Grupo: quem percebe avisa os outros no raio `aviso`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub grupo: String,
    /// Raio do aviso ao grupo, m.
    pub aviso: f32,
    /// Não persegue além desta distância do posto, m (0 = sem limite).
    #[serde(skip_serializing_if = "eh_zero")]
    pub limite: f32,
    /// Etiqueta de quem ele ataca.
    pub alvo: String,
    /// Fases de chefe, da maior fração para a menor.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fases: Vec<FaseChefe>,
    /// Efeitos ao perceber o alvo.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_perceber: Vec<Effect>,
}

impl Default for InimigoDef {
    fn default() -> Self {
        Self {
            id: String::new(),
            entidade: None,
            tag: None,
            patrulha: Vec::new(),
            espera_s: 1.5,
            visao: 14.0,
            campo_graus: 110.0,
            audicao: 1.0,
            reacao_s: 0.4,
            memoria_s: 5.0,
            velocidade_patrulha: 0.5,
            velocidade: 1.0,
            distancia_ataque: 0.0,
            distancia_minima: 0.0,
            intervalo_s: 0.6,
            erro_graus: 2.0,
            foge: false,
            recuar_abaixo: 0.0,
            cobertura: false,
            grupo: String::new(),
            aviso: 12.0,
            limite: 0.0,
            alvo: "jogador".into(),
            fases: Vec::new(),
            ao_perceber: Vec::new(),
        }
    }
}

// ---- sobrevivência --------------------------------------------------------------------------

/// Item que faz algo ao ser usado (`usar_item`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsoItem {
    /// Item.
    pub item: String,
    /// Condição.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Gasta uma unidade.
    #[serde(default = "verdadeiro", skip_serializing_if = "eh_verdadeiro")]
    pub gasta: bool,
    /// Efeitos (`@ator` = quem usou).
    pub efeitos: Vec<Effect>,
}

/// Receita de fabricação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receita {
    /// Id.
    pub id: String,
    /// Nome.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Itens gastos.
    pub gasta: Vec<Pilha>,
    /// Itens produzidos.
    pub produz: Vec<Pilha>,
    /// Precisa estar perto de uma entidade com esta etiqueta (`bancada`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estacao: Option<String>,
    /// Tempo de fabricação, s.
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub tempo_s: f32,
    /// Condição.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
}

/// Oferta de loja.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Oferta {
    /// Item.
    pub item: String,
    /// Preço de compra (o jogador paga).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compra: Option<u32>,
    /// Preço de venda (o jogador recebe).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venda: Option<u32>,
    /// Estoque (ausente = infinito).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estoque: Option<u32>,
}

/// Loja.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loja {
    /// Id.
    pub id: String,
    /// Nome.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Item usado como dinheiro.
    #[serde(default = "moeda")]
    pub moeda: String,
    /// Vendedor: a compra exige estar perto (ausente = em qualquer lugar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entidade: Option<String>,
    /// Ofertas.
    pub ofertas: Vec<Oferta>,
}

/// O que o jogador pode construir.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConstrucaoDef {
    /// Id.
    pub id: String,
    /// Nome.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// O que nasce.
    pub modelo: Modelo,
    /// Itens gastos.
    pub gasta: Vec<Pilha>,
    /// Distância máxima, m.
    #[serde(default = "quatro")]
    pub alcance: f32,
    /// Encaixe na grade, m (0 = livre).
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub grade: f32,
    /// Raio livre exigido em volta, m.
    #[serde(default = "um")]
    pub espaco: f32,
    /// Etiquetas da construção criada.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Efeitos ao construir (`@alvo` = a construção).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_construir: Vec<Effect>,
}

fn quatro() -> f32 {
    4.0
}

/// Necessidade que cai com o tempo (fome, sede, calor, fôlego). O valor fica na propriedade da
/// entidade com o nome do `id`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Necessidade {
    /// Id e nome da propriedade (`fome`).
    pub id: String,
    /// Nome para exibir.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Entidade.
    pub entidade: String,
    /// Máximo (e valor inicial).
    pub maximo: f32,
    /// Quanto cai por minuto.
    pub por_minuto: f32,
    /// Só cai com esta condição verdadeira.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Quanto cai a mais com a entidade encharcada: 1 = o dobro (calor do corpo, por exemplo).
    #[serde(skip_serializing_if = "eh_zero")]
    pub molhado_gasta: f32,
    /// Quanto sobe por segundo com a condição falsa.
    #[serde(skip_serializing_if = "eh_zero")]
    pub recupera: f32,
    /// Dano por segundo em zero.
    pub dano: f32,
    /// Efeitos ao chegar a zero.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_zerar: Vec<Effect>,
}

impl Default for Necessidade {
    fn default() -> Self {
        Self {
            id: String::new(),
            nome: String::new(),
            entidade: "@jogador".into(),
            maximo: 100.0,
            por_minuto: 10.0,
            condicao: None,
            molhado_gasta: 0.0,
            recupera: 0.0,
            dano: 2.0,
            ao_zerar: Vec::new(),
        }
    }
}

/// Ciclo de dia: efeitos ao amanhecer e ao anoitecer do relógio do mundo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CicloDia {
    /// Hora do amanhecer.
    pub amanhecer: f32,
    /// Hora do anoitecer.
    pub anoitecer: f32,
    /// Efeitos ao amanhecer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_amanhecer: Vec<Effect>,
    /// Efeitos ao anoitecer.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_anoitecer: Vec<Effect>,
}

impl Default for CicloDia {
    fn default() -> Self {
        Self {
            amanhecer: 6.0,
            anoitecer: 18.0,
            ao_amanhecer: Vec::new(),
            ao_anoitecer: Vec::new(),
        }
    }
}

impl CicloDia {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

// ---- corrida --------------------------------------------------------------------------------

/// Adversário de corrida guiado pela linha dos pontos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adversario {
    /// Entidade.
    pub entidade: String,
    /// Habilidade, 0..1 (velocidade nas retas e frenagem nas curvas).
    #[serde(default = "habilidade")]
    pub habilidade: f32,
    /// Deslocamento lateral da linha ideal, m.
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub desvio: f32,
}

fn habilidade() -> f32 {
    0.8
}

/// Corrida por pontos de volta em ordem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Corrida {
    /// Id.
    pub id: String,
    /// Pontos de volta em ordem; o primeiro é a largada e a chegada.
    pub pontos: Vec<Volume>,
    /// Voltas.
    pub voltas: u32,
    /// Quem corre além dos adversários (padrão: o jogador).
    pub corredores: Vec<String>,
    /// Adversários.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub adversarios: Vec<Adversario>,
    /// Contagem regressiva, s.
    pub contagem_s: f32,
    /// Tempo limite, s (0 = sem limite).
    #[serde(skip_serializing_if = "eh_zero")]
    pub limite_s: f32,
    /// Larga sozinha ao abrir (senão, efeito `Largar`).
    pub automatica: bool,
    /// Efeitos na largada.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_largar: Vec<Effect>,
    /// Efeitos a cada volta (`@ator` = quem completou).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_completar_volta: Vec<Effect>,
    /// Efeitos quando alguém termina (`@ator`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ao_chegar: Vec<Effect>,
}

impl Default for Corrida {
    fn default() -> Self {
        Self {
            id: String::new(),
            pontos: Vec::new(),
            voltas: 3,
            corredores: vec!["@jogador".into()],
            adversarios: Vec::new(),
            contagem_s: 3.0,
            limite_s: 0.0,
            automatica: true,
            ao_largar: Vec::new(),
            ao_completar_volta: Vec::new(),
            ao_chegar: Vec::new(),
        }
    }
}

// ---- partículas -----------------------------------------------------------------------------

/// O que um sensor mede.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Medida {
    /// Massa do material, kg.
    #[default]
    Massa,
    /// Partículas do material.
    Quantidade,
    /// Altura de coluna de líquido, m.
    Profundidade,
    /// Temperatura média, °C.
    Temperatura,
    /// Umidade média, 0..1.
    Umidade,
}

/// Peça de quebra-cabeça: fica ativa enquanto a medida das partículas está na faixa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensorParticulas {
    /// Id.
    pub id: String,
    /// Onde mede.
    pub volume: Volume,
    /// Material (vazio = qualquer).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
    /// O que mede.
    #[serde(default)]
    pub medida: Medida,
    /// Mínimo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimo: Option<f32>,
    /// Máximo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maximo: Option<f32>,
    /// Tempo seguido na faixa para ativar, s.
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub segurar_s: f32,
    /// Fica ativo para sempre depois da primeira vez.
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub trava: bool,
    /// Efeitos ao ativar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_ativar: Vec<Effect>,
    /// Efeitos ao desativar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_desativar: Vec<Effect>,
}

/// Efeitos de cada material sob o jogador: som do passo e dano por contato.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RegrasPasso {
    /// Quem deixa som de passo (vazio = jogador).
    #[serde(skip_serializing_if = "Filtro::is_empty")]
    pub quem: Filtro,
    /// Distância entre passos, m (0 = a que o personagem dá pela altura e pela velocidade).
    #[serde(skip_serializing_if = "eh_zero")]
    pub passada: f32,
    /// Som por material (`areia` → id de som); os outros usam a síntese do material.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sons: BTreeMap<String, String>,
}

impl RegrasPasso {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub(crate) fn vec_zero(v: &Vec3) -> bool {
    *v == Vec3::ZERO
}

pub(crate) fn tipo_fisico() -> String {
    "fisico".into()
}

pub(crate) fn eh_fisico(s: &String) -> bool {
    s == "fisico"
}
