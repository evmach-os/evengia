//! Extensão `nav` do mundo: navegação (crate `nav`) mantida atualizada pelas mudanças do `Sim` e
//! locomoção das entidades por intenção — andar até um ponto ou seguir uma entidade pelo
//! caminho calculado, movimento contínuo relativo ao olhar (o `SetMovement` do ModBridge), olhar,
//! pulo, alvo de ataque e mãos do inventário.
//!
//! **Como os comandos chegam**: como ações nomeadas (`InputEvent::Acao`), gravadas no replay e no
//! anel de voltar no tempo como qualquer entrada:
//!
//! | Ação | Parâmetros | Efeito |
//! | --- | --- | --- |
//! | `andar_ate` | `destino` (vec3) **ou** `alvo` (entidade); `distancia` (m, chegada ou distância mínima ao seguir), `max_distancia` (seguir: volta a andar além disso), `velocidade` (multiplicador), `seguir` (bool), `perfil` (`humano`, `nadador`, `bombeiro`, `animal_pequeno`, `plataforma`), `parar` (bool) | Calcula o caminho e anda por ele; ao seguir, acompanha a entidade |
//! | `mover` | eixo (x = lado, + direita; y = frente), `correr`, `agachar`, `duracao_s` (0 = até o próximo) | Movimento contínuo relativo ao olhar |
//! | `olhar` | `yaw`/`pitch` (graus) **ou** `delta_yaw`/`delta_pitch` **ou** `ponto` (vec3) **ou** `alvo` (entidade) | Direção do olhar |
//! | `pular` | valor > 0 | Pulo (corpos: a extensão de corpos; sem corpo: arco simples) |
//! | `atacar` | `alvo` (vazio = limpa) | Alvo de ataque (evento `entity.target_changed`) |
//! | `selecionar_slot` | valor = slot | Mão principal = esse slot do inventário |
//! | `trocar_maos` | — | Troca os slots da mão principal e da secundária |
//!
//! **Corpos articulados** andam pela extensão de corpos: a navegação escreve a ação `andar` (eixo
//! y = velocidade, x = curva, parâmetro `nav`) que ela lê; um corpo com pernas que recebe
//! `andar_ate` passa à marcha animada (locomoção assistida por animação; a marcha dos músculos é
//! alpha). O seguidor de caminho vira no lugar quando o próximo ponto está muito fora da frente
//! (mais de 50°), curva proporcional ao erro de rumo andando, desacelera no último metro e para
//! no alvo.
//!
//! **Entidades sem corpo**: se uma regra de movimento simples do jogo (`GameRules::movimento`)
//! cobre a entidade, a extensão escreve a ação `andar` no formato do jogo e o jogo move; senão,
//! ela mesma move a entidade (cinemática, seguindo o piso da navegação).
//!
//! **Convenção de ângulos** (a mesma do Minecraft): yaw 0 olha para +Z e cresce no sentido
//! horário visto de cima (90 = −X); pitch −90 olha para cima, +90 para baixo; Y para cima.
//!
//! **Atualização e planejamento fora do passo**: a cada [`PERIODO_VARREDURA`] passos (ou quando há
//! rota a planejar) o passo tira um retrato do `Sim`, e uma tarefa refaz até
//! [`NavSettings::colunas_por_passo`] colunas por passo decorrido, confere as partículas em volta das
//! rotas pedidas e calcula os caminhos. Cada resultado entra [`ATRASO_NAV`] passos depois ou mais, no
//! passo que a contagem do trabalho manda (nós e colunas, nunca o relógio): a máquina não muda o jogo, e
//! busca longa chega mais tarde em vez de segurar o passo. Enquanto isso quem anda segue o caminho que
//! tinha. As regiões acompanham as ativas dos níveis de detalhe (ou os limites da cena).
//!
//! **Longe do jogador**, quem anda precisa do campo entre onde está e aonde vai ([`trecho`]). Essas regiões são
//! montadas na tarefa, poucas por vez, e o caminho sai quando o trecho está completo. O rio que só existe na definição
//! conta como água, e a ponte que dorme ([`world::ext::passagens`]) como chão. Quem não acha caminho a pé e tem corpo
//! para nadar procura outra vez, a nado.
//!
//! **Eventos**: `nav.started`, `nav.arrived`, `nav.failed` (`motivo`), `nav.stopped`,
//! `nav.unreachable` (sem caminho até quem se segue: a rota continua e tenta de novo, cada vez mais
//! espaçado),
//! `entity.spawned`/`entity.removed` (entidades de topo que entram ou saem do mundo vivo) e
//! `entity.target_changed`.

mod voo;

use game::GameRules;
use glam::{Quat, Vec2, Vec3};
use nav::{
    AgentProfile, AguaDefinida, NavConfig, NavError, NavWorld, Orcamento, Path, TabelaCustos,
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, BodyId, Dim, ParticleFlags, Phase, Sim, StaticCollider, Transform};
use sim_lod::{LodLevel, RegionCoord};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use voo::{Andamento, AoSair, COLUNA_NOVA, Chegando, Mapa, Voo};
use world::ext::passagens::{Graos, PassagensExtension};
use world::ext::rigidos::RigidosExtension;
use world::ext::rio::Tracado;
use world::scene::TipoCorpo;
use world::snapshot::EstadoAdiado;
use world::{
    ActionState, BodiesExtension, EntityKind, InputEvent, Tarefa, Value, ValueMap, World,
    WorldEvent, WorldExtension,
};

/// Nome da extensão (chave do blob no snapshot).
pub const NOME_EXTENSAO_NAV: &str = "nav";
/// Ação: andar até um ponto ou seguir uma entidade.
pub const ACAO_ANDAR_ATE: &str = "andar_ate";
/// Ação: movimento contínuo relativo ao olhar.
pub const ACAO_MOVER: &str = "mover";
/// Ação: direção do olhar.
pub const ACAO_OLHAR: &str = "olhar";
/// Ação: pulo.
pub const ACAO_PULAR: &str = "pular";
/// Ação: alvo de ataque.
pub const ACAO_ATACAR: &str = "atacar";
/// Ação: seleciona o slot da mão principal.
pub const ACAO_SELECIONAR_SLOT: &str = "selecionar_slot";
/// Ação: troca as mãos.
pub const ACAO_TROCAR_MAOS: &str = "trocar_maos";

/// Ações que criam um agente.
const DE_AGENTE: [&str; 7] = [
    ACAO_ANDAR_ATE,
    ACAO_MOVER,
    ACAO_OLHAR,
    ACAO_PULAR,
    ACAO_ATACAR,
    ACAO_SELECIONAR_SLOT,
    ACAO_TROCAR_MAOS,
];

/// Versão do estado no snapshot (a 2 guarda pedidos e caminhos em andamento; a 4, as regiões do campo).
const VERSAO_BLOB: u32 = 4;
/// Sobra lateral abaixo da qual um ponto do caminho é um vão estreito, m.
const ESTREITO: f32 = 0.35;
/// Distância ao trecho até a qual se está em cima dele, m.
const FORA_DO_TRECHO: f32 = 0.12;
/// O que se anda, no máximo, enquanto um caminho é calculado, m.
const JA_ANDOU: f32 = 8.0;
/// Etiqueta do personagem que, parado e sem ordem, sai da frente de quem encosta nele. Quem segue alguém dá
/// passagem sempre.
pub const TAG_DA_PASSAGEM: &str = "da_passagem";
/// Folga entre dois personagens abaixo da qual quem está parado abre caminho, m.
const ENCOSTADO: f32 = 0.15;
/// Velocidade de quem dá passagem, fração da de andar.
const DEVAGAR: f32 = 0.7;
/// Quanto se espera a vez antes de recuar, e por quanto tempo se recua, s.
const ESPERA_S: f32 = 2.5;
const RECUO_S: f32 = 1.0;

/// Menor número de passos entre o retrato do `Sim` e a entrada do resultado da tarefa.
pub const ATRASO_NAV: u64 = 3;
/// Regiões novas do campo montadas por tarefa.
const REGIOES_POR_TAREFA: usize = 4;
/// Folga em volta do trecho entre quem anda e o destino, m.
const MARGEM_DO_TRECHO: f32 = 24.0;
/// Ponte a esta distância do trecho entra nele, m.
const PONTE_PERTO: f32 = 96.0;
/// Até onde o trecho vai na direção do destino, m, e quantas regiões ele tem no máximo.
const TRECHO: (f32, usize) = (256.0, 64);
/// Com níveis de detalhe, as partículas que se mexem ficam perto dos focos: em volta de uma rota longa não se refaz
/// além disto antes de cada caminho, m.
const REFAZ: f32 = 48.0;
/// Nós de uma busca antes de desistir: uns 16 mil m² de chão aberto.
const NOS_POR_BUSCA: u32 = 65_536;
/// Passos de espera a partir dos quais um pedido passa à frente dos mais curtos.
const IDADE_PEDIDO: u64 = 30;
/// Passos até tentar de novo o caminho a quem se segue: dobra a cada busca sem resultado, até o segundo.
const TENTAR_DE_NOVO: (u64, u64) = (30, 600);
/// Passos entre varreduras do campo sem rota a planejar.
pub const PERIODO_VARREDURA: u64 = 4;

/// Configuração da extensão.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NavSettings {
    /// Tamanho das regiões da navegação, m (cada região tem um tile de colunas).
    pub tamanho_regiao: f32,
    /// Lado da célula, m.
    pub celula: f32,
    /// Colunas refeitas por passo na varredura incremental (determinístico).
    pub colunas_por_passo: usize,
    /// Passos entre replanejamentos de uma rota em andamento.
    pub replanejar_a_cada: u64,
    /// Margem em volta da origem e do destino refeita antes de planejar, m.
    pub margem_planejamento: f32,
    /// Altura dos olhos das entidades sem corpo, m acima da posição.
    pub altura_olhos: f32,
}

impl Default for NavSettings {
    fn default() -> Self {
        Self {
            tamanho_regiao: 32.0,
            celula: 0.5,
            colunas_por_passo: 512,
            replanejar_a_cada: 120,
            margem_planejamento: 12.0,
            altura_olhos: 1.6,
        }
    }
}

/// Para onde a rota leva.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AlvoRota {
    /// Um ponto fixo.
    Ponto(Vec3),
    /// Seguir uma entidade, mantendo a distância entre `min` e `max`.
    Entidade {
        /// Id da entidade seguida.
        id: String,
        /// Distância em que para.
        min: f32,
        /// Distância a partir da qual volta a andar.
        max: f32,
    },
}

