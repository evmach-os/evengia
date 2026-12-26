//! Extensão `"corpos"`: corpos articulados do crate `bodies` no mundo.
//!
//! - Construção: `EntityKind::Corpo { def, controlador }` e `Asset` de corpo
//!   (`*.body.ron`, `*.osim`, `*.mhm`). O `def` pode ser:
//!   - texto: caminho de `*.body.ron` ([`bodies::load_body`]), `*.osim` (OpenSim pelo
//!     `import`) ou `*.mhm` (MPFB → parâmetros → [`bodies::generate`]);
//!   - mapa com `osim` (e opcionalmente `mhm`): o esqueleto e os músculos do OpenSim na altura,
//!     massa e carne do humano do MPFB ("um humano importado do MPFB com músculos do
//!     OpenSim");
//!   - mapa com `bones` (uma [`bodies::BodyDef`] completa);
//!   - mapa de [`bodies::BodyParams`] (`species`, `height`, `mass`, `proportions`...) para o
//!     gerador de corpos.
//!
//!   Chaves extras: `especie` (nome na população agregada), `importante` (identidade
//!   preservada nos níveis de detalhe), `carne` (padrão `true`: a carne preenche o volume da
//!   pele — malha do MakeHuman no humanoide, procedural nos demais; `false` é a exceção para
//!   treino barato, só ossos), `carne_capsulas` (`true` = carne em cápsulas em volta dos ossos,
//!   mais leve), `ligamentos` (padrão `true`: cápsula articular), `espacamento_carne`, `seed`.
//!   O spawn usa [`bodies::try_spawn_body`] com um `BodyId` de [`World::alloc_body`]. A malha
//!   visual do corpo sai da mesma definição (`bodies::skin_for_def`), e o `render` a deforma
//!   pelos ossos.
//! - Controladores por entidade ([`BodyControl`], pelo texto do `controlador`): `nenhum`,
//!   `equilibrio`, `marcha[:padrão[:velocidade]]`, `marcha_animada`, `animacao:<clip>[:peso]`,
//!   `jogador` e `externo`/`ia:<...>` (ativações vindas de fora). Todos passam pelo
//!   [`bodies::MuscleDriver`] (excitação → ativação).
//! - **Locomoção**: a marcha *treinada por músculos* (`marcha`, e a IA) está em **alpha**
//!   (`docs/IA-LOCOMOCAO.md`: o humano não anda por ela). Personagens usam a `marcha_animada`
//!   ([`bodies::AnimatedLocomotion`]), assistida por animação: cápsula de personagem conduzindo
//!   a raiz (chão, degraus, obstáculos, empurrões), ciclo de marcha procedural com IK de pé
//!   tocado pelo [`AnimationDriver`] com peso alto e a física seguindo a pose (músculos, carne,
//!   ligamentos); impacto forte derruba (boneco físico) e o corpo levanta sozinho. É o padrão:
//!   do `jogador` (e de entidades com etiqueta de jogador sem `controlador`) em corpos com pernas
//!   e de corpos com pernas que recebem `andar_ate` da navegação (a ação `andar` que ela escreve
//!   leva o parâmetro `nav`), a menos que o controle seja `externo`, `nenhum` ou
//!   `marcha_musculos` (a marcha dos músculos explícita, sem troca).
//! - Ações nomeadas do jogador ou da IA (`World::apply_input` com `InputEvent::Acao`): `andar`
//!   (eixo: x = virar, y = frente; ou valor = frente; na marcha animada y vai até 2 = correr e
//!   negativo anda de costas), `correr` (botão), `virar`, `parar`, `pular` (impulso para cima
//!   se estiver apoiado; na marcha animada, pulo da cápsula). `InputEvent::Musculos` vira
//!   excitações externas (o controle passa a `externo`; `2n` valores = força + postura).
//! - Eventos do jogo (no fim do passo, aplicados no seguinte): `anim.play` (`clip`, `peso`,
//!   `fade`, `arquivo`), `anim.stop`, `face.expression` (`expressao`, `intensidade`,
//!   `transicao`), `dialog.line` (`text` e `duration_s` como no `game` e no SDK C#; aceita
//!   também `texto`/`duracao`): visemas sincronizados com o início da fala na boca do falante,
//!   que é a `origem` do evento (o `alvo`, o ouvinte, só quando a origem não tem corpo).
//! - Sensores ([`bodies::BodySensors`]) atualizados a cada passo; [`World::body_sensors`],
//!   [`head_eye_pose`] e [`body_info`] expõem o estado. Eventos emitidos: `body.step` (pé
//!   tocou o chão, com o material), `body.fell`, `body.got_up` (a marcha animada levantou),
//!   `body.aggregated`, `body.spawned`.
//! - Chão no spawn: com a etiqueta `no_chao`, depois do spawn o corpo é assentado pelo chão
//!   embaixo de cada osso de apoio, medido com a sonda grossa de [`bodies::ground_height`] (num
//!   solo de grãos o raio fino da coluna passa pelas frestas e o corpo nasceria enterrado).
//! - Níveis de detalhe: corpos fora do `Sim` principal ficam inativos e voltam com os índices
//!   remapeados (a extensão `lod` informa a ordem das partículas restauradas); corpos com
//!   espécie (sem `importante`/jogador) perdem a marca `IMPORTANT` que o `bodies` põe na cabeça,
//!   viram população no agregado e voltam como corpos novos
//!   ([`BodiesExtension::adopt_population`]) a partir do modelo guardado da espécie (ou de
//!   [`template_for_species`] para espécies nunca vistas, como as de um mundo gerado).
//! - Snapshot: instâncias, controladores, drivers, sensores, rosto, comandos pendentes.

use crate::build::Built;
use crate::error::{WorldError, WorldResult};
use crate::ext::hash_bytes;
use crate::replay::InputEvent;
use crate::scene::{EntityKind, SceneEntity, SceneGame};
use crate::snapshot::EstadoAdiado;
use crate::value::{Value, ValueMap};
use crate::world::{LiveEntity, World, WorldEvent, WorldExtension};
use bodies::{
    AnimatedLocomotion, AnimationClip, AnimationDriver, BalanceController, BodyDef, BodyInstance,
    BodyKinematics, BodyParams, BodySensors, Expression, FaceState, GaitController, GaitPattern,
    MuscleDriver, PoseTargets, SpawnOptions, Species,
};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{BodyId, ParticleFlags, RayTarget, Sim, Transform};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Nome da extensão (chave do blob no snapshot).
pub const NAME: &str = "corpos";

/// Versão do blob do snapshot (2: marcha animada no estado de cada corpo).
/// 3: joelhos dobrados no pulo, no fim.
const BLOB_VERSION: u32 = 3;

/// Controlador de um corpo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BodyControl {
    /// Músculos relaxados (boneco de pano).
    Nenhum,
    /// Fica em pé (controlador de equilíbrio).
    Equilibrio,
    /// Anda com o padrão e a velocidade dados (CPG por perna; marcha dos músculos, alpha).
    /// Troca para a marcha animada quando recebe `andar_ate` da navegação.
    Marcha {
        /// Padrão de marcha.
        padrao: GaitPattern,
        /// Velocidade relativa (0 = parado, 1 = normal).
        velocidade: f32,
    },
    /// Marcha dos músculos explícita (`marcha_musculos[:padrão[:velocidade]]`): como `Marcha`,
    /// sem trocar para a marcha animada (treino e diagnóstico da locomoção alpha).
    MarchaMusculos {
        /// Padrão de marcha.
        padrao: GaitPattern,
        /// Velocidade relativa.
        velocidade: f32,
    },
    /// Locomoção assistida por animação ([`bodies::AnimatedLocomotion`]): anda, corre e vira
    /// pelas ações (`andar`, `correr`, `virar`) ou pela navegação; parado, fica em pé com o
    /// clipe `parado`.
    MarchaAnimada,
    /// Toca um clipe como alvo dos músculos (sobre o equilíbrio).
    Animacao {
        /// Nome do clipe (embutido ou `animacoes/<nome>.anim.ron` do projeto).
        clip: String,
        /// Peso do alvo, 0..1.
        peso: f32,
    },
    /// Comandado pelas ações do jogador (anda quando há `andar`, senão fica em pé).
    Jogador,
    /// Excitações vindas de fora (IA, `InputEvent::Musculos`); até a primeira chegar, fica
    /// em pé com o equilíbrio.
    Externo,
}

