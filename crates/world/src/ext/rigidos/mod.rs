//! Extensão `rigidos`: corpos rígidos, personagens, veículos e animação das entidades com malha ou
//! sprite ([`EntityKind::Modelo`], [`EntityKind::Sprite`]), no mesmo `dt` do `Sim`.
//!
//! **Ordem do passo.** Antes do `Sim`: entidades que saíram ou foram movidas por fora, terreno e
//! partículas que viram colisores ([`cenario`]) e a pose e velocidade de cada corpo em `sim.moveis`.
//! Depois: impulso das partículas nos corpos, personagens, veículos, o passo do `rigid`, a reação do
//! peso nas partículas, eventos, animação e encaixes.
//!
//! **Pose.** A dona da verdade é a física; `LiveEntity::transform` recebe a pose no fim do passo.
//! Quem muda `transform` por fora (operação de cena, `World::move_entity`, regra de jogo) teleporta
//! um corpo dinâmico, parado ou personagem e conduz um cinemático até lá, empurrando os outros.
//!
//! **Partículas.** Corpos parados entram em `sim.colliders` (por isso a navegação, a câmera e
//! `no_chao` os veem). Os que se movem viram `ColisorMovel`: líquido dá empuxo e arrasto; sólidos e
//! granulares apoiam pelo contato rígido com as células de partículas e recebem o peso de volta.
//!
//! Malha côncava entra no `Sim` como campo de distância ([`campos`]), parada ou não: caneca, tanque e
//! funil ficam abertos. Nesse caso, `sim.colliders` leva só as caixas que cabem dentro do material, para a
//! navegação.
//!
//! **Rosto.** Modelos com formas de expressão atendem a `face.expression` e `dialog.line` ([`rosto`]).
//!
//! **Ações** (`InputEvent::Acao`): `mover` (eixo x = direita, y = frente; params `direcao` vec3 no
//! mundo, que vale no lugar do eixo, `correr`, `agachar`, `duracao_s`), `olhar` (`yaw`/`pitch`,
//! `delta_yaw`/`delta_pitch`, `ponto` ou `alvo`), `pular`, `correr`, `agachar`, `subir` (nado, -1..1),
//! `acelerar`, `virar`, `frear` ou `freio_mao`, `desvirar`. `andar_ate` chega como `mover`, escrito
//! pela navegação.
//!
//! **Longe do jogador.** Fora das regiões ativas e além de [`RigidosConfig::distancia_suspensao`], um corpo
//! fica suspenso. Quem está agindo (com `mover` ou `acelerar` valendo) ou tem a etiqueta ou propriedade
//! [`TAG_SEMPRE_ATIVO`] segue: com física se houver piso, ou andando sem ela onde o chão está agregado.
//!
//! **Contatos:** `contato.inicio` leva `pos`, `normal` (da origem para o alvo), `velocidade` de aproximação e
//! `impulso` (N·s). Enquanto um corpo raspa noutro acima de [`RASPA_MIN`], sai `contato.mantido`, no máximo
//! dez por segundo por par, com `pos`, `normal`, `deslize` (vetor, m/s), `velocidade` (o tamanho dele),
//! `impulso` do passo e `forca` (N).
//!
//! **Eventos:** `contato.inicio`, `contato.mantido`, `contato.fim`, `modelo.trocou`, `sensor.entrou`, `sensor.saiu`, `animacao.fim`,
//! `animacao.marca`, `personagem.pulou`, `personagem.pousou`, `personagem.pisou` (`pe`, `pos`, `rumo`, `velocidade`), `veiculo.desvirou`.

mod animacao;
mod antigo;
mod apoios;
mod campos;
mod cenario;
mod consultas;
mod formas;
mod modelos;
mod passo;
mod pisado;
mod rosto;
pub mod superficies;
#[cfg(test)]
mod testes;
#[cfg(test)]
mod testes_passo;

pub use animacao::{Animador, Tocando};
pub use consultas::{
    AcertoRaio, Olhar, comando_amassar, comando_animacao, comando_desencaixar, comando_encaixar,
    comando_expressao, comando_impulso, comando_reparar, comando_soltar_parte, comando_sujar,
    comando_teleportar, comando_trocar, comando_velocidade,
};

use crate::WorldResult;
use crate::build::Built;
use crate::ext::{hash_bytes, lod::LodExtension};
use crate::replay::InputEvent;
use crate::scene::hibrido::{JuntaModeloDef, RigidosConfig, TipoJuntaDef};
use crate::scene::{
    AnimacaoDef, EntityKind, FisicaDef, FormaColisor, ModeloDef, PersonagemDef, SceneEntity,
    SceneGame, SpriteDef, TipoCorpo, VeiculoDef,
};
use crate::snapshot::EstadoAdiado;
use crate::value::{Value, ValueMap};
use crate::world::{ActionState, World, WorldEvent, WorldExtension};
pub use animacao::pe_do_modelo;
use animacao::{AvisoAnimacao, Clipes, clipe_do_papel, queda};
use bodies::{Fase, Flexao};
use campos::{Campos, Chave};
use cenario::{ABRE_CAMINHO, Cenario, Perto};
use glam::{Mat4, Quat, Vec3};
use modelos::Modelos;
use passo::{Medidas, Passo, Pisada};
use rigid::{
    Camadas, CorpoDesc, CorpoId, EntradaPersonagem, EntradaVeiculo, EventoRigido, Forma, JuntaDesc,
    JuntaId, MotorJunta, Movimento, MundoRigido, ParamsPersonagem, ParamsRoda, ParamsVeiculo,
    Personagem, TipoJunta, Veiculo,
};
use rosto::Rosto;
use serde::{Deserialize, Serialize};
use sim_core::campo::CampoPosto;
use sim_core::{
    Aabb, ColisorMovel, Collider, Dim, MaterialId, ParticleFlags, StaticCollider, Transform,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use superficies::{Nascente, Rastro, Superficie, nos_presentes, so_a_parte, suja_por_contato};

/// Nome da extensão (chave do blob no snapshot).
pub const NOME_EXTENSAO_RIGIDOS: &str = "rigidos";
/// 2: listas de corpos mexidos e desligados no mundo rígido, juntas com a entidade em segundo. 3: embates, no fim.
/// 4: o mesmo miolo da 3, com amassados, sujeira, partes soltas e rastros atrás dele ([`Extras`]).
/// 5: pés e joelhos no pulo, no fim dos extras.
const BLOB_VERSION: u32 = 5;

/// Quanto dura a lembrança de um embate com a areia, s.
const EMBATE_DURA: f32 = 0.5;
/// Embate a partir do qual a areia em volta não devolve nada ao corpo, m/s.
const EMBATE_MIN: f32 = 0.5;

/// Material de quem não declara.
const MATERIAL_PADRAO: &str = "madeira";
/// Um cinemático que salta mais que isto num passo é teleportado, m.
const SALTO: f32 = 5.0;
/// Chave em `configuracoes` do manifesto do projeto com a [`RigidosConfig`].
const CONFIG_DO_PROJETO: &str = "rigidos";
/// Meia espessura das caixas de cenas 2D no `Sim`, m: fina, para o líquido do plano a molhar toda.
const MEIA_CHAPA: f32 = 0.05;
/// De quantos em quantos passos a suspensão é decidida.
const DECIDE_LOD: u64 = 8;
/// Um corpo dinâmico abaixo disto dos limites da cena sai do mundo, m.
const FUNDO: f32 = 50.0;
/// Antecipação máxima do contato dos corpos dinâmicos, m por passo ([`rigid::CorpoDesc::previsao`]).
const PREVISAO: f32 = 1.0;
/// Rotação escrita por fora que merece registro, graus.
const GIRO_ESTRANHO: f32 = 15.0;
/// [`FisicaDef::vedacao`] de um veículo que não diz a sua: a água entra pelo fundo e pelas portas.
const VEDACAO_VEICULO: f32 = 0.2;
/// Etiqueta (ou propriedade viva) de quem nunca é suspenso pela distância.
pub const TAG_SEMPRE_ATIVO: &str = "sempre_ativo";
/// Altura dos olhos, em fração da altura do personagem.
const FRACAO_OLHOS: f32 = 0.92;
/// Repetições de `pular` mais próximas que isto são o mesmo aperto do botão, s.
const APERTO_S: f64 = 0.25;
/// Contato com o cenário só vira evento acima desta velocidade, m/s.
const CONTATO_MIN: f32 = 0.5;
/// Deslizamento a partir do qual um contato raspa, m/s.
pub const RASPA_MIN: f32 = 0.4;
/// Intervalo de `contato.mantido` de um par, s.
const RASPA_S: f64 = 0.1;
/// Ações que a engine atende, aqui ou em outra parte dela.
const ACOES: &[&str] = &[
    "acelerar",
    "agachar",
    "andar",
    "atacar",
    "correr",
    "desvirar",
    "frear",
    "freio_mao",
    "interagir",
    "mirar",
    "mover",
    "nadar",
    "olhar",
    "pular",
    "recarregar",
    "reparar",
    "subir",
    "trocar_arma",
    "virar",
    "voltar_a_pista",
];
/// Maior transição para os clipes do pulo e do pouso, que duram pouco, s.
const TRANSICAO_PULO: f32 = 0.04;
/// Até esta velocidade quem pousa toca `aterrissar`; mais depressa, segue o passo, m/s.
const POUSA_PARADO: f32 = 0.8;
/// Mais longe que isto do foco da simulação o personagem toca as partículas com uma forma só, sem pés, m.
const PES_LONGE: f32 = 40.0;
/// Velocidade máxima que o peso de um corpo dá a uma partícula por passo, m/s.
const REACAO_MAX: f32 = 1.5;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Jogavel {
    p: Personagem,
    yaw: f32,
    pitch: f32,
    olhar_alvo: Option<String>,
    /// Passo do último `olhar` atendido.
    olhar_passo: Option<u64>,
    pediu_pulo: bool,
    /// Passo do último `pular` recebido.
    pulo_passo: Option<u64>,
    pulo_solto: bool,
    /// Altura dos olhos sobre os pés, m: acompanha o agachar sem dar salto.
    olhos: f32,
    /// Joelhos no pulo e no pouso; o estado salvo os guarda em [`Estado::joelhos`].
    #[serde(skip)]
    joelhos: Flexao,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Encaixe {
    alvo: String,
    no: String,
    local: Transform,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Ligacao {
    junta: JuntaId,
    a: CorpoId,
    b: CorpoId,
}

/// Uma entidade híbrida viva.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Ente {
    corpo: Option<CorpoId>,
    tipo: TipoCorpo,
    /// Transformação da definição ao construir.
    autoral: Transform,
    /// Última pose escrita em `LiveEntity::transform`.
    pose: Transform,
    /// A pose guardada vale mais que a da definição (entidade reconstruída em jogo).
    repor: bool,
    velocidade: Vec3,
    angular: Vec3,
    /// Primitivas no espaço da entidade, para `sim.moveis`.
    partes: Vec<Collider>,
    /// Campo de distância que substitui as primitivas no `Sim` ([`campos`]).
    campo: Option<Chave>,
    /// Multiplica a força do líquido: em 2D o corpo rígido tem 1 m de espessura e a peça do `Sim`, não.
    fator_fluido: f32,
    /// [`FisicaDef::vedacao`], já com o padrão.
    vedacao: f32,
    material: MaterialId,
    /// Chaves dos colisores estáticos que pôs no `Sim`.
    chaves: Vec<u64>,
    particulas: bool,
    /// Massa do personagem ou do veículo, kg.
    massa: f32,
    jogavel: Option<Jogavel>,
    veiculo: Option<Veiculo>,
    animador: Option<Animador>,
    rosto: Option<Rosto>,
    /// Espelhado (sprite virado para a esquerda).
    espelhado: bool,
    encaixe: Option<Encaixe>,
    /// Amassados e sujeira ([`superficies`]). `None` = intacta e limpa.
    #[serde(skip)]
    superficie: Option<Box<Superficie>>,
    suspenso: bool,
    /// Suspenso, mas com comando: anda sem física ([`passear`]).
    passeia: bool,
    submerso: f32,
    ligacoes: Vec<Option<Ligacao>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Estado {
    mundo: MundoRigido,
    entes: BTreeMap<String, Ente>,
    donos: BTreeMap<CorpoId, String>,
    cenario: Cenario,
    /// Corpo parado na origem, do outro lado das juntas com o mundo.
    ancora: Option<CorpoId>,
    /// Passo do último `contato.mantido` de cada par que raspa.
    raspando: BTreeMap<(CorpoId, CorpoId), u64>,
    /// Passo do último choque de cada par que ainda está na mesma batida, e o impulso somado dela, N·s.
    #[serde(skip)]
    batendo: BTreeMap<(CorpoId, CorpoId), (u64, f32)>,
    /// Partes que se soltaram e nascem no fim do passo.
    #[serde(skip)]
    nascendo: BTreeMap<String, Nascente>,
    /// Modelos que perderam ou recuperaram uma parte neste passo.
    #[serde(skip)]
    refazer_colisor: BTreeSet<String>,
    /// Peças caídas e o passo em que caíram.
    #[serde(skip)]
    pecas: BTreeMap<String, u64>,
    /// Rastros em andamento, por quem os deixa.
    #[serde(skip)]
    rastros: BTreeMap<String, Rastro>,
    /// Pés de cada personagem ([`passo`]).
    #[serde(skip)]
    passos: BTreeMap<String, Passo>,
    /// [`Personagem::preparo`] e [`Jogavel::joelhos`] de quem está no meio de um pulo ou de um pouso.
    #[serde(skip)]
    joelhos: BTreeMap<String, (Option<f32>, Flexao)>,
    /// Ajustes do projeto, lidos ao montar; os da cena valem mais.
    projeto: RigidosConfig,
    /// Velocidade com que cada corpo bateu há pouco em grãos, m/s: some em [`EMBATE_DURA`]. É a que os grãos
    /// ganharam dele, e não volta. Fica no fim: um estado da versão 2 é o mesmo, sem este mapa.
    embates: BTreeMap<CorpoId, Vec3>,
}

/// O que veio depois da versão 2, gravado atrás do [`Estado`]: assim o miolo continua o mesmo, e um estado sem este
/// bloco abre inteiro. Campo novo entra no fim, com versão nova.
#[derive(Default, Serialize, Deserialize)]
struct Extras {
    superficies: BTreeMap<String, Superficie>,
    batendo: BTreeMap<(CorpoId, CorpoId), (u64, f32)>,
    nascendo: BTreeMap<String, Nascente>,
    refazer_colisor: BTreeSet<String>,
    pecas: BTreeMap<String, u64>,
    rastros: BTreeMap<String, Rastro>,
    passos: BTreeMap<String, Passo>,
    joelhos: BTreeMap<String, (Option<f32>, Flexao)>,
}

impl Estado {
    fn extras(&self) -> Extras {
        Extras {
            superficies: self
                .entes
                .iter()
                .filter_map(|(id, e)| Some((id.clone(), e.superficie.as_deref()?.clone())))
                .collect(),
            batendo: self.batendo.clone(),
            nascendo: self.nascendo.clone(),
            refazer_colisor: self.refazer_colisor.clone(),
            pecas: self.pecas.clone(),
            rastros: self.rastros.clone(),
            passos: self.passos.clone(),
            joelhos: self.joelhos.clone(),
        }
    }

    fn repor(&mut self, m: Extras) {
        for (id, s) in m.superficies {
            if let Some(e) = self.entes.get_mut(&id) {
                e.superficie = Some(Box::new(s));
            }
        }
        self.batendo = m.batendo;
        self.nascendo = m.nascendo;
        self.refazer_colisor = m.refazer_colisor;
        self.pecas = m.pecas;
        self.rastros = m.rastros;
        self.passos = m.passos;
        for (id, (preparo, joelhos)) in &m.joelhos {
            if let Some(j) = self.entes.get_mut(id).and_then(|e| e.jogavel.as_mut()) {
                (j.p.preparo, j.joelhos) = (*preparo, *joelhos);
            }
        }
        self.joelhos = m.joelhos;
    }
}

/// Extensão de corpos rígidos (ver o módulo).
#[derive(Default)]
pub struct RigidosExtension {
    estado: Option<Estado>,
    modelos: Modelos,
    campos: Campos,
    /// Quando o pé esquerdo pousa em cada clipe (modelo, clipe): sai do modelo, não vai no estado.
    pisadas: BTreeMap<(String, String), Option<f32>>,
    /// Entidades lidas de um estado salvo antigo, até `on_restore` refazer os corpos.
    recuperados: BTreeMap<String, Ente>,
    /// Ações desconhecidas já avisadas, para o log dizer uma vez só.
    acoes_avisadas: BTreeSet<String>,
    /// Resultado do último comando recebido como entrada.
    resultado: Option<Result<bool, String>>,
}

impl std::fmt::Debug for RigidosExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RigidosExtension")
            .field("entidades", &self.estado.as_ref().map(|e| e.entes.len()))
            .finish()
    }
}

/// O que interessa da definição de uma entidade híbrida.
struct Def<'a> {
    modelo: Option<&'a ModeloDef>,
    sprite: Option<&'a SpriteDef>,
    fisica: Option<&'a FisicaDef>,
    personagem: Option<&'a PersonagemDef>,
    veiculo: Option<&'a VeiculoDef>,
    animacao: Option<&'a AnimacaoDef>,
}

