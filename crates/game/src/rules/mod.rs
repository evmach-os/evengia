//! Seção de jogo da cena (`game: (...)` no `*.scene.ron` e no `*.prefab.ron`): regras declaradas
//! sem código. [`GameRules`] implementa [`world::SceneGame`]: é instanciada com prefixo de id e
//! transformação quando vem de um prefab ou região, combinada com as outras, alterada por
//! operações tipadas ([`GameOp`], JSON na `api`) com inversa, e validada.
//!
//! Exemplo (trecho de cena):
//!
//! ```ron
//! game: (
//!     jogador: Some("player"),
//!     variaveis: {"ouro": 0},
//!     gatilhos: [
//!         (
//!             id: "chegada",
//!             volume: Caixa(centro: (0.0, 1.0, -12.0), meia: (2.0, 2.0, 1.0)),
//!             ao_entrar: [ConcluirObjetivo(id: "sair")],
//!             uma_vez: true,
//!         ),
//!     ],
//!     objetivos: [
//!         (id: "chave", titulo: "Pegue a chave", concluir: Some("has(\"player\", \"chave\")")),
//!         (id: "sair", titulo: "Saia pela porta", depende_de: ["chave"]),
//!     ],
//!     vitoria: [(id: "fim", condicoes: ["objectives_done()"], saida: (tela: Some("resultado")))],
//!     derrota: [(id: "morte", condicoes: ["deaths() >= 3"])],
//! )
//! ```
//!
//! **Prefabs e regiões**: ids declarados (gatilhos, objetivos...) e referências a entidades e
//! a outros elementos de jogo ganham o prefixo da instância (`casa1/porta`); para citar algo de
//! fora do prefab comece com `/` (`"/player"`), e as referências de contexto (`@ator`, `@alvo`,
//! `@jogador`) ficam como estão. `${id}` em qualquer texto vira o id da instância (útil para
//! variáveis e eventos locais: `var("${id}/aberto")`). Etiquetas, itens, variáveis e tipos de
//! evento são globais. Volumes e pontos passam pela transformação da instância. Os outros
//! parâmetros do prefab também valem: `${param}` em qualquer texto (ids, condições, falas,
//! nomes) vira o valor; um valor que é só `${param}` (em `DefinirVar`, dados de evento,
//! variáveis iniciais) vira o valor tipado.

pub mod effect;
pub mod jogabilidade;
pub mod ops;
pub mod recursos;
pub(crate) mod refs;
mod validate;
pub mod volume;

pub use effect::{Effect, Modelo, Saida};
pub use jogabilidade::{
    Adversario, ArmaDef, CanalSom, CicloDia, Coletavel, Combatente, ConstrucaoDef, CorpoDef,
    Corrida, DefesaDef, EsquivaDef, EstadoDef, ExplosaoDef, FaseChefe, FicaCorpo, FolegoDef,
    InimigoDef, Loja, Medida, ModoArma, ModoSangue, MunicaoDef, Necessidade, Oferta, ProjetilDef,
    Receita, RegrasPasso, SangueDef, SensorParticulas, SomDef, TrocaCalor, UsoItem, VisaoArma,
};
pub use ops::{Elemento, GameOp, TipoElemento};
pub use refs::RefKind;
pub use volume::Volume;

use crate::input::ActionDef;
use effect::{eh_falso, eh_verdadeiro, um_u32, verdadeiro};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use sim_core::Transform;
use std::collections::{BTreeMap, BTreeSet};
use world::{CameraTransition, SceneGame, Value, ValueMap};

fn dois() -> f32 {
    2.0
}

fn quatro() -> f32 {
    4.0
}

fn tres() -> f32 {
    3.0
}

fn um_e_meio() -> f32 {
    1.5
}

fn cem() -> f32 {
    100.0
}

fn fator_corrida() -> f32 {
    1.8
}

fn andar() -> String {
    "andar".into()
}

fn correr() -> String {
    "correr".into()
}

fn exploracao() -> String {
    "exploracao".into()
}

fn eh_dois(x: &f32) -> bool {
    *x == 2.0
}

fn eh_zero(x: &f32) -> bool {
    *x == 0.0
}

// ---------------------------------------------------------------------------------------------
// Filtros
// ---------------------------------------------------------------------------------------------

/// Quem conta para um gatilho ou pode usar uma interação. Vazio = entidades com a etiqueta
/// `jogador`; `tags: ["*"]` = qualquer entidade.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filtro {
    /// Etiquetas aceitas (qualquer uma).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Entidades aceitas pelo id (aceita `@jogador`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entidades: Vec<String>,
}