impl BodyControl {
    /// Lê o texto do `controlador` da cena (ausente = equilíbrio).
    pub fn parse(texto: Option<&str>) -> Result<Self, String> {
        let Some(t) = texto else {
            return Ok(BodyControl::Equilibrio);
        };
        let partes: Vec<&str> = t.split(':').map(str::trim).collect();
        Ok(match partes[0].to_lowercase().as_str() {
            "" | "equilibrio" | "equilíbrio" | "balance" | "em_pe" | "roteiro" => {
                BodyControl::Equilibrio
            }
            "nenhum" | "livre" | "none" => BodyControl::Nenhum,
            "marcha_animada" | "animada" | "assistida" | "animated" | "marcha_assistida" => {
                BodyControl::MarchaAnimada
            }
            "marcha" | "gait" | "andar" | "marcha_musculos" | "musculos" | "músculos" => {
                let explicito = matches!(
                    partes[0].to_lowercase().as_str(),
                    "marcha_musculos" | "musculos" | "músculos"
                );
                let padrao = match partes.get(1).map(|s| s.to_lowercase()) {
                    None => GaitPattern::Auto,
                    Some(p) => match p.as_str() {
                        "" | "auto" => GaitPattern::Auto,
                        "passo" | "walk" => GaitPattern::Walk,
                        "trote" | "trot" => GaitPattern::Trot,
                        "esquipado" | "pace" => GaitPattern::Pace,
                        "salto" | "bound" => GaitPattern::Bound,
                        "ondulacao" | "ondulação" | "undulate" => GaitPattern::Undulate,
                        outro => return Err(format!("padrão de marcha desconhecido '{outro}'")),
                    },
                };
                let velocidade = match partes.get(2) {
                    Some(v) => v
                        .parse::<f32>()
                        .map_err(|_| format!("velocidade de marcha inválida '{v}'"))?,
                    None => 1.0,
                };
                if explicito {
                    BodyControl::MarchaMusculos { padrao, velocidade }
                } else {
                    BodyControl::Marcha { padrao, velocidade }
                }
            }
            "animacao" | "animação" | "anim" => {
                let clip = partes
                    .get(1)
                    .filter(|c| !c.is_empty())
                    .ok_or("animação sem clipe (use animacao:<clipe>)")?
                    .to_string();
                let peso = match partes.get(2) {
                    Some(v) => v
                        .parse::<f32>()
                        .map_err(|_| format!("peso de animação inválido '{v}'"))?,
                    None => 1.0,
                };
                BodyControl::Animacao { clip, peso }
            }
            "jogador" | "player" => BodyControl::Jogador,
            "externo" | "ia" | "agente" | "ai" => BodyControl::Externo,
            outro => return Err(format!("controlador desconhecido '{outro}'")),
        })
    }

    /// Nome curto.
    pub fn label(&self) -> String {
        match self {
            BodyControl::Nenhum => "nenhum".into(),
            BodyControl::Equilibrio => "equilibrio".into(),
            BodyControl::Marcha { padrao, velocidade } => {
                format!("marcha:{padrao:?}:{velocidade}")
            }
            BodyControl::MarchaMusculos { padrao, velocidade } => {
                format!("marcha_musculos:{padrao:?}:{velocidade}")
            }
            BodyControl::MarchaAnimada => "marcha_animada".into(),
            BodyControl::Animacao { clip, peso } => format!("animacao:{clip}:{peso}"),
            BodyControl::Jogador => "jogador".into(),
            BodyControl::Externo => "externo".into(),
        }
    }
}

/// Modelo para recriar indivíduos de uma espécie da população agregada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PopulationTemplate {
    /// Nome da espécie na população.
    pub especie: String,
    /// Definição do corpo.
    pub def: BodyDef,
    /// Opções de spawn.
    pub spawn: SpawnOptions,
    /// Controlador dos recriados.
    pub controle: BodyControl,
    /// Valor `def` da entidade original (vai na definição das entidades recriadas).
    pub def_valor: Value,
}

/// Indivíduo recriado pela população (vindo da extensão `lod`).
#[derive(Clone, Debug)]
pub struct SpawnedIndividual {
    /// Espécie.
    pub especie: String,
    /// Corpo já colocado no `Sim`.
    pub instancia: BodyInstance,
    /// Onde foi colocado.
    pub transform: Transform,
}

/// Comando vindo dos eventos do jogo, aplicado no passo seguinte.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Comando {
    Tocar {
        entidade: String,
        clip: AnimationClip,
        peso: f32,
        fade: f32,
    },
    Parar {
        entidade: String,
        fade: f32,
    },
    Expressao {
        entidade: String,
        expressao: Expression,
        intensidade: f32,
        transicao: f32,
    },
    Fala {
        entidade: String,
        texto: String,
        duracao: f32,
    },
}

/// Estado de um corpo no mundo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyRuntime {
    /// Entidade dona.
    pub entidade: String,
    /// Instância no `Sim`.
    pub instancia: BodyInstance,
    /// Definição usada no spawn.
    pub def: BodyDef,
    /// Opções do spawn.
    pub spawn: SpawnOptions,
    /// Espécie na população agregada (`None` = não vira população).
    pub especie: Option<String>,
    /// Identidade preservada nos níveis de detalhe.
    pub importante: bool,
    /// Controlador.
    pub controle: BodyControl,
    /// Dinâmica de ativação.
    pub driver: MuscleDriver,
    /// Controlador de equilíbrio (criado quando usado).
    pub equilibrio: Option<BalanceController>,
    /// Controlador de marcha dos músculos (criado quando usado; alpha).
    pub marcha: Option<GaitController>,
    /// Marcha animada (criada quando usada; ver [`bodies::AnimatedLocomotion`]).
    pub locomocao: Option<AnimatedLocomotion>,
    /// Botão `correr` apertado.
    pub correr: bool,
    /// A última ação `andar` veio da navegação (`andar_ate`).
    pub pedido_nav: bool,
    /// Animação como alvo dos músculos.
    pub animacao: AnimationDriver,
    /// Sensores (atualizados a cada passo).
    pub sensores: BodySensors,
    /// Rosto (expressão, piscadas, visemas).
    pub rosto: FaceState,
    /// Excitações externas (IA), na ordem dos músculos.
    pub externas: Vec<f32>,
    /// Já chegou alguma excitação externa (antes disso o controle externo fica em pé).
    pub externas_recebidas: bool,
    /// As partículas estão no `Sim` principal.
    pub ativo: bool,
    /// Velocidade pedida pelas ações (relativa).
    pub velocidade: f32,
    /// Giro pedido pelas ações (-1..1).
    pub giro: f32,
    /// Passo da última ação de pulo atendida.
    pub ultimo_pulo: u64,
    /// Contato de cada osso de apoio no passo anterior.
    pub apoio_anterior: Vec<bool>,
    /// Caído (último estado do equilíbrio).
    pub caido: bool,
    /// Valor `def` da entidade (modelo para a população).
    pub def_valor: Value,
}

/// Informações de um corpo para a `api`, o editor e o MCP.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BodyInfo {
    /// Entidade.
    pub entidade: String,
    /// Corpo.
    pub corpo: BodyId,
    /// Nome da definição.
    pub nome: String,
    /// Espécie (forma do corpo).
    pub especie: String,
    /// Nome na população agregada.
    pub populacao: Option<String>,
    /// Controlador.
    pub controle: String,
    /// No `Sim` principal.
    pub ativo: bool,
    /// Ossos: nome, posição (cabeça do osso), rotação, contato (0..1).
    pub ossos: Vec<(String, Vec3, Quat, f32)>,
    /// Nomes dos músculos.
    pub musculos: Vec<String>,
    /// Ativação de cada músculo, 0..1.
    pub ativacoes: Vec<f32>,
    /// Tensão de cada músculo, N.
    pub tensoes: Vec<f32>,
    /// Comprimento de cada músculo relativo ao ótimo.
    pub comprimentos: Vec<f32>,
    /// Ângulos das articulações por grau de liberdade (rótulo, rad).
    pub angulos: Vec<(String, f32)>,
    /// Centro de massa, m.
    pub centro_massa: Vec3,
    /// Velocidade do centro de massa, m/s.
    pub velocidade: Vec3,
    /// Massa total, kg.
    pub massa: f32,
    /// Altura, m.
    pub altura: f32,
    /// Dor, 0..1.
    pub dor: f32,
    /// Dano médio, 0..1.
    pub dano: f32,
    /// Temperatura da pele, °C.
    pub temperatura_pele: f32,
    /// Temperatura do núcleo, °C.
    pub temperatura_nucleo: f32,
    /// Algum osso de apoio tocando o chão.
    pub apoio: bool,
    /// Ossos em contato.
    pub contatos: usize,
    /// Caído.
    pub caido: bool,
    /// Pesos do rosto (blendshapes).
    pub rosto: BTreeMap<String, f32>,
    /// Expressão atual.
    pub expressao: String,
    /// Falando agora.
    pub falando: bool,
}

/// Estado salvo.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Estado {
    corpos: BTreeMap<String, BodyRuntime>,
    comandos: Vec<Comando>,
    /// Modelo de cada espécie vista (fica depois que o último indivíduo vira população).
    modelos: BTreeMap<String, PopulationTemplate>,
    /// Cinemática de cada corpo medida no fim do passo anterior: alimenta os sensores e o
    /// controlador do passo seguinte (calculada uma vez por passo; vai no snapshot para a
    /// retomada fazer exatamente as mesmas contas).
    cinematica: BTreeMap<String, BodyKinematics>,
}

impl Estado {
    /// Corpos com os joelhos dobrados por um pulo.
    fn joelhos(&self) -> BTreeMap<&str, bodies::Flexao> {
        let f = |r: &BodyRuntime| r.locomocao.as_ref().map(|l| l.knees);
        self.corpos
            .iter()
            .filter_map(|(id, r)| Some((id.as_str(), f(r)?)))
            .filter(|(_, k)| *k != bodies::Flexao::default())
            .collect()
    }
}

/// Extensão de corpos articulados.
#[derive(Debug, Default)]
pub struct BodiesExtension {
    estado: Estado,
    /// Rascunho da busca de contato (reaproveitado entre passos, fora do snapshot).
    rascunho: Vec<((i32, i32, i32), u32)>,
}

/// Leva as iterações do `Sim` ao mínimo do [`bodies::recommended_sim_config`] (número ímpar). Só é
/// aplicada quando o mundo tem corpo articulado. Os subpassos que um corpo pede valem só na ilha
/// dele ([`body_substeps`]).
pub fn ensure_body_sim_config(c: &mut sim_core::SimConfig) {
    let r = bodies::recommended_sim_config();
    c.iterations = c.iterations.max(r.iterations);
    if c.iterations.is_multiple_of(2) {
        c.iterations += 1;
    }
}