impl<'a> Def<'a> {
    fn de(k: &'a EntityKind) -> Option<Self> {
        match k {
            EntityKind::Modelo(m) => Some(Self {
                modelo: Some(m),
                sprite: None,
                fisica: m.fisica.as_ref(),
                personagem: m.personagem.as_ref(),
                veiculo: m.veiculo.as_ref(),
                animacao: m.animacao.as_ref(),
            }),
            EntityKind::Sprite(s) => Some(Self {
                modelo: None,
                sprite: Some(s),
                fisica: s.fisica.as_ref(),
                personagem: s.personagem.as_ref(),
                veiculo: None,
                animacao: None,
            }),
            _ => None,
        }
    }

    fn juntas(&self) -> &'a [JuntaModeloDef] {
        self.modelo.map_or(&[], |m| m.juntas.as_slice())
    }
}

fn params_personagem(d: &PersonagemDef) -> ParamsPersonagem {
    ParamsPersonagem {
        altura: d.altura.max(0.1),
        raio: d.raio.clamp(0.02, d.altura.max(0.1) * 0.5),
        massa: d.massa,
        velocidade: d.velocidade,
        corrida: d.corrida,
        agachado: d.agachado,
        aceleracao: d.aceleracao,
        controle_no_ar: d.controle_no_ar,
        pulo: d.pulo,
        pulos_extras: d.pulos_extras,
        tolerancia_pulo: d.tolerancia_pulo,
        preparo_pulo: d.preparo_pulo.max(0.0),
        gravidade: d.gravidade,
        rampa_max: d.rampa_max.clamp(0.0, 89.0).to_radians(),
        degrau: d.degrau.max(0.0),
        nada_acima: d.nada_acima,
    }
}

fn params_veiculo(d: &VeiculoDef, escala: Vec3) -> ParamsVeiculo {
    ParamsVeiculo {
        rodas: d
            .rodas
            .iter()
            .map(|r| ParamsRoda {
                posicao: r.posicao * escala,
                raio: r.raio * escala.y.abs(),
                direcao: r.direcao,
                tracao: r.tracao,
                aderencia: 1.0,
            })
            .collect(),
        forca_motor: d.forca_motor,
        forca_freio: d.forca_freio,
        angulo_max: d.angulo_max.to_radians(),
        velocidade_max: d.velocidade_max,
        suspensao: d.suspensao.max(0.01),
        rigidez: d.rigidez,
        amortecimento: d.amortecimento,
        aderencia: d.aderencia,
    }
}

/// Ajustes do manifesto. `None` sem manifesto ou sem a chave; valor inválido vira aviso.
fn config_do_projeto(raiz: &std::path::Path) -> Option<RigidosConfig> {
    let texto = std::fs::read_to_string(raiz.join(crate::project::MANIFEST_FILE)).ok()?;
    let m = crate::project::ProjectManifest::from_ron_str(&texto).ok()?;
    let v = m.configuracoes.get(CONFIG_DO_PROJETO)?;
    v.deserialize_into()
        .map_err(|e| {
            tracing::warn!(
                "rigidos: configuracoes.{CONFIG_DO_PROJETO} inválida ({e}); usando o padrão"
            );
        })
        .ok()
}

/// Direção do olhar com a convenção da navegação: yaw 0 = +Z, horário visto de cima, em graus.
fn direcao(yaw: f32) -> Vec3 {
    let a = yaw.to_radians();
    Vec3::new(-a.sin(), 0.0, a.cos())
}

fn yaw_de(d: Vec3) -> f32 {
    (-d.x).atan2(d.z).to_degrees()
}

fn girar_180(a: f32) -> f32 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

/// Rotação que leva a frente do modelo (-Z) para o rumo.
fn rotacao_do_yaw(yaw: f32) -> Quat {
    Quat::from_rotation_y(std::f32::consts::PI - yaw.to_radians())
}

fn mesma_pose(a: &Transform, b: &Transform) -> bool {
    (a.translation - b.translation).length_squared() < 1e-8
        && a.rotation.dot(b.rotation).abs() > 1.0 - 1e-6
}

fn acao<'a>(a: Option<&'a BTreeMap<String, ActionState>>, nome: &str) -> Option<&'a ActionState> {
    a?.get(nome)
}

fn valor(a: Option<&BTreeMap<String, ActionState>>, nome: &str) -> f32 {
    acao(a, nome).map_or(0.0, |x| if x.valor.is_finite() { x.valor } else { 0.0 })
}

fn numero(p: &ValueMap, k: &str) -> Option<f32> {
    p.get(k).and_then(Value::as_f32).filter(|v| v.is_finite())
}

fn liga(p: &ValueMap, k: &str) -> bool {
    p.get(k).is_some_and(Value::truthy)
}

/// O que o validador de cenas diz de um modelo com física: colisor diferente do que se vê e rodas com raio
/// errado. Lê o arquivo; `raiz` é a pasta do projeto. Vazio também quando o modelo não abre (o validador já
/// acusa o caminho) ou precisa do Blender para ser lido.
pub fn conferir_modelo(raiz: &std::path::Path, d: &ModeloDef, escala: Vec3) -> Vec<String> {
    if d.fisica.is_none() && d.veiculo.is_none() {
        return Vec::new();
    }
    let direto = [".glb", ".gltf"].iter().any(|x| d.caminho.ends_with(x));
    if !direto && !d.caminho.starts_with("forma:") {
        return Vec::new();
    }
    import::modelo::carregar(raiz, &d.caminho)
        .map(|m| formas::conferir(d, &m, escala))
        .unwrap_or_default()
}

impl RigidosExtension {
    /// Extensão nova.
    pub fn new() -> Self {
        Self::default()
    }

    /// Tira o resultado do último comando `rigidos.*` (`Ok(false)` = não se aplica à entidade).
    pub fn tomar_resultado(&mut self) -> Option<Result<bool, String>> {
        self.resultado.take()
    }

    /// Mundo rígido, depois de montado.
    pub fn mundo(&self) -> Option<&MundoRigido> {
        self.estado.as_ref().map(|e| &e.mundo)
    }

    /// Corpo de uma entidade.
    pub fn corpo(&self, id: &str) -> Option<CorpoId> {
        self.estado.as_ref()?.entes.get(id)?.corpo
    }

    /// Entidade dona de um corpo.
    pub fn dono(&self, corpo: CorpoId) -> Option<&str> {
        self.estado.as_ref()?.donos.get(&corpo).map(String::as_str)
    }

    /// Personagem de uma entidade.
    pub fn personagem(&self, id: &str) -> Option<&Personagem> {
        self.ente(id)?.jogavel.as_ref().map(|j| &j.p)
    }

    /// Veículo de uma entidade.
    pub fn veiculo(&self, id: &str) -> Option<&Veiculo> {
        self.ente(id)?.veiculo.as_ref()
    }

    /// Animador de uma entidade.
    pub fn animador(&self, id: &str) -> Option<&Animador> {
        self.ente(id)?.animador.as_ref()
    }

    fn ente(&self, id: &str) -> Option<&Ente> {
        self.estado.as_ref()?.entes.get(id)
    }

    fn montar<G: SceneGame>(&mut self, w: &World<G>) -> &mut Estado {
        let c = &w.sim.config;
        let dim = match c.dim {
            Dim::D2 => rigid::Dimensao::D2,
            Dim::D3 => rigid::Dimensao::D3,
        };
        let raiz = w.raiz.as_deref();
        self.estado.get_or_insert_with(|| Estado {
            mundo: MundoRigido::novo(dim, c.gravity, c.plane_z),
            entes: BTreeMap::new(),
            donos: BTreeMap::new(),
            cenario: Cenario::default(),
            ancora: None,
            raspando: BTreeMap::new(),
            batendo: BTreeMap::new(),
            nascendo: BTreeMap::new(),
            refazer_colisor: BTreeSet::new(),
            pecas: BTreeMap::new(),
            rastros: BTreeMap::new(),
            embates: BTreeMap::new(),
            passos: BTreeMap::new(),
            joelhos: BTreeMap::new(),
            projeto: raiz.and_then(config_do_projeto).unwrap_or_default(),
        })
    }