/// Rota em andamento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rota {
    /// Alvo.
    pub alvo: AlvoRota,
    /// Pontos do caminho atual.
    pub pontos: Vec<Vec3>,
    /// Sobra lateral do corpo em cada ponto, m (folga menos o raio).
    pub sobras: Vec<f32>,
    /// Passos seguidos esperando a vez num vão estreito.
    pub espera: u32,
    /// Recuando de um vão entupido: de onde, e por quantos passos ainda.
    pub recuo: Option<(Vec3, u32)>,
    /// Buscas seguidas sem caminho até quem ele segue.
    pub sem_caminho: u32,
    /// Próximo ponto.
    pub k: usize,
    /// Distância de chegada, m.
    pub chegada: f32,
    /// Multiplicador de velocidade.
    pub velocidade: f32,
    /// Perfil de navegação.
    pub perfil: String,
    /// Passo do próximo replanejamento.
    pub proximo_plano: u64,
    /// Última checagem de progresso (passo, posição).
    pub checagem: (u64, Vec3),
    /// Replanejamentos seguidos sem progresso.
    pub sem_progresso: u32,
    /// Seguindo e já perto do alvo (parado esperando).
    pub esperando: bool,
    /// Caminho pedido e ainda não chegado: número e destino.
    pub pedido: Option<(u64, Vec3)>,
}

/// Movimento contínuo relativo ao olhar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Movimento {
    /// Frente (−1..1).
    pub frente: f32,
    /// Lado (−1..1, + = direita).
    pub lado: f32,
    /// Correndo.
    pub correr: bool,
    /// Agachado.
    pub agachar: bool,
    /// Até este passo (`None` = até o próximo comando).
    pub ate_passo: Option<u64>,
}

/// Estado de locomoção de uma entidade.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Agente {
    /// Olhar: guinada, graus.
    pub yaw: f32,
    /// Olhar: arfagem, graus.
    pub pitch: f32,
    /// Entidade acompanhada pelo olhar.
    pub olhar_alvo: Option<String>,
    /// Rota em andamento.
    pub rota: Option<Rota>,
    /// Movimento contínuo.
    pub mover: Option<Movimento>,
    /// Pulo das entidades sem corpo: (altura sobre o piso, velocidade vertical).
    pub pulo: Option<(f32, f32)>,
    /// Alvo de ataque.
    pub alvo_ataque: Option<String>,
    /// Slot da mão principal.
    pub slot: i32,
    /// Slot da mão secundária.
    pub mao_secundaria: Option<i32>,
    /// Velocidade medida no último passo, m/s.
    pub velocidade: Vec3,
    /// Posição no fim do último passo.
    pub posicao: Option<Vec3>,
}

impl Agente {
    fn ocioso(&self) -> bool {
        self.pitch.abs() < 1e-3
            && self.rota.is_none()
            && self.mover.is_none()
            && self.pulo.is_none()
            && self.olhar_alvo.is_none()
            && self.alvo_ataque.is_none()
            && self.slot == 0
            && self.mao_secundaria.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct EstadoNav {
    agentes: BTreeMap<String, Agente>,
    vistos: BTreeSet<String>,
    /// Caminhos a calcular na próxima tarefa, pelo número do pedido.
    pedidos: BTreeMap<u64, Pedido>,
    /// Caminhos calculados que o agente ainda não leu (`None` = sem caminho).
    respostas: BTreeMap<u64, Option<Trajeto>>,
    proximo_pedido: u64,
    /// Tarefa em andamento ao salvar.
    chegando: Option<Chegando>,
}

/// Caminho calculado: os pontos e a sobra lateral em cada um.
type Trajeto = (Vec<Vec3>, Vec<f32>);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pedido {
    de: Vec3,
    para: Vec3,
    perfil: String,
    /// Passo em que foi pedido.
    em: u64,
    /// Raio e altura do corpo de quem anda (`None` = os do perfil).
    corpo: Option<(f32, f32)>,
}

/// Retrato do `Sim` para a tarefa, reaproveitado entre varreduras.
type Retrato = Arc<Mutex<Option<Sim>>>;

/// Corpo que se move mais devagar que isto (m/s e rad/s) está parado para a navegação.
const PARADO: f32 = 0.05;
/// Dinâmico mais leve que isto não barra o caminho: quem anda o empurra, kg.
const EMPURRAVEL: f32 = 60.0;

/// Corpos rígidos móveis que estão parados e barram o caminho: porta fechada, carro estacionado, caixote
/// pesado. Personagens, vivos ou mortos, não contam.
fn moveis_parados(w: &World<GameRules>) -> Vec<StaticCollider> {
    if w.sim.moveis.is_empty() {
        return Vec::new();
    }
    let Some(r) = w.extension::<RigidosExtension>() else {
        return Vec::new();
    };
    let barram: BTreeSet<u64> = w
        .defs
        .values()
        .filter(|d| match &d.kind {
            EntityKind::Modelo(m) => {
                m.personagem.is_none()
                    && (m.veiculo.is_some()
                        || m.fisica.as_ref().is_some_and(|f| {
                            f.tipo == TipoCorpo::Cinematico
                                || f.massa.is_some_and(|m| m >= EMPURRAVEL)
                        }))
            }
            _ => false,
        })
        .filter_map(|d| Some(r.corpo(&d.id)?.0))
        .collect();
    w.sim
        .moveis
        .iter()
        .filter(|c| {
            c.velocidade.length() < PARADO
                && c.angular.length() < PARADO
                && barram.contains(&c.chave)
        })
        .map(|c| StaticCollider {
            shape: c.shape.clone(),
            material: c.material,
        })
        .collect()
}

/// Rios que valem pela definição: os de `corrente`, que o jogo trata como água no rio inteiro, e os que ainda não
/// foram construídos.
fn aguas(w: &World<GameRules>) -> Vec<AguaDefinida> {
    if w.scene.dim == Dim::D2 {
        return Vec::new();
    }
    let lod = w.lod_extension();
    (w.defs.values())
        .filter_map(|d| {
            let t = Tracado::com_corrente(d).or_else(|| {
                lod.is_some_and(|l| l.adormecida(&d.id))
                    .then(|| Tracado::de_rio(d))?
            })?;
            let material = match &d.kind {
                EntityKind::Gerador { params, .. } => {
                    w.materiais.id(params.get_str("material", "agua"))
                }
                _ => return None,
            };
            let mut b = d.id.clone().into_bytes();
            t.marcar(|x| b.extend(x.to_le_bytes()));
            b.extend(material.0.to_le_bytes());
            Some(AguaDefinida {
                chave: hash64(&b),
                caixa: t.caixa(),
                material,
                nivel: Arc::new(move |x, z| t.nivel(x, z)),
            })
        })
        .collect()
}

/// Corpos das passagens: chão, por mais leve que seja cada partícula.
fn apoios(w: &World<GameRules>) -> BTreeSet<BodyId> {
    (w.extension::<PassagensExtension>().into_iter())
        .flat_map(PassagensExtension::todas)
        .filter_map(|(id, _)| w.entity(id).map(|e| e.corpo))
        .filter(|c| c.is_some())
        .collect()
}

/// Áreas das passagens da cena.
fn pontes(w: &World<GameRules>) -> Vec<Aabb> {
    (w.extension::<PassagensExtension>().into_iter())
        .flat_map(PassagensExtension::todas)
        .map(|(_, a)| *a)
        .collect()
}

/// Põe no retrato as partículas das passagens que dormem.
fn com_dormentes(sim: &mut Sim, dormem: &[Tarefa<Arc<Graos>>]) {
    let p = &mut sim.particles;
    for g in dormem.iter().filter_map(Tarefa::esperar) {
        for x in g.lista() {
            p.pos.push(x.pos);
            p.inv_mass.push(0.0);
            p.radius.push(x.raio);
            p.material.push(x.material);
            p.temperature.push(sim.config.ambient_temperature);
            p.phase.push(Phase::Solid);
            p.body.push(BodyId::NONE);
            p.flags.push(ParticleFlags::FIXED);
        }
    }
}

/// Regiões do campo que um caminho de `de` a `para` pode usar: o trecho entre os dois e as pontes perto dele, das mais
/// perto da reta para as mais longe.
fn trecho(
    n: &NavWorld,
    limites: Option<Aabb>,
    pontes: &[Aabb],
    de: Vec3,
    para: Vec3,
) -> Vec<RegionCoord> {
    if n.dim() == Dim::D2 || !(de.is_finite() && para.is_finite()) {
        return Vec::new();
    }
    let para = de + horizontal(para - de, false).clamp_length_max(TRECHO.0);
    let a_reta = |p: Vec3| {
        let (d, v) = (para - de, horizontal(p - de, false));
        let t = (v.dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
        v.distance(d * t)
    };
    let mut caixa = Aabb::new(de.min(para), de.max(para));
    for p in pontes.iter().filter(|p| a_reta(p.center()) < PONTE_PERTO) {
        caixa.grow(p.min);
        caixa.grow(p.max);
    }
    let margem = Vec3::splat(MARGEM_DO_TRECHO);
    (caixa.min, caixa.max) = (caixa.min - margem, caixa.max + margem);
    let grade = n.grid();
    let mut v: Vec<(f32, RegionCoord)> = (n.regions_in(&caixa).into_iter())
        .filter(|c| {
            let r = grade.bounds(*c);
            limites.is_none_or(|b| {
                r.max.x > b.min.x && r.min.x < b.max.x && r.max.z > b.min.z && r.min.z < b.max.z
            })
        })
        .map(|c| (a_reta(grade.center(c)), c))
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    v.into_iter().take(TRECHO.1).map(|x| x.1).collect()
}

/// O caminho a pé e, se não há nenhum e quem anda sabe nadar, a nado.
fn a_pe_ou_a_nado(
    n: &NavWorld,
    de: Vec3,
    para: Vec3,
    perfil: &AgentProfile,
    nada: bool,
    contar: &dyn Fn(u32),
) -> Result<Path, NavError> {
    let r = n.find_path_contando(de, para, perfil, contar);
    if r.is_ok() || !nada || perfil.nada || !n.tem_agua_funda(perfil) {
        return r;
    }
    let a_nado = AgentProfile {
        nada: true,
        ..perfil.clone()
    };
    n.find_path_contando(de, para, &a_nado, contar)
}

fn retratar(w: &World<GameRules>, reserva: &Retrato) -> Sim {
    let sim = &w.sim;
    let mut s = reserva
        .lock()
        .take()
        .unwrap_or_else(|| Sim::new(sim.config.clone()));
    let (d, o) = (&mut s.particles, &sim.particles);
    d.pos.clone_from(&o.pos);
    d.inv_mass.clone_from(&o.inv_mass);
    d.radius.clone_from(&o.radius);
    d.material.clone_from(&o.material);
    d.temperature.clone_from(&o.temperature);
    d.phase.clone_from(&o.phase);
    d.body.clone_from(&o.body);
    d.flags.clone_from(&o.flags);
    let parados = moveis_parados(w);
    if !s.colliders.iter().eq(sim.colliders.iter().chain(&parados)) {
        s.colliders.clone_from(&sim.colliders);
        s.colliders.extend(parados);
    }
    if s.materials.len() != sim.materials.len() || s.step_index.is_multiple_of(600) {
        s.materials = sim.materials.clone();
    }
    s.config = sim.config.clone();
    s.step_index = sim.step_index;
    s
}

/// Métricas da navegação.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavMetrics {
    /// Regiões com tile carregado.
    pub regioes: usize,
    /// Células de navegação.
    pub celulas: usize,
    /// Colunas refeitas no último passo.
    pub colunas_ultimo_passo: usize,
    /// Tempo da atualização do último passo, ms.
    pub ultimo_ms: f64,
    /// Tempo do último planejamento (refazer a área + A*), ms.
    pub ultimo_plano_ms: f64,
    /// Rotas em andamento.
    pub rotas: usize,
    /// Revisão do campo (muda a cada alteração).
    pub revisao: u64,
}

/// Prévia de caminho.
#[derive(Clone, Debug, PartialEq)]
pub struct PathPreview {
    /// Pontos.
    pub pontos: Vec<Vec3>,
    /// Comprimento, m.
    pub comprimento: f32,
    /// Custo.
    pub custo: f32,
    /// Chega ao destino (falso = parcial, até a borda das regiões carregadas).
    pub completo: bool,
}

/// Extensão `nav` (ver o módulo).
pub struct NavExtension {
    cfg: NavSettings,
    estado: EstadoNav,
    nav: Option<Arc<NavWorld>>,
    voo: Option<Voo>,
    reserva: Retrato,
    varreu_em: u64,
    regioes_em: u64,
    /// O campo do save, para montar ao reabrir.
    retomar: Option<Campo>,
    metricas: NavMetrics,
}

/// O que o campo tem carregado e quando foi conferido: quem reabre o save continua do mesmo ponto.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Campo {
    regioes: Vec<RegionCoord>,
    varreu_em: u64,
    regioes_em: u64,
}

impl std::fmt::Debug for NavExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NavExtension")
            .field("agentes", &self.estado.agentes.len())
            .field("regioes", &self.metricas.regioes)
            .finish()
    }
}