/// Subpassos que a ilha de um corpo articulado precisa no passo `dt_s`.
pub fn body_substeps(dt_s: f32) -> u32 {
    let r = bodies::recommended_sim_config();
    crate::ritmo::substeps_for(dt_s, r.dt, r.substeps)
}

/// Cinemática de um corpo ([`BodyKinematics::compute`]) com o contato de cada osso calculado
/// por uma busca local: as partículas de fora do corpo perto da caixa dos pontos de contato
/// vão para uma grade pequena do tamanho da folga de contato. Mesmo critério do
/// `bodies::kinematics::particle_touching` (colisor a menos de `r + tol`, partícula de outro
/// corpo ou solta a menos de `r + rj + tol`, `tol = 0,3 r + 3 mm`), sem varrer, para cada ponto
/// de contato, as centenas de partículas do próprio corpo que caem na célula da grade pública.
pub fn body_kinematics(
    inst: &BodyInstance,
    sim: &mut Sim,
    rascunho: &mut Vec<((i32, i32, i32), u32)>,
) -> BodyKinematics {
    // sem a grade pública, o `compute` só confere os colisores (o contato é refeito abaixo)
    let grade = std::mem::take(&mut sim.grid);
    let mut kin = BodyKinematics::compute(inst, sim);
    sim.grid = grade;
    let p = &sim.particles;
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    let mut rmax = 0.0f32;
    for b in &inst.bones {
        for &i in &b.contact {
            if p.is_alive(i) {
                let k = i as usize;
                lo = lo.min(p.pos[k] - Vec3::splat(p.radius[k]));
                hi = hi.max(p.pos[k] + Vec3::splat(p.radius[k]));
                rmax = rmax.max(p.radius[k]);
            }
        }
    }
    rascunho.clear();
    let g = &sim.grid;
    if !lo.is_finite() || g.is_empty() {
        return kin;
    }
    // vizinhas candidatas: fora do corpo, nas células da grade pública em volta da caixa
    let inv = g.inv_cell();
    let margem = Vec3::splat(g.cell);
    let c0 = sim_core::grid::cell_coord(lo - margem, inv);
    let c1 = sim_core::grid::cell_coord(hi + margem, inv);
    let mut outras: Vec<u32> = Vec::new();
    let mut rmax_outra = 0.0f32;
    for z in c0[2]..=c1[2] {
        for y in c0[1]..=c1[1] {
            for x in c0[0]..=c1[0] {
                g.for_each_in_cell([x, y, z], &mut |j| {
                    let k = j as usize;
                    if p.body[k] != inst.id
                        && p.is_alive(j)
                        && !p.flags[k].contains(ParticleFlags::NO_COLLIDE)
                    {
                        outras.push(j);
                        rmax_outra = rmax_outra.max(p.radius[k]);
                    }
                });
            }
        }
    }
    let h = (rmax + rmax_outra + 0.3 * rmax + 0.003).max(1e-4);
    let chave = |v: Vec3| {
        (
            (v.x / h).floor() as i32,
            (v.y / h).floor() as i32,
            (v.z / h).floor() as i32,
        )
    };
    rascunho.extend(outras.iter().map(|&j| (chave(p.pos[j as usize]), j)));
    rascunho.sort_unstable();
    for (b, bone) in inst.bones.iter().enumerate() {
        let mut n = 0usize;
        let mut acc = Vec3::ZERO;
        for &i in &bone.contact {
            if !p.is_alive(i) {
                continue;
            }
            let k = i as usize;
            let pos = p.pos[k];
            let r = p.radius[k];
            let tol = 0.3 * r + 0.003;
            let mut toca = sim
                .colliders
                .iter()
                .any(|c| c.shape.signed_distance(pos).0 < r + tol);
            if !toca {
                let (cx, cy, cz) = chave(pos);
                'busca: for dz in -1..=1 {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let alvo = (cx + dx, cy + dy, cz + dz);
                            let ini = rascunho.partition_point(|e| e.0 < alvo);
                            for e in &rascunho[ini..] {
                                if e.0 != alvo {
                                    break;
                                }
                                let jj = e.1 as usize;
                                if (p.pos[jj] - pos).length() < r + p.radius[jj] + tol {
                                    toca = true;
                                    break 'busca;
                                }
                            }
                        }
                    }
                }
            }
            if toca {
                n += 1;
                acc += pos;
            }
        }
        let total = bone.contact.len().max(1);
        if let Some(c) = kin.contact.get_mut(b) {
            *c = n as f32 / total as f32;
        }
        if let Some(cp) = kin.contact_point.get_mut(b) {
            *cp = if n > 0 {
                acc / n as f32
            } else {
                kin.bones[b].frame.centroid
            };
        }
    }
    kin
}