    fn construir<G: SceneGame>(&mut self, w: &World<G>, e: &SceneEntity) -> Built {
        let Some(d) = Def::de(&e.kind) else {
            return Built::default();
        };
        let mut avisos: Vec<String> = Vec::new();
        let raiz = w.raiz.as_deref();
        let formas = d.modelo.is_some_and(|m| m.caminho.starts_with("forma:"));
        let modelo = d.modelo.and_then(|m| {
            // uma forma pronta só precisa da malha para clipes, casco ou rodas
            match self.modelos.carregar(raiz, m) {
                Ok(x) => Some(x),
                Err(x) if formas => {
                    tracing::debug!("rigidos: {x}");
                    None
                }
                Err(x) => {
                    avisos.push(x);
                    None
                }
            }
        });
        let nome_material = d
            .modelo
            .map(|m| m.material.as_str())
            .filter(|m| !m.is_empty())
            .unwrap_or(MATERIAL_PADRAO);
        let material = w.materiais.id(nome_material);
        let params = *w.sim.materials.get(material);
        let d2 = w.sim.config.dim == Dim::D2;
        self.montar(w);
        let marcada = self.estado.as_ref().is_some_and(|x| {
            x.nascendo.contains_key(&e.id)
                || x.entes.get(&e.id).is_some_and(|x| x.superficie.is_some())
        });
        let tipo = d.fisica.map_or(TipoCorpo::Estatico, |f| f.tipo);
        if let Some(m) = d
            .modelo
            .filter(|m| marcada || modelo.is_some() && suja_por_contato(m, tipo))
        {
            self.modelos.mapa(m);
        }
        let Self {
            estado: Some(est),
            campos,
            ..
        } = self
        else {
            return Built::default();
        };

        // reconstruída em jogo sem mudar de lugar na cena: continua de onde estava
        let antigo = est.entes.remove(&e.id);
        if let Some(a) = &antigo
            && let Some(c) = a.corpo
        {
            est.donos.remove(&c);
            est.mundo.remover(c);
        }
        let mut antigo = antigo.filter(|a| mesma_pose(&a.autoral, &e.transform));
        let nascente = est.nascendo.remove(&e.id);
        let superficie = match (&mut antigo, &nascente) {
            // o corpo novo nasce com a forma do arquivo; quem reconstrói a amassa de novo
            (Some(a), _) => a.superficie.take().map(|mut s| {
                s.no_colisor = 0.0;
                s
            }),
            (None, Some(n)) => (!n.superficie.intacta()).then(|| Box::new(n.superficie.clone())),
            (None, None) => None,
        };
        // com uma parte a menos (ou só ela), o colisor é o do que sobrou
        let modelo = modelo.map(|m| {
            let apenas = d.modelo.map_or("", |x| x.apenas.as_str());
            let nos = nos_presentes(&m, apenas, superficie.as_deref());
            if nos.iter().all(|x| *x) {
                m
            } else {
                Arc::new(so_a_parte(&m, &nos))
            }
        });
        let t = antigo.as_ref().map_or(e.transform, |a| Transform {
            scale: e.transform.scale,
            ..a.pose
        });

        let mut ente = Ente {
            corpo: None,
            tipo: d.fisica.map_or(TipoCorpo::Estatico, |f| f.tipo),
            autoral: e.transform,
            pose: t,
            repor: antigo.is_some(),
            velocidade: match (&antigo, &nascente) {
                (Some(a), _) => a.velocidade,
                (None, n) => n.as_ref().map_or(Vec3::ZERO, |n| n.velocidade),
            },
            angular: match (&antigo, &nascente) {
                (Some(a), _) => a.angular,
                (None, n) => n.as_ref().map_or(Vec3::ZERO, |n| n.angular),
            },
            partes: Vec::new(),
            campo: None,
            fator_fluido: 1.0,
            vedacao: vedacao_de(d.fisica.and_then(|f| f.vedacao), d.veiculo.is_some()),
            material,
            chaves: Vec::new(),
            particulas: d.fisica.is_none_or(|f| f.particulas && !f.sensor),
            massa: d.personagem.map_or(0.0, |p| p.massa),
            jogavel: None,
            veiculo: None,
            animador: antigo.as_ref().and_then(|a| a.animador.clone()),
            rosto: antigo
                .as_ref()
                .and_then(|a| a.rosto.clone())
                .or_else(|| Rosto::do_modelo(modelo.as_deref()?, hash_bytes(e.id.as_bytes()))),
            espelhado: false,
            encaixe: antigo.as_ref().and_then(|a| a.encaixe.clone()),
            superficie,
            suspenso: false,
            passeia: false,
            submerso: 0.0,
            ligacoes: vec![None; d.juntas().len()],
        };
        let camadas = |padrao: u32| {
            d.fisica.map_or(
                Camadas {
                    membro: padrao,
                    aceita: Camadas::TODAS,
                },
                |f| Camadas {
                    membro: if f.camadas == Camadas::COMUM {
                        padrao
                    } else {
                        f.camadas
                    },
                    aceita: if d.veiculo.is_some() {
                        f.colide_com & !Camadas::DESTROCO
                    } else {
                        f.colide_com
                    },
                },
            )
        };
        let mut built = Built::default();
        if let Some(p) = d.personagem {
            let p = params_personagem(p);
            match Personagem::criar(
                &mut est.mundo,
                &p,
                t.translation,
                Quat::IDENTITY,
                camadas(Camadas::PERSONAGEM),
            ) {
                Ok(j) => {
                    ente.corpo = Some(j.corpo);
                    ente.tipo = TipoCorpo::Cinematico;
                    ente.partes = vec![capsula_do_sim(&p, p.altura)];
                    let velho = antigo.and_then(|a| a.jogavel);
                    let yaw = match &velho {
                        Some(v) => v.yaw,
                        None if w.sim.config.dim == Dim::D2 => -90.0,
                        None => yaw_de(t.rotation * Vec3::NEG_Z),
                    };
                    ente.jogavel = Some(Jogavel {
                        p: j,
                        yaw,
                        pitch: velho.map_or(0.0, |v| v.pitch),
                        olhar_alvo: None,
                        olhar_passo: None,
                        pediu_pulo: false,
                        pulo_passo: None,
                        pulo_solto: true,
                        olhos: p.altura * FRACAO_OLHOS,
                        joelhos: Flexao::default(),
                    });
                }
                Err(x) => avisos.push(format!("personagem sem corpo: {x}")),
            }
        } else if d.fisica.is_some() || d.veiculo.is_some() {
            let padrao = FisicaDef {
                tipo: TipoCorpo::Dinamico,
                ..FisicaDef::default()
            };
            let f = d.fisica.unwrap_or(&padrao);
            // um veículo só anda como corpo dinâmico
            let tipo = if d.veiculo.is_some() {
                TipoCorpo::Dinamico
            } else {
                f.tipo
            };
            ente.tipo = tipo;
            let forma = match (d.modelo, d.sprite) {
                (Some(m), _) => {
                    formas::forma_do_modelo(&f.forma, &m.caminho, modelo.as_deref(), t.scale, tipo)
                }
                (None, Some(s)) => Ok(forma_do_sprite(&f.forma, s, t.scale)),
                (None, None) => Err("sem forma".into()),
            };
            let feito = forma.and_then(|(forma, centro)| {
                let centro = centro + f.centro * t.scale;
                let fiel = d
                    .modelo
                    .filter(|_| ente.particulas)
                    .and_then(|m| {
                        formas::malha_do_campo(
                            &f.forma,
                            &forma,
                            &m.caminho,
                            modelo.as_deref(),
                            t.scale,
                            d2,
                        )
                    })
                    .and_then(|(mut p, tri)| {
                        p.iter_mut().for_each(|v| *v += centro);
                        campos.da_malha(raiz, &p, &tri, d2)
                    });
                // com o casco no lugar da malha, a massa sai do material que existe, não do vão
                let massa = f.massa.or_else(|| {
                    let (_, c) = fiel.as_ref().filter(|_| !d2)?;
                    matches!(forma, Forma::Casco(_)).then(|| c.sim.volume() * params.density)
                });
                let c = est
                    .mundo
                    .criar(&CorpoDesc {
                        movimento: match tipo {
                            TipoCorpo::Estatico => Movimento::Estatico,
                            TipoCorpo::Dinamico => Movimento::Dinamico,
                            TipoCorpo::Cinematico => Movimento::Cinematico,
                        },
                        forma: forma.clone(),
                        centro,
                        posicao: t.translation,
                        rotacao: t.rotation,
                        velocidade: ente.velocidade,
                        angular: ente.angular,
                        massa,
                        densidade: params.density,
                        atrito: f.atrito.unwrap_or(params.friction),
                        quique: f.quique,
                        amortecimento: f.amortecimento,
                        amortecimento_angular: f.amortecimento_angular,
                        gravidade: f.gravidade,
                        sem_rotacao: f.sem_rotacao,
                        sensor: f.sensor,
                        continua: f.continua,
                        previsao: PREVISAO,
                        camadas: camadas(if f.sensor {
                            Camadas::SENSOR
                        } else {
                            Camadas::COMUM
                        }),
                        eventos: true,
                    })
                    .map_err(|x| x.to_string())?;
                Ok((c, forma, centro, fiel))
            });
            match feito {
                Ok((c, forma, centro, fiel)) => {
                    ente.massa = est.mundo.estado(c).map_or(0.0, |s| s.massa);
                    ente.corpo = Some(c);
                    if ente.particulas {
                        let parado = tipo == TipoCorpo::Estatico;
                        ente.partes = formas::partes_do_sim(&forma, centro, parado);
                        // em 2D tudo está no plano: a espessura não conta para caber no campo
                        let chapa = |v: &mut Vec<Collider>, z: f32| {
                            for x in v {
                                if let Collider::Box { center, half, .. } = x {
                                    center.z = 0.0;
                                    half.z = z;
                                }
                            }
                        };
                        if d2 {
                            chapa(&mut ente.partes, 0.0);
                        }
                        if let Some((k, c)) = &fiel {
                            let (cabem, fieis) =
                                formas::dentro_do_campo(std::mem::take(&mut ente.partes), &c.campo);
                            ente.partes = cabem;
                            if !(fieis && parado) || ente.partes.is_empty() {
                                ente.campo = Some(*k);
                            }
                        }
                        if d2 {
                            // parada, grossa: a face mais próxima nunca é a de Z
                            chapa(&mut ente.partes, if parado { 1.0 } else { MEIA_CHAPA });
                            let fino = match &fiel {
                                Some((_, c)) => c.sim.volume(),
                                None => ente.partes.iter().map(formas::volume).sum(),
                            };
                            let area = est.mundo.volume(c);
                            if fino > 0.0 && area > 0.0 {
                                ente.fator_fluido = area / fino;
                            }
                        }
                    }
                    if tipo == TipoCorpo::Estatico {
                        built.colisores = ente.colisores(&t);
                    }
                    if let Some(v) = d.veiculo {
                        ente.veiculo = Some(Veiculo::novo(c, &params_veiculo(v, t.scale)));
                    }
                }
                Err(x) => avisos.push(format!("sem corpo rígido: {x}")),
            }
        }

        if ente.animador.is_none() {
            let clipes: Option<&dyn Clipes> = match (&modelo, d.sprite) {
                (Some(m), _) if !m.clipes.is_empty() => Some(&**m),
                (None, Some(s)) if !s.animacoes.is_empty() => Some(&s.animacoes),
                _ => None,
            };
            if let Some(clipes) = clipes {
                let mut a = Animador::default();
                let inicial = d
                    .animacao
                    .map(|a| a.inicial.as_str())
                    .or(d.sprite.map(|s| s.inicial.as_str()))
                    .unwrap_or_default();
                let nome = if inicial.is_empty() {
                    clipe_do_papel("parado", d.animacao, clipes)
                } else {
                    let achado = clipe_do_papel(inicial, d.animacao, clipes);
                    if achado.is_none() {
                        avisos.push(format!("clipe inicial '{inicial}' não existe"));
                    }
                    achado
                };
                if let Some(n) = nome {
                    let v = d.animacao.map_or(1.0, |a| a.velocidade);
                    a.tocar(&n, v, true, 0.0, false);
                }
                ente.animador = Some(a);
            }
        }
        if let Some(c) = ente.corpo {
            est.donos.insert(c, e.id.clone());
        }
        est.entes.insert(e.id.clone(), ente);
        if !avisos.is_empty() {
            built.aviso = Some(avisos.join("; "));
        }
        built
    }
}

fn capsula_do_sim(p: &ParamsPersonagem, altura: f32) -> Collider {
    Collider::Capsule {
        a: Vec3::Y * p.raio,
        b: Vec3::Y * (altura - p.raio).max(p.raio),
        radius: p.raio,
    }
}

fn forma_do_sprite(f: &FormaColisor, s: &SpriteDef, escala: Vec3) -> (Forma, Vec3) {
    let e = escala.abs();
    let forma = match f {
        FormaColisor::Caixa(m) => Forma::Caixa(*m * e),
        FormaColisor::Esfera(r) => Forma::Esfera(r * e.x.max(e.y)),
        FormaColisor::Capsula(h, r) => Forma::Capsula {
            meia_altura: h * e.y,
            raio: r * e.x,
        },
        FormaColisor::Cilindro(h, r) => Forma::Cilindro {
            meia_altura: h * e.y,
            raio: r * e.x,
        },
        // a imagem não tem malha: o retângulo dela
        FormaColisor::Auto
        | FormaColisor::Convexo
        | FormaColisor::Decomposto
        | FormaColisor::Malha => Forma::Caixa(Vec3::new(
            s.tamanho.x * e.x * 0.5,
            s.tamanho.y * e.y * 0.5,
            0.05,
        )),
    };
    (forma, Vec3::ZERO)
}

impl Ente {
    /// Colisores estáticos do `Sim` nesta pose; guarda as chaves.
    fn colisores(&mut self, t: &Transform) -> Vec<StaticCollider> {
        let v: Vec<StaticCollider> = self
            .partes
            .iter()
            .map(|c| StaticCollider {
                shape: formas::no_mundo(c, t),
                material: self.material,
            })
            .collect();
        self.chaves = v.iter().map(cenario::chave).collect();
        v
    }

    fn movel(&self) -> bool {
        self.jogavel.is_some() || self.tipo != TipoCorpo::Estatico
    }
}

impl Estado {
    fn largar(&mut self, id: &str) {
        self.passos.remove(id);
        if let Some(e) = self.entes.remove(id)
            && let Some(c) = e.corpo
        {
            self.donos.remove(&c);
            self.mundo.remover(c);
        }
    }

    /// Entidades que saíram e poses mudadas por fora desde o último passo.
    fn conferir<G: SceneGame>(&mut self, w: &mut World<G>, dt: f32) {
        let sairam: Vec<String> = self
            .entes
            .keys()
            .filter(|id| {
                !w.defs.get(*id).is_some_and(|d| Def::de(&d.kind).is_some())
                    || !w.entities.contains_key(*id)
            })
            .cloned()
            .collect();
        for id in sairam {
            self.largar(&id);
        }
        let mut refazer = Vec::new();
        let movidas = std::mem::take(&mut w.movidas);
        let passo = w.sim.step_index;
        for (id, e) in &mut self.entes {
            let Some(viva) = w.entities.get_mut(id) else {
                continue;
            };
            if std::mem::take(&mut e.repor) {
                viva.transform = e.pose;
                continue;
            }
            let t = viva.transform;
            if t.scale != e.pose.scale {
                refazer.push(id.clone());
                continue;
            }
            if !t.translation.is_finite() || !t.rotation.is_finite() {
                viva.transform = e.pose;
                continue;
            }
            if mesma_pose(&t, &e.pose) || e.encaixe.is_some() {
                continue;
            }
            let Some(c) = e.corpo else {
                e.pose = t;
                continue;
            };
            if e.tipo == TipoCorpo::Dinamico {
                let giro = t.rotation.angle_between(e.pose.rotation).to_degrees();
                match movidas.get(id) {
                    Some(quem) if giro > GIRO_ESTRANHO => tracing::info!(
                        "rigidos: '{id}' girado {giro:.0} graus por fora da física no passo {passo}, por {quem}"
                    ),
                    None if giro > GIRO_ESTRANHO => {
                        tracing::error!(
                            "rigidos: '{id}' apareceu girado {giro:.0} graus no passo {passo} sem ninguém o \
                             mover; mantida a pose da física"
                        );
                        viva.transform = e.pose;
                        continue;
                    }
                    _ => {}
                }
            }
            let salto = (t.translation - e.pose.translation).length();
            let r = if let Some(j) = &mut e.jogavel {
                j.yaw = if w.sim.config.dim == Dim::D2 {
                    j.yaw
                } else {
                    yaw_de(t.rotation * Vec3::NEG_Z)
                };
                if salto > 1e-3 {
                    j.p.reiniciar();
                    self.mundo.teleportar(c, t.translation, Quat::IDENTITY)
                } else {
                    Ok(())
                }
            } else if e.tipo == TipoCorpo::Cinematico && salto <= SALTO {
                // chega lá no fim deste passo, empurrando
                e.velocidade = (t.translation - e.pose.translation) / dt;
                e.angular = angular_entre(e.pose.rotation, t.rotation, dt);
                continue;
            } else {
                self.mundo.teleportar(c, t.translation, t.rotation)
            };
            if let Err(x) = r {
                tracing::warn!("rigidos: '{id}': {x}");
            }
            e.pose = t;
            if e.tipo == TipoCorpo::Estatico && !e.partes.is_empty() {
                for c in &viva.colisores {
                    if let Some(k) = w.sim.colliders.iter().position(|x| x == c) {
                        w.sim.colliders.remove(k);
                    }
                }
                let novos = e.colisores(&t);
                w.sim.colliders.extend(novos.iter().cloned());
                viva.colisores = novos;
            }
        }
        for id in refazer {
            w.request_rebuild(&id);
            // a definição viva precisa da escala nova para a reconstrução
            if let (Some(d), Some(v)) = (w.defs.get_mut(&id), w.entities.get(&id)) {
                d.transform = v.transform;
            }
            if let (Some(e), Some(v)) = (self.entes.get_mut(&id), w.entities.get(&id)) {
                e.pose.scale = v.transform.scale;
            }
        }
    }

    /// Há chão que não depende de partículas embaixo do ponto.
    fn tem_piso_fixo(&self, c: CorpoId, p: Vec3) -> bool {
        let f = rigid::Filtro::sem(c).com_camadas(Camadas::TODAS & !Camadas::PARTICULAS);
        self.mundo
            .raio(p + Vec3::Y * 0.1, -Vec3::Y, 50.0, &f)
            .is_some()
    }

    fn suspender<G: SceneGame>(&mut self, w: &World<G>) {
        if !w.sim.step_index.is_multiple_of(DECIDE_LOD) {
            return;
        }
        let Some(lod) = w.extension::<LodExtension>() else {
            return;
        };
        let Some(grade) = lod.grid() else {
            return;
        };
        let longe = w.scene.rigidos.unwrap_or(self.projeto).distancia_suspensao;
        let focos = w.lod_foci();
        let ligado = longe > 0.0 && !focos.is_empty();
        let ids: Vec<String> = self.entes.keys().cloned().collect();
        for id in &ids {
            let Some((c, p, antes, solto)) =
                self.entes.get(id).filter(|e| e.movel()).and_then(|e| {
                    Some((
                        e.corpo?,
                        e.pose.translation,
                        e.suspenso,
                        e.encaixe.is_none(),
                    ))
                })
            else {
                continue;
            };
            let perto = focos
                .iter()
                .any(|f| (*f - p).length_squared() < longe * longe);
            // fora do nível ativo as partículas saem do `Sim`: quem se apoiava nelas cairia
            let fora = ligado
                && lod.level(grade.coord_of(p)) != sim_lod::LodLevel::Ativo
                && !(perto && self.tem_piso_fixo(c, p));
            let protegido = w.entities.get(id).is_some_and(|v| {
                v.tags
                    .iter()
                    .any(|t| crate::ext::lod::PLAYER_TAGS.contains(&t.as_str()))
            });
            // quem está agindo (corrida, perseguição, rota) continua: com física se houver piso, ou
            // andando sem ela onde o chão está agregado
            let age = w.entities.get(id).is_some_and(|v| {
                v.tags.iter().any(|t| t == TAG_SEMPRE_ATIVO)
                    || v.props.get(TAG_SEMPRE_ATIVO).is_some_and(Value::truthy)
            }) || comandada(w, id)
                || self.entes.get(id).is_some_and(|e| {
                    e.veiculo.is_some() && !e.suspenso && e.velocidade.length_squared() > 0.25
                });
            let fora = fora && !protegido && !(age && self.tem_piso_fixo(c, p));
            if let Some(e) = self.entes.get_mut(id) {
                e.passeia = fora && age;
            }
            if fora == antes {
                continue;
            }
            let mut volta = None;
            if let Some(e) = self.entes.get_mut(id) {
                e.suspenso = fora;
                if !fora && solto {
                    volta = Some((e.pose, e.velocidade));
                }
            }
            let r = if let Some((mut pose, v)) = volta {
                // o chão pode não ser o de quando saiu: põe em cima dele
                let base = self
                    .mundo
                    .limites(c)
                    .map_or(0.0, |b| (pose.translation.y - b.min.y).max(0.0));
                if let Some(h) = w.ground_height(p.x, p.z)
                    && pose.translation.y < h + base
                    && !self.tem_piso_fixo(c, p)
                {
                    pose.translation.y = h + base;
                }
                let jogavel = self.entes.get(id).is_some_and(|e| e.jogavel.is_some());
                let q = if jogavel {
                    Quat::IDENTITY
                } else {
                    pose.rotation
                };
                let r = self
                    .mundo
                    .ativar(c, true)
                    .and_then(|()| self.mundo.teleportar(c, pose.translation, q));
                match self.entes.get(id).map(|e| e.tipo) {
                    Some(TipoCorpo::Dinamico) => {
                        r.and_then(|()| self.mundo.definir_velocidade(c, v, Vec3::ZERO))
                    }
                    _ => r,
                }
            } else if solto {
                self.mundo.ativar(c, !fora)
            } else {
                Ok(())
            };
            if let Err(x) = r {
                tracing::warn!("rigidos: '{id}': {x}");
            }
        }
    }