impl Filtro {
    /// Sem restrições declaradas (vale a etiqueta `jogador`).
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.entidades.is_empty()
    }

    /// Filtro por uma etiqueta.
    pub fn tag(tag: &str) -> Self {
        Self {
            tags: vec![tag.to_string()],
            entidades: Vec::new(),
        }
    }

    /// Aceita a entidade (`id` já resolvido; `jogador` = id do jogador, para `@jogador`).
    pub fn aceita(&self, id: &str, tags: &[String], jogador: Option<&str>) -> bool {
        if self.is_empty() {
            return tags.iter().any(|t| t == "jogador");
        }
        if self.tags.iter().any(|t| t == "*" || tags.contains(t)) {
            return true;
        }
        self.entidades.iter().any(|e| {
            let e = e.strip_prefix('/').unwrap_or(e);
            if e == "@jogador" {
                jogador == Some(id)
            } else {
                e == id
            }
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Gatilhos, spawns, checkpoints
// ---------------------------------------------------------------------------------------------

/// Reação a permanecer dentro de um gatilho.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permanencia {
    /// Tempo contínuo dentro, s.
    pub segundos: f32,
    /// Dispara de novo a cada `segundos` enquanto ficar dentro.
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub repetir: bool,
    /// Efeitos (o `@ator` é quem ficou).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
}

/// Volume de gatilho: dispara ao entrar, sair, permanecer N segundos ou quando uma condição fica
/// verdadeira com alguém dentro. Emite `trigger.enter`, `trigger.exit`, `trigger.stay` e
/// `trigger.condition` (origem = id do gatilho, alvo = entidade).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gatilho {
    /// Id (também é nome de região para as condições).
    pub id: String,
    /// Nome para exibir.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Volume.
    pub volume: Volume,
    /// Entidade que o volume acompanha (o volume fica relativo à posição dela).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seguir: Option<String>,
    /// Quem conta (vazio = etiqueta `jogador`).
    #[serde(default, skip_serializing_if = "Filtro::is_empty")]
    pub filtro: Filtro,
    /// Guarda: os efeitos só rodam com esta condição verdadeira (os eventos saem sempre).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub se: Option<String>,
    /// Ao entrar (`@ator` = quem entrou).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_entrar: Vec<Effect>,
    /// Ao sair.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_sair: Vec<Effect>,
    /// Ao permanecer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ao_permanecer: Option<Permanencia>,
    /// Condição avaliada para cada ocupante (`"temperature_in(\"forja\") > 300"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Quando a condição fica verdadeira (por ocupante).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_condicao: Vec<Effect>,
    /// Avalia a condição mesmo sem ninguém dentro (uma vez por passo, sem `@ator`).
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub condicao_sem_ocupante: bool,
    /// Depois do primeiro disparo o gatilho se desliga.
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub uma_vez: bool,
    /// Começa ligado.
    #[serde(default = "verdadeiro", skip_serializing_if = "eh_verdadeiro")]
    pub ativo: bool,
}

impl Gatilho {
    /// Gatilho que só emite eventos (sem efeitos).
    pub fn new(id: &str, volume: Volume) -> Self {
        Self {
            id: id.to_string(),
            nome: String::new(),
            volume,
            seguir: None,
            filtro: Filtro::default(),
            se: None,
            ao_entrar: Vec::new(),
            ao_sair: Vec::new(),
            ao_permanecer: None,
            condicao: None,
            ao_condicao: Vec::new(),
            condicao_sem_ocupante: false,
            uma_vez: false,
            ativo: true,
        }
    }
}

/// Tipo do que nasce num spawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoSpawn {
    /// Jogador: nasce se não houver jogador; o ponto é o de renascimento sem checkpoint.
    Jogador,
    /// Personagem não jogador.
    Npc,
    /// Objeto.
    #[default]
    Objeto,
}

/// Ondas de um spawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ondas {
    /// Quantidade de ondas.
    pub quantidade: u32,
    /// Intervalo entre ondas, s.
    pub intervalo_s: f32,
    /// A próxima onda só vem quando todos os da anterior morreram ou sumiram.
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub esperar_limpar: bool,
}

/// Ponto de nascimento de jogador, NPC ou objeto. Ids criados: `<spawn>_<n>` (o jogador usa o
/// id de [`GameRules::jogador`], se houver).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spawn {
    /// Id.
    pub id: String,
    /// Tipo.
    #[serde(default)]
    pub tipo: TipoSpawn,
    /// Modelo (prefab ou entidade existente).
    pub modelo: Modelo,
    /// Ponto, m.
    pub ponto: Vec3,
    /// Guinada, graus.
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub guinada_graus: f32,
    /// Raio de espalhamento (sorteio determinístico), m.
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub espalhar: f32,
    /// Quantos por leva.
    #[serde(default = "um_u32")]
    pub quantidade: u32,
    /// Ondas (ausente = uma leva).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ondas: Option<Ondas>,
    /// Condição para começar (ausente = ao abrir a fase).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Atraso depois de liberado, s.
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub atraso_s: f32,
    /// Etiquetas extras nas entidades criadas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Máximo de vivos deste spawn ao mesmo tempo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_vivos: Option<u32>,
    /// Efeitos para cada criado (`@ator` = o criado).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_spawnar: Vec<Effect>,
}