fn seed_of(base: u64, id: &str) -> u64 {
    let h = blake3::hash(id.as_bytes());
    let b = h.as_bytes();
    base ^ u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Converte o modelo da `aparencia` durante o carregamento. Quem o desenha acha o cache pronto e a pessoa aparece
/// logo no começo da cena; o arquivo com defeito é avisado por quem desenha.
fn converter_aparencia(raiz: Option<&Path>, def: &Value) {
    let caminho = def
        .as_map()
        .and_then(|m| m.get("aparencia"))
        .and_then(Value::as_str);
    if let (Some(raiz), Some(caminho)) = (raiz, caminho)
        && let Ok(Some(cache)) = import::modelo::caminho_cache(raiz, caminho)
        && !cache.is_file()
    {
        let _ = import::modelo::carregar(raiz, caminho);
    }
}

fn read_path(raiz: Option<&Path>, caminho: &str) -> WorldResult<std::path::PathBuf> {
    let Some(raiz) = raiz else {
        return Err(WorldError::Mundo(format!(
            "'{caminho}' precisa da pasta do projeto"
        )));
    };
    Ok(crate::project::paths::ProjectPaths::new(raiz).resolve(caminho)?)
}

/// Altura do esqueleto (maior y − menor y das pontas dos ossos), m.
fn skeleton_height(def: &BodyDef) -> f32 {
    let mut lo = f32::INFINITY;
    let mut hi = f32::NEG_INFINITY;
    for b in &def.bones {
        for p in [b.head, b.tail] {
            lo = lo.min(p.y);
            hi = hi.max(p.y);
        }
    }
    (hi - lo).max(1e-3)
}

/// Junta um esqueleto com músculos do OpenSim a um humano do MPFB: escala o esqueleto para a
/// altura do `.mhm`, reparte a massa dele pelos ossos (proporcional à do OpenSim), escala os
/// comprimentos dos músculos e põe a carne em camadas (pele, gordura, músculo) com a espessura
/// pela gordura do MPFB.
pub fn combine_mhm_osim(osim: &BodyDef, mhm: &BodyParams) -> BodyDef {
    let mut d = osim.clone();
    let s = mhm.height / skeleton_height(osim);
    let s = if s.is_finite() && s > 0.0 { s } else { 1.0 };
    for b in &mut d.bones {
        b.head *= s;
        b.tail *= s;
        b.radius *= s;
    }
    for j in &mut d.joints {
        j.anchor *= s;
    }
    for m in &mut d.muscles {
        m.origin.pos *= s;
        m.insertion.pos *= s;
        for v in &mut m.via {
            v.pos *= s;
        }
        m.optimal_fiber_length *= s;
        m.tendon_slack_length *= s;
        m.max_isometric_force *= s * s * mhm.muscle_strength.max(0.1);
    }
    d.eye_offset *= s;
    let total: f32 = d.bones.iter().map(|b| b.mass.max(0.0)).sum();
    if total > 0.0 && mhm.mass > 0.0 {
        let k = mhm.mass / total;
        for b in &mut d.bones {
            b.mass *= k;
        }
    }
    let mut carne = d.flesh.clone().unwrap_or_default();
    carne.default_thickness = (0.03 * mhm.fat.clamp(0.3, 3.0)).clamp(0.015, 0.08);
    d.flesh = Some(carne);
    d.params = mhm.clone();
    d
}

/// Forma, altura (m) e massa (kg) típicas pelo nome da espécie da população (quando a
/// entidade só diz `especie`, como os prefabs de encontro).
pub fn species_by_name(nome: &str) -> (Species, f32, f32) {
    match nome.trim().to_lowercase().as_str() {
        "humano" | "pessoa" | "npc" | "morador" | "humanoid" => (Species::Humanoid, 1.75, 70.0),
        "lobo" | "cao" | "cão" => (Species::Quadruped, 0.8, 40.0),
        "javali" | "porco" => (Species::Quadruped, 0.9, 80.0),
        "urso" => (Species::Quadruped, 1.2, 250.0),
        "cervo" | "veado" | "cavalo" => (Species::Quadruped, 1.3, 120.0),
        "lagarto" | "criatura" | "inseto" | "aranha" | "critter" => (Species::Critter, 0.5, 10.0),
        "verme" | "minhoca" | "cobra" | "worm" => (Species::Worm, 0.2, 2.0),
        _ => (Species::Quadruped, 0.8, 40.0),
    }
}

/// Modelo padrão de uma espécie sem corpo visto no mundo (população vinda de um mundo gerado):
/// corpo do gerador com a forma, altura e massa típicas do nome ([`species_by_name`]).
pub fn template_for_species(nome: &str) -> PopulationTemplate {
    let (species, height, mass) = species_by_name(nome);
    let params = BodyParams {
        species,
        height,
        mass,
        ..BodyParams::default()
    };
    let seed = seed_of(0x5EED_E5BE_C1E5, nome);
    let mut def = bodies::generate(&params, seed);
    def.name = nome.to_string();
    let mut v = ValueMap::new();
    v.insert("especie".into(), Value::Text(nome.to_string()));
    PopulationTemplate {
        especie: nome.to_string(),
        def,
        spawn: SpawnOptions::default(),
        controle: BodyControl::Equilibrio,
        def_valor: Value::Map(v),
    }
}

/// Opções de uma entidade de corpo além da definição.
struct Opcoes {
    especie: Option<String>,
    importante: bool,
    spawn: SpawnOptions,
}

/// Resolve a definição de corpo de uma entidade.
fn resolve_def<G: SceneGame>(
    world: &World<G>,
    e: &SceneEntity,
    def: &Value,
) -> WorldResult<(BodyDef, Opcoes)> {
    let raiz = world.raiz.as_deref();
    let seed_padrao = seed_of(world.scene.seed, &e.id);
    let erro = |m: String| WorldError::Mundo(format!("'{}': {m}", e.id));
    let mut op = Opcoes {
        especie: None,
        importante: false,
        spawn: SpawnOptions::default(),
    };
    // músculos do OpenSim recalibrados pelo caminho de repouso no motor (padrão); `false` mantém
    // os do arquivo (políticas treinadas antes da recalibração)
    let recalibrar = match def {
        Value::Map(m) => m.get("recalibrar_musculos").is_none_or(Value::truthy),
        _ => true,
    };
    let de_caminho = |caminho: &str, seed: u64| -> WorldResult<BodyDef> {
        let abs = read_path(raiz, caminho)?;
        let c = caminho.to_lowercase();
        if c.ends_with(".body.ron") {
            bodies::load_body(&abs).map_err(|x| erro(x.to_string()))
        } else if c.ends_with(".osim") {
            import::load_osim(&abs)
                .and_then(|m| {
                    m.to_body_def(&import::OsimOptions {
                        recalibrar_musculos: recalibrar,
                        ..import::OsimOptions::default()
                    })
                })
                .map_err(|x| erro(x.to_string()))
        } else if c.ends_with(".mhm") {
            let m = import::load_mhm(&abs).map_err(|x| erro(x.to_string()))?;
            let mut d = bodies::generate(&m.to_body_params(), seed);
            if !m.name.is_empty() {
                d.name = m.name.clone();
            }
            Ok(d)
        } else {
            Err(erro(format!(
                "'{caminho}' não é um corpo (*.body.ron, *.osim, *.mhm)"
            )))
        }
    };
    let def = match def {
        Value::Text(caminho) => de_caminho(caminho, seed_padrao)?,
        Value::Map(m) => {
            let seed = m
                .get("seed")
                .and_then(Value::as_i64)
                .map_or(seed_padrao, |s| s as u64);
            op.especie = m.get("especie").and_then(Value::as_str).map(str::to_string);
            op.importante = m.get("importante").is_some_and(Value::truthy);
            // carne ligada por padrão (preenche o volume da pele); `carne: false` só para
            // treino barato (só ossos), `carne_capsulas: true` = carne em cápsulas em volta
            // dos ossos (mais leve), `ligamentos: false` tira a cápsula articular
            if let Some(c) = m.get("carne") {
                op.spawn.flesh = c.truthy();
            }
            if let Some(c) = m.get("carne_capsulas") {
                op.spawn.flesh_from_skin = !c.truthy();
            }
            if let Some(c) = m.get("ligamentos") {
                op.spawn.ligaments = c.truthy();
            }
            if let Some(v) = m.get("espacamento_carne").and_then(Value::as_f32) {
                op.spawn.flesh_spacing = Some(v);
            }
            if let Some(osim) = m.get("osim").and_then(Value::as_str) {
                let esq = de_caminho(osim, seed)?;
                match m.get("mhm").and_then(Value::as_str) {
                    Some(mhm) => {
                        let abs = read_path(raiz, mhm)?;
                        let f = import::load_mhm(&abs).map_err(|x| erro(x.to_string()))?;
                        let mut d = combine_mhm_osim(&esq, &f.to_body_params());
                        if !f.name.is_empty() {
                            d.name = f.name.clone();
                        }
                        d
                    }
                    None => esq,
                }
            } else if let Some(arq) = m.get("arquivo").and_then(Value::as_str) {
                de_caminho(arq, seed)?
            } else if m.contains_key("bones") {
                def.deserialize_into::<BodyDef>()
                    .map_err(|x| erro(format!("definição de corpo inválida: {x}")))?
            } else {
                let mut p: BodyParams = def
                    .deserialize_into()
                    .map_err(|x| erro(format!("parâmetros de corpo inválidos: {x}")))?;
                if !m.contains_key("species")
                    && let Some(nome) = op.especie.as_deref()
                {
                    let (sp, h, kg) = species_by_name(nome);
                    p.species = sp;
                    if !m.contains_key("height") {
                        p.height = h;
                    }
                    if !m.contains_key("mass") {
                        p.mass = kg;
                    }
                }
                if let Some(k) = m.get("escala").and_then(Value::as_f32)
                    && k > 0.0
                {
                    p.height *= k;
                    p.mass *= k * k * k;
                }
                match m.get("dificuldade").and_then(Value::as_str) {
                    Some("facil" | "fácil") => p.muscle_strength *= 0.8,
                    Some("dificil" | "difícil") => p.muscle_strength *= 1.25,
                    _ => {}
                }
                let mut d = bodies::generate(&p, seed);
                if let Some(n) = m.get("nome").and_then(Value::as_str) {
                    d.name = n.to_string();
                }
                d
            }
        }
        outro => {
            return Err(erro(format!(
                "definição de corpo precisa ser um caminho ou um mapa (veio {})",
                outro.type_name()
            )));
        }
    };
    if op.especie.is_none() && def.params.species != Species::Humanoid {
        op.especie = Some(format!("{:?}", def.params.species).to_lowercase());
    }
    if e.tags.iter().any(|t| t == "importante")
        || e.tags
            .iter()
            .any(|t| crate::ext::lod::PLAYER_TAGS.contains(&t.as_str()))
    {
        op.importante = true;
    }
    Ok((def, op))
}

/// Assenta um corpo `no_chao` recém-criado: o chão embaixo de cada partícula de contato dos
/// ossos de apoio é medido com a sonda grossa de [`bodies::ground_height`] (topo dos grãos
/// perto da coluna, não só o raio fino que passa pelas frestas de um solo granular e acha a
/// rocha embaixo); se alguma estiver abaixo do chão, o corpo inteiro sobe até a mais enterrada
/// encostar nele (nunca desce: a altura autoral sobre o chão fica).
fn settle_on_ground(sim: &mut Sim, inst: &BodyInstance) {
    // a grade das consultas ainda não tem o que foi construído antes do primeiro passo
    sim.refresh_grid();
    let mut pontos: Vec<u32> = Vec::new();
    for &b in &inst.support_bones {
        pontos.extend(inst.bones[b].contact.iter().copied());
        pontos.extend(inst.bones[b].particles.iter().copied());
    }
    if pontos.is_empty() {
        pontos = inst.particles.clone();
    }
    pontos.sort_unstable();
    pontos.dedup();
    let p = &sim.particles;
    let mut subir = 0.0f32;
    for &i in &pontos {
        if !p.is_alive(i) {
            continue;
        }
        let k = i as usize;
        let (c, r) = (p.pos[k], p.radius[k]);
        let fundo = c.y - r;
        // chão até 40 cm acima do fundo da partícula (terra solta em volta do pé), não o que
        // estiver bem acima (copa de árvore)
        if let Some(g) = bodies::ground_height(sim, c.x, c.z, fundo + 0.4, 1.4, inst.id, r) {
            subir = subir.max(g - fundo);
        }
    }
    if subir > 1e-3 && subir.is_finite() {
        let d = Vec3::Y * (subir + 0.002);
        for &i in &inst.particles {
            let k = i as usize;
            if sim.particles.is_alive(i) {
                sim.particles.pos[k] += d;
                sim.particles.prev[k] += d;
            }
        }
    }
}

/// Tira a marca `IMPORTANT` (que o `bodies` põe na cabeça) das partículas de um corpo que
/// pode virar população: sem ela, os níveis de detalhe contam o corpo como indivíduo da
/// espécie no agregado em vez de guardá-lo inteiro.
fn allow_population(sim: &mut Sim, inst: &BodyInstance) {
    for &i in &inst.particles {
        if sim.particles.is_alive(i) {
            sim.particles.flags[i as usize].remove(ParticleFlags::IMPORTANT);
        }
    }
}

/// Remapeia todos os índices de partícula de uma instância.
fn remap_instance(inst: &mut BodyInstance, mapa: &BTreeMap<u32, u32>) {
    let m = |i: &mut u32| {
        if let Some(n) = mapa.get(i) {
            *i = *n;
        }
    };
    for b in &mut inst.bones {
        b.particles.iter_mut().for_each(m);
        b.flesh.iter_mut().for_each(m);
        b.contact.iter_mut().for_each(m);
    }
    for j in &mut inst.joints {
        m(&mut j.anchor);
        for a in &mut j.anchors {
            a.iter_mut().for_each(m);
        }
        for l in &mut j.limits {
            l.iter_mut().for_each(m);
        }
    }
    for mu in &mut inst.muscles {
        for p in &mut mu.points {
            m(&mut p.particle);
        }
        for s in &mut mu.segments {
            m(&mut s.a);
            m(&mut s.b);
        }
    }
    inst.head_particles.iter_mut().for_each(m);
    inst.particles.iter_mut().for_each(m);
    // `BodyInstance::contains_particle` faz busca binária
    inst.particles.sort_unstable();
}

fn clip_by_name<G: SceneGame>(
    world: &World<G>,
    nome: &str,
    arquivo: Option<&str>,
) -> Option<AnimationClip> {
    if let Some(a) = arquivo
        && let Ok(abs) = read_path(world.raiz.as_deref(), a)
        && let Ok(t) = std::fs::read_to_string(&abs)
        && let Ok(c) = AnimationClip::from_ron(&t)
    {
        return Some(c);
    }
    if let Some(c) = bodies::builtin_clip(nome) {
        return Some(c);
    }
    let rel = format!("animacoes/{nome}.anim.ron");
    let abs = read_path(world.raiz.as_deref(), &rel).ok()?;
    let t = std::fs::read_to_string(abs).ok()?;
    AnimationClip::from_ron(&t).ok()
}

impl BodyRuntime {
    fn new(
        entidade: &str,
        instancia: BodyInstance,
        def: BodyDef,
        spawn: SpawnOptions,
        controle: BodyControl,
        seed: u64,
        def_valor: Value,
    ) -> Self {
        let driver = MuscleDriver::for_body(&instancia);
        let sensores = BodySensors::new(&instancia);
        let pernas = instancia.legs.len();
        Self {
            entidade: entidade.to_string(),
            externas: vec![0.0; instancia.muscles.len()],
            externas_recebidas: false,
            instancia,
            def,
            spawn,
            especie: None,
            importante: false,
            controle,
            driver,
            equilibrio: None,
            marcha: None,
            locomocao: None,
            correr: false,
            pedido_nav: false,
            animacao: AnimationDriver::new(1.0),
            sensores,
            rosto: FaceState::new(seed),
            ativo: true,
            velocidade: 0.0,
            giro: 0.0,
            ultimo_pulo: 0,
            apoio_anterior: vec![false; pernas],
            caido: false,
            def_valor,
        }
    }

    /// Lê as ações correntes da entidade.
    fn read_actions(
        &mut self,
        acoes: Option<&BTreeMap<String, crate::world::ActionState>>,
        sim: &mut Sim,
    ) {
        let Some(a) = acoes else {
            return;
        };
        if let Some(an) = a.get("andar") {
            // eixo: y = frente (até 2 = correr; negativo = de costas, só na marcha animada),
            // x = virar
            if an.eixo != glam::Vec2::ZERO {
                self.velocidade = an.eixo.y.clamp(-0.5, 2.0);
                self.giro = an.eixo.x.clamp(-1.0, 1.0);
            } else {
                // só valor (ou eixo zerado ao parar): anda reto ou para, sem curva
                self.velocidade = an.valor.clamp(-0.5, 2.0);
                self.giro = 0.0;
            }
            self.pedido_nav = an.params.get("nav").is_some_and(Value::truthy);
        }
        if let Some(c) = a.get("correr") {
            self.correr = c.valor > 0.0;
        }
        if let Some(v) = a.get("virar") {
            self.giro = v.valor.clamp(-1.0, 1.0);
        }
        if let Some(p) = a.get("parar")
            && p.valor > 0.0
        {
            self.velocidade = 0.0;
            self.giro = 0.0;
        }
        if let Some(p) = a.get("pular")
            && p.valor > 0.0
            && p.passo >= self.ultimo_pulo
        {
            self.ultimo_pulo = p.passo + 1;
            if let Some(loc) = self.locomocao.as_mut()
                && matches!(self.controle, BodyControl::MarchaAnimada)
            {
                loc.jump = true;
                return;
            }
            let apoiado = self
                .instancia
                .legs
                .iter()
                .any(|l| self.sensores.contacts.get(l.foot).copied().unwrap_or(0.0) > 0.0);
            if apoiado {
                let m = self.instancia.total_mass.max(0.1);
                let up = self.instancia.spawn.rotation * Vec3::Y;
                self.instancia
                    .apply_impulse(sim, up * m * 2.5 * p.valor.clamp(0.0, 1.0), None);
            }
        }
    }

    /// O corpo tem pernas para a marcha animada (humanoide, quadrúpede ou criatura com pernas
    /// de 2 a 4 articulações).
    pub fn has_legs(&self) -> bool {
        self.instancia.species != Species::Worm
            && self
                .instancia
                .legs
                .iter()
                .any(|l| (2..=4).contains(&l.joints.len()))
    }

    /// A marcha animada conduz este corpo agora.
    pub fn animated(&self) -> bool {
        matches!(self.controle, BodyControl::MarchaAnimada)
    }

    /// Frente do corpo no mundo (horizontal, unitária): a da cápsula na marcha animada; senão a
    /// do osso raiz.
    pub fn heading(&self, sim: &Sim) -> Vec3 {
        if let Some(loc) = self.locomocao.as_ref()
            && self.animated()
            && !loc.is_down()
        {
            return loc.heading_world(&self.instancia);
        }
        let inst = &self.instancia;
        let (_, q) = inst.bone_pose(sim, inst.root);
        let f = q * inst.forward_body;
        Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::Z)
    }

    /// Troca para a marcha animada quando o controle pede: o `jogador` sempre (corpos com
    /// pernas); `equilibrio`, `marcha` e `animacao` quando a navegação manda andar.
    fn upgrade_control(&mut self) {
        if !self.has_legs() {
            return;
        }
        let quer_andar = self.velocidade.abs() > 0.05 || self.giro.abs() > 0.05;
        let trocar = match self.controle {
            BodyControl::Jogador => true,
            BodyControl::Equilibrio | BodyControl::Marcha { .. } | BodyControl::Animacao { .. } => {
                self.pedido_nav && quer_andar
            }
            _ => false,
        };
        if trocar {
            self.controle = BodyControl::MarchaAnimada;
        }
    }

    /// Calcula e aplica as ativações do passo com a cinemática dada (a do fim do passo
    /// anterior). Espelha `GaitController::update` e `BalanceController::update` do `bodies`
    /// sem recalcular a cinemática.
    fn control(&mut self, sim: &mut Sim, dt: f32, kin: &BodyKinematics) {
        self.upgrade_control();
        if self.animated() {
            let inst = &self.instancia;
            let loc = self
                .locomocao
                .get_or_insert_with(|| AnimatedLocomotion::new(inst));
            let v = self.velocidade.clamp(-0.5, 2.0);
            loc.speed = if self.correr && v > 0.05 {
                (v + 1.0).min(2.0)
            } else {
                v
            };
            loc.turn = self.giro;
            let ex = loc.update(inst, sim, kin, &mut self.animacao, dt);
            self.driver.drive(inst, sim, ex, dt);
            self.caido = loc.is_down();
            return;
        }
        if self.locomocao.take().is_some() {
            // saiu da marcha animada: solta os pinos dela
            self.animacao.release_pins(sim);
        }
        let inst = &self.instancia;
        let quer_andar = self.velocidade > 0.05 || self.giro.abs() > 0.05;
        let marcha_cfg = match &self.controle {
            BodyControl::Marcha { padrao, velocidade }
            | BodyControl::MarchaMusculos { padrao, velocidade } => Some((*padrao, *velocidade)),
            _ => None,
        };
        match &self.controle {
            BodyControl::Nenhum => {
                // excitação ausente = 0 (o driver completa com zeros)
                self.driver.drive(inst, sim, &[], dt);
            }
            BodyControl::Externo if self.externas_recebidas => {
                self.driver.drive(inst, sim, &self.externas, dt);
            }
            _ => {
                // bípede com `marcha` parada (velocidade 0, sem andar nem girar): as duas pernas
                // apoiadas não têm estratégia de tornozelo; fica em pé pelo equilíbrio e volta à
                // marcha quando tiver velocidade
                let bipede_parado = inst.legs.len() == 2
                    && !quer_andar
                    && marcha_cfg.is_some_and(|m| m.1.abs() <= 0.05);
                let usar_marcha = !bipede_parado
                    && (marcha_cfg.is_some() || (quer_andar && !inst.legs.is_empty()));
                if usar_marcha {
                    let padrao = marcha_cfg.map_or(GaitPattern::Auto, |m| m.0);
                    let g = self
                        .marcha
                        .get_or_insert_with(|| GaitController::new(inst, padrao));
                    let base = marcha_cfg.map_or(1.0, |m| m.1);
                    g.speed = if quer_andar {
                        self.velocidade.clamp(0.0, 1.5)
                    } else if marcha_cfg.is_some() {
                        base
                    } else {
                        0.0
                    };
                    g.turn = self.giro;
                    g.compute(inst, sim, kin, dt);
                    self.driver.drive(inst, sim, &g.excitation, dt);
                    // ajuda com a frente da marcha e o peso `assist_pitch` (bípedes: só de lado)
                    g.apply_assist(inst, sim, kin, dt);
                } else {
                    let alvo: Option<PoseTargets> = if self.animacao.is_playing() {
                        Some(self.animacao.update(inst, sim, kin, dt))
                    } else {
                        None
                    };
                    let b = self
                        .equilibrio
                        .get_or_insert_with(|| BalanceController::new(inst));
                    b.compute(inst, sim, kin, dt, alvo.as_ref());
                    self.driver.drive(inst, sim, &b.excitation, dt);
                    if b.assist > 0.0 && !b.state.fallen {
                        b.apply_assist(inst, sim, kin, dt, alvo.as_ref());
                    }
                    self.caido = b.state.fallen;
                }
            }
        }
    }
}