    fn ligar_juntas<G: SceneGame>(&mut self, w: &World<G>) {
        let ids: Vec<String> = self
            .entes
            .iter()
            .filter(|(_, e)| !e.ligacoes.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            let Some(defs) = w.defs.get(&id).and_then(|d| Def::de(&d.kind)) else {
                continue;
            };
            for (k, j) in defs.juntas().iter().enumerate() {
                let Some(e) = self.entes.get(&id) else {
                    continue;
                };
                let Some(a) = e.corpo else {
                    continue;
                };
                let atual = e.ligacoes.get(k).cloned().flatten();
                let b = if j.com.is_empty() {
                    match self.ancora {
                        Some(x) => Some(x),
                        None => {
                            let nova = self.mundo.criar(&CorpoDesc {
                                forma: Forma::Esfera(0.01),
                                sensor: true,
                                eventos: false,
                                camadas: Camadas {
                                    membro: 0,
                                    aceita: 0,
                                },
                                ..CorpoDesc::default()
                            });
                            self.ancora = nova.ok();
                            self.ancora
                        }
                    }
                } else {
                    // dentro de um prefab ou região, o id local vale antes do global
                    let irmao = id
                        .rfind(crate::scene::ID_SEPARATOR)
                        .map(|i| format!("{}{}{}", &id[..i], crate::scene::ID_SEPARATOR, j.com));
                    irmao
                        .and_then(|i| self.entes.get(&i))
                        .or_else(|| self.entes.get(&j.com))
                        .and_then(|e| e.corpo)
                };
                let Some(b) = b else {
                    continue;
                };
                if atual.as_ref().is_some_and(|l| (l.a, l.b) == (a, b)) {
                    continue;
                }
                if let Some(l) = atual {
                    self.mundo.soltar(l.junta);
                }
                let (Some(ea), Some(eb)) = (self.mundo.estado(a), self.mundo.estado(b)) else {
                    continue;
                };
                let escala = self.entes.get(&id).map_or(Vec3::ONE, |e| e.pose.scale);
                let ancora_a = j.ancora * escala;
                let ponto = ea.posicao + ea.rotacao * ancora_a;
                let motor = |m: &Option<(f32, f32)>, f: f32| {
                    m.map(|(v, t)| MotorJunta {
                        velocidade: v * f,
                        forca_max: t,
                    })
                };
                let graus = 1f32.to_radians();
                // a junta mede o segundo corpo em relação ao primeiro: esta entidade vai em segundo, para
                // limite e motor positivos a levarem no sentido do eixo
                let no_outro = |e: &Vec3| eb.rotacao.conjugate() * ea.rotacao * *e;
                let (tipo, ancora_b) = match &j.tipo {
                    TipoJuntaDef::Fixa => (TipoJunta::Fixa, ponto),
                    TipoJuntaDef::Dobradica {
                        eixo,
                        limites,
                        motor: m,
                    } => (
                        TipoJunta::Dobradica {
                            eixo: no_outro(eixo),
                            limites: limites.map(|(x, y)| (x * graus, y * graus)),
                            motor: motor(m, graus),
                        },
                        ponto,
                    ),
                    TipoJuntaDef::Trilho {
                        eixo,
                        limites,
                        motor: m,
                    } => (
                        TipoJunta::Trilho {
                            eixo: no_outro(eixo),
                            limites: *limites,
                            motor: motor(m, 1.0),
                        },
                        ponto,
                    ),
                    TipoJuntaDef::Corda(c) => (
                        TipoJunta::Corda { comprimento: *c },
                        if j.com.is_empty() { ponto } else { eb.posicao },
                    ),
                };
                let r = self.mundo.ligar(&JuntaDesc {
                    a: b,
                    b: a,
                    ancora_a: eb.rotacao.conjugate() * (ancora_b - eb.posicao),
                    ancora_b: ancora_a,
                    tipo,
                    colidem: j.colidem,
                });
                match r {
                    Ok(junta) => {
                        if let Some(x) = self.entes.get_mut(&id).and_then(|e| e.ligacoes.get_mut(k))
                        {
                            *x = Some(Ligacao { junta, a, b });
                        }
                    }
                    Err(x) => tracing::warn!("rigidos: junta de '{id}': {x}"),
                }
            }
        }
    }

    /// `contato.mantido` de quem raspa. `h` é o passo rígido.
    fn raspar<G: SceneGame>(&mut self, w: &World<G>, h: f32, emitir: &mut Vec<WorldEvent>) {
        let passo = w.sim.step_index;
        let espera = (RASPA_S / f64::from(w.sim.config.dt)).round().max(1.0) as u64;
        self.raspando
            .retain(|_, p| passo.saturating_sub(*p) < espera);
        for c in self.mundo.contatos_com_forca() {
            let rapidez = c.deslize.length();
            if rapidez < RASPA_MIN || self.raspando.contains_key(&(c.a, c.b)) {
                continue;
            }
            // a origem é quem se move por conta própria; as rodas e os pés não passam por aqui
            let move_se = |c: &CorpoId| {
                let e = self.donos.get(c).and_then(|id| self.entes.get(id));
                e.is_some_and(Ente::movel)
            };
            let (a, b, lado) = if move_se(&c.a) || !move_se(&c.b) {
                (c.a, c.b, 1.0)
            } else {
                (c.b, c.a, -1.0)
            };
            let Some(origem) = self.donos.get(&a) else {
                continue;
            };
            self.raspando.insert((c.a, c.b), passo);
            let alvo = self.entidade_do_corpo(w, b);
            emitir.push(
                WorldEvent::new("contato.mantido", origem, &alvo)
                    .with("pos", c.ponto)
                    .with("normal", c.normal * lado)
                    .with("deslize", c.deslize * lado)
                    .with("velocidade", rapidez)
                    .with("impulso", c.impulso)
                    .with("forca", c.impulso / h.max(1e-6))
                    .with("material", self.material_do_corpo(w, a, c.ponto))
                    .with("material_alvo", self.material_do_corpo(w, b, c.ponto)),
            );
        }
    }

    /// Caixas em volta de quem precisa de chão de partículas.
    fn perto(&self, dt: f32) -> Vec<Perto> {
        self.entes
            .values()
            .filter(|e| e.movel() && !e.suspenso && e.encaixe.is_none() && e.particulas)
            .filter_map(|e| {
                let corpo = self.mundo.limites(e.corpo?)?;
                let mut a = corpo;
                let folga = Vec3::splat(0.4);
                let v = e.velocidade * dt * 2.0;
                a.min = a.min.min(a.min + v) - folga;
                a.max = a.max.max(a.max + v) + folga;
                let h = Vec3::new(e.velocidade.x, 0.0, e.velocidade.z);
                let abre = e.jogavel.is_none()
                    && e.tipo == TipoCorpo::Dinamico
                    && h.length_squared() > ABRE_CAMINHO * ABRE_CAMINHO;
                Some(Perto {
                    zona: a,
                    corpo,
                    avanco: if abre { h * dt } else { Vec3::ZERO },
                })
            })
            .collect()
    }

    fn cenario<G: SceneGame>(&mut self, w: &World<G>, campos: &Campos, dt: f32) {
        let proprios: BTreeSet<u64> = self
            .entes
            .values()
            .flat_map(|e| e.chaves.iter().copied())
            .collect();
        self.cenario
            .atualizar_fixos(&mut self.mundo, &w.sim, &proprios);
        let perto = self.perto(dt);
        // o que está dentro de um recipiente que se move pertence a ele: virar apoio parado travaria o
        // próprio recipiente
        let recipientes: Vec<(Transform, Aabb)> = self
            .entes
            .values()
            .filter(|e| e.movel() && !e.suspenso)
            .filter_map(|e| {
                let c = campos.achar(&e.campo?)?.sim.clone();
                let s = self.mundo.estado(e.corpo?)?;
                let margem = Vec3::splat(c.celula() * 2.0);
                let b = c.caixa();
                Some((
                    Transform {
                        translation: s.posicao,
                        rotation: s.rotacao,
                        scale: Vec3::ONE,
                    },
                    Aabb::new(b.min + margem, b.max - margem),
                ))
            })
            .collect();
        let dormem = w
            .extension::<crate::ext::passagens::PassagensExtension>()
            .map_or_else(Vec::new, |p| p.perto(perto.iter().map(|x| &x.zona)));
        self.cenario
            .atualizar_celulas(&mut self.mundo, &w.sim, &perto, &recipientes, &dormem);
    }

    /// Corpos que se movem, para o `Sim`.
    fn publicar_moveis(&self, sim: &mut sim_core::Sim, campos: &Campos) {
        sim.moveis.clear();
        for (id, e) in &self.entes {
            // malha oca parada também entra: `sim.colliders` não tem campo de distância
            let entra = e.movel() || e.campo.is_some();
            if !entra || !e.particulas || e.suspenso || e.encaixe.is_some() {
                continue;
            }
            let Some((c, s)) = e.corpo.and_then(|c| Some((c, self.mundo.estado(c)?))) else {
                continue;
            };
            let t = Transform {
                translation: s.posicao,
                rotation: s.rotacao,
                scale: Vec3::ONE,
            };
            let dinamico = e.tipo == TipoCorpo::Dinamico;
            let campo = e.campo.and_then(|k| campos.achar(&k)).map(|c| CampoPosto {
                campo: c.sim.clone(),
                posicao: t.translation,
                rotacao: t.rotation,
            });
            let caixa = campo.as_ref().map(|c| {
                let b = c.campo.caixa();
                Collider::Box {
                    center: b.center(),
                    half: b.size() * 0.5,
                    rotation: Quat::IDENTITY,
                }
            });
            // cada pé tem a velocidade dele
            let passo = self.passos.get(id).filter(|_| e.jogavel.is_some());
            for (k, parte) in caixa
                .iter()
                .chain(e.partes.iter().filter(|_| caixa.is_none()))
                .enumerate()
            {
                let propria = passo.and_then(|p| p.velocidades.get(k)).copied();
                let mut m = ColisorMovel {
                    chave: c.0,
                    shape: formas::no_mundo(parte, &t),
                    material: e.material,
                    centro: if dinamico {
                        s.centro_de_massa
                    } else {
                        s.posicao
                    },
                    velocidade: if dinamico {
                        s.velocidade
                    } else {
                        propria.map_or(e.velocidade, |p| p.0)
                    },
                    angular: if dinamico {
                        s.angular
                    } else {
                        propria.map_or(e.angular, |p| p.1)
                    },
                    pe: k > 0 && propria.is_some(),
                    campo: campo.clone(),
                };
                if k > 0 && propria.is_some() {
                    // o pé muda de velocidade a cada passo: parte de onde o passo anterior o deixou e chega aonde está.
                    // Adiantado pela velocidade, ele daria um tranco de até 5 cm, e a gota tocada sairia como bala
                    m.shape = m.em(-sim.config.dt);
                    m.centro -= m.velocidade * sim.config.dt;
                }
                sim.moveis.push(m);
            }
        }
    }

    /// Soma aos corpos o que as partículas fizeram neles.
    fn receber_impulsos(&mut self, sim: &sim_core::Sim, campos: &Campos) {
        let resta = 1.0 - (sim.config.dt / EMBATE_DURA).min(1.0);
        self.embates.retain(|_, v| {
            *v *= resta;
            v.length_squared() > 0.01
        });
        for i in &sim.impulsos {
            let c = CorpoId(i.chave);
            let Some(id) = self.donos.get(&c).cloned() else {
                continue;
            };
            let Some(e) = self.entes.get_mut(&id) else {
                continue;
            };
            e.submerso = i.submerso;
            if e.tipo != TipoCorpo::Dinamico || e.jogavel.is_some() {
                continue;
            }
            // apoiado numa célula de partículas, o contato com elas já está no mundo rígido. O que falta é a
            // carga: os grãos dentro de um recipiente pesam nele mesmo que ele encoste em areia de fora
            let apoiado = self
                .mundo
                .contatos(c)
                .iter()
                .any(|o| self.cenario.de_particulas(*o));
            let s = self.mundo.estado(c);
            let (solido, torque_solido) = if apoiado {
                // a mesma caixa que separa o que é do recipiente do que é chão (`cenario`)
                let caixa = e.campo.and_then(|k| campos.achar(&k)).map(|x| {
                    let (b, m) = (x.sim.caixa(), Vec3::splat(x.sim.celula() * 2.0));
                    Aabb::new(b.min + m, b.max - m)
                });
                let (carga, torque) = match (s, caixa) {
                    (Some(s), Some(b)) => peso_da_carga(sim, &s, b),
                    _ => (Vec3::ZERO, Vec3::ZERO),
                };
                // o que está na frente dele não é chão, e freia
                let freio = match s {
                    Some(s) => freio_do_caminho(i.impulso - i.fluido, &s),
                    None => Vec3::ZERO,
                };
                (carga + freio, torque)
            } else {
                let (v, m) = s.map_or((Vec3::ZERO, 0.0), |s| (s.velocidade, s.massa));
                let solido = i.impulso - i.fluido;
                let embate = self.embates.get(&c).copied().unwrap_or(Vec3::ZERO);
                let k = parte_que_cabe(sim, &self.mundo, c, solido, v, m, embate);
                // só o que o corpo leva contra os grãos: o que eles trazem é deles
                let n = solido.normalize_or_zero();
                let entra = n * v.dot(n).min(0.0);
                if entra.length_squared() > embate.length_squared() {
                    self.embates.insert(c, entra);
                }
                // o torque dos sólidos encolhe junto
                (solido * k, (i.torque - i.torque_fluido) * k)
            };
            // em 2D, só o líquido precisa da escala: o contato já é partícula a partícula
            let k = e.fator_fluido;
            // o que não é vedado enche: perde empuxo, não o arrasto
            let (veda, vaza) = (e.vedacao, 1.0 - e.vedacao);
            let fluido = (i.fluido - i.empuxo * vaza) * k;
            let torque_fluido = (i.torque_fluido - i.torque_empuxo * vaza) * k;
            let reacao = rigid::Reacao {
                rigidez: i.rigidez * k * veda,
                rigidez_giro: i.rigidez_giro * (k * veda),
                amortecimento: i.amortecimento * k,
                amortecimento_giro: i.amortecimento_giro * k,
            };
            let h = if i.passo > 0.0 {
                i.passo
            } else {
                sim.config.dt
            };
            let ha = |a: Vec3, b: Vec3| a.length_squared() + b.length_squared() >= 1e-12;
            let mut r = Ok(());
            if ha(solido, torque_solido) {
                r = self
                    .mundo
                    .impulso(c, solido, None)
                    .and_then(|()| self.mundo.impulso_angular(c, torque_solido));
            }
            if ha(fluido, torque_fluido) {
                r = r.and_then(|()| {
                    self.mundo
                        .impulso_implicito(c, fluido, torque_fluido, &reacao, h)
                });
            }
            if let Err(x) = r {
                tracing::warn!("rigidos: '{id}': impulso das partículas: {x}");
            }
        }
    }
}

/// [`FisicaDef::vedacao`] que vale: a pedida ou o padrão.
fn vedacao_de(pedida: Option<f32>, veiculo: bool) -> f32 {
    let padrao = if veiculo { VEDACAO_VEICULO } else { 1.0 };
    pedida
        .filter(|v| v.is_finite())
        .unwrap_or(padrao)
        .clamp(0.0, 1.0)
}