/// Checkpoint: quando o jogador entra no volume, o mundo inteiro é gravado num snapshot nomeado
/// (em memória); a morte do jogador volta a ele.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    /// Id.
    pub id: String,
    /// Nome para exibir.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Volume que ativa.
    pub volume: Volume,
    /// Condição extra.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Ativa só uma vez.
    #[serde(default = "verdadeiro", skip_serializing_if = "eh_verdadeiro")]
    pub uma_vez: bool,
    /// Efeitos ao gravar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
}

/// Regras de renascimento do jogador.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RegrasRespawn {
    /// Renasce ao morrer (sem isto, a morte só conta para as condições).
    pub ativo: bool,
    /// Espera depois da morte, s.
    pub atraso_s: f32,
    /// Vida ao renascer sem checkpoint.
    pub vida: f32,
    /// Respiro depois da volta, s: os inimigos não percebem nem ferem o jogador até o fim dele ou até o
    /// jogador atacar. 0 = sem respiro.
    #[serde(skip_serializing_if = "sem_respiro")]
    pub respiro_s: f32,
}

fn sem_respiro(x: &f32) -> bool {
    *x == 0.0
}

impl Default for RegrasRespawn {
    fn default() -> Self {
        Self {
            ativo: true,
            atraso_s: um_e_meio(),
            vida: cem(),
            respiro_s: 0.0,
        }
    }
}

impl RegrasRespawn {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

// ---------------------------------------------------------------------------------------------
// Objetivos e fim de fase
// ---------------------------------------------------------------------------------------------

/// Objetivo (nó do grafo de objetivos): `locked` até as dependências concluírem, depois
/// `active`, e então `done` ou `failed`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Objetivo {
    /// Id.
    pub id: String,
    /// Título (interface de missão).
    pub titulo: String,
    /// Descrição.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub descricao: String,
    /// Objetivos que precisam estar concluídos antes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depende_de: Vec<String>,
    /// Opcional (não conta para `objectives_done()`).
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub opcional: bool,
    /// Escondido da interface enquanto não ativo.
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub oculto: bool,
    /// Condição de conclusão (ausente = só por efeito `ConcluirObjetivo` ou script).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concluir: Option<String>,
    /// Condição de falha.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falhar: Option<String>,
    /// Efeitos ao ativar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_ativar: Vec<Effect>,
    /// Efeitos (recompensas) ao concluir.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_concluir: Vec<Effect>,
    /// Efeitos ao falhar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_falhar: Vec<Effect>,
}

/// Condição de vitória ou de derrota: conjunto de condições (todas, ou qualquer uma com
/// `qualquer: true`) e a interação de saída.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Final {
    /// Id.
    pub id: String,
    /// Título/motivo (aparece no resultado).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub titulo: String,
    /// Condições.
    pub condicoes: Vec<String>,
    /// Basta uma das condições.
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub qualquer: bool,
    /// Interação de saída.
    #[serde(default, skip_serializing_if = "Saida::is_empty")]
    pub saida: Saida,
}

// ---------------------------------------------------------------------------------------------
// Roteiros e máquinas de estados
// ---------------------------------------------------------------------------------------------

/// O que acontece numa chave de roteiro.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AcaoRoteiro {
    /// Ativa uma câmera (`camera.switch`).
    Camera {
        /// Câmera.
        camera: String,
        /// Transição.
        #[serde(default)]
        transicao: CameraTransition,
    },
    /// Fala (`dialog.line`).
    Fala {
        /// Quem fala.
        falante: String,
        /// Texto.
        texto: String,
        /// Tempo na tela, s (0 = pelo tamanho do texto).
        #[serde(default)]
        duracao_s: f32,
        /// Áudio sincronizado.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio: Option<String>,
        /// Para quem.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        ouvinte: String,
    },
    /// Animação (`anim.play`).
    Animacao {
        /// Entidade.
        entidade: String,
        /// Clipe.
        clipe: String,
        /// Peso, 0..1.
        #[serde(default = "effect::um")]
        peso: f32,
        /// Velocidade.
        #[serde(default = "effect::um")]
        velocidade: f32,
        /// Repete.
        #[serde(default, skip_serializing_if = "eh_falso")]
        repetir: bool,
    },
    /// Expressão facial (`face.expression`).
    Expressao {
        /// Entidade.
        entidade: String,
        /// Expressão.
        expressao: String,
        /// Intensidade.
        #[serde(default = "effect::um")]
        intensidade: f32,
        /// Duração, s.
        #[serde(default)]
        duracao_s: f32,
    },
    /// Evento.
    Evento {
        /// Tipo.
        tipo: String,
        /// Alvo.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        alvo: String,
        /// Dados.
        #[serde(default, skip_serializing_if = "ValueMap::is_empty")]
        dados: ValueMap,
    },
    /// Define variável.
    Variavel {
        /// Nome.
        nome: String,
        /// Valor.
        valor: Value,
    },
    /// Para a linha do tempo até a condição ficar verdadeira (ou o limite passar).
    Esperar {
        /// Condição.
        condicao: String,
        /// Limite, s.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limite_s: Option<f32>,
    },
    /// Efeitos quaisquer.
    Efeitos {
        /// Efeitos.
        efeitos: Vec<Effect>,
    },
}