impl BodiesExtension {
    /// Extensão vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// Corpo de uma entidade.
    pub fn body(&self, entidade: &str) -> Option<&BodyRuntime> {
        self.estado.corpos.get(entidade)
    }

    /// Corpo de uma entidade, mutável (trocar controlador, excitações).
    pub fn body_mut(&mut self, entidade: &str) -> Option<&mut BodyRuntime> {
        self.estado.corpos.get_mut(entidade)
    }

    /// Entidades com corpo, em ordem.
    pub fn entities(&self) -> Vec<String> {
        self.estado.corpos.keys().cloned().collect()
    }

    /// Quantos corpos articulados estão vivos.
    pub fn body_count(&self) -> usize {
        self.estado.corpos.len()
    }

    /// Troca o controlador de um corpo.
    pub fn set_control(&mut self, entidade: &str, controle: BodyControl) -> bool {
        match self.estado.corpos.get_mut(entidade) {
            Some(r) => {
                r.controle = controle;
                true
            }
            None => false,
        }
    }

    /// Excitações externas de um corpo (o controle passa a externo).
    pub fn set_excitations(&mut self, entidade: &str, ex: &[f32]) -> bool {
        match self.estado.corpos.get_mut(entidade) {
            Some(r) => {
                // `2n` valores = força de cada músculo + comando de postura (ver
                // `bodies::MuscleDriver`): o replay de `InputEvent::Musculos` mantém a postura
                let n = r.instancia.muscles.len();
                let m = if ex.len() >= 2 * n { 2 * n } else { n };
                r.externas = ex.to_vec();
                r.externas.resize(m, 0.0);
                r.externas_recebidas = true;
                r.controle = BodyControl::Externo;
                true
            }
            None => false,
        }
    }