/// Peso, num passo, das partículas sólidas soltas de um recipiente, com a caixa no espaço dele: impulso e
/// impulso angular em torno do centro de massa.
fn peso_da_carga(sim: &sim_core::Sim, s: &rigid::EstadoCorpo, caixa: Aabb) -> (Vec3, Vec3) {
    let p = &sim.particles;
    let t = Transform {
        translation: s.posicao,
        rotation: s.rotacao,
        scale: Vec3::ONE,
    };
    let centro = s.posicao + s.rotacao * caixa.center();
    let (mut impulso, mut torque) = (Vec3::ZERO, Vec3::ZERO);
    for i in sim.neighbors_within(centro, caixa.size().length()) {
        let k = i as usize;
        if p.phase[k] != sim_core::Phase::Solid || p.escoa(i) || p.inv_mass[k] == 0.0 {
            continue;
        }
        if cenario::da_carga(&t, &caixa, p.pos[k], p.radius[k]) {
            let j = sim.config.gravity * (sim.config.dt / p.inv_mass[k]);
            impulso += j;
            torque += (p.pos[k] - s.centro_de_massa).cross(j);
        }
    }
    (impulso, torque)
}

/// Fração do impulso das partículas que um corpo pode receber. O `Sim` o calcula como se o corpo tivesse massa
/// infinita; num corpo leve, inteiro, ele viraria uma explosão. Um contato não dá mais que a velocidade com que
/// os dois lados se aproximam, e o que os grãos trazem se reparte: o corpo sai, no máximo, com a velocidade que ele
/// e os que vêm mais depressa que ele teriam seguindo juntos. A que os grãos ganharam do próprio corpo (`embate`)
/// não conta: devolvida, ela cresceria a cada troca entre a areia de fora e a carga, até lançar o corpo.
fn parte_que_cabe(
    sim: &sim_core::Sim,
    mundo: &MundoRigido,
    c: CorpoId,
    impulso: Vec3,
    v: Vec3,
    massa: f32,
    embate: Vec3,
) -> f32 {
    let l = impulso.length();
    let peso = sim.config.gravity.length() * sim.config.dt;
    if massa <= 0.0 || l <= massa * peso {
        return 1.0;
    }
    let n = impulso / l;
    let esmagou = -embate.dot(n) > EMBATE_MIN;
    // quem já vai com eles só ganha a diferença
    let foge = v.dot(n).max(0.0);
    let (mut gas, mut graos, mut embalo) = (0.0f32, 0.0f32, 0.0f32);
    // quantidade de movimento desses grãos, e a de todos os de perto com a massa deles
    let mut leva = Vec3::ZERO;
    let mut todos = (Vec3::ZERO, 0.0f32);
    let mut na_areia = false;
    if let Some(b) = mundo.limites(c) {
        let p = &sim.particles;
        let r = b.size().length() * 0.5 + 0.2;
        for i in sim.neighbors_within(b.center(), r) {
            if p.escoa(i) {
                continue;
            }
            let k = i as usize;
            let vem = p.vel[k].dot(n);
            if p.phase[k] == sim_core::Phase::Gas {
                gas = gas.max(vem);
            } else if p.inv_mass[k] > 0.0 {
                na_areia = true;
                todos.0 += p.vel[k] / p.inv_mass[k];
                todos.1 += 1.0 / p.inv_mass[k];
                if !esmagou && vem > foge {
                    leva += p.vel[k] / p.inv_mass[k];
                    graos += 1.0 / p.inv_mass[k];
                    embalo += (vem - foge) / p.inv_mass[k];
                }
            }
        }
    }
    let mut juntos = embalo / (massa + graos);
    // o empurrão de través (um grão que aperta de cima, na quina) não leva o corpo a passar deles no rumo em que vão
    if let Some(rumo) = leva.try_normalize()
        && n.dot(rumo) > 1e-3
    {
        juntos = juntos.min((leva.length() / graos - v.dot(rumo)).max(0.0) / n.dot(rumo));
    }
    let contra = (-v.dot(n)).max(0.0);
    // correndo por dentro da areia, ela não é parede: leva a parte dela
    let h = Vec3::new(v.x, 0.0, v.z).length();
    let freia = if n.y.abs() < 0.5 && h > ABRE_CAMINHO && contra > h * 0.5 {
        contra * parte_dos_levados(l, contra, massa)
    } else {
        contra
    };
    // a areia segura o corpo, mas não o acelera a cada passo nem o levanta no embate; o que pesa nele empurra
    // sempre, também quando ele já desce
    let apoio = if !na_areia || n.dot(sim.config.gravity) > 0.0 {
        2.0 * peso
    } else if contra > EMBATE_MIN {
        0.0
    } else {
        (2.0 * peso - foge).max(0.0)
    };
    // nem o peso do que está em cima, de través, empurra para a frente quem já corre mais que a areia
    let lado = Vec3::new(n.x, 0.0, n.z);
    let corre = v.dot(lado);
    let apoio = if corre > ABRE_CAMINHO * lado.length() && corre * todos.1 > todos.0.dot(lado) {
        0.0
    } else {
        apoio
    };
    let cabe = (freia + gas + juntos + apoio) * massa;
    (cabe / l).min(1.0)
}

/// Freio de um corpo que corre por dentro da areia. O impulso do `Sim`, com o corpo de massa infinita, o pararia
/// de uma vez: ele perde só o que os grãos que vão com ele tomam do embalo, e nunca é jogado para trás.
fn freio_do_caminho(impulso: Vec3, s: &rigid::EstadoCorpo) -> Vec3 {
    let h = Vec3::new(s.velocidade.x, 0.0, s.velocidade.z);
    let v = h.length();
    if v <= ABRE_CAMINHO || s.massa <= 0.0 {
        return Vec3::ZERO;
    }
    let d = h / v;
    let contra = -impulso.dot(d);
    if contra <= 0.0 {
        return Vec3::ZERO;
    }
    -d * contra.min(v * s.massa * parte_dos_levados(contra, v, s.massa))
}

/// Do embalo de um corpo que vai a `v` contra grãos, a parte que fica com eles. O `Sim` deu a eles `impulso` como se
/// o corpo não perdesse velocidade: é a massa que passou a ir com ele.
fn parte_dos_levados(impulso: f32, v: f32, massa: f32) -> f32 {
    let levados = impulso / v.max(1e-3);
    levados / (massa + levados)
}

fn angular_entre(de: Quat, para: Quat, dt: f32) -> Vec3 {
    let mut q = para * de.conjugate();
    if q.w < 0.0 {
        q = -q;
    }
    q.to_scaled_axis() / dt
}

/// Fração da altura dentro de líquido e a velocidade média dele em volta de uma cápsula de pé.
fn liquido(sim: &sim_core::Sim, pes: Vec3, altura: f32, raio: f32) -> (f32, Vec3) {
    let centro = pes + Vec3::Y * altura * 0.5;
    let p = &sim.particles;
    let (mut topo, mut v, mut n) = (f32::MIN, Vec3::ZERO, 0u32);
    for i in sim.neighbors_within(centro, altura * 0.5 + raio + 0.4) {
        let k = i as usize;
        if !p.escoa(i) {
            continue;
        }
        let d = p.pos[k] - pes;
        if d.x.hypot(d.z) > raio + 0.3 || d.y < -0.2 || d.y > altura + 0.2 {
            continue;
        }
        topo = topo.max(d.y + p.radius[k]);
        v += p.vel[k];
        n += 1;
    }
    if n < 3 {
        return (0.0, Vec3::ZERO);
    }
    ((topo / altura).clamp(0.0, 1.0), v / n as f32)
}

/// A entidade tem uma ação de movimento valendo.
fn comandada<G: SceneGame>(w: &World<G>, id: &str) -> bool {
    let a = w.acoes.get(id);
    let dt = w.sim.config.dt.max(1e-4);
    acao(a, "mover").is_some_and(|m| {
        let vale = numero(&m.params, "duracao_s")
            .filter(|d| *d > 0.0)
            .is_none_or(|d| w.sim.step_index < m.passo + (d / dt).ceil() as u64);
        vale && (m.eixo.length_squared() > 1e-6
            || m.valor.abs() > 0.01
                && m.params
                    .get("direcao")
                    .and_then(Value::as_vec3)
                    .is_some_and(|d| d.length_squared() > 1e-6))
    }) || valor(a, "acelerar").abs() > 0.01
}

/// Um passo sem física de quem está suspenso num lugar sem chão carregado: mantém a altura e segue o
/// comando na velocidade que teria. Barato, e o bastante para a corrida e a perseguição continuarem.
fn passear(
    e: &mut Ente,
    d: &Def<'_>,
    personagem: Option<EntradaPersonagem>,
    v: EntradaVeiculo,
    dt: f32,
) {
    if let (Some(x), Some(p)) = (personagem, d.personagem) {
        let vmax = if x.agachar {
            p.agachado
        } else if x.correr {
            p.corrida
        } else {
            p.velocidade
        };
        e.velocidade = x.direcao.clamp_length_max(1.0) * vmax;
        if e.velocidade.length_squared() > 0.04 {
            e.pose.rotation = rotacao_do_yaw(yaw_de(e.velocidade));
        }
        if let Some(j) = &mut e.jogavel {
            j.p.velocidade = e.velocidade;
        }
    } else if let Some(def) = d.veiculo {
        let massa = e.massa.max(1.0);
        let frente = e.pose.rotation * Vec3::NEG_Z;
        let antes = e.velocidade.dot(frente);
        let forca = v.acelerar.clamp(-1.0, 1.0) * def.forca_motor
            - antes.signum() * v.frear.clamp(0.0, 1.0) * def.forca_freio;
        let agora =
            (antes + forca / massa * dt).clamp(-def.velocidade_max * 0.3, def.velocidade_max);
        // raio da curva pela distância entre eixos, com a direção mais curta em alta velocidade
        let (a, b) = def.rodas.iter().fold((f32::MAX, f32::MIN), |(a, b), r| {
            (a.min(r.posicao.z), b.max(r.posicao.z))
        });
        let eixos = (b - a).max(0.5);
        let rapidez = (agora.abs() / def.velocidade_max.max(1.0)).min(1.0);
        let angulo =
            v.virar.clamp(-1.0, 1.0) * def.angulo_max.to_radians() * (1.0 - 0.65 * rapidez);
        // a aderência limita a curva
        let guinada = (agora / eixos * angulo.tan()).clamp(
            -def.aderencia * 9.81 / agora.abs().max(1.0),
            def.aderencia * 9.81 / agora.abs().max(1.0),
        );
        let f = Vec3::new(frente.x, 0.0, frente.z).normalize_or(Vec3::NEG_Z);
        e.pose.rotation =
            Quat::from_rotation_y((-f.x).atan2(-f.z)) * Quat::from_rotation_y(-guinada * dt);
        e.velocidade = e.pose.rotation * Vec3::NEG_Z * agora;
        if let Some(x) = &mut e.veiculo {
            x.velocidade = agora;
        }
    } else {
        return;
    }
    e.velocidade.y = 0.0;
    e.pose.translation += e.velocidade * dt;
}

/// O que se pede a um personagem neste passo.
fn entrada_do_personagem<G: SceneGame>(
    w: &World<G>,
    id: &str,
    j: &mut Jogavel,
    dt: f32,
) -> EntradaPersonagem {
    let a = w.acoes.get(id);
    let passo = w.sim.step_index;
    let mut e = EntradaPersonagem {
        correr: valor(a, "correr") > 0.5,
        agachar: valor(a, "agachar") > 0.5,
        subir: valor(a, "subir"),
        pular: std::mem::take(&mut j.pediu_pulo),
        ..EntradaPersonagem::default()
    };
    // `pular` escrito direto nas ações (navegação, IA) não passa por `on_input`
    if let Some(p) = acao(a, "pular")
        && p.valor > 0.5
        && j.pulo_passo.is_none_or(|x| p.passo > x)
    {
        j.pulo_passo = Some(p.passo);
        e.pular = true;
    }
    if let Some(alvo) = &j.olhar_alvo {
        match w.entity_position(alvo).zip(w.entity_position(id)) {
            Some((q, eu)) => {
                let d = q - eu;
                j.yaw = yaw_de(d);
                j.pitch = -d.y.atan2(d.x.hypot(d.z)).to_degrees();
            }
            None => j.olhar_alvo = None,
        }
    }
    if let Some(m) = acao(a, "mover") {
        let vale = numero(&m.params, "duracao_s")
            .filter(|d| *d > 0.0)
            .is_none_or(|d| passo < m.passo + (d / dt.max(1e-4)).round().max(1.0) as u64);
        if vale {
            e.correr |= liga(&m.params, "correr");
            e.agachar |= liga(&m.params, "agachar");
            let mult = numero(&m.params, "velocidade").unwrap_or(1.0).max(0.0);
            e.direcao = match m.params.get("direcao").and_then(Value::as_vec3) {
                Some(d) => Vec3::new(d.x, 0.0, d.z) * mult,
                // a navegação anda sempre para a frente do olhar
                None if w.sim.config.dim == Dim::D2 => {
                    let frente = if liga(&m.params, "nav") {
                        direcao(j.yaw).x * m.eixo.y
                    } else {
                        0.0
                    };
                    Vec3::X * (m.eixo.x + frente) * mult
                }
                None => {
                    let f = direcao(j.yaw);
                    (f * m.eixo.y + Vec3::new(-f.z, 0.0, f.x) * m.eixo.x) * mult
                }
            };
            if !e.direcao.is_finite() {
                e.direcao = Vec3::ZERO;
            }
        }
    }
    e
}

impl RigidosExtension {
    /// Antes do `Sim`: o cenário para o mundo rígido e os corpos que se movem para o `Sim`.
    fn preparar<G: SceneGame>(&mut self, w: &mut World<G>) {
        let Some(est) = &mut self.estado else {
            return;
        };
        let dt = w.sim.config.dt;
        est.mundo.definir_gravidade(w.sim.config.gravity);
        est.conferir(w, dt.max(1e-4));
        if est.entes.is_empty() {
            w.sim.moveis.clear();
            return;
        }
        est.suspender(w);
        est.cenario(w, &self.campos, dt);
        est.ligar_juntas(w);
        est.publicar_moveis(&mut w.sim, &self.campos);
    }