/// Chave de uma faixa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chave {
    /// Instante na linha do tempo, s.
    pub t: f32,
    /// Ação.
    pub acao: AcaoRoteiro,
}

/// Faixa de uma linha do tempo (câmera, falas, animação, expressões, eventos...).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Faixa {
    /// Nome (para o editor: `camera`, `falas`, `anim:velho`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Chaves.
    pub chaves: Vec<Chave>,
}

/// Roteiro: linha do tempo com faixas, para cenas e cinemáticas. Emite `script.start` e
/// `script.end`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roteiro {
    /// Id.
    pub id: String,
    /// Nome.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Faixas.
    #[serde(default)]
    pub faixas: Vec<Faixa>,
    /// Duração, s (ausente = fim da última chave).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duracao_s: Option<f32>,
    /// Começa sozinho quando a condição fica verdadeira (uma vez).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iniciar_quando: Option<String>,
    /// Repete ao terminar.
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub repetir: bool,
    /// É cinemática (a interface esconde o HUD e pode bloquear o controle).
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub cinematica: bool,
    /// Efeitos ao terminar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_terminar: Vec<Effect>,
}

impl Roteiro {
    /// Duração efetiva.
    pub fn duracao(&self) -> f32 {
        self.duracao_s.unwrap_or_else(|| {
            self.faixas
                .iter()
                .flat_map(|f| f.chaves.iter())
                .map(|c| match &c.acao {
                    AcaoRoteiro::Fala {
                        duracao_s, texto, ..
                    } => c.t + duracao_fala(*duracao_s, texto),
                    AcaoRoteiro::Expressao { duracao_s, .. } => c.t + duracao_s,
                    _ => c.t,
                })
                .fold(0.0, f32::max)
        })
    }
}

/// Duração de uma fala: a dada ou pelo tamanho do texto.
pub fn duracao_fala(dada: f32, texto: &str) -> f32 {
    if dada > 0.0 {
        dada
    } else {
        (texto.chars().count() as f32 * 0.06).clamp(1.5, 8.0)
    }
}

/// Transição de estado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transicao {
    /// Estado de destino.
    pub para: String,
    /// Condição.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Evento que dispara (tipo exato, `familia.` ou `familia`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evento: Option<String>,
    /// Origem exigida do evento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub de: Option<String>,
    /// Tempo mínimo no estado, s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apos_s: Option<f32>,
    /// Efeitos da transição.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
}

/// Estado de uma máquina.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Estado {
    /// Id (local à máquina).
    pub id: String,
    /// Efeitos ao entrar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_entrar: Vec<Effect>,
    /// Efeitos ao sair.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_sair: Vec<Effect>,
    /// Transições (a primeira que valer, uma por passo).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transicoes: Vec<Transicao>,
}

/// Máquina de estados da lógica de missão (`fsm.state` a cada troca).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Maquina {
    /// Id.
    pub id: String,
    /// Estado inicial.
    pub inicial: String,
    /// Estados.
    pub estados: Vec<Estado>,
}

// ---------------------------------------------------------------------------------------------
// Interação, diálogo, inventário
// ---------------------------------------------------------------------------------------------

/// Tipo de interação.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TipoInteracao {
    /// Pegar.
    Pegar,
    /// Falar.
    Falar,
    /// Usar.
    #[default]
    Usar,
    /// Empurrar.
    Empurrar,
    /// Abrir.
    Abrir,
    /// Outra (nome livre).
    Personalizada(String),
}

impl TipoInteracao {
    /// Nome estável.
    pub fn nome(&self) -> &str {
        match self {
            TipoInteracao::Pegar => "pegar",
            TipoInteracao::Falar => "falar",
            TipoInteracao::Usar => "usar",
            TipoInteracao::Empurrar => "empurrar",
            TipoInteracao::Abrir => "abrir",
            TipoInteracao::Personalizada(s) => s,
        }
    }
}

/// Ação disponível entre um ator e um alvo (entidade ou etiqueta), com alcance, pré-condição e
/// efeitos (`@ator`, `@alvo`). A ação nomeada `interagir` executa a mais próxima disponível.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interacao {
    /// Id.
    pub id: String,
    /// Tipo.
    #[serde(default)]
    pub tipo: TipoInteracao,
    /// Texto para a interface ("Pegar a chave").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rotulo: String,
    /// Alvo por id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entidade: Option<String>,
    /// Alvo por etiqueta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Alcance, m.
    #[serde(default = "dois", skip_serializing_if = "eh_dois")]
    pub alcance: f32,
    /// Quem pode (vazio = etiqueta `jogador`).
    #[serde(default, skip_serializing_if = "Filtro::is_empty")]
    pub ator: Filtro,
    /// Pré-condição.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Efeitos.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
    /// Só uma vez (por alvo).
    #[serde(default, skip_serializing_if = "eh_falso")]
    pub uma_vez: bool,
    /// Prioridade na escolha automática (maior primeiro).
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub prioridade: i32,
}

fn is_zero_i32(x: &i32) -> bool {
    *x == 0
}