    /// Espécie de população por `BodyId` (corpos com espécie que não são importantes).
    pub fn population_species(&self) -> BTreeMap<BodyId, String> {
        self.estado
            .corpos
            .values()
            .filter(|r| !r.importante)
            .filter_map(|r| r.especie.clone().map(|e| (r.instancia.id, e)))
            .collect()
    }

    /// Modelos de cada espécie: o primeiro corpo visto de cada uma (guardado mesmo depois que
    /// ele vira população).
    pub fn population_templates(&self) -> BTreeMap<String, PopulationTemplate> {
        self.estado.modelos.clone()
    }

    fn remember_template(&mut self, r: &BodyRuntime) {
        if let Some(e) = &r.especie {
            self.estado
                .modelos
                .entry(e.clone())
                .or_insert_with(|| PopulationTemplate {
                    especie: e.clone(),
                    def: r.def.clone(),
                    spawn: r.spawn.clone(),
                    controle: r.controle.clone(),
                    def_valor: r.def_valor.clone(),
                });
        }
    }

    /// Corpos que viraram população ou material solto: some o estado e a entidade.
    pub fn bodies_absorbed<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        corpos: &BTreeSet<BodyId>,
    ) {
        if corpos.is_empty() {
            return;
        }
        let ids: Vec<String> = self
            .estado
            .corpos
            .iter()
            .filter(|(_, r)| corpos.contains(&r.instancia.id))
            .map(|(k, _)| k.clone())
            .collect();
        for id in ids {
            let especie = self
                .estado
                .corpos
                .remove(&id)
                .and_then(|r| r.especie)
                .unwrap_or_default();
            world.despawn_entity(&id);
            world.emit(
                WorldEvent::new("body.aggregated", NAME, &id).with("especie", especie.as_str()),
            );
        }
    }

    /// Corpos que voltaram ao `Sim` principal: `restaurados` dá, por corpo, os índices novos na
    /// ordem de captura (a ordem crescente dos índices antigos). Remapeia a instância; se o
    /// número de partículas não bate, recria o corpo no centroide.
    pub fn bodies_returned<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        restaurados: &BTreeMap<BodyId, Vec<u32>>,
    ) {
        for r in self.estado.corpos.values_mut() {
            let Some(novos) = restaurados.get(&r.instancia.id) else {
                continue;
            };
            let mut antigos = r.instancia.particles.clone();
            antigos.sort_unstable();
            antigos.dedup();
            if antigos.len() == novos.len() {
                let mapa: BTreeMap<u32, u32> =
                    antigos.iter().copied().zip(novos.iter().copied()).collect();
                remap_instance(&mut r.instancia, &mapa);
                r.instancia.rebind(&world.sim);
            } else {
                // contagem diferente: recria o corpo em pé no centroide das partículas
                let c = novos
                    .iter()
                    .map(|&i| world.sim.particles.pos[i as usize])
                    .sum::<Vec3>()
                    / novos.len().max(1) as f32;
                let id = r.instancia.id;
                world.sim.despawn_particles(novos);
                world.sim.constraints.muscle.retain(|m| m.body != id);
                world.sim.manter_grupos(|g| g.body != id);
                let mut xf = r.instancia.spawn;
                xf.translation = Vec3::new(c.x, c.y - r.instancia.height * 0.5, c.z);
                r.instancia =
                    bodies::spawn_body(&r.def, &mut world.sim, &world.materiais, &xf, id, &r.spawn);
                r.equilibrio = None;
                r.marcha = None;
            }
            r.ativo = true;
            self.estado.cinematica.remove(&r.entidade);
            r.driver = MuscleDriver::for_body(&r.instancia);
            r.animacao.pinned.clear();
            r.locomocao = None;
            if let Some(e) = world.entities.get_mut(&r.entidade) {
                e.particulas = r.instancia.particles.clone();
            }
        }
    }

    /// Registra os indivíduos recriados pela população como entidades
    /// (`populacao/<espécie>_<corpo>`).
    pub fn adopt_population<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        criados: Vec<SpawnedIndividual>,
    ) {
        let mut modelos = self.population_templates();
        for c in &criados {
            modelos
                .entry(c.especie.clone())
                .or_insert_with(|| template_for_species(&c.especie));
        }
        for c in criados {
            let id = format!("populacao/{}_{}", c.especie, c.instancia.id.0);
            let modelo = modelos.get(&c.especie);
            let controle = modelo.map_or(BodyControl::Equilibrio, |m| m.controle.clone());
            let def_valor = modelo.map_or(Value::map(), |m| m.def_valor.clone());
            let def = modelo.map_or_else(BodyDef::default, |m| m.def.clone());
            let spawn = modelo.map_or_else(SpawnOptions::default, |m| m.spawn.clone());
            let mut def_entidade = SceneEntity::new(
                &id,
                EntityKind::Corpo {
                    def: def_valor.clone(),
                    controlador: Some(controle.label()),
                },
            )
            .with_transform(c.transform);
            def_entidade.nome = format!("{} (população)", c.especie);
            def_entidade.tags = vec!["populacao".into()];
            let viva = LiveEntity {
                id: id.clone(),
                nome: def_entidade.nome.clone(),
                tipo: "corpo".into(),
                tags: def_entidade.tags.clone(),
                transform: c.transform,
                corpo: c.instancia.id,
                particulas: c.instancia.particles.clone(),
                colisores: Vec::new(),
                grupo: None,
                filhos: Vec::new(),
                vivo: true,
                props: ValueMap::new(),
            };
            world.entities.insert(id.clone(), viva);
            world.defs.insert(id.clone(), def_entidade);
            let seed = seed_of(world.scene.seed, &id);
            allow_population(&mut world.sim, &c.instancia);
            let mut r = BodyRuntime::new(&id, c.instancia, def, spawn, controle, seed, def_valor);
            r.especie = Some(c.especie.clone());
            self.estado.corpos.insert(id.clone(), r);
            world.emit(
                WorldEvent::new("body.spawned", NAME, &id).with("especie", c.especie.as_str()),
            );
        }
    }

    fn spawn_entity<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        e: &SceneEntity,
        def_valor: &Value,
        controlador: Option<&str>,
    ) -> WorldResult<Built> {
        let (def, op) = resolve_def(world, e, def_valor)?;
        converter_aparencia(world.raiz.as_deref(), def_valor);
        // sem `controlador`, o jogador (etiqueta de jogador) anda pela marcha animada
        let jogador = e
            .tags
            .iter()
            .any(|t| crate::ext::lod::PLAYER_TAGS.contains(&t.as_str()));
        let controle = match controlador {
            None if jogador => BodyControl::MarchaAnimada,
            c => {
                BodyControl::parse(c).map_err(|m| WorldError::Mundo(format!("'{}': {m}", e.id)))?
            }
        };
        let id = world.alloc_body();
        let inst = bodies::try_spawn_body(
            &def,
            &mut world.sim,
            &world.materiais,
            &e.transform,
            id,
            &op.spawn,
        )
        .map_err(|x| WorldError::Mundo(format!("'{}': {x}", e.id)))?;
        if e.tags.iter().any(|t| t == crate::world::TAG_NO_CHAO) {
            settle_on_ground(&mut world.sim, &inst);
        }
        if op.especie.is_some() && !op.importante {
            allow_population(&mut world.sim, &inst);
        }
        let particulas = inst.particles.clone();
        let seed = seed_of(world.scene.seed, &e.id);
        let mut r = BodyRuntime::new(
            &e.id,
            inst,
            def,
            op.spawn,
            controle,
            seed,
            def_valor.clone(),
        );
        r.especie = op.especie;
        r.importante = op.importante;
        // controlador `animacao:<clip>`: o clipe começa a tocar no spawn
        if let BodyControl::Animacao { clip, peso } = &r.controle
            && let Some(c) = clip_by_name(world, clip, None)
        {
            r.animacao.set_weight(*peso);
            r.animacao.play(c, 0.25);
        }
        self.remember_template(&r);
        self.estado.corpos.insert(e.id.clone(), r);
        Ok(Built {
            particulas,
            corpo: id,
            estruturado: true,
            ..Built::default()
        })
    }

    fn queue_event<G: SceneGame>(&mut self, world: &World<G>, ev: &WorldEvent) {
        let tem = |id: &str| self.estado.corpos.contains_key(id);
        // Na fala, o `game` (e o SDK C#) põe o falante na `origem` e o ouvinte no `alvo`; nos
        // demais eventos o corpo afetado é o `alvo`.
        let alvo = if ev.tipo == "dialog.line" {
            if tem(&ev.origem) {
                ev.origem.clone()
            } else if tem(&ev.alvo) {
                ev.alvo.clone()
            } else {
                return;
            }
        } else if tem(&ev.alvo) {
            ev.alvo.clone()
        } else if tem(&ev.origem) {
            ev.origem.clone()
        } else {
            return;
        };
        let d = &ev.dados;
        let f = |k: &str, p: f32| d.get(k).and_then(Value::as_f32).unwrap_or(p);
        let s = |k: &str| d.get(k).and_then(Value::as_str).map(str::to_string);
        let cmd = match ev.tipo.as_str() {
            "anim.play" => {
                let nome = s("clip").unwrap_or_default();
                let Some(clip) = clip_by_name(world, &nome, s("arquivo").as_deref()) else {
                    tracing::warn!("corpos: clipe '{nome}' não encontrado");
                    return;
                };
                Comando::Tocar {
                    entidade: alvo,
                    clip,
                    peso: f("peso", 1.0),
                    fade: f("fade", 0.25),
                }
            }
            "anim.stop" => Comando::Parar {
                entidade: alvo,
                fade: f("fade", 0.25),
            },
            "face.expression" => {
                let nome = s("expressao")
                    .or_else(|| s("expressão"))
                    .unwrap_or_default();
                let Some(expressao) = Expression::from_name(&nome) else {
                    tracing::warn!("corpos: expressão '{nome}' desconhecida");
                    return;
                };
                Comando::Expressao {
                    entidade: alvo,
                    expressao,
                    intensidade: f("intensidade", 1.0),
                    transicao: f("transicao", 0.3),
                }
            }
            "dialog.line" => {
                // chaves do `game`/SDK C# (`text`, `duration_s`) e as antigas (`texto`, `duracao`)
                let texto = s("text")
                    .or_else(|| s("texto"))
                    .or_else(|| s("fala"))
                    .unwrap_or_default();
                if texto.is_empty() {
                    return;
                }
                let padrao = 0.35 + 0.065 * texto.chars().count() as f32;
                let duracao = d
                    .get("duration_s")
                    .or_else(|| d.get("duracao"))
                    .or_else(|| d.get("duração"))
                    .and_then(Value::as_f32)
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(padrao);
                Comando::Fala {
                    entidade: alvo,
                    duracao,
                    texto,
                }
            }
            _ => return,
        };
        self.estado.comandos.push(cmd);
    }

    fn apply_commands(&mut self) {
        for c in std::mem::take(&mut self.estado.comandos) {
            match c {
                Comando::Tocar {
                    entidade,
                    clip,
                    peso,
                    fade,
                } => {
                    if let Some(r) = self.estado.corpos.get_mut(&entidade) {
                        r.animacao.set_weight(peso);
                        r.animacao.play(clip, fade);
                    }
                }
                Comando::Parar { entidade, fade } => {
                    if let Some(r) = self.estado.corpos.get_mut(&entidade) {
                        r.animacao.stop(fade);
                    }
                }
                Comando::Expressao {
                    entidade,
                    expressao,
                    intensidade,
                    transicao,
                } => {
                    if let Some(r) = self.estado.corpos.get_mut(&entidade) {
                        r.rosto.set_expression(expressao, intensidade, transicao);
                    }
                }
                Comando::Fala {
                    entidade,
                    texto,
                    duracao,
                } => {
                    if let Some(r) = self.estado.corpos.get_mut(&entidade) {
                        let t = r.rosto.time;
                        r.rosto.speak(&texto, t, duracao);
                    }
                }
            }
        }
    }
}