    /// Depois do `Sim`: o passo rígido, os eventos e a animação.
    fn avancar<G: SceneGame>(&mut self, w: &mut World<G>) {
        let Some(est) = &mut self.estado else {
            return;
        };
        if est.entes.is_empty() {
            return;
        }
        let dt = w.sim.config.dt;
        if dt <= 0.0 {
            return;
        }
        // `olhar` escrito direto nas ações (navegação) não passa por `on_input`
        let olhares: Vec<(String, ValueMap)> = est
            .entes
            .iter_mut()
            .filter_map(|(id, e)| {
                let j = e.jogavel.as_mut()?;
                let o = acao(w.acoes.get(id), "olhar")?;
                if j.olhar_passo.is_some_and(|p| o.passo <= p)
                    || o.params.contains_key("delta_yaw")
                    || o.params.contains_key("delta_pitch")
                {
                    return None;
                }
                j.olhar_passo = Some(o.passo);
                Some((id.clone(), o.params.clone()))
            })
            .collect();
        for (id, p) in olhares {
            self.olhar(w, &id, &p);
        }
        let Some(est) = &mut self.estado else {
            return;
        };
        let mut emitir: Vec<WorldEvent> = Vec::new();
        est.receber_impulsos(&w.sim, &self.campos);
        let antes: BTreeMap<CorpoId, Vec3> = est
            .entes
            .values()
            .filter(|e| e.tipo == TipoCorpo::Dinamico)
            .filter_map(|e| Some((e.corpo?, est.mundo.estado(e.corpo?)?.velocidade)))
            .collect();

        let rotacoes: BTreeMap<CorpoId, (Quat, f32)> = antes
            .keys()
            .filter_map(|c| {
                let s = est.mundo.estado(*c)?;
                Some((*c, (s.rotacao, s.angular.length())))
            })
            .collect();

        // comandos do passo
        let mut personagens: Vec<(String, ParamsPersonagem, EntradaPersonagem)> = Vec::new();
        let mut veiculos: Vec<(String, ParamsVeiculo, EntradaVeiculo)> = Vec::new();
        let mut cinematicos: Vec<(CorpoId, Transform, Transform)> = Vec::new();
        let entrada_do_veiculo = |id: &str| {
            let a = w.acoes.get(id);
            EntradaVeiculo {
                acelerar: valor(a, "acelerar"),
                virar: valor(a, "virar"),
                frear: valor(a, "frear").max(valor(a, "freio_mao")),
            }
        };
        let mut passeios: Vec<(String, Transform)> = Vec::new();
        for (id, e) in &mut est.entes {
            if e.suspenso && !e.passeia || e.encaixe.is_some() {
                continue;
            }
            let Some(d) = w.defs.get(id).and_then(|d| Def::de(&d.kind)) else {
                continue;
            };
            if e.suspenso {
                let vivo = w.entities.get(id).is_some_and(|v| v.vivo);
                if vivo && w.sim.config.dim == Dim::D3 {
                    let x = e
                        .jogavel
                        .as_mut()
                        .map(|j| entrada_do_personagem(w, id, j, dt));
                    passear(e, &d, x, entrada_do_veiculo(id), dt);
                    passeios.push((id.clone(), e.pose));
                }
                continue;
            }
            if let (Some(j), Some(p)) = (&mut e.jogavel, d.personagem) {
                let p = params_personagem(p);
                let mut x = entrada_do_personagem(w, id, j, dt);
                (x.submerso, x.correnteza) =
                    liquido(&w.sim, e.pose.translation, j.p.altura(&p), p.raio);
                let rio = w.extension::<crate::ext::rio::RioExtension>();
                if let Some((s, v)) =
                    rio.and_then(|r| r.molhado(e.pose.translation, j.p.altura(&p)))
                    && s > x.submerso
                {
                    (x.submerso, x.correnteza) = (s, v);
                }
                e.submerso = x.submerso;
                if w.entities.get(id).is_some_and(|v| !v.vivo) {
                    x = EntradaPersonagem {
                        submerso: x.submerso,
                        correnteza: x.correnteza,
                        ..EntradaPersonagem::default()
                    };
                }
                personagens.push((id.clone(), p, x));
            } else if let (Some(_), Some(v)) = (&e.veiculo, d.veiculo) {
                let mut p = params_veiculo(v, e.pose.scale);
                let mut x = entrada_do_veiculo(id);
                if let (Some(s), Some(m)) = (&e.superficie, d.modelo)
                    && let (Some(modelo), Some(mapa)) =
                        (self.modelos.achar(m), self.modelos.achar_mapa(m))
                {
                    for (r, def) in p.rodas.iter_mut().zip(&v.rodas) {
                        if let Some(k) = def.no.as_deref().and_then(|n| modelo.no(n)) {
                            r.aderencia = s.aderencia_da_roda(mapa, mapa.grupo_do_no(k));
                        }
                    }
                }
                if let (Some(dano), Some(s)) = (&v.dano, &e.superficie) {
                    let (forca, velocidade, puxa) = s.efeito_no_veiculo(dano);
                    p.forca_motor *= forca;
                    p.velocidade_max *= velocidade;
                    // o volante continua mandando: a puxada soma e o total não passa do batente
                    x.virar = (x.virar + puxa / v.angulo_max.max(1.0)).clamp(-1.0, 1.0);
                }
                veiculos.push((id.clone(), p, x));
            } else if e.tipo == TipoCorpo::Cinematico
                && let (Some(c), Some(v)) = (e.corpo, w.entities.get(id))
            {
                if mesma_pose(&v.transform, &e.pose) {
                    e.velocidade = Vec3::ZERO;
                    e.angular = Vec3::ZERO;
                } else {
                    cinematicos.push((c, e.pose, v.transform));
                    e.pose = v.transform;
                }
            }
        }

        for (id, pose) in passeios {
            if let Some(v) = w.entities.get_mut(&id) {
                v.transform = pose;
            }
        }

        let n = rigid::subpassos(dt);
        let h = dt / n as f32;
        let mut eventos: Vec<EventoRigido> = Vec::new();
        let mut choques: Vec<rigid::Choque> = Vec::new();
        let inicio: BTreeMap<String, Vec3> = personagens
            .iter()
            .filter_map(|(id, ..)| Some((id.clone(), est.entes.get(id)?.pose.translation)))
            .collect();
        for k in 1..=n {
            for (c, de, ate) in &cinematicos {
                let f = k as f32 / n as f32;
                let r = est.mundo.mover_para(
                    *c,
                    de.translation.lerp(ate.translation, f),
                    de.rotation.slerp(ate.rotation, f),
                );
                if let Err(x) = r {
                    tracing::warn!("rigidos: cinemático: {x}");
                }
            }
            for (id, p, x) in &mut personagens {
                let Some(j) = est.entes.get_mut(id).and_then(|e| e.jogavel.as_mut()) else {
                    continue;
                };
                match j.p.atualizar(&mut est.mundo, p, x, h) {
                    Ok(v) => {
                        let (k, prepara) = (&mut j.joelhos, j.p.preparo.is_some());
                        k.avancar(h);
                        if v.pulou {
                            k.entrar(if k.fase == Fase::Preparo {
                                Fase::Saida
                            } else {
                                Fase::Parada
                            });
                        } else if prepara && k.fase != Fase::Preparo {
                            k.entrar(Fase::Preparo);
                        } else if !prepara && k.fase == Fase::Preparo {
                            k.entrar(Fase::Parada);
                        } else if let Some(q) = v.pousou.filter(|_| !prepara) {
                            k.pousar(q);
                        }
                        if v.pulou {
                            emitir.push(WorldEvent::new("personagem.pulou", id, ""));
                        }
                        if let Some(q) = v.pousou {
                            emitir.push(
                                WorldEvent::new("personagem.pousou", id, "").with("velocidade", q),
                            );
                        }
                    }
                    Err(e) => tracing::warn!("rigidos: personagem '{id}': {e}"),
                }
                // o aperto vale para um subpasso só
                x.pular = false;
            }
            for (id, p, x) in &veiculos {
                let Some(v) = est.entes.get_mut(id).and_then(|e| e.veiculo.as_mut()) else {
                    continue;
                };
                match v.atualizar(&mut est.mundo, p, x, h) {
                    Ok(true) => emitir.push(WorldEvent::new("veiculo.desvirou", id, "")),
                    Ok(false) => {}
                    Err(e) => tracing::warn!("rigidos: veículo '{id}': {e}"),
                }
            }
            eventos.extend(est.mundo.passo(h));
            choques.extend(est.mundo.choques().iter().cloned());
        }
        for (id, p, _) in &veiculos {
            if let Some(v) = est.entes.get_mut(id).and_then(|e| e.veiculo.as_mut()) {
                v.assentar(&mut est.mundo, p);
            }
        }
        reagir(est, &mut w.sim, &antes, dt);
        est.joelhos = est
            .entes
            .iter()
            .filter_map(|(id, e)| {
                let j = e.jogavel.as_ref()?;
                let x = (j.p.preparo, j.joelhos);
                (x != (None, Flexao::default())).then(|| (id.clone(), x))
            })
            .collect();

        // poses
        let d2 = w.sim.config.dim == Dim::D2;
        let fundo = w.sim.config.bounds.map_or(-1000.0, |b| b.min.y) - FUNDO;
        let mut perdidos = Vec::new();
        let focos = w.sim_foci();
        let passada = w.game.passada();
        let mut pisadas: BTreeMap<String, Vec<Pisada>> = BTreeMap::new();
        for (id, e) in &mut est.entes {
            let Some(c) = e.corpo.filter(|_| e.encaixe.is_none() && !e.suspenso) else {
                continue;
            };
            if !e.movel() {
                continue;
            }
            let Some(mut s) = est.mundo.estado(c) else {
                continue;
            };
            let Some(viva) = w.entities.get_mut(id) else {
                continue;
            };
            // sentinela: a rotação não anda mais que o giro permite, a não ser ao desvirar
            if let Some((q, giro)) = rotacoes.get(&c) {
                let andou = s.rotacao.angle_between(*q);
                let max = giro.max(s.angular.length()) * dt * 1.5 + 0.2;
                let desvirou = || {
                    emitir
                        .iter()
                        .any(|e| e.tipo == "veiculo.desvirou" && e.origem == *id)
                };
                if (andou.is_nan() || andou > max) && !desvirou() {
                    tracing::error!(
                        "rigidos: '{id}' girou {:.0} graus no passo {} com giro de {:.2} rad/s; mantida a \
                         rotação anterior",
                        andou.to_degrees(),
                        w.sim.step_index,
                        s.angular.length()
                    );
                    s.rotacao = *q;
                    if let Err(x) = est.mundo.teleportar(c, s.posicao, *q) {
                        tracing::error!("rigidos: '{id}': {x}");
                    }
                }
            }
            if let Some(j) = &mut e.jogavel {
                let real = inicio.get(id).map_or(Vec3::ZERO, |i| (s.posicao - *i) / dt);
                e.velocidade = real;
                e.pose.translation = s.posicao;
                let def = w.defs.get(id).and_then(|d| Def::de(&d.kind));
                let p = def.and_then(|d| d.personagem);
                if let Some(p) = p {
                    let alvo = j.p.altura(&params_personagem(p)) * FRACAO_OLHOS;
                    j.olhos += (alvo - j.olhos) * (1.0 - 1.0 / (1.0 + 14.0 * dt));
                }
                let v = Vec3::new(j.p.velocidade.x, 0.0, j.p.velocidade.z);
                let anda = v.length_squared() > 0.04;
                if d2 {
                    if anda {
                        e.espelhado = v.x < 0.0;
                        j.yaw = yaw_de(v);
                    }
                    // um modelo em cena 2D vira de lado; o sprite só espelha
                    if e.animador.is_none() || viva.tipo == "modelo" {
                        e.pose.rotation = rotacao_do_yaw(if e.espelhado { 90.0 } else { -90.0 });
                    }
                    if viva.tipo == "sprite" {
                        e.pose.rotation = Quat::IDENTITY;
                    }
                } else {
                    let ao_andar = p.is_none_or(|p| p.gira_ao_andar);
                    let alvo = if ao_andar {
                        anda.then(|| rotacao_do_yaw(yaw_de(v)))
                    } else {
                        Some(rotacao_do_yaw(j.yaw))
                    };
                    if let Some(q) = alvo {
                        e.pose.rotation = if ao_andar {
                            let max = 12.0 * dt;
                            let ang = e.pose.rotation.angle_between(q);
                            if ang <= max {
                                q
                            } else {
                                e.pose.rotation.slerp(q, max / ang).normalize()
                            }
                        } else {
                            q
                        };
                    }
                }
                if let Some(p) = p {
                    let params = params_personagem(p);
                    let altura = j.p.altura(&params);
                    let inteiro = capsula_do_sim(&params, altura);
                    let perto =
                        focos.is_empty() || focos.iter().any(|f| f.distance(s.posicao) < PES_LONGE);
                    if !viva.vivo || j.p.nadando || !perto {
                        e.partes = vec![inteiro];
                        est.passos.remove(id);
                    } else {
                        let chao =
                            j.p.apoio
                                .and_then(|a| est.mundo.estado(a))
                                .map_or(Vec3::ZERO, |a| {
                                    a.velocidade + a.angular.cross(s.posicao - a.centro_de_massa)
                                });
                        let corpo = passo::Corpo {
                            pos: s.posicao,
                            vel: real - chao,
                            chao,
                            frente: if d2 {
                                Vec3::X * if e.espelhado { -1.0 } else { 1.0 }
                            } else {
                                (e.pose.rotation * Vec3::NEG_Z)
                                    .with_y(0.0)
                                    .normalize_or(Vec3::NEG_Z)
                            },
                            normal: j.p.normal,
                            no_chao: j.p.no_chao,
                            plano: d2,
                        };
                        let m = Medidas::da_cena(altura, p.pes.as_ref(), passada);
                        let passo = est.passos.entry(id.clone()).or_default();
                        let v = passo.ciclo.avancar(&m, &corpo, dt);
                        for x in &v {
                            emitir.push(
                                WorldEvent::new("personagem.pisou", id, "")
                                    .with("pe", x.pe as i64)
                                    .with("pos", x.pos)
                                    .with("rumo", corpo.frente)
                                    .with("velocidade", x.vel),
                            );
                        }
                        if !v.is_empty() {
                            pisadas.insert(id.clone(), v);
                        }
                        let baixo = altura * passo::JOELHO + params.raio;
                        let tronco = Collider::Capsule {
                            a: Vec3::Y * baixo.min(altura - params.raio),
                            b: Vec3::Y * (altura - params.raio),
                            radius: params.raio,
                        };
                        (e.partes, passo.velocidades) =
                            std::iter::once((tronco, (real, Vec3::ZERO)))
                                .chain(passo.ciclo.formas(&m, &corpo))
                                .unzip();
                    }
                }
            } else {
                e.pose.translation = s.posicao;
                e.pose.rotation = s.rotacao;
                if e.tipo == TipoCorpo::Dinamico {
                    e.velocidade = s.velocidade;
                    e.angular = s.angular;
                }
            }
            viva.transform = e.pose;
            if e.pose.translation.y < fundo && e.jogavel.is_none() {
                perdidos.push(id.clone());
            }
        }
        for id in perdidos {
            emitir.push(WorldEvent::new("entity.lost", &id, "").with("motivo", "caiu do mundo"));
            est.largar(&id);
            w.despawn_entity(&id);
        }

        for ev in &eventos {
            if let Some(x) = traduzir(est, w, ev) {
                emitir.push(x);
            }
        }
        for e in emitir.iter_mut().filter(|e| e.tipo == "personagem.pisou") {
            let apoio = (est.entes.get(&e.origem))
                .and_then(|x| x.jogavel.as_ref())
                .and_then(|j| j.p.apoio);
            if let Some(p) = e.dados.get("pos").and_then(Value::as_vec3) {
                let c = pisado::chao(est, w, p, apoio);
                *e = c.em(std::mem::replace(e, WorldEvent::new("", "", "")));
            }
        }
        pisado::rodas(est, w, &mut emitir);
        est.raspar(w, h, &mut emitir);
        self.bater(w, &choques);
        self.refazer_colisores(w);
        self.trocar_por_contato(w, dt, &pisadas);
        self.cuidar_das_pecas(w);
        self.animar(w, dt, &mut emitir);
        self.encaixar_todos(w);
        for e in emitir {
            w.emit(e);
        }
    }