/// Opção de resposta num nó de diálogo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opcao {
    /// Texto.
    pub texto: String,
    /// Só aparece com a condição verdadeira.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Efeitos (em variáveis de jogo, inventário...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
    /// Próximo nó (ausente = fim do diálogo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proximo: Option<String>,
}

/// Nó de diálogo (uma fala).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoDialogo {
    /// Id (local ao diálogo).
    pub id: String,
    /// Quem fala (`@alvo` = o NPC da interação).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub falante: String,
    /// Texto.
    pub texto: String,
    /// Para quem (vazio = o ator do diálogo).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ouvinte: String,
    /// Áudio da fala.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
    /// Tempo na tela, s (0 = pelo tamanho do texto).
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub duracao_s: f32,
    /// Expressão facial do falante.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expressao: Option<String>,
    /// Animação do falante.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub animacao: Option<String>,
    /// Só fala se a condição for verdadeira (senão segue para `proximo`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condicao: Option<String>,
    /// Efeitos ao chegar no nó.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
    /// Opções (vazio = segue sozinho depois da fala).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opcoes: Vec<Opcao>,
    /// Próximo nó sem opções (ausente = fim).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proximo: Option<String>,
}

/// Diálogo: árvore de falas com condições e efeitos. Emite `dialog.start`, `dialog.line`,
/// `dialog.choice` e `dialog.end`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dialogo {
    /// Id.
    pub id: String,
    /// Nó inicial (vazio = o primeiro).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub inicio: String,
    /// Nós.
    pub nos: Vec<NoDialogo>,
    /// Efeitos ao terminar.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ao_terminar: Vec<Effect>,
}

impl Dialogo {
    /// Id do nó inicial.
    pub fn no_inicial(&self) -> Option<&str> {
        if self.inicio.is_empty() {
            self.nos.first().map(|n| n.id.as_str())
        } else {
            Some(self.inicio.as_str())
        }
    }

    /// Nó pelo id.
    pub fn no(&self, id: &str) -> Option<&NoDialogo> {
        self.nos.iter().find(|n| n.id == id)
    }
}

/// Definição de item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemDef {
    /// Id.
    pub id: String,
    /// Nome para exibir.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nome: String,
    /// Máximo por pilha (1 = não empilha).
    #[serde(default = "um_u32")]
    pub empilha: u32,
    /// Descrição.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub descricao: String,
}

/// Pilha de itens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pilha {
    /// Item.
    pub item: String,
    /// Quantidade.
    pub quantidade: u32,
}

// ---------------------------------------------------------------------------------------------
// Música, regras simples, movimento
// ---------------------------------------------------------------------------------------------

/// Regra de música: com a condição verdadeira (há `entrar_apos_s`), o estado vale; ao ficar
/// falsa, continua por `sair_apos_s` (histerese). Vence a de maior prioridade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegraMusica {
    /// Id (vazio = o estado).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Estado de música (`perigo`, `combate`...).
    pub estado: String,
    /// Condição.
    pub condicao: String,
    /// Prioridade.
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub prioridade: i32,
    /// Tempo com a condição verdadeira para entrar, s.
    #[serde(default, skip_serializing_if = "eh_zero")]
    pub entrar_apos_s: f32,
    /// Tempo que o estado se mantém depois da condição ficar falsa, s.
    #[serde(default = "tres")]
    pub sair_apos_s: f32,
}

impl RegraMusica {
    /// Id efetivo.
    pub fn chave(&self) -> &str {
        if self.id.is_empty() {
            &self.estado
        } else {
            &self.id
        }
    }
}

/// Música por regra (o crate `audio` toca; aqui só a decisão do estado e o evento
/// `music.state`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Musica {
    /// Estado sem regra valendo.
    pub padrao: String,
    /// Transição sugerida ao áudio, s.
    pub transicao_s: f32,
    /// Regras.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regras: Vec<RegraMusica>,
}

impl Default for Musica {
    fn default() -> Self {
        Self {
            padrao: exploracao(),
            transicao_s: dois(),
            regras: Vec::new(),
        }
    }
}

impl Musica {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Regra simples: quando a condição fica verdadeira (ou o evento acontece), roda os efeitos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Regra {
    /// Id.
    pub id: String,
    /// Condição (borda de subida).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quando: Option<String>,
    /// Evento que dispara.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evento: Option<String>,
    /// Origem exigida do evento.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub de: Option<String>,
    /// Efeitos (`@ator` = origem do evento, quando há).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
    /// Dispara só uma vez.
    #[serde(default = "verdadeiro", skip_serializing_if = "eh_verdadeiro")]
    pub uma_vez: bool,
}

/// Movimento cinemático simples por ação nomeada, para entidades sem corpo simulado
/// (marcadores, protótipos, testes automáticos): `andar` (eixo 2D) move no plano XZ em 3D
/// (`y` do eixo = para frente, `-Z`) e no plano XY em 2D. Entidades com corpo articulado
/// (`Corpo`, também dentro de prefabs) são ignoradas: a extensão de corpos do `world` trata
/// `andar`/`virar`/`parar`/`pular` com a marcha simulada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovimentoSimples {
    /// Id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// Entidade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entidade: Option<String>,
    /// Etiqueta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Velocidade, m/s.
    #[serde(default = "quatro")]
    pub velocidade: f32,
    /// Ação de andar (eixo 2D).
    #[serde(default = "andar")]
    pub acao: String,
    /// Ação de correr (botão).
    #[serde(default = "correr")]
    pub correr: String,
    /// Multiplicador ao correr.
    #[serde(default = "fator_corrida")]
    pub fator_corrida: f32,
}