impl<G: SceneGame> WorldExtension<G> for BodiesExtension {
    fn name(&self) -> &str {
        NAME
    }

    fn build_entity_full(
        &mut self,
        world: &mut World<G>,
        e: &SceneEntity,
    ) -> Option<WorldResult<Built>> {
        match &e.kind {
            EntityKind::Corpo { def, controlador } => {
                Some(self.spawn_entity(world, e, def, controlador.as_deref()))
            }
            EntityKind::Asset { caminho, .. } if crate::build::is_body_path(caminho) => {
                let v = Value::Text(caminho.clone());
                Some(self.spawn_entity(world, e, &v, None))
            }
            _ => None,
        }
    }

    fn on_build(&mut self, world: &mut World<G>) -> WorldResult<()> {
        if !self.estado.corpos.is_empty() {
            ensure_body_sim_config(&mut world.sim.config);
        }
        Ok(())
    }

    fn before_step(&mut self, world: &mut World<G>) {
        if !self.estado.corpos.is_empty() {
            ensure_body_sim_config(&mut world.sim.config);
        }
        // entidades que saíram do mundo
        let (entidades, sim) = (&world.entities, &mut world.sim);
        self.estado.corpos.retain(|id, r| {
            let fica = entidades.get(id).is_some_and(|e| e.corpo == r.instancia.id);
            if !fica {
                sim.definir_subpassos(r.instancia.id, 0);
            }
            fica
        });
        let n = body_substeps(world.sim.config.dt);
        let corpos = &self.estado.corpos;
        self.estado
            .cinematica
            .retain(|id, _| corpos.contains_key(id));
        self.apply_commands();
        let dt = world.sim.config.dt;
        let cin = &mut self.estado.cinematica;
        for (id, r) in self.estado.corpos.iter_mut() {
            if r.ativo {
                let i = r.instancia.particles.first().copied();
                let presente = i.is_some_and(|i| {
                    world.sim.particles.is_alive(i)
                        && world.sim.particles.body[i as usize] == r.instancia.id
                });
                if !presente {
                    r.ativo = false;
                    cin.remove(id);
                    // os pinos saíram do `Sim` com as partículas
                    r.animacao.pinned.clear();
                    r.locomocao = None;
                    world.sim.definir_subpassos(r.instancia.id, 0);
                }
            }
            if !r.ativo {
                continue;
            }
            if world.sim.subpassos_de(r.instancia.id) != Some(n) {
                world.sim.definir_subpassos(r.instancia.id, n);
            }
            r.read_actions(world.acoes.get(&r.entidade), &mut world.sim);
            if !cin.contains_key(id) {
                let k = body_kinematics(&r.instancia, &mut world.sim, &mut self.rascunho);
                cin.insert(id.clone(), k);
            }
            if let Some(kin) = cin.get(id) {
                r.control(&mut world.sim, dt, kin);
            }
        }
    }

    fn on_step(&mut self, world: &mut World<G>) {
        let dt = world.sim.config.dt;
        let mut eventos = Vec::new();
        for r in self.estado.corpos.values_mut() {
            r.rosto.update(dt);
            if !r.ativo {
                continue;
            }
            let kin = body_kinematics(&r.instancia, &mut world.sim, &mut self.rascunho);
            r.sensores.update(&r.instancia, &world.sim, &kin, dt);
            self.estado.cinematica.insert(r.entidade.clone(), kin);
            for (k, perna) in r.instancia.legs.iter().enumerate() {
                let toca = r.sensores.contacts.get(perna.foot).copied().unwrap_or(0.0) > 0.0;
                let antes = r.apoio_anterior.get(k).copied().unwrap_or(false);
                if toca && !antes {
                    let (p, _) = r.instancia.bone_pose(&world.sim, perna.foot);
                    let material = world
                        .sim
                        .raycast_ignoring(p, -Vec3::Y, 0.6, r.instancia.id)
                        .map(|h| match h.target {
                            RayTarget::Particle(j) => world.sim.particles.material[j as usize],
                            RayTarget::Collider(c) => world.sim.colliders[c].material,
                        })
                        .map(|m| world.materiais.name(m).to_string())
                        .unwrap_or_default();
                    eventos.push(
                        WorldEvent::new("body.step", &r.entidade, "")
                            .with("pos", p)
                            .with("material", material.as_str())
                            .with("massa", r.instancia.total_mass),
                    );
                }
                if k < r.apoio_anterior.len() {
                    r.apoio_anterior[k] = toca;
                }
            }
            if let Some(loc) = r.locomocao.as_ref()
                && r.animated()
            {
                for e in &loc.events {
                    if let Some(resto) = e.strip_prefix("caiu") {
                        eventos.push(
                            WorldEvent::new("body.fell", &r.entidade, "")
                                .with("quedas", loc.falls as i64)
                                .with("motivo", resto.trim_start_matches(':')),
                        );
                    } else if e == "levantou" {
                        eventos.push(WorldEvent::new("body.got_up", &r.entidade, ""));
                    }
                }
                r.caido = loc.is_down();
            } else {
                let caiu = r.equilibrio.as_ref().is_some_and(|b| b.state.fallen);
                if caiu && !r.caido {
                    eventos.push(WorldEvent::new("body.fell", &r.entidade, ""));
                }
                r.caido = caiu;
            }
        }
        for e in eventos {
            world.emit(e);
        }
    }

    fn on_input(&mut self, _world: &mut World<G>, entrada: &InputEvent) -> bool {
        if let InputEvent::Musculos {
            entidade,
            ativacoes,
        } = entrada
        {
            self.set_excitations(entidade, ativacoes);
        }
        false
    }