    fn animar<G: SceneGame>(&mut self, w: &World<G>, dt: f32, emitir: &mut Vec<WorldEvent>) {
        let Some(est) = &mut self.estado else {
            return;
        };
        for (id, e) in &mut est.entes {
            if let Some(r) = e.rosto.as_mut().filter(|_| !e.suspenso) {
                r.avancar(dt);
            }
            let Some(a) = &mut e.animador else {
                continue;
            };
            if e.suspenso {
                continue;
            }
            let Some(d) = w.defs.get(id).and_then(|d| Def::de(&d.kind)) else {
                continue;
            };
            let modelo = d.modelo.and_then(|m| {
                self.modelos.garantir(w.raiz.as_deref(), m);
                self.modelos.achar(m)
            });
            let clipes: &dyn Clipes = match (modelo, d.sprite) {
                (Some(m), _) => &**m,
                (None, Some(s)) => &s.animacoes,
                (None, None) => continue,
            };
            let vivo = w.entities.get(id).is_none_or(|v| v.vivo);
            let transicao = d.animacao.map_or(0.0, |x| x.transicao);
            let base = d.animacao.map_or(1.0, |x| x.velocidade);
            if !vivo {
                if let Some(c) = clipe_do_papel("morrer", d.animacao, clipes)
                    && a.atual
                        .as_ref()
                        .is_none_or(|t| !queda(&t.clipe, d.animacao, clipes))
                {
                    a.tocar(&c, base, false, transicao, true);
                }
            } else if let (Some(j), Some(p), false) = (&e.jogavel, d.personagem, a.em_comando()) {
                let (mut papel, ritmo) = papel_do_personagem(&j.p, p);
                let tem = |papel| clipe_do_papel(papel, d.animacao, clipes).is_some();
                let devagar = j.p.velocidade.with_y(0.0).length() < POUSA_PARADO;
                match j.joelhos.fase {
                    Fase::Preparo if tem("preparar_pulo") => papel = "preparar_pulo",
                    Fase::Saida if tem("preparar_pulo") => papel = "pular",
                    Fase::Pouso(_) if devagar && tem("aterrissar") => papel = "aterrissar",
                    _ => {}
                }
                if papel == "andar" {
                    let trote = clipe_do_papel("trotar", d.animacao, clipes);
                    let trotando = trote.is_some_and(|c| a.tocando(&c));
                    let v = j.p.velocidade.with_y(0.0).length();
                    if Medidas::de(p.altura).trota(v, trotando) {
                        papel = "trotar";
                    }
                }
                if let Some(c) = clipe_do_papel(papel, d.animacao, clipes) {
                    let curto = matches!(papel, "preparar_pulo" | "aterrissar")
                        || papel == "pular" && tem("preparar_pulo");
                    let laco = !matches!(papel, "preparar_pulo" | "pular" | "cair" | "aterrissar");
                    let transicao = if curto {
                        transicao.min(TRANSICAO_PULO)
                    } else {
                        transicao
                    };
                    let ritmo = match (papel, clipes.achar(&c)) {
                        // o clipe cabe no preparo
                        ("preparar_pulo", Some((_, dur))) => dur / p.preparo_pulo.max(1e-3),
                        ("pular" | "aterrissar", _) => base,
                        _ => base * ritmo,
                    };
                    a.tocar(&c, ritmo, laco, transicao, false);
                    if let (true, Some(m), Some(passo)) = (
                        matches!(papel, "andar" | "trotar" | "correr"),
                        modelo.as_ref(),
                        est.passos.get(id),
                    ) {
                        let nome = d.modelo.map_or("", |m| m.caminho.as_str());
                        let pisa = *self
                            .pisadas
                            .entry((nome.to_string(), c.clone()))
                            .or_insert_with(|| {
                                let v = animacao::pisada_do_clipe(m, &c, d.animacao);
                                if v.is_none() {
                                    tracing::warn!(
                                        "rigidos: '{nome}': o clipe '{c}' não diz quando o pé pisa (marca `passo`, ou \
                                         ossos de pé esquerdo e direito): ele toca sem acompanhar os passos"
                                    );
                                }
                                v
                            });
                        if let (Some(pisa), Some((_, dur))) = (pisa, clipes.achar(&c)) {
                            a.acompanhar(pisa, passo.ciclo.fase, passo.ciclo.ritmo, dur);
                        }
                    }
                }
            }
            for aviso in a.avancar(dt, clipes, d.animacao) {
                emitir.push(match aviso {
                    AvisoAnimacao::Fim(c) => {
                        WorldEvent::new("animacao.fim", id, "").with("clipe", c)
                    }
                    AvisoAnimacao::Marca { clipe, marca } => {
                        WorldEvent::new("animacao.marca", id, "")
                            .with("clipe", clipe)
                            .with("marca", marca)
                    }
                });
            }
        }
    }

    /// Leva cada entidade encaixada para o nó do alvo.
    fn encaixar_todos<G: SceneGame>(&mut self, w: &mut World<G>) {
        let Some(est) = &mut self.estado else {
            return;
        };
        // quem segura vem antes de quem é segurado (mão → arma → mira)
        let mut fila: Vec<String> = est
            .entes
            .iter()
            .filter(|(_, e)| e.encaixe.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        let mut soltos = Vec::new();
        for _ in 0..=fila.len() {
            if fila.is_empty() {
                break;
            }
            let espera: BTreeSet<String> = fila.iter().cloned().collect();
            let mut resto = Vec::new();
            for id in std::mem::take(&mut fila) {
                let Some(x) = est.entes.get(&id).and_then(|e| e.encaixe.clone()) else {
                    continue;
                };
                if espera.contains(&x.alvo) && x.alvo != id {
                    resto.push(id);
                    continue;
                }
                let Some(alvo) = w.entities.get(&x.alvo).map(|v| v.transform) else {
                    soltos.push(id);
                    continue;
                };
                let no = est
                    .entes
                    .get(&x.alvo)
                    .and_then(|e| {
                        let d = Def::de(&w.defs.get(&x.alvo)?.kind)?;
                        let m = self.modelos.achar(d.modelo?)?;
                        let k = m.no(&x.no)?;
                        Some(
                            animacao::globais(
                                m,
                                &e.pose_dos_nos(&d, m, w.sim.config.dim == Dim::D2),
                            )[k],
                        )
                    })
                    .unwrap_or(Mat4::IDENTITY);
                let (_, r, t) = no.to_scale_rotation_translation();
                let pose = Transform {
                    translation: alvo.apply(t + r * x.local.translation),
                    rotation: (alvo.rotation * r * x.local.rotation).normalize(),
                    scale: x.local.scale,
                };
                if let Some(e) = est.entes.get_mut(&id) {
                    let dt = w.sim.config.dt.max(1e-4);
                    e.velocidade = (pose.translation - e.pose.translation) / dt;
                    e.pose = pose;
                }
                if let Some(v) = w.entities.get_mut(&id) {
                    v.transform = pose;
                }
            }
            fila = resto;
        }
        for id in soltos {
            est.soltar(&id);
        }
    }
}

impl Estado {
    /// Desfaz o encaixe: o corpo volta a existir onde está, com o embalo que tinha.
    fn soltar(&mut self, id: &str) -> bool {
        let Some(e) = self.entes.get_mut(id) else {
            return false;
        };
        if e.encaixe.take().is_none() {
            return false;
        }
        if let Some(c) = e.corpo {
            let r = self
                .mundo
                .ativar(c, !e.suspenso)
                .and_then(|()| {
                    self.mundo
                        .teleportar(c, e.pose.translation, e.pose.rotation)
                })
                .and_then(|()| match e.tipo {
                    TipoCorpo::Dinamico => self.mundo.definir_velocidade(
                        c,
                        e.velocidade.clamp_length_max(30.0),
                        Vec3::ZERO,
                    ),
                    _ => Ok(()),
                });
            if let Err(x) = r {
                tracing::warn!("rigidos: soltar '{id}': {x}");
            }
        }
        true
    }
}

impl Ente {
    /// Pose dos nós do modelo: clipes e, por cima, as rodas.
    fn pose_dos_nos(&self, d: &Def<'_>, m: &visual::Modelo, d2: bool) -> visual::PoseLocal {
        let mut pose = match &self.animador {
            Some(a) => a.pose(m),
            None => visual::PoseLocal::repouso(m),
        };
        if let (Some(j), Some(p)) = (&self.jogavel, d.personagem) {
            let clipe = |papel| clipe_do_papel(papel, d.animacao, m);
            // o clipe do papel, se há, já dobra os joelhos
            let no_clipe = match j.joelhos.fase {
                Fase::Pouso(_) => clipe("aterrissar")
                    .is_some_and(|c| self.animador.as_ref().is_some_and(|a| a.tocando(&c))),
                _ => clipe("preparar_pulo").is_some(),
            };
            if !no_clipe {
                animacao::dobrar_joelhos(m, &mut pose, j.joelhos.fundo(p.preparo_pulo));
            }
        }
        if let Some(r) = &self.rosto {
            r.aplicar(m, &mut pose);
        }
        if let (Some(v), Some(def)) = (&self.veiculo, d.veiculo) {
            for (r, s) in def.rodas.iter().zip(&v.rodas) {
                if let Some(no) = &r.no {
                    let escala = self.pose.scale.y.abs().max(1e-6);
                    let y = r.posicao.y - s.comprimento / escala;
                    animacao::aplicar_roda(&mut pose, m, no, s, y, d2);
                }
            }
        }
        pose
    }
}

fn papel_do_personagem(p: &Personagem, d: &PersonagemDef) -> (&'static str, f32) {
    let v = p.velocidade.x.hypot(p.velocidade.z);
    let ritmo = |ref_: f32| (v / ref_.max(0.1)).clamp(0.4, 1.6);
    if p.nadando {
        return ("nadar", if v > 0.2 { 1.0 } else { 0.5 });
    }
    if !p.no_chao && p.no_ar_s > 0.08 {
        return (
            if p.velocidade.y > 0.5 {
                "pular"
            } else {
                "cair"
            },
            1.0,
        );
    }
    if p.agachado {
        return ("agachar", 1.0);
    }
    if v > (d.velocidade + d.corrida) * 0.5 {
        ("correr", ritmo(d.corrida))
    } else if v > 0.15 {
        ("andar", ritmo(d.velocidade))
    } else {
        ("parado", 1.0)
    }
}

/// Devolve às partículas o peso e os choques dos corpos apoiados nelas.
fn reagir(est: &Estado, sim: &mut sim_core::Sim, antes: &BTreeMap<CorpoId, Vec3>, dt: f32) {
    let g = est.mundo.gravidade();
    for e in est.entes.values() {
        let Some(c) = e
            .corpo
            .filter(|_| e.movel() && e.particulas && !e.suspenso && e.encaixe.is_none())
        else {
            continue;
        };
        let Some(s) = est.mundo.estado(c) else {
            continue;
        };
        let impulso = if let Some(j) = &e.jogavel {
            if !j.p.apoio.is_some_and(|a| est.cenario.de_particulas(a)) {
                continue;
            }
            g * dt * e.massa
        } else {
            if e.tipo != TipoCorpo::Dinamico || s.dormindo {
                continue;
            }
            let apoiado = est
                .mundo
                .contatos(c)
                .iter()
                .any(|o| est.cenario.de_particulas(*o));
            let Some(v0) = antes.get(&c).filter(|_| apoiado) else {
                continue;
            };
            // o que os contatos fizeram no corpo, ao contrário
            (*v0 + g * dt - s.velocidade) * s.massa
        };
        let Some(b) = est.mundo.limites(c) else {
            continue;
        };
        let meio = b.center();
        let folga = 0.06;
        let raio = b.size().length() * 0.5 + 0.2;
        let mut tocadas = Vec::new();
        let mut massa = 0.0;
        for i in sim.neighbors_within(meio, raio) {
            let k = i as usize;
            let p = &sim.particles;
            let r = Vec3::splat(p.radius[k] + folga);
            if p.inv_mass[k] <= 0.0
                || p.escoa(i)
                || p.flags[k].contains(ParticleFlags::KINEMATIC)
                || !Aabb::new(b.min - r, b.max + r).contains(p.pos[k])
                // só quem está do lado para onde o corpo empurra
                || (p.pos[k] - meio).dot(impulso) <= 0.0
            {
                continue;
            }
            massa += 1.0 / p.inv_mass[k];
            tocadas.push(i);
        }
        if massa <= 0.0 {
            continue;
        }
        let dv = (impulso / massa).clamp_length_max(REACAO_MAX);
        if dv.length_squared() < 1e-10 {
            continue;
        }
        for i in tocadas {
            let m = 1.0 / sim.particles.inv_mass[i as usize];
            sim.apply_impulse(i, dv * m);
        }
    }
}

/// Entidade dona de uma partícula.
pub(super) fn dona_da_particula<G: SceneGame>(w: &World<G>, i: u32) -> Option<String> {
    let c = *w.sim.particles.body.get(i as usize)?;
    if !c.is_some() {
        return None;
    }
    w.entities
        .values()
        .find(|e| e.corpo == c)
        .map(|e| e.id.clone())
}

impl Estado {
    /// Entidade dona do corpo: híbrida, ou a que pôs o colisor no `Sim`.
    fn entidade_do_corpo<G: SceneGame>(&self, w: &World<G>, c: CorpoId) -> String {
        if let Some(id) = self.donos.get(&c) {
            return id.clone();
        }
        let Some(k) = self.cenario.fixo(c) else {
            return String::new();
        };
        w.entities
            .values()
            .find(|e| e.colisores.iter().any(|x| cenario::chave(x) == k))
            .map(|e| e.id.clone())
            .unwrap_or_default()
    }

    fn material_do_corpo<G: SceneGame>(&self, w: &World<G>, c: CorpoId, p: Vec3) -> String {
        if let Some(e) = self.donos.get(&c).and_then(|id| self.entes.get(id)) {
            return w.materiais.name(e.material).to_string();
        }
        if let Some(k) = self.cenario.fixo(c) {
            return w
                .sim
                .colliders
                .iter()
                .find(|x| cenario::chave(x) == k)
                .map(|x| w.materiais.name(x.material).to_string())
                .unwrap_or_default();
        }
        mais_perto(&w.sim, p)
            .map(|i| {
                let m = w.sim.particles.material[i as usize];
                w.materiais.name(m).to_string()
            })
            .unwrap_or_default()
    }
}

fn mais_perto(sim: &sim_core::Sim, p: Vec3) -> Option<u32> {
    sim.neighbors_within(p, 0.4).into_iter().min_by(|a, b| {
        let d = |i: &u32| (sim.particles.pos[*i as usize] - p).length_squared();
        d(a).total_cmp(&d(b))
    })
}

fn traduzir<G: SceneGame>(est: &Estado, w: &World<G>, ev: &EventoRigido) -> Option<WorldEvent> {
    let nome = |c: CorpoId| est.donos.get(&c).cloned();
    match *ev {
        EventoRigido::ContatoInicio {
            a,
            b,
            ponto,
            normal,
            velocidade,
            impulso,
        } => {
            // a origem é sempre uma entidade híbrida; o cenário só conta com choque de verdade
            let (a, b, normal) = if nome(a).is_some() {
                (a, b, normal)
            } else {
                (b, a, -normal)
            };
            let origem = nome(a)?;
            let alvo = match nome(b) {
                Some(x) => x,
                None if velocidade < CONTATO_MIN => return None,
                None if est.cenario.de_particulas(b) => mais_perto(&w.sim, ponto)
                    .and_then(|i| dona_da_particula(w, i))
                    .unwrap_or_default(),
                None => est.entidade_do_corpo(w, b),
            };
            Some(
                WorldEvent::new("contato.inicio", &origem, &alvo)
                    .with("pos", ponto)
                    .with("normal", normal)
                    .with("velocidade", velocidade)
                    .with("impulso", impulso)
                    .with("material", est.material_do_corpo(w, a, ponto))
                    .with("material_alvo", est.material_do_corpo(w, b, ponto)),
            )
        }
        EventoRigido::ContatoFim { a, b } => {
            Some(WorldEvent::new("contato.fim", &nome(a)?, &nome(b)?))
        }
        EventoRigido::SensorEntrou { sensor, outro } => Some(WorldEvent::new(
            "sensor.entrou",
            &nome(sensor)?,
            &nome(outro)?,
        )),
        EventoRigido::SensorSaiu { sensor, outro } => Some(WorldEvent::new(
            "sensor.saiu",
            &nome(sensor)?,
            &nome(outro)?,
        )),
    }
}

impl RigidosExtension {
    fn olhar<G: SceneGame>(&mut self, w: &World<G>, id: &str, p: &ValueMap) {
        let Some(eu) = w.entity_position(id) else {
            return;
        };
        let altura = w
            .defs
            .get(id)
            .and_then(|d| Def::de(&d.kind)?.personagem)
            .map_or(1.6, |p| p.altura * 0.9);
        let olhos = eu + Vec3::Y * altura;
        let Some(j) = self
            .estado
            .as_mut()
            .and_then(|e| e.entes.get_mut(id))
            .and_then(|e| e.jogavel.as_mut())
        else {
            return;
        };
        j.olhar_passo = Some(j.olhar_passo.unwrap_or(0).max(w.sim.step_index));
        let mirar = |j: &mut Jogavel, q: Vec3| {
            let d = q - olhos;
            j.yaw = yaw_de(d);
            j.pitch = -d.y.atan2(d.x.hypot(d.z)).to_degrees();
        };
        if let (Some(y), Some(x)) = (numero(p, "yaw"), numero(p, "pitch")) {
            j.yaw = girar_180(y);
            j.pitch = x.clamp(-90.0, 90.0);
            j.olhar_alvo = None;
        } else if numero(p, "delta_yaw").is_some() || numero(p, "delta_pitch").is_some() {
            j.yaw = girar_180(j.yaw + numero(p, "delta_yaw").unwrap_or(0.0));
            j.pitch = (j.pitch + numero(p, "delta_pitch").unwrap_or(0.0)).clamp(-90.0, 90.0);
            j.olhar_alvo = None;
        } else if let Some(q) = p.get("ponto").and_then(Value::as_vec3) {
            if q.is_finite() {
                mirar(j, q);
                j.olhar_alvo = None;
            }
        } else if let Some(alvo) = p.get("alvo").and_then(Value::as_str) {
            if let Some(q) = w.entity_position(alvo) {
                mirar(j, q);
                j.olhar_alvo = Some(alvo.to_string());
            } else {
                j.olhar_alvo = None;
            }
        }
    }