// ---------------------------------------------------------------------------------------------
// Seção de jogo
// ---------------------------------------------------------------------------------------------

fn sangue_padrao(s: &SangueDef) -> bool {
    *s == SangueDef::default()
}

/// Seção de jogo da cena: tudo o que a fase declara sem código.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GameRules {
    /// Id da entidade do jogador (ausente = a primeira com a etiqueta `jogador`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jogador: Option<String>,
    /// Variáveis iniciais (só as que o mundo ainda não tem).
    #[serde(skip_serializing_if = "ValueMap::is_empty")]
    pub variaveis: ValueMap,
    /// Volumes de gatilho.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gatilhos: Vec<Gatilho>,
    /// Pontos de nascimento.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spawns: Vec<Spawn>,
    /// Checkpoints.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub checkpoints: Vec<Checkpoint>,
    /// Renascimento.
    #[serde(skip_serializing_if = "RegrasRespawn::is_default")]
    pub respawn: RegrasRespawn,
    /// Objetivos.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub objetivos: Vec<Objetivo>,
    /// Condições de vitória.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vitoria: Vec<Final>,
    /// Condições de derrota.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub derrota: Vec<Final>,
    /// Roteiros (linhas do tempo).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roteiros: Vec<Roteiro>,
    /// Máquinas de estados de missão.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub maquinas: Vec<Maquina>,
    /// Interações.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub interacoes: Vec<Interacao>,
    /// Diálogos.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dialogos: Vec<Dialogo>,
    /// Itens.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub itens: Vec<ItemDef>,
    /// Inventários iniciais por entidade.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub inventarios: BTreeMap<String, Vec<Pilha>>,
    /// Música por regra.
    #[serde(skip_serializing_if = "Musica::is_default")]
    pub musica: Musica,
    /// Regras simples.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regras: Vec<Regra>,
    /// Movimento cinemático simples.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub movimento: Vec<MovimentoSimples>,
    /// Ações extras de controle desta fase (não mexem nas globais).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub acoes_extras: Vec<ActionDef>,
    /// Entidades escondidas ao abrir (modelos de spawn, recompensas que aparecem depois).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub escondidas: Vec<String>,
    /// Sons nomeados.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sons: Vec<SomDef>,
    /// Armas.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub armas: Vec<ArmaDef>,
    /// Projéteis.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub projeteis: Vec<ProjetilDef>,
    /// Quem luta.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub combatentes: Vec<Combatente>,
    /// Comportamento de inimigos.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inimigos: Vec<InimigoDef>,
    /// Itens que fazem algo ao ser usados.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub usos: Vec<UsoItem>,
    /// Receitas de fabricação.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub receitas: Vec<Receita>,
    /// Lojas.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lojas: Vec<Loja>,
    /// O que o jogador constrói.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub construcoes: Vec<ConstrucaoDef>,
    /// Fome, sede e afins.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub necessidades: Vec<Necessidade>,
    /// Corridas.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub corridas: Vec<Corrida>,
    /// Sensores de partículas.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sensores: Vec<SensorParticulas>,
    /// Estados passageiros.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub estados: Vec<EstadoDef>,
    /// Coisas que se pegam ao encostar.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub coletaveis: Vec<Coletavel>,
    /// Sangue.
    #[serde(skip_serializing_if = "sangue_padrao")]
    pub sangue: SangueDef,
    /// Trocas de calor de contato.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trocas_calor: Vec<TrocaCalor>,
    /// Ciclo de dia.
    #[serde(skip_serializing_if = "CicloDia::is_default")]
    pub ciclo: CicloDia,
    /// Sons de passo.
    #[serde(skip_serializing_if = "RegrasPasso::is_default")]
    pub passos: RegrasPasso,
}

impl GameRules {
    /// Gatilho pelo id.
    pub fn gatilho(&self, id: &str) -> Option<&Gatilho> {
        self.gatilhos.iter().find(|g| g.id == id)
    }

    /// Objetivo pelo id.
    pub fn objetivo(&self, id: &str) -> Option<&Objetivo> {
        self.objetivos.iter().find(|o| o.id == id)
    }

    /// Diálogo pelo id.
    pub fn dialogo(&self, id: &str) -> Option<&Dialogo> {
        self.dialogos.iter().find(|d| d.id == id)
    }

    /// Roteiro pelo id.
    pub fn roteiro(&self, id: &str) -> Option<&Roteiro> {
        self.roteiros.iter().find(|r| r.id == id)
    }