    fn on_events(&mut self, world: &mut World<G>, eventos: &[WorldEvent]) {
        for ev in eventos {
            if matches!(
                ev.tipo.as_str(),
                "anim.play" | "anim.stop" | "face.expression" | "dialog.line"
            ) {
                self.queue_event(world, ev);
            }
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&(BLOB_VERSION, &self.estado, self.estado.joelhos()))
            .map_err(|e| e.to_string())
    }

    fn capturar(&self) -> EstadoAdiado {
        let copia = Self {
            estado: self.estado.clone(),
            rascunho: Vec::new(),
        };
        EstadoAdiado::depois(move || {
            let e: &dyn WorldExtension<G> = &copia;
            (e.save_state(), e.state_hash())
        })
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let (v, resto): (u32, &[u8]) =
            postcard::take_from_bytes(bytes).map_err(|e| e.to_string())?;
        if !(2..=BLOB_VERSION).contains(&v) {
            return Err(format!(
                "versão {v} do estado dos corpos não suportada (esta lê {BLOB_VERSION})"
            ));
        }
        let (mut e, resto): (Estado, &[u8]) =
            postcard::take_from_bytes(resto).map_err(|e| e.to_string())?;
        if v >= 3 {
            let joelhos: BTreeMap<String, bodies::Flexao> =
                postcard::from_bytes(resto).map_err(|e| e.to_string())?;
            for (id, f) in joelhos {
                if let Some(l) = e.corpos.get_mut(&id).and_then(|r| r.locomocao.as_mut()) {
                    l.knees = f;
                }
            }
        }
        self.estado = e;
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        let mut b = postcard::to_allocvec(&self.estado).unwrap_or_default();
        let joelhos = self.estado.joelhos();
        if !joelhos.is_empty() {
            b.extend(postcard::to_allocvec(&joelhos).unwrap_or_default());
        }
        Some(hash_bytes(&b))
    }
}

/// Pose dos olhos de uma entidade com corpo (posição e rotação; olha para `rot * +Z`). Sem
/// corpo, a posição da entidade e a rotação da transformação.
pub fn head_eye_pose<G: SceneGame>(world: &World<G>, entidade: &str) -> Option<(Vec3, Quat)> {
    if let Some(b) = world.extension::<BodiesExtension>()
        && let Some(r) = b.body(entidade)
        && r.ativo
    {
        return Some(r.instancia.head_eye_pose(&world.sim));
    }
    let e = world.entity(entidade)?;
    Some((world.entity_position(entidade)?, e.transform.rotation))
}

/// Estado completo de um corpo (ossos, músculos, ativações, tensões, ângulos, centro de
/// massa, dor, temperatura, apoio, rosto).
pub fn body_info<G: SceneGame>(world: &World<G>, entidade: &str) -> Option<BodyInfo> {
    let b = world.extension::<BodiesExtension>()?;
    let r = b.body(entidade)?;
    let inst = &r.instancia;
    let sim = &world.sim;
    let s = &r.sensores;
    let mut info = BodyInfo {
        entidade: entidade.to_string(),
        corpo: inst.id,
        nome: inst.name.clone(),
        especie: format!("{:?}", inst.species),
        populacao: r.especie.clone(),
        controle: r.controle.label(),
        ativo: r.ativo,
        musculos: inst.muscle_names().iter().map(|n| n.to_string()).collect(),
        massa: inst.total_mass,
        altura: inst.height,
        dor: s.pain,
        dano: s.damage,
        temperatura_pele: s.skin_temperature,
        temperatura_nucleo: s.core_temperature,
        caido: r.caido,
        rosto: r.rosto.weights().clone(),
        expressao: r.rosto.expression.name().to_string(),
        falando: r.rosto.time < r.rosto.speech_end(),
        ..BodyInfo::default()
    };
    if r.ativo {
        info.ativacoes = inst.activations(sim);
        info.tensoes = inst.muscle_tensions(sim);
        info.comprimentos = s.muscle_lengths.clone();
        info.angulos = inst
            .dof_labels()
            .into_iter()
            .zip(inst.joint_angles(sim))
            .collect();
        info.centro_massa = inst.center_of_mass(sim);
        info.velocidade = inst.com_velocity(sim);
        info.ossos = (0..inst.bones.len())
            .map(|k| {
                let (p, q) = inst.bone_pose(sim, k);
                (
                    inst.bones[k].name.clone(),
                    p,
                    q,
                    s.contacts.get(k).copied().unwrap_or(0.0),
                )
            })
            .collect();
        info.contatos = s.contacts.iter().filter(|c| **c > 0.0).count();
        info.apoio = inst
            .legs
            .iter()
            .any(|l| s.contacts.get(l.foot).copied().unwrap_or(0.0) > 0.0);
    }
    Some(info)
}

impl<G: SceneGame> World<G> {
    /// Extensão de corpos, se instalada.
    pub fn bodies_extension(&self) -> Option<&BodiesExtension> {
        self.extension::<BodiesExtension>()
    }

    /// Sensores de um corpo (atualizados no último passo).
    pub fn body_sensors(&self, entidade: &str) -> Option<&BodySensors> {
        self.bodies_extension()?.body(entidade).map(|r| &r.sensores)
    }

    /// Estado completo de um corpo ([`body_info`]).
    pub fn body_info(&self, entidade: &str) -> Option<BodyInfo> {
        body_info(self, entidade)
    }

    /// Pose dos olhos de uma entidade ([`head_eye_pose`]).
    pub fn head_eye_pose(&self, entidade: &str) -> Option<(Vec3, Quat)> {
        head_eye_pose(self, entidade)
    }

    /// Troca o controlador do corpo de uma entidade.
    pub fn set_body_control(&mut self, entidade: &str, controle: BodyControl) -> bool {
        self.extension_mut::<BodiesExtension>()
            .is_some_and(|b| b.set_control(entidade, controle))
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::scene::Scene;
    use crate::world::WorldOptions;
    use sim_core::{Dim, MaterialId, ParticleDesc};

    /// Cubo de oito partículas em `c`, já virado quase de cabeça para baixo, com a rotação dele no grupo.
    fn cubo_virado(sim: &mut Sim, material: MaterialId, c: Vec3) -> Vec<u32> {
        let q = Quat::from_rotation_z(3.1);
        let ids: Vec<u32> = (0..8u32)
            .map(|k| {
                let d = Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32) - 0.5;
                sim.spawn_particle(ParticleDesc {
                    pos: c + d * 0.1,
                    radius: 0.05,
                    body: BodyId(900),
                    material,
                    ..Default::default()
                })
            })
            .collect();
        sim.add_shape_group(&ids, 1.0, false);
        for &i in &ids {
            let k = i as usize;
            sim.particles.pos[k] = c + q * (sim.particles.pos[k] - c);
            sim.particles.prev[k] = sim.particles.pos[k];
        }
        *sim.shape_rotations.last_mut().expect("grupo") = q;
        ids
    }

    /// Quanto o cubo se mexe em `n` passos sem gravidade (nada o empurra), m.
    fn mexe(sim: &mut Sim, ids: &[u32], n: u32) -> f32 {
        let antes: Vec<Vec3> = ids.iter().map(|&i| sim.particles.pos[i as usize]).collect();
        sim.config.gravity = Vec3::ZERO;
        sim.config.air_density = 0.0;
        sim.step_n(n);
        ids.iter()
            .zip(antes)
            .map(|(&i, a)| sim.particles.pos[i as usize].distance(a))
            .fold(0.0, f32::max)
    }

    /// Corpo que volta com outra contagem de partículas é recriado, e os outros grupos guardam a rotação.
    #[test]
    fn recriar_um_corpo_nao_troca_a_rotacao_dos_outros() {
        let mut s: Scene = Scene::new("teste", Dim::D3);
        s.entidades = vec![SceneEntity::new(
            "bicho",
            EntityKind::Corpo {
                def: Value::map_from([("species", Value::from("Critter"))]),
                controlador: None,
            },
        )];
        let mut w: World = World::from_scene(s, WorldOptions::default()).expect("mundo");
        let b = w.extension::<BodiesExtension>().expect("corpos");
        let inst = &b.body("bicho").expect("bicho").instancia;
        let (id, mut volta) = (inst.id, inst.particles.clone());
        volta.sort_unstable();
        volta.dedup();
        let m = w.sim.particles.material[volta[0] as usize];
        // algo que o corpo segura: o grupo é dele, as partículas não
        let preso: Vec<u32> = (0..2)
            .map(|k| {
                w.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(k as f32 * 0.1, 20.0, 0.0),
                    radius: 0.05,
                    material: m,
                    ..Default::default()
                })
            })
            .collect();
        let g = w.sim.add_shape_group(&preso, 1.0, false);
        w.sim.constraints.shape[g].body = id;
        let cubo = cubo_virado(&mut w.sim, m, Vec3::new(5.0, 10.0, 0.0));
        let giro = *w.sim.shape_rotations.last().expect("grupo");
        volta.pop();
        let volta = BTreeMap::from([(id, volta)]);
        w.with_extension::<BodiesExtension, _>(|b, w| b.bodies_returned(w, &volta));
        let g = (w.sim.constraints.shape.iter())
            .position(|g| g.particles == cubo)
            .expect("o cubo ficou");
        let certa = w.sim.shape_rotations.get(g) == Some(&giro);
        let d = mexe(&mut w.sim, &cubo, 1);
        println!("o cubo andou {d:.4} m num passo");
        assert!(certa, "rotação de outro grupo; o cubo andou {d} m");
        assert!(d < 1e-3, "{d}");
    }
}