    /// Leva o rosto a uma expressão. `false` = sem rosto ou sem forma que corresponda.
    fn expressar<G: SceneGame>(
        &mut self,
        w: &World<G>,
        id: &str,
        nome: &str,
        peso: f32,
        transicao: f32,
    ) -> bool {
        let Some(m) = w
            .defs
            .get(id)
            .and_then(|d| Def::de(&d.kind)?.modelo)
            .and_then(|m| {
                self.modelos.garantir(w.raiz.as_deref(), m);
                self.modelos.achar(m)
            })
        else {
            return false;
        };
        self.estado
            .as_mut()
            .and_then(|e| e.entes.get_mut(id)?.rosto.as_mut())
            .is_some_and(|r| peso.is_finite() && r.definir(m, nome, peso, transicao))
    }

    /// Refaz os campos de distância que o estado cita (não vão no snapshot: saem do modelo).
    fn garantir_campos<G: SceneGame>(&mut self, w: &World<G>) {
        let Some(est) = &mut self.estado else {
            return;
        };
        let d2 = w.sim.config.dim == Dim::D2;
        for (id, e) in &mut est.entes {
            let Some(k) = e.campo.filter(|k| self.campos.achar(k).is_none()) else {
                continue;
            };
            let raiz = w.raiz.as_deref();
            let novo = w.defs.get(id).and_then(|d| Def::de(&d.kind)).and_then(|d| {
                let (m, f) = (d.modelo?, d.fisica.cloned().unwrap_or_default());
                self.modelos.garantir(raiz, m);
                let modelo = self.modelos.achar(m).map(|m| &**m);
                let escala = e.pose.scale;
                let (forma, centro) =
                    formas::forma_do_modelo(&f.forma, &m.caminho, modelo, escala, e.tipo).ok()?;
                let (mut p, t) =
                    formas::malha_do_campo(&f.forma, &forma, &m.caminho, modelo, escala, d2)?;
                p.iter_mut().for_each(|v| *v += centro + f.centro * escala);
                Some(self.campos.da_malha(raiz, &p, &t, d2)?.0)
            });
            if novo != Some(k) {
                tracing::warn!("rigidos: o modelo de '{id}' mudou desde o snapshot");
                e.campo = novo;
            }
        }
    }

    /// Toca o clipe (ou papel) numa entidade. `false` se ela não o tem.
    fn tocar<G: SceneGame>(
        &mut self,
        w: &World<G>,
        id: &str,
        clipe: &str,
        velocidade: f32,
        repetir: bool,
    ) -> bool {
        let Some(d) = w.defs.get(id).and_then(|d| Def::de(&d.kind)) else {
            return false;
        };
        if let Some(m) = d.modelo {
            self.modelos.garantir(w.raiz.as_deref(), m);
        }
        let modelo = d.modelo.and_then(|m| self.modelos.achar(m));
        let clipes: &dyn Clipes = match (modelo, d.sprite) {
            (Some(m), _) => &**m,
            (None, Some(s)) => &s.animacoes,
            (None, None) => return false,
        };
        let Some(nome) = clipe_do_papel(clipe, d.animacao, clipes) else {
            return false;
        };
        // morto não reage: o golpe que matou também pede `ferido`, e apagaria a queda escolhida
        if w.entities.get(id).is_some_and(|e| !e.vivo) && !queda(&nome, d.animacao, clipes) {
            return false;
        }
        let transicao = d.animacao.map_or(0.0, |a| a.transicao);
        let Some(a) = self
            .estado
            .as_mut()
            .and_then(|e| e.entes.get_mut(id))
            .and_then(|e| e.animador.as_mut())
        else {
            return false;
        };
        let base = d.animacao.map_or(1.0, |a| a.velocidade);
        a.tocar(&nome, base * velocidade, repetir, transicao, true);
        true
    }
}

impl<G: SceneGame> WorldExtension<G> for RigidosExtension {
    fn name(&self) -> &str {
        NOME_EXTENSAO_RIGIDOS
    }

    fn build_entity_full(
        &mut self,
        world: &mut World<G>,
        e: &SceneEntity,
    ) -> Option<WorldResult<Built>> {
        Def::de(&e.kind)?;
        Some(Ok(self.construir(world, e)))
    }

    fn on_build(&mut self, world: &mut World<G>) -> WorldResult<()> {
        // as consultas valem antes do primeiro passo
        if let Some(est) = &mut self.estado {
            est.cenario(world, &self.campos, world.sim.config.dt);
            est.ligar_juntas(world);
            est.mundo.sincronizar();
        }
        Ok(())
    }

    fn antes_da_fisica(&mut self, world: &mut World<G>) {
        self.preparar(world);
    }

    fn depois_da_fisica(&mut self, world: &mut World<G>) {
        self.avancar(world);
    }

    fn on_input(&mut self, world: &mut World<G>, entrada: &InputEvent) -> bool {
        match entrada {
            InputEvent::Acao {
                entidade,
                acao,
                valor,
                params,
                ..
            } => match acao.as_str() {
                "olhar" => self.olhar(world, entidade, params),
                "pular" => {
                    let passo = world.sim.step_index;
                    let dt = f64::from(world.sim.config.dt.max(1e-4));
                    if let Some(j) = self
                        .estado
                        .as_mut()
                        .and_then(|e| e.entes.get_mut(entidade))
                        .and_then(|e| e.jogavel.as_mut())
                    {
                        if *valor > 0.5 {
                            // botão segurado repete a ação a cada quadro; `Engine::jump` nunca solta
                            let longe = j
                                .pulo_passo
                                .is_none_or(|p| (passo - p.min(passo)) as f64 * dt > APERTO_S);
                            if j.pulo_solto || longe {
                                j.pediu_pulo = true;
                            }
                            j.pulo_solto = false;
                            j.pulo_passo = Some(passo);
                        } else {
                            j.pulo_solto = true;
                        }
                    }
                }
                // o mesmo que `comando_reparar`, ao alcance de quem só manda ações
                "reparar" if *valor > 0.5 => {
                    let parte = params.get("parte").and_then(Value::as_str);
                    let parte = parte.filter(|p| !p.is_empty()).map(str::to_string);
                    if let Err(e) = self.reparar(world, entidade, parte.as_deref()) {
                        tracing::warn!("rigidos: reparar '{entidade}': {e}");
                    }
                }
                "desvirar" if *valor > 0.5 => {
                    if let Some(est) = &mut self.estado
                        && let Some(v) =
                            est.entes.get_mut(entidade).and_then(|e| e.veiculo.as_mut())
                        && v.desvirar(&mut est.mundo).is_ok()
                    {
                        world.emit(WorldEvent::new("veiculo.desvirou", entidade, ""));
                    }
                }
                outra
                    if *valor != 0.0
                        && !ACOES.contains(&outra)
                        && self.acoes_avisadas.insert(outra.to_string()) =>
                {
                    tracing::warn!(
                        "ação '{outra}' em '{entidade}' não é da engine: só tem efeito se um script a ler"
                    );
                }
                _ => {}
            },
            InputEvent::Jogo {
                tipo, alvo, dados, ..
            } if tipo.starts_with(consultas::PREFIXO) => {
                self.resultado = Some(consultas::comando(self, world, tipo, alvo, dados));
                return true;
            }
            _ => {}
        }
        false
    }

    fn on_events(&mut self, world: &mut World<G>, eventos: &[WorldEvent]) {
        for e in eventos {
            match e.tipo.as_str() {
                "anim.play" => {
                    let clipe = e.dados.get("clipe").and_then(Value::as_str).unwrap_or("");
                    let v = numero(&e.dados, "velocidade")
                        .filter(|v| *v > 0.0)
                        .unwrap_or(1.0);
                    self.tocar(world, &e.origem, clipe, v, liga(&e.dados, "repetir"));
                }
                "anim.stop" => {
                    if let Some(a) = self
                        .estado
                        .as_mut()
                        .and_then(|x| x.entes.get_mut(&e.origem))
                        .and_then(|x| x.animador.as_mut())
                    {
                        a.soltar();
                    }
                }
                // com transição, como nos corpos articulados
                "face.expression" => {
                    let nome = ["expressao", "expressão"]
                        .iter()
                        .find_map(|k| e.dados.get(*k)?.as_str())
                        .unwrap_or("");
                    let peso = numero(&e.dados, "intensidade").unwrap_or(1.0);
                    let transicao = numero(&e.dados, "transicao").unwrap_or(0.3);
                    self.expressar(world, &e.origem, nome, peso, transicao);
                }
                "dialog.line" => {
                    let texto = ["text", "texto", "fala"]
                        .iter()
                        .find_map(|k| e.dados.get(*k)?.as_str())
                        .unwrap_or("");
                    if let Some(r) = self
                        .estado
                        .as_mut()
                        .and_then(|x| x.entes.get_mut(&e.origem)?.rosto.as_mut())
                        .filter(|_| !texto.is_empty())
                    {
                        let duracao = numero(&e.dados, "duration_s")
                            .or_else(|| numero(&e.dados, "duracao"))
                            .filter(|d| *d > 0.0)
                            .unwrap_or(0.35 + 0.065 * texto.chars().count() as f32);
                        r.falar(texto, duracao);
                    }
                }
                "combat.attack" => {
                    self.tocar(world, &e.origem, "atacar", 1.0, false);
                }
                "combat.hit" => {
                    self.tocar(world, &e.alvo, "ferido", 1.0, false);
                }
                _ => {}
            }
        }
    }

    fn on_restore(&mut self, world: &mut World<G>) {
        if self.estado.is_none() {
            // snapshot de antes desta extensão, ou de um formato que não se lê mais: monta tudo a partir das
            // definições, cada um onde estava. Só o embalo se perde.
            let defs: Vec<SceneEntity> = world
                .defs
                .values()
                .filter(|d| Def::de(&d.kind).is_some())
                .cloned()
                .collect();
            let mut lidos = std::mem::take(&mut self.recuperados);
            for mut d in defs {
                if let Some(mut e) = lidos.remove(&d.id) {
                    // a definição pode ter mudado de lugar: vale onde o corpo estava ao salvar
                    e.autoral = d.transform;
                    self.montar(world).entes.insert(d.id.clone(), e);
                    let id = d.id.clone();
                    if let Err(m) = self.remontar(world, &d) {
                        tracing::warn!("rigidos: '{id}': {m}");
                    }
                    continue;
                }
                // de onde estava ao salvar, não de onde a cena o pôs
                let autoral = d.transform;
                if let Some(v) = world.entities.get(&d.id) {
                    d.transform = v.transform;
                }
                self.construir(world, &d);
                if let Some(e) = self.estado.as_mut().and_then(|x| x.entes.get_mut(&d.id)) {
                    e.autoral = autoral;
                }
            }
        }
        let raiz = world.raiz.clone();
        for d in world.defs.values() {
            if let EntityKind::Modelo(m) = &d.kind {
                self.modelos.garantir(raiz.as_deref(), m);
                // o cenário parado só tem mapa se alguém o marcou
                let quer = self
                    .estado
                    .as_ref()
                    .and_then(|x| x.entes.get(&d.id))
                    .is_some_and(|e| e.superficie.is_some() || suja_por_contato(m, e.tipo));
                if quer {
                    self.modelos.mapa(m);
                }
            }
        }
        self.garantir_campos(world);
    }

    fn publicar(&self, world: &World<G>, quadro: &mut crate::quadro::QuadroMundo) {
        self.completar_quadro(world, quadro);
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        let extras = self.estado.as_ref().map(Estado::extras);
        postcard::to_allocvec(&(BLOB_VERSION, &self.estado, extras)).map_err(|e| e.to_string())
    }

    fn capturar(&self) -> EstadoAdiado {
        let copia = Self {
            estado: self.estado.clone(),
            ..Self::default()
        };
        EstadoAdiado::depois(move || {
            let e: &dyn WorldExtension<G> = &copia;
            (e.save_state(), e.state_hash())
        })
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (v, resto): (u32, &[u8]) =
            postcard::take_from_bytes(bytes).map_err(|e| e.to_string())?;
        self.recuperados.clear();
        if v == 1 {
            // o miolo do Rapier mudou de formato: `on_restore` refaz os corpos onde estavam, com o embalo
            self.estado = None;
            match antigo::entes_v1(resto) {
                Ok(x) => {
                    tracing::info!("rigidos: estado da versão 1, {} corpos refeitos", x.len());
                    self.recuperados = x;
                }
                Err(m) => tracing::warn!(
                    "rigidos: estado da versão 1 ilegível ({m}); corpos refeitos no lugar, parados"
                ),
            }
            return Ok(());
        }
        if !(2..=BLOB_VERSION).contains(&v) {
            return Err(format!(
                "versão {v} do estado dos corpos rígidos não suportada (esta lê até a {BLOB_VERSION})"
            ));
        }
        // a 2 não tem o mapa de embates do fim do miolo
        let da_2 = (v == 2).then(|| [resto, &[0]].concat());
        let (mut estado, fim): (Option<Estado>, &[u8]) =
            postcard::take_from_bytes(da_2.as_deref().unwrap_or(resto))
                .map_err(|e| e.to_string())?;
        if v >= 4 {
            // a 4 não tem os pés nem os joelhos do fim dos extras
            let da_4 = (v == 4 && fim != [0]).then(|| [fim, &[0; 2]].concat());
            let extras: Option<Extras> =
                postcard::from_bytes(da_4.as_deref().unwrap_or(fim)).map_err(|e| e.to_string())?;
            if let (Some(e), Some(m)) = (&mut estado, extras) {
                e.repor(m);
            }
        }
        self.estado = estado;
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        let e = self.estado.as_ref()?;
        let mut b = Vec::new();
        e.mundo.bytes_de_estado(&mut b);
        b.extend(postcard::to_allocvec(&(&e.entes, &e.embates, &e.passos, &e.joelhos)).ok()?);
        // só quem tem marca entra na conta das marcas
        let m = e.extras();
        if !m.superficies.is_empty() {
            b.extend(postcard::to_allocvec(&m.superficies).ok()?);
        }
        Some(hash_bytes(&b))
    }
}