/// Perfil de navegação pelo nome (desconhecido = humano).
pub fn profile(nome: &str) -> AgentProfile {
    match nome {
        "nadador" => AgentProfile::nadador(),
        "bombeiro" => AgentProfile::bombeiro(),
        "animal_pequeno" | "animal" => AgentProfile::animal_pequeno(),
        "plataforma" => AgentProfile::plataforma(),
        _ => AgentProfile::humano(),
    }
}

/// Direção do olhar (yaw/pitch em graus, convenção do módulo).
pub fn look_dir(yaw: f32, pitch: f32) -> Vec3 {
    look_rotation(yaw, pitch) * Vec3::Z
}

/// Rotação do olhar (olha para `rot * +Z`).
pub fn look_rotation(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(-yaw.to_radians()) * Quat::from_rotation_x(pitch.to_radians())
}

/// Yaw e pitch (graus) que olham na direção dada.
pub fn yaw_pitch_of(d: Vec3) -> (f32, f32) {
    let d = d.normalize_or(Vec3::Z);
    let yaw = (-d.x).atan2(d.z).to_degrees();
    let pitch = (-d.y).clamp(-1.0, 1.0).asin().to_degrees();
    (yaw, pitch)
}

fn wrap180(a: f32) -> f32 {
    let mut x = (a + 180.0).rem_euclid(360.0) - 180.0;
    if x <= -180.0 {
        x += 360.0;
    }
    x
}

fn texto(p: &ValueMap, k: &str) -> Option<String> {
    p.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

fn num(p: &ValueMap, k: &str) -> Option<f32> {
    p.get(k).and_then(Value::as_f32).filter(|x| x.is_finite())
}

fn vetor(p: &ValueMap, k: &str) -> Option<Vec3> {
    let v = p.get(k)?;
    v.as_vec3().or_else(|| {
        let l = v.as_list()?;
        (l.len() == 3).then(|| {
            Vec3::new(
                l[0].as_f32().unwrap_or(0.0),
                l[1].as_f32().unwrap_or(0.0),
                l[2].as_f32().unwrap_or(0.0),
            )
        })
    })
}

fn tem_corpo(w: &World<GameRules>, id: &str) -> bool {
    w.extension::<BodiesExtension>()
        .and_then(|b| b.body(id))
        .is_some_and(|r| r.ativo)
}

/// Raio e altura do personagem da entidade (a física não usa a escala dela).
fn medidas(w: &World<GameRules>, id: &str) -> Option<(f32, f32)> {
    let p = match &w.defs.get(id)?.kind {
        EntityKind::Modelo(m) => m.personagem.as_ref()?,
        EntityKind::Sprite(s) => s.personagem.as_ref()?,
        _ => return None,
    };
    Some((p.raio, p.altura))
}

/// Ordem de andar de um personagem; `passagem` marca quem só sai da frente.
fn mandar_andar(
    w: &mut World<GameRules>,
    id: &str,
    dir: Vec3,
    mult: f32,
    passo: u64,
    passagem: bool,
) {
    let mut params = ValueMap::new();
    params.insert("direcao".into(), Value::Vec3(dir));
    params.insert("velocidade".into(), Value::Float(mult as f64));
    if passagem {
        params.insert(TAG_DA_PASSAGEM.into(), Value::Bool(true));
    }
    w.acoes.entry(id.to_string()).or_default().insert(
        ACAO_MOVER.into(),
        ActionState {
            valor: 1.0,
            eixo: Vec2::ZERO,
            params,
            passo,
        },
    );
}

/// O personagem mais perto, entre os que encostam em `id`.
fn quem_encosta(w: &World<GameRules>, id: &str, pos: Vec3) -> Option<(String, Vec3)> {
    let meu = medidas(w, id)?.0;
    (w.defs.keys())
        .filter(|o| o.as_str() != id)
        .filter_map(|o| Some((o, medidas(w, o)?.0, w.entity_position(o)?)))
        .map(|(o, raio, q)| (o, q, horizontal(q - pos, false).length() - raio))
        .filter(|(_, q, d)| *d < meu + ENCOSTADO && (q.y - pos.y).abs() < 1.0)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(o, q, _)| (o.clone(), q))
}

/// Próximo ponto de quem está em `pos` quando o caminho chega: o fim do trecho em cima do qual está, se já passou do
/// começo; senão, o começo.
fn ja_saiu(pontos: &[Vec3], pos: Vec3, d2: bool) -> usize {
    let mut antes = 0.0;
    let mut k = 0;
    for (i, w) in pontos.windows(2).enumerate() {
        let trecho = horizontal(w[1] - w[0], d2);
        let andou = horizontal(pos - w[0], d2);
        let t = andou.dot(trecho) / trecho.length_squared().max(1e-6);
        if t > 0.0 && t < 1.0 && (andou - trecho * t).length() < FORA_DO_TRECHO {
            k = i + 1;
        }
        antes += trecho.length();
        if antes > JA_ANDOU {
            break;
        }
    }
    k
}

fn horizontal(v: Vec3, d2: bool) -> Vec3 {
    if d2 {
        Vec3::new(v.x, 0.0, 0.0)
    } else {
        Vec3::new(v.x, 0.0, v.z)
    }
}

/// Entidades de topo do mundo vivo que contam para `entity.spawned`/`entity.removed`.
fn topo(w: &World<GameRules>) -> impl Iterator<Item = &String> {
    w.entities
        .iter()
        .filter(|(_, e)| {
            e.grupo.is_none() && !matches!(e.tipo.as_str(), "camera" | "luz" | "pintura")
        })
        .map(|(id, _)| id)
}

impl NavExtension {
    /// Extensão com a configuração dada.
    pub fn new(cfg: NavSettings) -> Self {
        Self {
            cfg,
            estado: EstadoNav::default(),
            nav: None,
            voo: None,
            reserva: Retrato::default(),
            varreu_em: 0,
            regioes_em: 0,
            retomar: None,
            metricas: NavMetrics::default(),
        }
    }

    /// Em caixa, para `WorldOptions::extensoes`.
    pub fn boxed(cfg: NavSettings) -> Box<dyn WorldExtension<GameRules>> {
        Box::new(Self::new(cfg))
    }

    /// Configuração.
    pub fn settings(&self) -> &NavSettings {
        &self.cfg
    }

    /// Mundo de navegação (pode estar ausente se a cena não tiver área navegável).
    pub fn nav_world(&self) -> Option<&NavWorld> {
        self.nav.as_deref()
    }

    /// Métricas.
    pub fn metrics(&self) -> NavMetrics {
        let mut m = self.metricas.clone();
        if let Some(n) = &self.nav {
            m.regioes = n.regioes().len();
            m.celulas = n.quantidade_celulas();
            m.revisao = n.revisao();
        }
        m.rotas = self
            .estado
            .agentes
            .values()
            .filter(|a| a.rota.is_some())
            .count();
        m
    }

    /// Estado de locomoção de uma entidade.
    pub fn agent(&self, id: &str) -> Option<&Agente> {
        self.estado.agentes.get(id)
    }

    /// Entidades com estado de locomoção.
    pub fn agents(&self) -> impl Iterator<Item = (&String, &Agente)> {
        self.estado.agentes.iter()
    }

    /// Caminho de `de` a `para` com o campo atual (sem refazer nada; só leitura).
    pub fn preview(&self, de: Vec3, para: Vec3, perfil: &str) -> Option<PathPreview> {
        let n = self.nav.as_ref()?;
        let perfil = profile(perfil);
        let nada = n.dim() == Dim::D3;
        let p = a_pe_ou_a_nado(n, de, para, &perfil, nada, &|_| {}).ok()?;
        Some(PathPreview {
            comprimento: p.comprimento,
            custo: p.custo,
            completo: p.completo,
            pontos: p.pontos,
        })
    }