    /// Máquina pelo id.
    pub fn maquina(&self, id: &str) -> Option<&Maquina> {
        self.maquinas.iter().find(|m| m.id == id)
    }

    /// Spawn pelo id.
    pub fn spawn(&self, id: &str) -> Option<&Spawn> {
        self.spawns.iter().find(|s| s.id == id)
    }

    /// Checkpoint pelo id.
    pub fn checkpoint(&self, id: &str) -> Option<&Checkpoint> {
        self.checkpoints.iter().find(|c| c.id == id)
    }

    /// Interação pelo id.
    pub fn interacao(&self, id: &str) -> Option<&Interacao> {
        self.interacoes.iter().find(|i| i.id == id)
    }

    /// Item pelo id.
    pub fn item(&self, id: &str) -> Option<&ItemDef> {
        self.itens.iter().find(|i| i.id == id)
    }

    /// SomDef pelo id.
    pub fn som(&self, id: &str) -> Option<&SomDef> {
        self.sons.iter().find(|x| x.id == id)
    }

    /// ArmaDef pelo id.
    pub fn arma(&self, id: &str) -> Option<&ArmaDef> {
        self.armas.iter().find(|x| x.id == id)
    }

    /// ProjetilDef pelo id.
    pub fn projetil(&self, id: &str) -> Option<&ProjetilDef> {
        self.projeteis.iter().find(|x| x.id == id)
    }

    /// Receita pelo id.
    pub fn receita(&self, id: &str) -> Option<&Receita> {
        self.receitas.iter().find(|x| x.id == id)
    }

    /// Loja pelo id.
    pub fn loja(&self, id: &str) -> Option<&Loja> {
        self.lojas.iter().find(|x| x.id == id)
    }

    /// ConstrucaoDef pelo id.
    pub fn construcao(&self, id: &str) -> Option<&ConstrucaoDef> {
        self.construcoes.iter().find(|x| x.id == id)
    }

    /// Necessidade pelo id.
    pub fn necessidade(&self, id: &str) -> Option<&Necessidade> {
        self.necessidades.iter().find(|x| x.id == id)
    }

    /// Corrida pelo id.
    pub fn corrida(&self, id: &str) -> Option<&Corrida> {
        self.corridas.iter().find(|x| x.id == id)
    }

    /// SensorParticulas pelo id.
    pub fn sensor(&self, id: &str) -> Option<&SensorParticulas> {
        self.sensores.iter().find(|x| x.id == id)
    }

    /// UsoItem pelo item.
    pub fn uso(&self, id: &str) -> Option<&UsoItem> {
        self.usos.iter().find(|x| x.item == id)
    }

    /// Estado pelo id.
    pub fn estado(&self, id: &str) -> Option<&EstadoDef> {
        self.estados.iter().find(|x| x.id == id)
    }

    /// Lê de texto RON (só a seção de jogo).
    pub fn from_ron_str(texto: &str) -> Result<Self, String> {
        world::format::ron_options()
            .from_str(texto)
            .map_err(|e| format!("seção de jogo inválida: {e}"))
    }

    /// Texto RON legível.
    pub fn to_ron_string(&self) -> Result<String, String> {
        world::format::to_ron_pretty(self).map_err(|e| e.to_string())
    }

    /// Todos os textos de condição, com onde estão (`gatilhos[0] 'chegada'.condicao`).
    pub fn conditions(&self) -> Vec<(String, String)> {
        let mut c = self.clone();
        let mut out = Vec::new();
        c.visit_refs(&mut |local, kind, s| {
            if kind == RefKind::Condicao {
                out.push((local.to_string(), s.clone()));
            }
        });
        out
    }

    /// Ids de entidade que as regras podem criar (spawns e `Criar`), para não acusar como
    /// referência quebrada.
    pub fn dynamic_entity_prefixes(&self) -> BTreeSet<String> {
        let mut out: BTreeSet<String> = self
            .spawns
            .iter()
            .flat_map(|s| [s.id.clone(), s.id.replace(world::scene::ID_SEPARATOR, "_")])
            .collect();
        if let Some(j) = &self.jogador {
            out.insert(j.clone());
        }
        let mut c = self.clone();
        let mut criados = Vec::new();
        c.visit_effects(&mut |e| {
            if let Effect::Criar { id, .. } = e {
                criados.push(id.clone());
            }
        });
        criados.extend(self.construcoes.iter().map(|c| c.id.clone()));
        out.extend(criados);
        out
    }

    /// Visita todos os efeitos (inclusive aninhados).
    pub fn visit_effects(&mut self, f: &mut dyn FnMut(&Effect)) {
        let mut lista: Vec<Effect> = Vec::new();
        refs::colher_efeitos(self, &mut lista);
        for e in &lista {
            e.walk(f);
        }
    }
}

impl SceneGame for GameRules {
    fn instantiate(&self, prefixo_id: &str, transform: &Transform) -> Self {
        refs::instantiate(self, prefixo_id, transform)
    }