    /// Regiões da navegação que devem estar carregadas: as ativas dos níveis de detalhe e as vazias
    /// perto dos focos, os limites da cena, ou em volta das entidades.
    fn regioes_necessarias(&self, w: &World<GameRules>, n: &NavWorld) -> Vec<RegionCoord> {
        let mut out: BTreeSet<RegionCoord> = BTreeSet::new();
        if let Some(e) = w.lod_extension()
            && let (Some(g), Some(politica)) = (e.grid(), e.politica())
        {
            let niveis = e.niveis();
            for (c, _) in niveis.iter().filter(|(_, n)| *n == LodLevel::Ativo) {
                out.extend(n.regions_in(&g.bounds(*c)));
            }
            // os níveis de detalhe só listam regiões com partículas; o chão estático sem nada em
            // cima também é caminho
            if !niveis.is_empty() {
                // só depende dos focos: a mesma lista depois de reabrir um snapshot
                let alcance = politica.active_radius + politica.hysteresis;
                for c in g.regions_near(&w.lod_foci(), alcance) {
                    let caixa = g.bounds(c);
                    let fora = w.sim.config.bounds.is_some_and(|b| {
                        caixa.max.x <= b.min.x
                            || caixa.min.x >= b.max.x
                            || caixa.max.z <= b.min.z
                            || caixa.min.z >= b.max.z
                    });
                    if fora || niveis.binary_search_by(|x| x.0.cmp(&c)).is_ok() {
                        continue;
                    }
                    out.extend(n.regions_in(&caixa));
                }
            }
        }
        if out.is_empty()
            && let Some(b) = w.sim.config.bounds
        {
            let area = (b.max.x - b.min.x) * (b.max.z - b.min.z).max(1.0);
            if area <= 512.0 * 512.0 {
                out.extend(n.regions_in(&b));
            }
        }
        if out.is_empty() {
            for e in w.entities.values().filter(|e| e.grupo.is_none()) {
                if let Some(p) = w.entity_position(&e.id) {
                    let r = Vec3::splat(16.0);
                    out.extend(n.regions_in(&Aabb {
                        min: p - r,
                        max: p + r,
                    }));
                }
                if out.len() > 64 {
                    break;
                }
            }
        }
        // o caminho de cada um
        let pontes = pontes(w);
        let rotas = (self.estado.agentes.iter()).filter_map(|(id, a)| {
            let para = match &a.rota.as_ref()?.alvo {
                AlvoRota::Ponto(p) => *p,
                AlvoRota::Entidade { id, .. } => w.entity_position(id)?,
            };
            Some((w.entity_position(id)?, para))
        });
        for (de, para) in rotas.chain(self.estado.pedidos.values().map(|p| (p.de, p.para))) {
            out.extend(trecho(n, w.sim.config.bounds, &pontes, de, para));
        }
        out.into_iter().collect()
    }

    /// Cria o mundo de navegação e carrega as regiões.
    fn montar(&mut self, w: &World<GameRules>) {
        let mut cfg = NavConfig {
            celula: self.cfg.celula,
            max_nos: NOS_POR_BUSCA,
            ..NavConfig::default()
        };
        cfg.ignorar_corpos = corpos_articulados(w);
        cfg.corpos_de_apoio = apoios(w);
        let mut sim = retratar(w, &self.reserva);
        match NavWorld::for_sim(
            &sim,
            self.cfg.tamanho_regiao,
            cfg,
            &TabelaCustos::default(),
            &w.materiais,
        ) {
            Ok(mut n) => {
                n.definir_aguas(aguas(w));
                let salvo = self.retomar.take();
                let regioes = match &salvo {
                    Some(c) => c.regioes.clone(),
                    None => self.regioes_necessarias(w, &n),
                };
                com_dormentes(&mut sim, &dormentes(w, &n, |c| regioes.contains(c)));
                let rel = n.build_regions(&sim, &regioes);
                tracing::debug!(
                    "nav: {} regiões, {} colunas em {:.1} ms",
                    rel.regioes.len(),
                    rel.colunas,
                    rel.tempo_ms
                );
                self.nav = Some(Arc::new(n));
                let agora = w.sim.step_index;
                (self.varreu_em, self.regioes_em) =
                    salvo.map_or((agora, agora), |c| (c.varreu_em, c.regioes_em));
            }
            Err(e) => {
                tracing::warn!("nav: sem navegação nesta cena ({e})");
                self.nav = None;
            }
        }
    }

    /// O campo novo entra: quem passa por onde ele mudou (porta que abriu ou fechou, parede que caiu) procura
    /// outro caminho.
    fn aplicar_mapa(&mut self, m: &Mapa, passo: u64) {
        if let Some(n) = &m.nav {
            self.nav = Some(n.clone());
            self.metricas.colunas_ultimo_passo = m.colunas;
            self.metricas.ultimo_ms = m.varredura_ms;
        }
        if m.plano_ms > 0.0 {
            self.metricas.ultimo_plano_ms = m.plano_ms;
        }
        for a in &m.areas {
            let folga = Vec3::new(1.0, 2.0, 1.0);
            let area = Aabb::new(a.min - folga, a.max + folga);
            for rota in (self.estado.agentes.values_mut()).filter_map(|x| x.rota.as_mut()) {
                let mut antes = None;
                let passa = rota.pontos[rota.k.min(rota.pontos.len())..]
                    .iter()
                    .any(|p| {
                        let de = antes.replace(*p).unwrap_or(*p);
                        de.min(*p).cmple(area.max).all() && de.max(*p).cmpge(area.min).all()
                    });
                if passa {
                    rota.proximo_plano = rota.proximo_plano.min(passo);
                } else if rota.sem_caminho > 0 {
                    // pode ter aberto a passagem que faltava; água correndo muda o campo sem parar
                    rota.proximo_plano = rota.proximo_plano.min(passo + TENTAR_DE_NOVO.0);
                }
            }
        }
    }

    /// Recebe o que a tarefa em andamento entrega neste passo e, quando ela acaba, manda a próxima.
    fn atualizar(&mut self, w: &World<GameRules>) {
        let passo = w.sim.step_index;
        if let Some(e) = self.voo.as_mut().map(|v| v.receber(passo)) {
            self.estado.respostas.extend(e.caminhos);
            if let Some(m) = e.mapa {
                self.aplicar_mapa(&m, passo);
            }
            if e.fim {
                self.voo = None;
            }
        }
        let vencida = passo >= self.varreu_em + PERIODO_VARREDURA;
        if self.voo.is_some() || (self.estado.pedidos.is_empty() && !vencida) {
            return;
        }
        let Some(atual) = &self.nav else {
            // sem campo não há caminho
            let sem = std::mem::take(&mut self.estado.pedidos);
            self.estado
                .respostas
                .extend(sem.into_keys().map(|k| (k, None)));
            return;
        };
        let mut n = (**atual).clone();
        n.config_mut().ignorar_corpos = corpos_articulados(w);
        n.config_mut().corpos_de_apoio = apoios(w);
        let mut novas = Vec::new();
        let mut faltam = false;
        if passo >= self.regioes_em + 30 {
            self.regioes_em = passo;
            n.definir_aguas(aguas(w));
            let precisa = self.regioes_necessarias(w, &n);
            for c in n.regioes() {
                if precisa.binary_search(&c).is_err() {
                    n.remove_region(c);
                }
            }
            // as mais perto dos focos primeiro, poucas por tarefa: quem corre pela pista abre uma faixa
            // inteira de uma vez, e o passo marcado não pode ficar esperando por ela
            let focos = w.lod_foci();
            let grade = n.grid();
            let mut faixa: Vec<(f32, RegionCoord)> = precisa
                .into_iter()
                .filter(|c| !n.tem_regiao(*c))
                .map(|c| (grade.distance_to_foci(c, &focos), c))
                .collect();
            faixa.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            faltam = faixa.len() > REGIOES_POR_TAREFA;
            novas = faixa
                .into_iter()
                .take(REGIOES_POR_TAREFA)
                .map(|x| x.1)
                .collect();
            if let Some(agg) = w.lod_extension().and_then(|l| l.aggregate()) {
                n.atualizar_agregado(agg);
            }
        }
        if faltam {
            // o resto entra na próxima tarefa
            self.regioes_em = passo.saturating_sub(30);
        }
        // prazo mínimo em tempo de jogo: 3 passos a 120 Hz seriam só 25 ms
        let dt = w.sim.config.dt.max(1e-4);
        let atraso = ((0.05 / dt - 1e-3).ceil() as u64).max(ATRASO_NAV);
        let decorridos = passo.saturating_sub(self.varreu_em).clamp(1, 8) as usize;
        self.varreu_em = passo;
        let colunas = self.cfg.colunas_por_passo * decorridos;
        let margem = Vec3::splat(self.cfg.margem_planejamento);
        // as mais curtas primeiro, para uma busca longa não atrasar as outras; quem já esperou demais passa à
        // frente. O pedido cujo trecho ainda não coube nas regiões da tarefa espera a seguinte
        let mut pedidos: Vec<(u64, Pedido)> = std::mem::take(&mut self.estado.pedidos)
            .into_iter()
            .collect();
        pedidos.sort_by(|a, b| {
            let d = |p: &Pedido| p.de.distance_squared(p.para);
            let velho = |p: &Pedido| passo < p.em + IDADE_PEDIDO;
            velho(&a.1)
                .cmp(&velho(&b.1))
                .then(d(&a.1).total_cmp(&d(&b.1)))
                .then(a.0.cmp(&b.0))
        });
        let pontes = pontes(w);
        let limites = w.sim.config.bounds;
        let mut cabem = REGIOES_POR_TAREFA;
        let mut no_caminho: BTreeSet<RegionCoord> = BTreeSet::new();
        let mut parte: Vec<RegionCoord> = Vec::new();
        let mut prontos: Vec<(u64, Pedido, Vec<RegionCoord>)> = Vec::new();
        for (k, p) in pedidos {
            let mut faltam: Vec<RegionCoord> = trecho(&n, limites, &pontes, p.de, p.para)
                .into_iter()
                .filter(|c| !n.tem_regiao(*c) && !no_caminho.contains(c))
                .collect();
            if faltam.len() <= cabem {
                cabem -= faltam.len();
                no_caminho.extend(faltam.iter().copied());
                prontos.push((k, p, faltam));
            } else {
                faltam.truncate(cabem);
                cabem = 0;
                parte.extend(faltam);
                self.estado.pedidos.insert(k, p);
            }
        }
        novas.retain(|c| !no_caminho.contains(c) && !parte.contains(c));
        novas.truncate(cabem);
        let novas = [parte, novas].concat();
        let dormem = dormentes(w, &n, |c| {
            n.tem_regiao(*c) || no_caminho.contains(c) || novas.contains(c)
        });
        let refaz = if w.lod_extension().is_some_and(|l| !l.niveis().is_empty()) {
            REFAZ
        } else {
            f32::INFINITY
        };
        let mut sim = retratar(w, &self.reserva);
        let reserva = self.reserva.clone();
        let andamento = Andamento::novo(passo, atraso, dt);
        let a = andamento.clone();
        let tarefa = Tarefa::nova(move || {
            a.comecar();
            let _fim = AoSair(a.clone());
            let mut n = n;
            com_dormentes(&mut sim, &dormem);
            let mut rel = n.update_from_sim(&sim, Orcamento::colunas(colunas));
            a.contar(rel.colunas as u64);
            let t0 = std::time::Instant::now();
            // o campo em volta das rotas acompanha o `Sim`: o caminho não depende de até onde a varredura
            // chegou. Colisor que mudou já foi refeito na varredura; aqui bastam as partículas
            let caixas: Vec<Aabb> = prontos
                .iter()
                .map(|(_, p, _)| {
                    let para = p.de + (p.para - p.de).clamp_length_max(refaz);
                    Aabb {
                        min: p.de.min(para) - margem,
                        max: p.de.max(para) + margem,
                    }
                })
                .collect();
            let r = n.refazer_particulas(&sim, &caixas);
            a.contar(r.colunas as u64);
            rel.areas_alteradas.extend(r.areas_alteradas);
            let houve = !prontos.is_empty();
            for (k, p, faltam) in prontos {
                if !faltam.is_empty() {
                    let r = n.build_regions(&sim, &faltam);
                    a.contar(r.colunas as u64 * COLUNA_NOVA);
                }
                let mut perfil = profile(&p.perfil);
                if let Some((raio, altura)) = p.corpo {
                    (perfil.raio, perfil.altura) = (raio, altura);
                }
                let contar = |nos: u32| a.contar(u64::from(nos));
                let nada = p.corpo.is_some() && n.dim() == Dim::D3;
                let c = a_pe_ou_a_nado(&n, p.de, p.para, &perfil, nada, &contar);
                let c = c.ok().map(|c| {
                    let sobras = c.folgas.iter().map(|f| f - perfil.raio).collect();
                    (c.pontos, sobras)
                });
                a.caminho(k, c);
            }
            let plano_ms = if houve {
                t0.elapsed().as_secs_f64() * 1e3
            } else {
                0.0
            };
            if !novas.is_empty() {
                let r = n.build_regions(&sim, &novas);
                a.contar(r.colunas as u64 * COLUNA_NOVA);
            }
            *reserva.lock() = Some(sim);
            a.mapa(Mapa {
                colunas: rel.colunas_alteradas.max(rel.colunas),
                varredura_ms: rel.tempo_ms,
                plano_ms,
                areas: rel.areas_alteradas,
                nav: Some(Arc::new(n)),
            });
        });
        self.voo = Some(Voo::novo(andamento, tarefa));
    }

    /// Pede um caminho; a resposta chega em [`EstadoNav::respostas`] com o número devolvido.
    fn pedir(
        &mut self,
        em: u64,
        de: Vec3,
        para: Vec3,
        perfil: &str,
        corpo: Option<(f32, f32)>,
    ) -> u64 {
        let k = self.estado.proximo_pedido;
        self.estado.proximo_pedido += 1;
        self.estado.pedidos.insert(
            k,
            Pedido {
                de,
                para,
                perfil: perfil.to_string(),
                em,
                corpo,
            },
        );
        k
    }

    /// Estado com os caminhos da tarefa em andamento (espera por ela): é o que vai no snapshot e no
    /// hash.
    fn estado_completo(estado: &EstadoNav, voo: Option<&Voo>) -> EstadoNav {
        let mut e = estado.clone();
        e.chegando = voo.map(Voo::falta);
        e
    }

    /// O campo como fica depois da tarefa em andamento.
    fn campo(&self, voo: Option<&Voo>) -> Campo {
        let novo = voo.and_then(Voo::campo);
        Campo {
            regioes: (novo.as_ref().or(self.nav.as_ref())).map_or_else(Vec::new, |n| n.regioes()),
            varreu_em: self.varreu_em,
            regioes_em: self.regioes_em,
        }
    }

    fn agente(&mut self, id: &str) -> &mut Agente {
        self.estado.agentes.entry(id.to_string()).or_default()
    }

    /// Trata as ações de locomoção.
    fn entrada(
        &mut self,
        w: &mut World<GameRules>,
        entidade: &str,
        acao: &str,
        valor: f32,
        eixo: Vec2,
        p: &ValueMap,
    ) {
        let passo = w.sim.step_index;
        // quem a física move só anda por aqui com uma regra de movimento, que não escreve a pose
        if [ACAO_ANDAR_ATE, ACAO_MOVER, ACAO_OLHAR, ACAO_PULAR].contains(&acao)
            && w.movida_pela_fisica(entidade)
            && !tem_regra(w, entidade)
        {
            if acao == ACAO_ANDAR_ATE && !p.get("parar").is_some_and(Value::truthy) {
                w.emit(
                    WorldEvent::new("nav.failed", entidade, "")
                        .with("motivo", "movida_pela_fisica"),
                );
            }
            return;
        }
        // quem ainda não tem agente parte do próprio rumo: com `yaw` 0, qualquer ação o viraria
        if DE_AGENTE.contains(&acao)
            && !self.estado.agentes.contains_key(entidade)
            && !tem_corpo(w, entidade)
            && !w.e_personagem(entidade)
            && let Some(e) = w.entity(entidade)
        {
            let (yaw, _) = yaw_pitch_of(e.transform.rotation * Vec3::Z);
            self.agente(entidade).yaw = yaw;
        }
        match acao {
            ACAO_ANDAR_ATE => {
                if p.get("parar").is_some_and(Value::truthy) {
                    if self.agente(entidade).rota.take().is_some() {
                        self.parar_entidade(w, entidade);
                        w.emit(WorldEvent::new("nav.stopped", entidade, ""));
                    }
                    return;
                }
                let perfil = texto(p, "perfil").unwrap_or_else(|| "humano".into());
                let velocidade = num(p, "velocidade")
                    .filter(|v| *v > 0.0)
                    .unwrap_or(1.0)
                    .clamp(0.1, 4.0);
                let seguir = p.get("seguir").is_some_and(Value::truthy);
                let alvo = match (vetor(p, "destino"), texto(p, "alvo")) {
                    (Some(d), _) if !seguir => AlvoRota::Ponto(d),
                    (_, Some(id)) => {
                        let min = num(p, "distancia").unwrap_or(2.0).max(0.3);
                        let max = num(p, "max_distancia").unwrap_or(min + 2.0).max(min + 0.5);
                        if seguir {
                            AlvoRota::Entidade { id, min, max }
                        } else {
                            match w.entity_position(&id) {
                                Some(pt) => AlvoRota::Ponto(pt),
                                None => {
                                    w.emit(
                                        WorldEvent::new("nav.failed", entidade, &id)
                                            .with("motivo", "alvo_inexistente"),
                                    );
                                    return;
                                }
                            }
                        }
                    }
                    (Some(d), None) => AlvoRota::Ponto(d),
                    (None, None) => {
                        w.emit(
                            WorldEvent::new("nav.failed", entidade, "")
                                .with("motivo", "sem_destino"),
                        );
                        return;
                    }
                };
                let corpo = tem_corpo(w, entidade);
                let chegada = match &alvo {
                    AlvoRota::Ponto(_) => num(p, "distancia")
                        .filter(|d| *d > 0.0)
                        .unwrap_or(if corpo { 0.8 } else { 0.4 }),
                    AlvoRota::Entidade { min, .. } => *min,
                };
                let pos = w.entity_position(entidade).unwrap_or_default();
                let ag = self.agente(entidade);
                ag.mover = None;
                // ordem nova no meio de uma rota (inimigo que persegue manda várias por segundo):
                // segue pelo caminho atual até o novo chegar, e o cálculo em andamento vale
                let (pontos, sobras, k, pedido, falhas) = ag
                    .rota
                    .take()
                    .map(|r| {
                        // a mesma ordem repetida não recomeça a contagem de quem não acha caminho
                        let falhas = if r.alvo == alvo {
                            (r.sem_caminho, r.proximo_plano)
                        } else {
                            (0, passo)
                        };
                        (r.pontos, r.sobras, r.k, r.pedido, falhas)
                    })
                    .unwrap_or((Vec::new(), Vec::new(), 0, None, (0, passo)));
                ag.rota = Some(Rota {
                    alvo,
                    pontos,
                    sobras,
                    espera: 0,
                    recuo: None,
                    sem_caminho: falhas.0,
                    k,
                    chegada,
                    velocidade,
                    perfil,
                    proximo_plano: if falhas.0 > 0 { falhas.1 } else { passo },
                    checagem: (passo, pos),
                    sem_progresso: 0,
                    esperando: false,
                    pedido,
                });
            }
            ACAO_MOVER => {
                if eixo.length_squared() < 1e-6 && valor.abs() < 1e-6 {
                    if let Some(ag) = self.estado.agentes.get_mut(entidade) {
                        ag.mover = None;
                    }
                    self.parar_entidade(w, entidade);
                    return;
                }
                let dt = w.sim.config.dt.max(1e-4) as f64;
                let ate = num(p, "duracao_s")
                    .filter(|d| *d > 0.0)
                    .map(|d| passo + (d as f64 / dt).round().max(1.0) as u64);
                let ag = self.agente(entidade);
                ag.rota = None;
                ag.mover = Some(Movimento {
                    frente: eixo.y.clamp(-1.0, 1.0),
                    lado: eixo.x.clamp(-1.0, 1.0),
                    correr: p.get("correr").is_some_and(Value::truthy),
                    agachar: p.get("agachar").is_some_and(Value::truthy),
                    ate_passo: ate,
                });
            }
            ACAO_OLHAR => {
                let eu = w.entity_position(entidade).unwrap_or_default()
                    + Vec3::Y * self.cfg.altura_olhos;
                let alvo_pos =
                    texto(p, "alvo").and_then(|id| w.entity_position(&id).map(|q| (id, q)));
                let diz = ["yaw", "delta_yaw", "delta_pitch"];
                if diz.iter().all(|k| num(p, k).is_none())
                    && vetor(p, "ponto").is_none()
                    && alvo_pos.is_none()
                {
                    // o mouse sobre um veículo manda `olhar` sem dizer para onde: não é um pedido
                    return;
                }
                let ag = self.agente(entidade);
                if let (Some(y), Some(pt)) = (num(p, "yaw"), num(p, "pitch")) {
                    ag.yaw = wrap180(y);
                    ag.pitch = pt.clamp(-90.0, 90.0);
                    ag.olhar_alvo = None;
                } else if num(p, "delta_yaw").is_some() || num(p, "delta_pitch").is_some() {
                    ag.yaw = wrap180(ag.yaw + num(p, "delta_yaw").unwrap_or(0.0));
                    ag.pitch = (ag.pitch + num(p, "delta_pitch").unwrap_or(0.0)).clamp(-90.0, 90.0);
                    ag.olhar_alvo = None;
                } else if let Some(pt) = vetor(p, "ponto") {
                    let (y, pi) = yaw_pitch_of(pt - eu);
                    ag.yaw = y;
                    ag.pitch = pi;
                    ag.olhar_alvo = None;
                } else if let Some((id, q)) = alvo_pos {
                    let (y, pi) = yaw_pitch_of(q - eu);
                    ag.yaw = y;
                    ag.pitch = pi;
                    ag.olhar_alvo = Some(id);
                }
            }
            ACAO_PULAR if valor > 0.0 && !tem_corpo(w, entidade) && !w.e_personagem(entidade) => {
                let ag = self.agente(entidade);
                if ag.pulo.is_none() {
                    ag.pulo = Some((0.0, 4.5));
                }
            }
            ACAO_ATACAR => {
                let novo = texto(p, "alvo");
                let ag = self.agente(entidade);
                if ag.alvo_ataque != novo {
                    ag.alvo_ataque = novo.clone();
                    w.emit(WorldEvent::new(
                        "entity.target_changed",
                        entidade,
                        novo.as_deref().unwrap_or(""),
                    ));
                }
            }
            ACAO_SELECIONAR_SLOT => {
                self.agente(entidade).slot = valor.round().max(0.0) as i32;
            }
            ACAO_TROCAR_MAOS => {
                let ag = self.agente(entidade);
                let principal = ag.slot;
                if let Some(sec) = ag.mao_secundaria {
                    ag.slot = sec;
                }
                ag.mao_secundaria = Some(principal);
            }
            _ => {}
        }
    }