    fn instantiate_with_params(
        &self,
        prefixo_id: &str,
        transform: &Transform,
        params: &ValueMap,
    ) -> Self {
        refs::instantiate_params(self, prefixo_id, transform, params)
    }

    fn passada(&self) -> f32 {
        self.passos.passada
    }

    fn merge(&mut self, outro: Self) {
        if self.jogador.is_none() {
            self.jogador = outro.jogador;
        }
        for (k, v) in outro.variaveis {
            self.variaveis.entry(k).or_insert(v);
        }
        self.gatilhos.extend(outro.gatilhos);
        self.spawns.extend(outro.spawns);
        self.checkpoints.extend(outro.checkpoints);
        if self.respawn.is_default() {
            self.respawn = outro.respawn;
        }
        self.objetivos.extend(outro.objetivos);
        self.vitoria.extend(outro.vitoria);
        self.derrota.extend(outro.derrota);
        self.roteiros.extend(outro.roteiros);
        self.maquinas.extend(outro.maquinas);
        self.interacoes.extend(outro.interacoes);
        self.dialogos.extend(outro.dialogos);
        for i in outro.itens {
            if self.item(&i.id).is_none() {
                self.itens.push(i);
            }
        }
        for (k, v) in outro.inventarios {
            self.inventarios.entry(k).or_default().extend(v);
        }
        if self.musica.padrao == exploracao() && outro.musica.padrao != exploracao() {
            self.musica.padrao = outro.musica.padrao.clone();
        }
        self.musica.regras.extend(outro.musica.regras);
        self.regras.extend(outro.regras);
        self.movimento.extend(outro.movimento);
        for a in outro.acoes_extras {
            if !self.acoes_extras.iter().any(|x| x.nome == a.nome) {
                self.acoes_extras.push(a);
            }
        }
        self.escondidas.extend(outro.escondidas);
        for x in outro.sons {
            if !self.sons.iter().any(|y| y.id == x.id) {
                self.sons.push(x);
            }
        }
        for x in outro.armas {
            if !self.armas.iter().any(|y| y.id == x.id) {
                self.armas.push(x);
            }
        }
        for x in outro.projeteis {
            if !self.projeteis.iter().any(|y| y.id == x.id) {
                self.projeteis.push(x);
            }
        }
        self.combatentes.extend(outro.combatentes);
        self.inimigos.extend(outro.inimigos);
        for x in outro.usos {
            if !self.usos.iter().any(|y| y.item == x.item) {
                self.usos.push(x);
            }
        }
        for x in outro.receitas {
            if !self.receitas.iter().any(|y| y.id == x.id) {
                self.receitas.push(x);
            }
        }
        self.lojas.extend(outro.lojas);
        self.construcoes.extend(outro.construcoes);
        self.necessidades.extend(outro.necessidades);
        self.corridas.extend(outro.corridas);
        self.sensores.extend(outro.sensores);
        for x in outro.estados {
            if self.estado(&x.id).is_none() {
                self.estados.push(x);
            }
        }
        self.coletaveis.extend(outro.coletaveis);
        self.trocas_calor.extend(outro.trocas_calor);
        if sangue_padrao(&self.sangue) {
            self.sangue = outro.sangue;
        }
        if self.ciclo.is_default() {
            self.ciclo = outro.ciclo;
        }
        if self.passos.is_default() {
            self.passos = outro.passos;
        }
    }

    fn apply_op(&mut self, op: &serde_json::Value) -> Result<serde_json::Value, String> {
        let op: GameOp = serde_json::from_value(op.clone())
            .map_err(|e| format!("operação de jogo inválida: {e}"))?;
        let inversa = op.apply(self)?;
        serde_json::to_value(&inversa).map_err(|e| e.to_string())
    }

    fn is_empty(&self) -> bool {
        *self == GameRules::default()
    }

    fn validate(&self, entity_ids: &BTreeSet<String>) -> Vec<String> {
        validate::validate(self, Some(entity_ids), None)
            .into_iter()
            .map(|p| format!("{}: {}", p.local, p.mensagem))
            .collect()
    }

    fn validate_with_nested(
        &self,
        entity_ids: &BTreeSet<String>,
        nested_ids: &BTreeSet<String>,
    ) -> Vec<String> {
        validate::validate(self, Some(entity_ids), Some(nested_ids))
            .into_iter()
            .map(|p| format!("{}: {}", p.local, p.mensagem))
            .collect()
    }

    fn check_resources(&self, raiz: &std::path::Path) -> Vec<(String, String)> {
        recursos::check_resources(self, raiz)
            .into_iter()
            .map(|r| (r.citado, r.mensagem))
            .collect()
    }

    fn rotas(&self) -> Vec<world::scene::Rota> {
        self.inimigos
            .iter()
            .filter(|i| !i.patrulha.is_empty())
            .map(|i| world::scene::Rota {
                id: i.id.clone(),
                entidade: i.entidade.clone(),
                pontos: i.patrulha.clone(),
            })
            .collect()
    }
}

pub use validate::{ProblemaRegra, validate_rules, validate_rules_nested};