    /// Para o corpo (ação `andar` zerada) depois de uma rota ou movimento.
    fn parar_entidade(&mut self, w: &mut World<GameRules>, id: &str) {
        let passo = w.sim.step_index;
        let personagem = w.e_personagem(id);
        if let Some(a) = w.acoes.get_mut(id)
            && let Some(an) = a.get_mut(if personagem { ACAO_MOVER } else { "andar" })
        {
            an.valor = 0.0;
            an.eixo = Vec2::ZERO;
            an.passo = passo;
            if personagem {
                an.params.clear();
            }
        }
    }

    /// Um passo de locomoção de todas as entidades com intenção.
    fn locomover(&mut self, w: &mut World<GameRules>) {
        let dt = w.sim.config.dt.max(1e-4);
        let passo = w.sim.step_index;
        let d2 = w.scene.dim == Dim::D2;
        if !d2 {
            self.dar_passagem_parados(w, passo);
        }
        let ids: Vec<String> = self.estado.agentes.keys().cloned().collect();
        for id in ids {
            let Some(pos) = w.entity_position(&id) else {
                // a entidade saiu do mundo
                if let Some(ag) = self.estado.agentes.remove(&id)
                    && ag.rota.is_some()
                {
                    w.emit(
                        WorldEvent::new("nav.failed", &id, "").with("motivo", "entidade_removida"),
                    );
                }
                continue;
            };
            let corpo = tem_corpo(w, &id);
            // velocidade medida
            if let Some(ag) = self.estado.agentes.get_mut(&id) {
                if let Some(ant) = ag.posicao {
                    ag.velocidade = (pos - ant) / dt;
                }
                ag.posicao = Some(pos);
            }
            // olhar que acompanha uma entidade
            let olhar_alvo = self
                .estado
                .agentes
                .get(&id)
                .and_then(|a| a.olhar_alvo.clone());
            if let Some(alvo) = olhar_alvo {
                match w.entity_position(&alvo) {
                    Some(q) => {
                        let (y, p) = yaw_pitch_of(q - (pos + Vec3::Y * self.cfg.altura_olhos));
                        let ag = self.agente(&id);
                        ag.yaw = y;
                        ag.pitch = p;
                    }
                    None => self.agente(&id).olhar_alvo = None,
                }
            }
            // intenção: direção horizontal desejada e velocidade relativa
            let mut intencao: Option<(Vec3, f32)> = None;
            let mut virar_para: Option<f32> = None;
            if self
                .estado
                .agentes
                .get(&id)
                .is_some_and(|a| a.rota.is_some())
            {
                intencao = self.seguir_rota(w, &id, pos, corpo, passo);
            } else if let Some(m) = self.estado.agentes.get(&id).and_then(|a| a.mover) {
                if m.ate_passo.is_some_and(|f| passo >= f) {
                    self.agente(&id).mover = None;
                    self.parar_entidade(w, &id);
                } else {
                    let ag = &self.estado.agentes[&id];
                    let frente = horizontal(look_dir(ag.yaw, 0.0), d2).normalize_or_zero();
                    let direita = if d2 {
                        Vec3::ZERO
                    } else {
                        (look_rotation(ag.yaw, 0.0) * Vec3::NEG_X).normalize_or_zero()
                    };
                    let v = frente * m.frente + direita * m.lado;
                    let mult = if m.correr {
                        1.8
                    } else if m.agachar {
                        0.4
                    } else {
                        1.0
                    };
                    if v.length_squared() > 1e-6 {
                        intencao = Some((v.clamp_length_max(1.0), mult));
                    }
                }
            } else if corpo {
                virar_para = self
                    .estado
                    .agentes
                    .get(&id)
                    .filter(|a| a.olhar_alvo.is_some())
                    .map(|a| a.yaw);
            }
            if corpo {
                self.dirigir_corpo(w, &id, intencao, virar_para, passo);
            } else if w.e_personagem(&id) {
                self.dirigir_personagem(w, &id, intencao, passo);
            } else {
                self.mover_cinematico(w, &id, pos, intencao, dt, d2);
            }
            if self.estado.agentes.get(&id).is_some_and(Agente::ocioso) && intencao.is_none() {
                self.estado.agentes.remove(&id);
            }
        }
    }

    /// Personagens com a etiqueta [`TAG_DA_PASSAGEM`], parados e sem ordem: saem da frente de quem encosta.
    fn dar_passagem_parados(&mut self, w: &mut World<GameRules>, passo: u64) {
        let gentis: Vec<String> = (w.defs.iter())
            .filter(|(id, d)| {
                d.tags.iter().any(|t| t == TAG_DA_PASSAGEM)
                    && w.e_personagem(id)
                    && (self.estado.agentes.get(*id))
                        .is_none_or(|a| a.rota.is_none() && a.mover.is_none())
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in gentis {
            let Some(pos) = w.entity_position(&id) else {
                continue;
            };
            let sai = quem_encosta(w, &id, pos)
                .and_then(|(alvo, q)| self.da_passagem(w, &id, "humano", pos, &alvo, q));
            match sai {
                Some(dir) => mandar_andar(w, &id, dir, DEVAGAR, passo, true),
                // só para o que foi mandado aqui: o resto é ordem de outro
                None if (w.acoes.get(&id).and_then(|a| a.get(ACAO_MOVER)))
                    .is_some_and(|m| m.params.contains_key(TAG_DA_PASSAGEM)) =>
                {
                    self.parar_se_anda(w, &id);
                }
                None => {}
            }
        }
    }

    /// Para quem ainda anda por ter dado passagem.
    fn parar_se_anda(&mut self, w: &mut World<GameRules>, id: &str) {
        if (w.acoes.get(id).and_then(|a| a.get(ACAO_MOVER)))
            .is_some_and(|m| m.valor != 0.0 || m.eixo != Vec2::ZERO)
        {
            self.parar_entidade(w, id);
        }
    }

    /// Para onde sai quem está encostado em `alvo`: para trás e para o lado, sem entrar em água, fogo ou queda.
    /// `None` se não está no caminho ou não há para onde sair.
    fn da_passagem(
        &self,
        w: &World<GameRules>,
        id: &str,
        perfil: &str,
        pos: Vec3,
        alvo: &str,
        destino: Vec3,
    ) -> Option<Vec3> {
        let (meu, dele) = (medidas(w, id)?, medidas(w, alvo)?);
        let de = horizontal(pos - destino, false);
        if de.length() >= meu.0 + dele.0 + ENCOSTADO || (pos.y - destino.y).abs() > 1.0 {
            return None;
        }
        let nav = self.nav.as_deref()?;
        let mut perfil = profile(perfil);
        (perfil.raio, perfil.altura) = meu;
        let aqui = nav.celula_em(pos)?;
        let custo = nav.custo_celula(&aqui, &perfil).unwrap_or(1.0);
        let seguro = |d: Vec3| {
            [0.3, 0.6].into_iter().all(|s| {
                let p = pos + d * s;
                nav.custo_em(p, &perfil).is_some_and(|m| m <= custo + 0.6)
                    && nav.celula_em(p).is_some_and(|c| {
                        c.agua <= aqui.agua + 0.05
                            && (c.piso - aqui.piso).abs() <= perfil.altura_passo
                    })
            })
        };
        let tras = de.normalize_or(Vec3::X);
        let lado = Vec3::new(-tras.z, 0.0, tras.x);
        [tras + lado, tras - lado, lado, -lado, tras]
            .into_iter()
            .map(Vec3::normalize)
            .find(|d| seguro(*d))
    }

    /// Vão estreito logo adiante e alguém mais perto dele, encostado: espera, e o grupo passa em fila em vez
    /// de entalar lado a lado na porta. Quem está mais perto passa (empate: o menor id). Devolve o vão.
    fn cede_a_vez(&self, w: &World<GameRules>, id: &str, pos: Vec3, rota: &Rota) -> Option<Vec3> {
        let vao = (rota.k..rota.pontos.len()).take(2).find_map(|k| {
            let p = rota.pontos[k];
            let d = horizontal(p - pos, false).length();
            (rota.sobras.get(k).is_some_and(|s| *s < ESTREITO) && d < 2.0).then_some((p, d))
        });
        let (vao, meu) = vao?;
        let raio = |id: &str| medidas(w, id).map_or(0.3, |m| m.0);
        let entupido = self
            .estado
            .agentes
            .iter()
            .filter(|(o, a)| o.as_str() != id && a.rota.as_ref().is_some_and(|r| !r.esperando))
            .filter_map(|(o, _)| Some((o, w.entity_position(o)?)))
            .any(|(o, q)| {
                let dele = horizontal(vao - q, false).length();
                (q.y - pos.y).abs() < 1.0
                    && horizontal(q - pos, false).length() < raio(id) + raio(o) + 0.25
                    && dele
                        .total_cmp(&meu)
                        .then_with(|| o.as_str().cmp(id))
                        .is_lt()
            });
        entupido.then_some(vao)
    }

    /// Avança a rota: replaneja quando devido, avança os pontos e devolve a intenção.
    fn seguir_rota(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        pos: Vec3,
        corpo: bool,
        passo: u64,
    ) -> Option<(Vec3, f32)> {
        let d2 = w.scene.dim == Dim::D2;
        let rota = self.estado.agentes.get(id)?.rota.clone()?;
        // destino atual
        let (destino, seguir) = match &rota.alvo {
            AlvoRota::Ponto(p) => (*p, None),
            AlvoRota::Entidade { id: alvo, min, max } => match w.entity_position(alvo) {
                Some(q) => (q, Some((*min, *max))),
                None => {
                    self.agente(id).rota = None;
                    self.parar_entidade(w, id);
                    w.emit(WorldEvent::new("nav.failed", id, alvo).with("motivo", "alvo_removido"));
                    return None;
                }
            },
        };
        let dist = horizontal(destino - pos, d2).length();
        let mut rota = rota;
        // seguir: parado dentro da faixa
        if let Some((min, max)) = seguir {
            if dist <= min || (rota.esperando && dist <= max) {
                if !rota.esperando {
                    rota.esperando = true;
                    rota.pontos.clear();
                    self.parar_entidade(w, id);
                }
                // quem vem seguido quer passar por onde ele espera: abre caminho
                if !corpo
                    && !d2
                    && let AlvoRota::Entidade { id: alvo, .. } = &rota.alvo
                    && let Some(sai) = self.da_passagem(w, id, &rota.perfil, pos, alvo, destino)
                {
                    self.agente(id).rota = Some(rota);
                    return Some((sai, DEVAGAR));
                }
                if !corpo && w.e_personagem(id) {
                    self.parar_se_anda(w, id);
                }
                // olha para quem segue
                let (y, _) = yaw_pitch_of(destino - pos);
                self.agente(id).yaw = y;
                self.agente(id).rota = Some(rota);
                return None;
            }
            if rota.esperando {
                rota.esperando = false;
                rota.proximo_plano = passo;
            }
        } else if dist <= rota.chegada {
            self.agente(id).rota = None;
            self.parar_entidade(w, id);
            w.emit(
                WorldEvent::new("nav.arrived", id, "")
                    .with("destino", destino)
                    .with("distancia", dist as f64),
            );
            return None;
        }
        // progresso (preso?)
        if passo >= rota.checagem.0 + 120 && rota.sem_caminho == 0 {
            let andou = horizontal(pos - rota.checagem.1, d2).length();
            if andou < 0.25 {
                rota.sem_progresso += 1;
                rota.proximo_plano = passo;
                if rota.sem_progresso >= 4 {
                    self.agente(id).rota = None;
                    self.parar_entidade(w, id);
                    w.emit(WorldEvent::new("nav.failed", id, "").with("motivo", "preso"));
                    return None;
                }
            } else {
                rota.sem_progresso = 0;
            }
            rota.checagem = (passo, pos);
        }
        // seguir: o alvo andou para longe do fim do caminho
        let ultimo_plano = rota
            .proximo_plano
            .saturating_sub(self.cfg.replanejar_a_cada);
        if seguir.is_some()
            && rota
                .pontos
                .last()
                .is_some_and(|f| horizontal(*f - destino, d2).length() > 1.5)
            && passo >= ultimo_plano + 30
        {
            rota.proximo_plano = passo;
        }
        // planejar
        let mut mudou_destino = false;
        let resposta = rota.pedido.and_then(|(k, para)| {
            mudou_destino = horizontal(para - destino, d2).length() > 1.0;
            self.estado.respostas.remove(&k)
        });
        if resposta.is_some() {
            rota.pedido = None;
        }
        let mut sem_caminho = false;
        match resposta {
            Some(Some((pts, sobras))) if !pts.is_empty() => {
                if rota.pontos.is_empty() && rota.k == 0 {
                    let comprimento: f32 = pts.windows(2).map(|p| p[0].distance(p[1])).sum();
                    w.emit(
                        WorldEvent::new("nav.started", id, "")
                            .with("destino", destino)
                            .with("pontos", pts.len() as i64)
                            .with("comprimento", comprimento as f64),
                    );
                }
                // o caminho sai de onde ele estava ao pedir: não volta para pisar nesse ponto. Onde o campo
                // muda sem parar (água correndo) há um caminho novo a cada poucos passos
                rota.k = ja_saiu(&pts, pos, d2);
                rota.pontos = pts;
                rota.sobras = sobras;
                rota.sem_caminho = 0;
                rota.proximo_plano = if mudou_destino {
                    passo + 1
                } else {
                    passo + self.cfg.replanejar_a_cada
                };
            }
            // sem caminho até um destino que já não é este: pede de novo
            Some(_) if mudou_destino => {
                rota.pontos.clear();
                rota.proximo_plano = passo;
            }
            Some(_) => sem_caminho = true,
            None if rota.pedido.is_none()
                && (passo >= rota.proximo_plano
                    || (rota.pontos.is_empty() && rota.sem_caminho == 0)) =>
            {
                rota.pedido = Some((
                    self.pedir(passo, pos, destino, &rota.perfil, medidas(w, id)),
                    destino,
                ));
                rota.proximo_plano = passo + self.cfg.replanejar_a_cada;
            }
            None => {}
        }
        if sem_caminho {
            if seguir.is_some() {
                // sem caminho até quem segue: avisa uma vez, espera cada vez mais e tenta de novo
                rota.pontos.clear();
                rota.k = 0;
                let (min, max) = TENTAR_DE_NOVO;
                rota.proximo_plano = passo + (min << rota.sem_caminho.min(8)).min(max);
                rota.sem_caminho += 1;
                if rota.sem_caminho == 1 {
                    w.emit(WorldEvent::new("nav.unreachable", id, "").with("destino", destino));
                }
                self.agente(id).rota = Some(rota);
                self.parar_entidade(w, id);
                return None;
            }
            self.agente(id).rota = None;
            self.parar_entidade(w, id);
            w.emit(
                WorldEvent::new("nav.failed", id, "")
                    .with("motivo", "sem_caminho")
                    .with("destino", destino),
            );
            return None;
        }
        if rota.pontos.is_empty() {
            // o primeiro caminho ainda está sendo calculado
            self.agente(id).rota = Some(rota);
            return None;
        }
        // avança os pontos alcançados
        let raio: f32 = if corpo { 0.7f32 } else { 0.3 }.max(self.cfg.celula * 0.6);
        while rota.k < rota.pontos.len() {
            // num vão estreito, vira só bem em cima do ponto: cortar o canto acerta o batente
            let sobra = rota.sobras.get(rota.k).copied().unwrap_or(f32::INFINITY);
            let perto = if corpo {
                raio
            } else {
                raio.min(0.8 * sobra).max(0.06)
            };
            if horizontal(rota.pontos[rota.k] - pos, d2).length() >= perto {
                break;
            }
            rota.k += 1;
        }
        if !corpo {
            let dt = w.sim.config.dt.max(1e-4);
            if let Some((de, n)) = rota.recuo.take() {
                rota.checagem = (passo, pos);
                if n > 0 {
                    rota.recuo = Some((de, n - 1));
                    let foge = horizontal(pos - de, d2).normalize_or(Vec3::X);
                    self.agente(id).rota = Some(rota);
                    return Some((foge, 0.7));
                }
                // tenta de novo, de onde parou
                rota.proximo_plano = passo;
            }
            if let Some(vao) = self.cede_a_vez(w, id, pos, &rota) {
                rota.espera += 1;
                if rota.espera as f32 * dt > ESPERA_S {
                    // quem vem do outro lado pode estar entalado em mim
                    rota.espera = 0;
                    rota.recuo = Some((vao, (RECUO_S / dt) as u32));
                }
                // esperar a vez não é estar preso
                rota.checagem = (passo, pos);
                rota.sem_progresso = 0;
                self.agente(id).rota = Some(rota);
                self.parar_entidade(w, id);
                return None;
            }
            rota.espera = 0;
        }
        let alvo_pt = if rota.k < rota.pontos.len() {
            rota.pontos[rota.k]
        } else {
            destino
        };
        let dir = horizontal(alvo_pt - pos, d2);
        let mut mult = rota.velocidade;
        if corpo {
            // corpos: desacelera no último trecho (para no alvo sem passar)
            let falta = match seguir {
                Some((min, _)) => (dist - min).max(0.0),
                None => (dist - rota.chegada).max(0.0),
            };
            mult *= (0.35 + falta / 1.2).min(1.0);
        }
        self.agente(id).rota = Some(rota);
        (dir.length_squared() > 1e-8).then(|| (dir.normalize(), mult))
    }

    /// Corpo articulado: ação `andar` (eixo y = velocidade, x = curva; parâmetro `nav`) pela
    /// direção desejada. Rumo do corpo: a frente da marcha animada (ou do osso raiz). Com o
    /// próximo ponto a mais de 50° da frente, vira no lugar (giro máximo, sem avançar); abaixo
    /// disso, curva proporcional ao erro (giro 1 a 45°) e avança mais devagar quanto maior o erro.
    fn dirigir_corpo(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        intencao: Option<(Vec3, f32)>,
        virar_para: Option<f32>,
        passo: u64,
    ) {
        let frente = match w
            .extension::<BodiesExtension>()
            .and_then(|b| b.body(id))
            .filter(|r| r.ativo)
        {
            Some(r) => r.heading(&w.sim),
            None => match world::head_eye_pose(w, id) {
                Some((_, rot)) => rot * Vec3::Z,
                None => return,
            },
        };
        let (yaw_corpo, _) = yaw_pitch_of(Vec3::new(frente.x, 0.0, frente.z));
        let (giro, vel) = match (intencao, virar_para) {
            (Some((dir, mult)), _) => {
                let (alvo, _) = yaw_pitch_of(dir);
                let erro = wrap180(alvo - yaw_corpo);
                if erro.abs() > 50.0 {
                    // muito fora da frente: vira no lugar
                    (erro.signum(), 0.0)
                } else {
                    let giro = (erro / 45.0).clamp(-1.0, 1.0);
                    let v = (1.0 - erro.abs() / 70.0).max(0.25) * mult.min(2.0);
                    (giro, v)
                }
            }
            (None, Some(alvo)) => {
                let erro = wrap180(alvo - yaw_corpo);
                if erro.abs() < 8.0 {
                    (0.0, 0.0)
                } else {
                    ((erro / 45.0).clamp(-1.0, 1.0), 0.0)
                }
            }
            (None, None) => return,
        };
        if intencao.is_some() || virar_para.is_some() {
            self.agente(id).yaw = yaw_corpo;
        }
        let mut params = ValueMap::new();
        params.insert("nav".into(), Value::Bool(true));
        w.acoes.entry(id.to_string()).or_default().insert(
            "andar".into(),
            ActionState {
                valor: vel,
                eixo: Vec2::new(giro, vel),
                params,
                passo,
            },
        );
    }

    /// Personagem rígido (`PersonagemDef`): a rota vira a ação `mover`, com a direção no mundo;
    /// quem o move é a física. As ações dadas por fora ela já lê.
    fn dirigir_personagem(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        intencao: Option<(Vec3, f32)>,
        passo: u64,
    ) {
        let em_rota = self
            .estado
            .agentes
            .get(id)
            .is_some_and(|a| a.rota.is_some());
        let Some((dir, mult)) = intencao.filter(|_| em_rota) else {
            return;
        };
        let (yaw, _) = yaw_pitch_of(dir);
        self.agente(id).yaw = yaw;
        mandar_andar(w, id, dir, mult, passo, false);
    }

    /// Entidade sem corpo: pela regra de movimento simples do jogo, se houver; senão, move
    /// direto seguindo o piso da navegação.
    fn mover_cinematico(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        pos: Vec3,
        intencao: Option<(Vec3, f32)>,
        dt: f32,
        d2: bool,
    ) {
        let Some(e) = w.entity(id) else {
            return;
        };
        let tags = e.tags.clone();
        let regra = w.game.movimento.iter().find(|m| {
            m.entidade.as_deref().is_some_and(|x| x == id)
                || m.tag
                    .as_deref()
                    .is_some_and(|t| tags.iter().any(|x| x == t))
        });
        let passo = w.sim.step_index;
        // carro, caixa, barco: quem os move é a física. Escrever a pose aqui os teleportaria, com a guinada do
        // agente no lugar da rotação de verdade
        let da_fisica = w.movida_pela_fisica(id);
        let mut t = e.transform;
        let yaw_atual = self.estado.agentes.get(id).map_or(0.0, |a| a.yaw);
        let mut mudou = false;
        if let Some((dir, mult)) = intencao {
            if let Some(r) = regra {
                // o jogo move: eixo 2D do mundo (y = −Z em 3D, +Y em 2D)
                let eixo = if d2 {
                    Vec2::new(dir.x, 0.0)
                } else {
                    Vec2::new(dir.x, -dir.z)
                } * mult.min(1.0);
                let acao = r.acao.clone();
                w.acoes.entry(id.to_string()).or_default().insert(
                    acao,
                    ActionState {
                        valor: 1.0,
                        eixo,
                        params: ValueMap::new(),
                        passo,
                    },
                );
                let (y, _) = yaw_pitch_of(dir);
                self.agente(id).yaw = y;
                return;
            }
            if da_fisica {
                return;
            }
            let v = profile("humano").velocidade * mult;
            let passo_m = dir * v * dt;
            t.translation = pos + passo_m;
            if let Some(n) = &self.nav
                && let Some(c) = n.celula_em(t.translation + Vec3::Y * 0.5)
                && (c.piso - pos.y).abs() < 1.0
            {
                t.translation.y = c.piso;
            }
            let (y, _) = yaw_pitch_of(dir);
            self.agente(id).yaw = y;
            mudou = true;
        } else if regra.is_some()
            && let Some(acao) = regra.map(|r| r.acao.clone())
            && let Some(a) = w.acoes.get_mut(id).and_then(|a| a.get_mut(&acao))
            && a.eixo != Vec2::ZERO
            && self
                .estado
                .agentes
                .get(id)
                .is_some_and(|ag| ag.rota.is_some() || ag.mover.is_some())
        {
            a.eixo = Vec2::ZERO;
            a.passo = passo;
        }
        if da_fisica {
            return;
        }
        // pulo simples
        if let Some((h, vy)) = self.estado.agentes.get(id).and_then(|a| a.pulo) {
            let g = w.sim.config.gravity.y;
            let nv = vy + g * dt;
            let nh = h + vy * dt;
            if nh <= 0.0 {
                self.agente(id).pulo = None;
                t.translation.y -= h;
            } else {
                self.agente(id).pulo = Some((nh, nv));
                t.translation.y += nh - h;
            }
            mudou = true;
        }
        let yaw = self.estado.agentes.get(id).map_or(yaw_atual, |a| a.yaw);
        let rot = Quat::from_rotation_y(-yaw.to_radians());
        // parada, só vira para onde mandaram olhar: inclinação e rumo de quem já está certo não mudam
        let (rumo, _) = yaw_pitch_of(t.rotation * Vec3::Z);
        if !mudou && self.estado.agentes.contains_key(id) && wrap180(yaw - rumo).abs() > 0.6 && !d2
        {
            mudou = true;
        }
        if mudou {
            if !d2 {
                t.rotation = rot;
            } else {
                t.translation.z = w.scene.sim.plane_z;
            }
            if let Err(err) = w.move_entity(id, t) {
                tracing::debug!("nav: mover '{id}': {err}");
            }
        }
    }

    /// `entity.spawned`/`entity.removed` das entidades de topo.
    fn diferencas(&mut self, w: &mut World<GameRules>, ja_anunciadas: &BTreeSet<String>) {
        // quase sempre nada nasceu nem saiu: as duas listas vêm na mesma ordem
        if self.estado.vistos.iter().eq(topo(w)) {
            return;
        }
        let agora: BTreeSet<String> = topo(w).cloned().collect();
        let novas: Vec<String> = agora.difference(&self.estado.vistos).cloned().collect();
        let sairam: Vec<String> = self.estado.vistos.difference(&agora).cloned().collect();
        for id in novas {
            if !ja_anunciadas.contains(&id) {
                let tipo = w.entity(&id).map(|e| e.tipo.clone()).unwrap_or_default();
                w.emit(WorldEvent::new("entity.spawned", &id, "").with("tipo", tipo.as_str()));
            }
        }
        for id in sairam {
            w.emit(WorldEvent::new("entity.removed", &id, ""));
        }
        self.estado.vistos = agora;
    }
}

/// Passagens que dormem e tocam alguma região que passa em `f`.
fn dormentes(
    w: &World<GameRules>,
    n: &NavWorld,
    f: impl Fn(&RegionCoord) -> bool,
) -> Vec<Tarefa<Arc<Graos>>> {
    w.extension::<PassagensExtension>()
        .map_or_else(Vec::new, |p| p.dormindo(|a| n.regions_in(a).iter().any(&f)))
}

/// Corpos articulados (não são obstáculo da navegação: andam).
fn corpos_articulados(w: &World<GameRules>) -> BTreeSet<BodyId> {
    let Some(b) = w.extension::<BodiesExtension>() else {
        return BTreeSet::new();
    };
    b.entities()
        .iter()
        .filter_map(|id| w.entity(id).map(|e| e.corpo))
        .filter(|c| c.is_some())
        .collect()
}

impl WorldExtension<GameRules> for NavExtension {
    fn name(&self) -> &str {
        NOME_EXTENSAO_NAV
    }

    fn on_build(&mut self, world: &mut World<GameRules>) -> world::WorldResult<()> {
        self.montar(world);
        self.estado.vistos = topo(world).cloned().collect();
        Ok(())
    }

    fn on_restore(&mut self, world: &mut World<GameRules>) {
        self.montar(world);
        // a tarefa que estava em andamento entra no passo já marcado, com os caminhos dela
        self.voo = self.estado.chegando.take().map(Chegando::voo);
    }

    fn on_input(&mut self, world: &mut World<GameRules>, entrada: &InputEvent) -> bool {
        if let InputEvent::Acao {
            entidade,
            acao,
            valor,
            eixo,
            params,
        } = entrada
            && matches!(
                acao.as_str(),
                ACAO_ANDAR_ATE
                    | ACAO_MOVER
                    | ACAO_OLHAR
                    | ACAO_PULAR
                    | ACAO_ATACAR
                    | ACAO_SELECIONAR_SLOT
                    | ACAO_TROCAR_MAOS
            )
        {
            self.entrada(world, entidade, acao, *valor, *eixo, params);
        }
        false
    }

    fn on_step(&mut self, world: &mut World<GameRules>) {
        self.atualizar(world);
        if !self.estado.agentes.is_empty() {
            self.locomover(world);
        }
        if !self.estado.respostas.is_empty() {
            // respostas de rotas canceladas
            let vivos: BTreeSet<u64> = self
                .estado
                .agentes
                .values()
                .filter_map(|a| Some(a.rota.as_ref()?.pedido?.0))
                .collect();
            self.estado.respostas.retain(|k, _| vivos.contains(k));
        }
    }

    fn on_events(&mut self, world: &mut World<GameRules>, eventos: &[WorldEvent]) {
        let anunciadas: BTreeSet<String> = eventos
            .iter()
            .filter(|e| e.tipo == "entity.spawned")
            .map(|e| e.origem.clone())
            .collect();
        self.diferencas(world, &anunciadas);
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        let e = Self::estado_completo(&self.estado, self.voo.as_ref());
        let c = self.campo(self.voo.as_ref());
        postcard::to_allocvec(&(VERSAO_BLOB, &e, &c)).map_err(|e| e.to_string())
    }

    fn capturar(&self) -> EstadoAdiado {
        let (estado, voo) = (self.estado.clone(), self.voo.clone());
        let atual = self.campo(None);
        EstadoAdiado::depois(move || {
            let mut c = atual;
            let e = Self::estado_completo(&estado, voo.as_ref());
            let h = postcard::to_allocvec(&e).ok().map(|b| hash64(&b));
            if let Some(n) = voo.as_ref().and_then(Voo::campo) {
                c.regioes = n.regioes();
            }
            let b = postcard::to_allocvec(&(VERSAO_BLOB, &e, &c)).map_err(|e| e.to_string());
            (b, h)
        })
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (v, resto): (u32, &[u8]) =
            postcard::take_from_bytes(bytes).map_err(|e| e.to_string())?;
        self.estado = match v {
            VERSAO_BLOB => {
                let (e, c) = postcard::from_bytes(resto).map_err(|e| e.to_string())?;
                self.retomar = Some(c);
                e
            }
            3 => postcard::from_bytes(resto).map_err(|e| e.to_string())?,
            2 => postcard::from_bytes::<voo::EstadoV2>(resto)
                .map_err(|e| e.to_string())?
                .into(),
            _ => return Err(format!("versão {v} do estado da navegação não suportada")),
        };
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        let e = Self::estado_completo(&self.estado, self.voo.as_ref());
        Some(hash64(&postcard::to_allocvec(&e).ok()?))
    }
}

/// Há uma regra de movimento simples do jogo para a entidade.
fn tem_regra(w: &World<GameRules>, id: &str) -> bool {
    let Some(e) = w.entity(id) else {
        return false;
    };
    w.game.movimento.iter().any(|m| {
        m.entidade.as_deref() == Some(id) || m.tag.as_ref().is_some_and(|t| e.tags.contains(t))
    })
}

fn hash64(b: &[u8]) -> u64 {
    // FNV-1a de 64 bits (determinístico, sem dependência nova).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for x in b {
        h ^= *x as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Transformação que olha para `yaw` (para entidades sem corpo).
pub fn yaw_transform(t: Transform, yaw: f32) -> Transform {
    Transform {
        rotation: Quat::from_rotation_y(-yaw.to_radians()),
        ..t
    }
}
