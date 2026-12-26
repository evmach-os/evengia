//! Marcha animada: locomoção **assistida por animação**, como os jogos fazem com personagem
//! físico.
//!
//! **Estado da locomoção dos corpos.** A locomoção *treinada por músculos* — o
//! [`crate::GaitController`] (CPG + cinemática inversa executada pelos músculos por ponto de
//! equilíbrio) e a política residual da IA por cima dele — está em **alpha**
//! (`docs/IA-LOCOMOCAO.md`: o humano importado do OpenSim cai e a marcha bípede por músculos
//! quase não sai do lugar). Personagens jogáveis e NPCs que precisam chegar aonde vão usam esta,
//! assistida por animação (controlador `marcha_animada` da extensão de corpos do `world`):
//!
//! 1. **Controlador de personagem** ([`AnimatedLocomotion`]): a raiz do corpo é conduzida por
//!    uma cápsula cinemática — velocidade e giro pedidos (ações `andar`/`correr`/`virar` ou o
//!    seguidor de caminho da navegação), com aceleração limitada; acompanha o chão (colisores,
//!    mapa de alturas e partículas sólidas, com sonda grossa: [`ground_height`]), sobe degraus de
//!    até [`LocomotionParams::step_height`], para nos obstáculos deslizando ao longo deles
//!    ([`capsule_push`]) e aceita empurrões (o desvio do corpo físico em relação ao alvo entra
//!    na cápsula, além de uma zona morta).
//! 2. **Ciclo de marcha procedural**: clipes gerados por código ([`LocomotionClips`]: `andar`,
//!    `correr`, `parado`, `virar`; `levantar` na hora de levantar) misturados pela velocidade e
//!    tocados na fase da marcha, com a cadência pela velocidade (a passada acompanha a
//!    velocidade). Os clipes dão braços, tronco, pelve e o ritmo das pernas; as pernas saem de um
//!    IK simples de pé que segue a mesma fase: no apoio o pé fica plantado no mundo (não
//!    escorrega), no balanço vai ao ponto de toque previsto, na altura do chão embaixo dele.
//!    Humanoide (duas pernas alternadas, corrida com fase de voo) e quadrúpede (passo em
//!    sequência lateral, trote na corrida).
//! 3. **A física continua**: a pose vai ao [`AnimationDriver`] com peso alto
//!    ([`AnimationDriver::drive_pose`]), que puxa o corpo inteiro por pinos rumo à pose
//!    (cinemática direta a partir da raiz da cápsula; gestos tocando no driver entram por cima);
//!    os músculos recebem a ativação de ponto de equilíbrio da mesma pose (seguem a pose), a
//!    carne e os ligamentos seguem os ossos. Um impacto forte (velocidade ou desvio da raiz além
//!    do limite, tronco tombado) solta os pinos: o corpo vira boneco físico, assenta e levanta
//!    com o clipe `levantar` (da pose caída, passando por agachado, até em pé).
//!
//! Custo: duas cinemáticas diretas, o IK das pernas, quatro amostras de clipe, as ativações de
//! equilíbrio e 3 pinos por osso; as consultas ao `Sim` (chão e obstáculos) usam a grade de
//! vizinhança do último passo.

use crate::anim::{
    AnimationClip, AnimationDriver, Interpolation, Pose, canonical_bone_name, forward_kinematics,
};
use crate::control::{PoseTargets, clamp_activations, equilibrium_activations};
use crate::def::{JointKind, Species};
use crate::flexao::{Fase, Flexao, PREPARO_S};
use crate::gait::{GaitController, GaitLeg, GaitPattern, ik2, to_plane};
use crate::geom::{horizontal, smoothstep, wrap_angle};
use crate::instance::{BodyInstance, BoneFrame};
use crate::kinematics::BodyKinematics;
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{BodyId, Collider, ParticleFlags, Phase, Sim};
use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

/// Quanto o quadril desce com os joelhos no mais fundo do pulo, em comprimentos de perna.
const JUMP_CROUCH: f32 = 0.16;

/// Parâmetros da marcha animada (escalados pelo corpo em [`LocomotionParams::for_body`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocomotionParams {
    /// Velocidade de caminhada (`speed` = 1), m/s.
    pub walk_speed: f32,
    /// Velocidade de corrida (`speed` = 2), m/s.
    pub run_speed: f32,
    /// Aceleração máxima, m/s².
    pub accel: f32,
    /// Desaceleração máxima, m/s².
    pub decel: f32,
    /// Giro máximo andando (`turn` = ±1), rad/s.
    pub turn_rate: f32,
    /// Giro máximo parado (virar no lugar), rad/s.
    pub turn_in_place: f32,
    /// Aceleração angular, rad/s².
    pub turn_accel: f32,
    /// Cadência da caminhada na velocidade de caminhada, ciclos/s.
    pub walk_cadence: f32,
    /// Cadência da corrida na velocidade de corrida, ciclos/s.
    pub run_cadence: f32,
    /// Cadência dos passos de virar no lugar, ciclos/s.
    pub turn_cadence: f32,
    /// Fração do ciclo com o pé no chão: caminhada, corrida, virar.
    pub duty: [f32; 3],
    /// Altura do pé no meio do balanço, fração do comprimento da perna: caminhada, corrida.
    pub lift: [f32; 2],
    /// Degrau mais alto que sobe sem parar, m.
    pub step_height: f32,
    /// Raio da cápsula de colisão com o cenário, m.
    pub radius: f32,
    /// Altura da cápsula, m.
    pub height: f32,
    /// Força dos pinos (fração do erro corrigida por subpasso): tronco e cabeça.
    pub pin_body: f32,
    /// Força dos pinos dos braços, das pernas em balanço e dos demais ossos.
    pub pin_limb: f32,
    /// Força dos pinos da perna apoiada (o pé plantado não escorrega).
    pub pin_stance: f32,
    /// Ativação mínima dos músculos das pernas apoiadas (os demais usam a metade).
    pub muscle_floor: f32,
    /// Diferença de velocidade horizontal do osso raiz para a cápsula que derruba, m/s (mais
    /// `fall_speed_gain` × a velocidade da cápsula: correndo, o pé que toca sacode a pelve).
    pub fall_speed: f32,
    /// Acréscimo do limite de queda por m/s de velocidade da cápsula.
    pub fall_speed_gain: f32,
    /// Desvio horizontal da raiz em relação ao alvo que derruba, m.
    pub fall_offset: f32,
    /// Inclinação do tronco em relação ao alvo que derruba, rad.
    pub fall_tilt: f32,
    /// Fração do empurrão que a cápsula aceita (velocidade que decai em ~0,4 s).
    pub push_follow: f32,
    /// Empurrão: salto da diferença de velocidade num passo que conta como empurrão parado (m/s;
    /// mais 0,15 × a velocidade da cápsula: os toques do pé sacodem o tronco) e zona morta do
    /// desvio de posição que a cápsula aceita (m).
    pub push_deadzone: [f32; 2],
    /// Tempo mínimo caído antes de levantar, s.
    pub fallen_min: f32,
    /// Duração do clipe de levantar, s.
    pub getup_time: f32,
    /// Velocidade vertical do pulo, m/s.
    pub jump_speed: f32,
}

impl Default for LocomotionParams {
    fn default() -> Self {
        Self::scaled(0.9, true, 1.75)
    }
}

impl LocomotionParams {
    /// Parâmetros para uma perna de `leg_length` m (Froude: velocidades com `√L`, cadências com
    /// `1/√L`), bípede ou não, e um corpo de `height` m.
    pub fn scaled(leg_length: f32, biped: bool, height: f32) -> Self {
        let l = leg_length.clamp(0.05, 3.0);
        let fr = (l / 0.9).sqrt();
        let (walk, run) = if biped {
            (1.35 * fr, 3.4 * fr)
        } else {
            (1.1 * fr, 2.4 * fr)
        };
        Self {
            walk_speed: walk,
            run_speed: run,
            accel: 3.5 * fr,
            decel: 5.0 * fr,
            turn_rate: 2.4,
            turn_in_place: 2.6,
            turn_accel: 14.0,
            walk_cadence: if biped { 0.95 / fr } else { 1.6 / fr },
            run_cadence: if biped { 1.35 / fr } else { 2.5 / fr },
            turn_cadence: if biped { 1.3 / fr } else { 1.5 / fr },
            duty: if biped {
                [0.62, 0.38, 0.55]
            } else {
                [0.68, 0.45, 0.62]
            },
            lift: [0.1, 0.2],
            step_height: 0.32 * l,
            radius: if biped { 0.16 * height } else { 0.33 * height },
            height,
            pin_body: 0.12,
            pin_limb: 0.06,
            pin_stance: 0.45,
            muscle_floor: 0.25,
            fall_speed: 2.4 * fr.max(0.5),
            fall_speed_gain: 0.35,
            fall_offset: 0.35 * l,
            fall_tilt: 0.75,
            push_follow: 0.8,
            push_deadzone: [0.4 * fr.max(0.5), 0.1 * fr],
            fallen_min: 1.2,
            getup_time: 1.8,
            jump_speed: 3.0 * fr.max(0.5),
        }
    }
}

/// Clipes procedurais da marcha animada, gerados por código para cada corpo (nomes dos ossos e
/// geometria das pernas do próprio corpo). `andar`, `correr` e `virar` têm duração 1 (uma volta
/// da fase da marcha) e são tocados na fase; `parado` repete em segundos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocomotionClips {
    /// `andar`: ciclo de caminhada.
    pub walk: AnimationClip,
    /// `correr`: ciclo de corrida (bípedes com fase de voo; quadrúpedes em trote).
    pub run: AnimationClip,
    /// `parado`: respiração e balanço leve.
    pub idle: AnimationClip,
    /// `virar`: passos no lugar.
    pub turn: AnimationClip,
}

/// Balanço de um pé em andamento.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Swing {
    /// Tempo desde a decolagem, s.
    pub t: f32,
    /// Duração do balanço, s.
    pub duration: f32,
    /// Efetuador na decolagem (mundo).
    pub from: Vec3,
    /// Guinada do pé na decolagem, rad.
    pub from_yaw: f32,
    /// Ponto de toque previsto (mundo).
    pub to: Vec3,
    /// Guinada do pé no toque, rad.
    pub to_yaw: f32,
}

/// Um pé (perna) da marcha animada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Foot {
    /// Geometria da perna (a mesma da marcha dos músculos: plano, âncora do quadril, segmentos).
    pub geom: GaitLeg,
    /// Defasagem no ciclo: caminhada, corrida.
    pub offsets: [f32; 2],
    /// Efetuador neutro em relação ao ponto de chão da raiz (espaço do corpo, horizontal).
    pub neutral: Vec3,
    /// Altura do efetuador (tornozelo; sola nas pernas de dois segmentos) acima da sola, m.
    pub end_height: f32,
    /// Efetuador plantado no apoio (mundo).
    pub planted: Vec3,
    /// Guinada do pé plantado, rad.
    pub planted_yaw: f32,
    /// Balanço em andamento.
    pub swing: Option<Swing>,
    /// Efetuador pedido no último passo (mundo).
    pub target: Vec3,
    /// Guinada pedida no último passo.
    pub target_yaw: f32,
    /// Fase local no passo anterior (detecta a entrada na janela de balanço).
    pub phase_prev: f32,
    /// Ossos filhos das articulações da perna (quadril, joelho, tornozelo).
    pub bones: Vec<String>,
    /// O quadril é esférico (gira o pé na curva).
    pub ball_hip: bool,
    /// Distância do tornozelo à ponta (eixo de rolar na saída do apoio), m; 0 = sem pé.
    pub toe: f32,
    /// Distância do tornozelo ao calcanhar (eixo de rolar no toque), m.
    pub heel: f32,
    /// Rolagem do pé no último passo (rad; positivo = calcanhar levantado).
    pub roll: f32,
}

/// Estado da marcha animada.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LocomotionState {
    /// Conduzido pela cápsula (andando, virando ou parado em pé).
    Active,
    /// Boneco físico depois de um impacto (pinos soltos, músculos relaxados).
    Fallen {
        /// Tempo caído, s.
        time: f32,
        /// Tempo quase parado, s.
        still: f32,
    },
    /// Levantando com o clipe `levantar`.
    GettingUp {
        /// Tempo desde o início, s.
        time: f32,
        /// Clipe `levantar` (da pose caída, por agachado, até `parado`).
        clip: AnimationClip,
        /// Referencial da raiz caída.
        from: BoneFrame,
        /// Ponto de chão onde fica em pé.
        to_pos: Vec3,
        /// Guinada em pé, rad.
        to_yaw: f32,
    },
}

/// Locomoção assistida por animação de um corpo (ver o módulo).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimatedLocomotion {
    /// Parâmetros.
    pub params: LocomotionParams,
    /// Clipes procedurais.
    pub clips: LocomotionClips,
    /// Pés.
    pub feet: Vec<Foot>,
    /// Velocidade pedida, relativa: 0..1 caminhada, 1..2 corrida, negativa = de costas (até
    /// −0,5).
    pub speed: f32,
    /// Giro pedido, −1..1 (positivo = para a direita, como o eixo x da ação `andar`).
    pub turn: f32,
    /// Pulo pedido (atendido no chão).
    pub jump: bool,
    /// Ponto de chão da cápsula (embaixo da raiz), mundo.
    pub pos: Vec3,
    /// Guinada em relação ao spawn (anti-horária vista de cima), rad.
    pub yaw: f32,
    /// Velocidade horizontal da cápsula, m/s.
    pub vel: Vec3,
    /// Velocidade de empurrão (soma-se à da cápsula e decai em ~0,4 s: o corpo cambaleia e dá
    /// passos para o lado do empurrão), m/s.
    pub push_vel: Vec3,
    /// Diferença de velocidade do tronco para a cápsula no passo anterior (o empurrão é um
    /// salto dela de um passo para o outro), m/s.
    pub last_dev: Vec3,
    /// Tempo restante sem ler empurrões nem quedas (o corpo assentando depois do início, de
    /// pousar, de levantar ou de a cápsula parar num obstáculo), s.
    pub settle: f32,
    /// Empurrões aceitos desde o spawn.
    pub pushes: u32,
    /// Velocidade vertical no ar, m/s.
    pub vy: f32,
    /// Velocidade de guinada, rad/s.
    pub yaw_rate: f32,
    /// Fase da marcha (0..1).
    pub phase: f32,
    /// Tempo do clipe `parado`, s.
    pub idle_time: f32,
    /// A cápsula está no chão.
    pub grounded: bool,
    /// Estado.
    pub state: LocomotionState,
    /// Frente do corpo, espaço do corpo.
    pub forward: Vec3,
    /// Centroide da raiz acima da sola, em repouso, m.
    pub root_height: f32,
    /// Altura da sola no espaço do corpo, m.
    pub sole_y: f32,
    /// Comprimento médio das pernas (coxa + canela), m.
    pub leg_length: f32,
    /// Duas pernas.
    pub biped: bool,
    /// Descida da raiz para os pés alcançarem o chão (desníveis), m.
    pub hip_drop: f32,
    /// Joelhos no pulo e na queda. Quem salva o corpo guarda à parte: os estados antigos não a têm.
    #[serde(skip)]
    pub knees: Flexao,
    /// Papel de cada osso: −2 tronco, −1 membro, k ≥ 0 perna k.
    pub bone_role: Vec<i32>,
    /// Referencial-alvo da raiz pedido no último passo.
    pub last_root: Option<BoneFrame>,
    /// Quedas desde o spawn.
    pub falls: u32,
    /// Eventos do último passo (`caiu[:motivo]`, `levantou`, `pisou:<pé>`, `pulou`).
    pub events: Vec<String>,
    /// Excitações do último passo (`2n`: força e postura, ver [`crate::MuscleDriver`]).
    pub excitation: Vec<f32>,
    /// Força dos pinos de cada osso no último passo.
    pub strength: Vec<f32>,
    /// Estado inicial já tirado do corpo.
    pub initialized: bool,
    /// A cápsula bateu num obstáculo no último passo.
    pub blocked: bool,
    /// Distância percorrida pela cápsula, m.
    pub distance: f32,
    /// Diagnóstico do último passo: diferença de velocidade (m/s) e desvio da raiz (m) do corpo
    /// físico em relação à cápsula, velocidade da cápsula (m/s), descida do quadril (m).
    pub diag: [f32; 4],
}

fn yaw_of(v: Vec3) -> f32 {
    v.x.atan2(v.z)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Média de duas fases (0..1) pelo caminho mais curto no círculo.
fn lerp_phase(a: f32, b: f32, t: f32) -> f32 {
    let d = (b - a + 0.5).rem_euclid(1.0) - 0.5;
    (a + d * t).rem_euclid(1.0)
}

/// Pé na esteira (espaço do corpo) na fase local `lp`: deslocamento à frente e altura.
fn nominal_foot(lp: f32, duty: f32, excursion: f32, lift: f32) -> (f32, f32) {
    let d = duty.clamp(0.05, 0.95);
    if lp < d {
        (excursion * (0.5 - lp / d), 0.0)
    } else {
        let s = (lp - d) / (1.0 - d);
        (
            excursion * (-0.5 + smoothstep(s)),
            lift * (PI * s).sin().max(0.0),
        )
    }
}

/// IK do pé: rotações de quadril, joelho e tornozelo que levam o efetuador da perna a `want`
/// (espaço do corpo do osso pai do quadril) com a torção `twist` no quadril; com `abduct`
/// (quadril esférico) o plano da perna também abre para o lado até o pé (pé fora da linha do
/// quadril: empurrão de lado, curva).
fn leg_ik(geom: &GaitLeg, want: Vec3, twist: f32, abduct: bool) -> [Quat; 3] {
    let qt = Quat::from_axis_angle(Vec3::Y, twist);
    let mut rel = qt.inverse() * (want - geom.hip_anchor);
    let e2 = geom.plane_axis.cross(Vec3::Y);
    let mut qa = Quat::IDENTITY;
    if abduct {
        let rest_lat = (geom.end_rest - geom.hip_anchor).dot(geom.plane_axis);
        let lat = rel.dot(geom.plane_axis) - rest_lat;
        let abd = lat.atan2((-rel.y).max(1e-3)).clamp(-0.5, 0.5);
        qa = Quat::from_axis_angle(e2, abd);
        rel = qa.inverse() * rel;
    }
    let t = to_plane(rel, Vec3::Y, e2);
    let (hip, knee) = ik2(t, geom.lengths, geom.rest_dirs, geom.bend);
    [
        (qt * qa * Quat::from_axis_angle(geom.plane_axis, hip)).normalize(),
        Quat::from_axis_angle(geom.plane_axis, knee),
        Quat::from_axis_angle(geom.plane_axis, -(hip + knee)),
    ]
}

/// Altura do chão embaixo de (x, z) entre `top` e `top − depth` (m), ou `None`: colisores
/// estáticos (plano, mapa de alturas, caixas, esferas, cápsulas) e partículas sólidas (sem as
/// do corpo `ignore`, as líquidas, as gasosas e as sem colisão).
///
/// **Sonda grossa**: conta o topo de toda partícula cujo centro fica a até `probe + 0,75·r` da
/// coluna — num chão de grãos o raio fino passa pelas frestas entre as esferas e acha a rocha
/// embaixo (o corpo nasce enterrado). Usa a grade de vizinhança do último passo; sem ela (antes
/// do primeiro passo), varre as partículas.
pub fn ground_height(
    sim: &Sim,
    x: f32,
    z: f32,
    top: f32,
    depth: f32,
    ignore: BodyId,
    probe: f32,
) -> Option<f32> {
    let bottom = top - depth.max(0.0);
    let mut best = f32::NEG_INFINITY;
    let ok = |y: f32| y <= top + 1e-4 && y >= bottom;
    for c in &sim.colliders {
        let y = match &c.shape {
            Collider::Plane { normal, offset } => {
                if normal.y <= 0.2 {
                    continue;
                }
                (offset - normal.x * x - normal.z * z) / normal.y
            }
            Collider::Heightfield(hf) => {
                let x1 = hf.origin.x + hf.cell * (hf.nx.max(1) - 1) as f32;
                let z1 = hf.origin.z + hf.cell * (hf.nz.max(1) - 1) as f32;
                if x < hf.origin.x || x > x1 || z < hf.origin.z || z > z1 {
                    continue;
                }
                hf.height_at(x, z)
            }
            shape => {
                // marcha de esferas de cima para baixo pela distância com sinal
                let mut y = top;
                let mut hit = None;
                for _ in 0..64 {
                    let (d, _) = shape.signed_distance(Vec3::new(x, y, z));
                    if d <= 1e-3 {
                        hit = Some(y);
                        break;
                    }
                    y -= d.max(0.004);
                    if y < bottom {
                        break;
                    }
                }
                match hit {
                    Some(y) => y,
                    None => continue,
                }
            }
        };
        if ok(y) && y > best {
            best = y;
        }
    }
    let p = &sim.particles;
    let check = |j: u32| -> Option<f32> {
        let k = j as usize;
        if !p.is_alive(j)
            || (ignore.is_some() && p.body[k] == ignore)
            || p.flags[k].contains(ParticleFlags::NO_COLLIDE)
            || p.phase[k] != Phase::Solid
        {
            return None;
        }
        let c = p.pos[k];
        let r = p.radius[k];
        let reach = probe.max(0.0) + 0.75 * r;
        let dh2 = (c.x - x) * (c.x - x) + (c.z - z) * (c.z - z);
        if dh2 > reach * reach {
            return None;
        }
        let y = c.y + r;
        ok(y).then_some(y)
    };
    let g = &sim.grid;
    if !g.is_empty() {
        let inv = g.inv_cell();
        let cell = g.cell.max(1e-3);
        let mut y = top + cell;
        let mut last = [i32::MIN; 3];
        let mut steps = 0;
        while y >= bottom - cell && steps < 512 {
            let c = sim_core::grid::cell_coord(Vec3::new(x, y, z), inv);
            if c != last {
                last = c;
                g.for_each_near_cell(c, |j| {
                    if let Some(h) = check(j)
                        && h > best
                    {
                        best = h;
                    }
                });
            }
            // já achou chão bem acima: o resto da coluna fica embaixo dele
            if best > f32::NEG_INFINITY && y < best - 2.0 * cell {
                break;
            }
            y -= cell;
            steps += 1;
        }
    } else {
        for j in p.alive() {
            if let Some(h) = check(j)
                && h > best
            {
                best = h;
            }
        }
    }
    (best > f32::NEG_INFINITY).then_some(best)
}

/// Empurrão horizontal que tira a cápsula (eixo vertical em `pos.xz`, raio `radius`, de `y0`
/// a `y1`) de dentro dos colisores (sem o chão: plano e mapa de alturas são tratados pela
/// altura do chão) e das partículas sólidas de raio ≥ 2 cm (sem as do corpo `ignore`, as
/// líquidas, as gasosas e as sem colisão). Limitado a `radius`.
pub fn capsule_push(sim: &Sim, pos: Vec3, radius: f32, y0: f32, y1: f32, ignore: BodyId) -> Vec3 {
    let n = (((y1 - y0) / radius.max(1e-3)).ceil() as usize).clamp(1, 4);
    let p = &sim.particles;
    let mut push = Vec3::ZERO;
    for s in 0..=n {
        let y = y0 + (y1 - y0) * s as f32 / n as f32;
        let q = Vec3::new(pos.x, y, pos.z);
        for c in &sim.colliders {
            if matches!(c.shape, Collider::Heightfield(_) | Collider::Plane { .. }) {
                continue;
            }
            let (d, nrm) = c.shape.signed_distance(q);
            if d < radius {
                // só paredes (normal quase horizontal); topo de degrau e rampa ficam com o chão
                let hn = Vec3::new(nrm.x, 0.0, nrm.z);
                if hn.length() > 0.5 {
                    let v = hn.normalize() * (radius - d);
                    if v.length() > push.length() {
                        push = v;
                    }
                }
            }
        }
        let mut acc = Vec3::ZERO;
        let mut deepest = 0.0f32;
        for j in sim.neighbors_within(q, radius + 0.35) {
            let k = j as usize;
            let r = p.radius[k];
            if (ignore.is_some() && p.body[k] == ignore)
                || p.flags[k].contains(ParticleFlags::NO_COLLIDE)
                || p.phase[k] != Phase::Solid
                || r < 0.02
            {
                continue;
            }
            let dv = q - p.pos[k];
            let pen = radius + r - dv.length();
            let hn = Vec3::new(dv.x, 0.0, dv.z);
            if pen > 0.0 && hn.length() > 1e-4 {
                acc += hn.normalize() * pen;
                deepest = deepest.max(pen);
            }
        }
        if deepest > 0.0 {
            let v = acc.normalize_or_zero() * deepest;
            if v.length() > push.length() {
                push = v;
            }
        }
    }
    let l = push.length();
    if l > radius {
        push * (radius / l)
    } else {
        push
    }
}

impl AnimatedLocomotion {
    /// Marcha animada para o corpo (pernas pela geometria da marcha dos músculos, clipes pelos
    /// nomes dos ossos do corpo). Sem pernas de 2 a 4 articulações a cápsula ainda conduz o
    /// corpo (sem passos).
    pub fn new(inst: &BodyInstance) -> Self {
        let gait = GaitController::new(inst, GaitPattern::Auto);
        let forward = gait.forward;
        let legs: Vec<GaitLeg> = if inst.species == Species::Worm {
            Vec::new()
        } else {
            gait.legs.clone()
        };
        let biped = legs.len() == 2;
        let support: Vec<usize> = if inst.support_bones.is_empty() {
            (0..inst.bones.len()).collect()
        } else {
            inst.support_bones.clone()
        };
        let sole_y = support
            .iter()
            .map(|&b| {
                let bone = &inst.bones[b];
                bone.head_body.y.min(bone.tail_body.y) - bone.outer_radius
            })
            .fold(f32::INFINITY, f32::min);
        let sole_y = if sole_y.is_finite() { sole_y } else { 0.0 };
        let root_c = inst.bones[inst.root].rest_centroid;
        let root_height = (root_c.y - sole_y).max(0.05);
        let leg_length = if legs.is_empty() {
            0.45 * inst.height.max(0.1)
        } else {
            legs.iter()
                .map(|g| g.lengths[0] + g.lengths[1])
                .sum::<f32>()
                / legs.len() as f32
        };
        // defasagens: alternadas nos bípedes; quatro patas em sequência lateral no passo e em
        // pares diagonais no trote
        let fronts: Vec<f32> = legs.iter().map(|g| inst.legs[g.leg].front).collect();
        let fmax = fronts.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let fmin = fronts.iter().copied().fold(f32::INFINITY, f32::min);
        let mid = 0.5 * (fmax + fmin);
        let n = legs.len();
        let mut feet = Vec::with_capacity(n);
        for (rank, g) in legs.into_iter().enumerate() {
            let lc = &inst.legs[g.leg];
            let left = lc.side >= 0.0;
            let front = lc.front >= mid || (fmax - fmin) < 1e-3;
            let walk = match n {
                1 => 0.0,
                2 => {
                    if left {
                        0.0
                    } else {
                        0.5
                    }
                }
                4 => match (front, left) {
                    (false, true) => 0.0,
                    (true, true) => 0.25,
                    (false, false) => 0.5,
                    (true, false) => 0.75,
                },
                _ => rank as f32 / n as f32,
            };
            let run = match n {
                1 | 2 => walk,
                _ => {
                    if left == front {
                        0.0
                    } else {
                        0.5
                    }
                }
            };
            let bones = lc
                .joints
                .iter()
                .take(3)
                .map(|&j| inst.bones[inst.joints[j].child].name.clone())
                .collect();
            let ball_hip = matches!(inst.joints[lc.joints[0]].kind, JointKind::Ball { .. });
            // pé plantígrado (osso do pé deitado, perna de três segmentos): ponta e calcanhar
            // para rolar; o pé em pé dos quadrúpedes (digitígrado) não rola
            let fb = &inst.bones[lc.foot];
            let fd = fb.tail_body - fb.head_body;
            let deitado = fd.dot(forward).abs() > fd.y.abs();
            let (toe, heel) = if lc.joints.len() >= 3 && deitado {
                let along = |q: Vec3| (q - g.end_rest).dot(forward);
                let a = along(fb.head_body);
                let b = along(fb.tail_body);
                (
                    0.85 * (a.max(b) + 0.5 * fb.outer_radius).max(0.0),
                    ((-a).max(-b) + 0.5 * fb.outer_radius).max(0.0),
                )
            } else {
                (0.0, 0.0)
            };
            feet.push(Foot {
                neutral: Vec3::new(g.end_rest.x - root_c.x, 0.0, g.end_rest.z - root_c.z),
                end_height: (g.end_rest.y - sole_y).max(0.0),
                offsets: [walk, run],
                geom: g,
                planted: Vec3::ZERO,
                planted_yaw: 0.0,
                swing: None,
                target: Vec3::ZERO,
                target_yaw: 0.0,
                phase_prev: 0.0,
                bones,
                ball_hip,
                toe,
                heel,
                roll: 0.0,
            });
        }
        // papéis dos ossos: tronco (raiz até a cabeça), pernas, o resto é membro
        let mut bone_role = vec![-1i32; inst.bones.len()];
        bone_role[inst.root] = -2;
        if let Some(h) = inst.head_bone {
            let mut b = Some(h);
            let mut guard = 0;
            while let Some(x) = b {
                bone_role[x] = -2;
                if x == inst.root || guard > inst.bones.len() {
                    break;
                }
                b = inst.bones[x].parent;
                guard += 1;
            }
        }
        for (k, f) in feet.iter().enumerate() {
            for &j in &inst.legs[f.geom.leg].joints {
                bone_role[inst.joints[j].child] = k as i32;
            }
        }
        let params = LocomotionParams::scaled(leg_length, biped, inst.height.max(0.1));
        let clips = build_clips(inst, &feet, &params, forward, biped, leg_length);
        Self {
            params,
            clips,
            feet,
            speed: 0.0,
            turn: 0.0,
            jump: false,
            pos: inst.spawn.translation,
            yaw: 0.0,
            vel: Vec3::ZERO,
            push_vel: Vec3::ZERO,
            last_dev: Vec3::ZERO,
            settle: 0.0,
            pushes: 0,
            vy: 0.0,
            yaw_rate: 0.0,
            phase: 0.0,
            idle_time: 0.0,
            grounded: true,
            state: LocomotionState::Active,
            forward,
            root_height,
            sole_y,
            leg_length,
            biped,
            hip_drop: 0.0,
            knees: Flexao::default(),
            bone_role,
            last_root: None,
            falls: 0,
            events: Vec::new(),
            excitation: Vec::new(),
            strength: Vec::new(),
            initialized: false,
            blocked: false,
            distance: 0.0,
            diag: [0.0; 4],
        }
    }

    /// Rotação do corpo para a guinada `yaw` (em pé, nivelado).
    fn body_rotation(&self, inst: &BodyInstance, yaw: f32) -> Quat {
        (Quat::from_rotation_y(yaw) * inst.spawn.rotation).normalize()
    }

    /// Guinada (relativa ao spawn) de uma direção horizontal do mundo.
    fn yaw_from_dir(&self, inst: &BodyInstance, dir: Vec3) -> f32 {
        let f0 = horizontal(inst.spawn.rotation * self.forward, Vec3::Y);
        wrap_angle(yaw_of(dir) - yaw_of(f0))
    }

    /// Frente da cápsula no mundo (horizontal, unitária).
    pub fn heading_world(&self, inst: &BodyInstance) -> Vec3 {
        horizontal(self.body_rotation(inst, self.yaw) * self.forward, Vec3::Y).normalize_or(Vec3::Z)
    }

    /// Caído ou levantando (sem controle).
    pub fn is_down(&self) -> bool {
        !matches!(self.state, LocomotionState::Active)
    }

    /// Caído (boneco físico).
    pub fn is_fallen(&self) -> bool {
        matches!(self.state, LocomotionState::Fallen { .. })
    }

    /// Derruba o corpo na hora (boneco físico; levanta sozinho depois).
    pub fn knock_down(&mut self, sim: &mut Sim, driver: &mut AnimationDriver) {
        if matches!(self.state, LocomotionState::Active) {
            self.start_fall(sim, driver);
        }
    }

    /// Velocidade pedida em m/s (com sinal: negativa = de costas).
    pub fn target_speed(&self) -> f32 {
        let s = self.speed.clamp(-0.5, 2.0);
        if s <= 1.0 {
            s * self.params.walk_speed
        } else {
            lerp(self.params.walk_speed, self.params.run_speed, s - 1.0)
        }
    }

    /// Efetuador neutro de um pé no mundo (horizontal) para a cápsula em `pos`/`yaw`.
    fn neutral_world(&self, inst: &BodyInstance, foot: &Foot, pos: Vec3, yaw: f32) -> Vec3 {
        let r = self.body_rotation(inst, yaw);
        let v = r * foot.neutral;
        Vec3::new(pos.x + v.x, pos.y, pos.z + v.z)
    }

    /// Chão embaixo de um ponto, sondando de `from_y + step_height` para baixo.
    fn ground_at(
        &self,
        inst: &BodyInstance,
        sim: &Sim,
        x: f32,
        z: f32,
        from_y: f32,
    ) -> Option<f32> {
        ground_height(
            sim,
            x,
            z,
            from_y + self.params.step_height + 0.05,
            2.0 * self.params.height.max(0.5) + self.params.step_height,
            inst.id,
            0.04 * self.leg_length.max(0.2),
        )
    }

    /// Tira o estado inicial do corpo como está (posição, guinada, pés plantados).
    pub fn reset_to_body(&mut self, inst: &BodyInstance, sim: &Sim, kin: &BodyKinematics) {
        let root = kin.bones[inst.root].frame;
        let f = horizontal(root.rotation * self.forward, Vec3::Y);
        if f.length() > 0.3 {
            self.yaw = self.yaw_from_dir(inst, f);
        }
        let sole = root.centroid.y - self.root_height;
        self.pos = Vec3::new(root.centroid.x, sole, root.centroid.z);
        self.grounded = match self.ground_at(inst, sim, self.pos.x, self.pos.z, sole) {
            Some(g) if sole - g < 0.08 => {
                self.pos.y = g;
                true
            }
            _ => false,
        };
        self.vel = Vec3::ZERO;
        self.push_vel = Vec3::ZERO;
        self.vy = 0.0;
        self.yaw_rate = 0.0;
        self.hip_drop = 0.0;
        self.last_root = None;
        self.plant_feet_here(inst, sim, kin);
        self.initialized = true;
    }

    /// Planta os pés onde estão (projetados no chão, se a cápsula estiver no chão).
    fn plant_feet_here(&mut self, inst: &BodyInstance, sim: &Sim, kin: &BodyKinematics) {
        let yaw = self.yaw;
        let grounded = self.grounded;
        let pos = self.pos;
        for k in 0..self.feet.len() {
            let f = &self.feet[k];
            let lc = &inst.legs[f.geom.leg];
            let end = match lc.joints.get(2) {
                Some(&ja) => kin.joint_pos[ja],
                None => kin.bones[lc.foot]
                    .frame
                    .to_world(&inst.bones[lc.foot], f.geom.end_rest),
            };
            let y = if grounded {
                self.ground_at(inst, sim, end.x, end.z, pos.y)
                    .map_or(end.y, |g| g + f.end_height)
            } else {
                end.y
            };
            let f = &mut self.feet[k];
            f.planted = Vec3::new(end.x, y, end.z);
            f.planted_yaw = yaw;
            f.target = f.planted;
            f.target_yaw = yaw;
            f.swing = None;
        }
    }

    /// Passo da marcha animada: conduz a cápsula, calcula a pose (clipes + IK de pé), puxa o
    /// corpo pelos pinos do `driver` e devolve as excitações dos músculos (`2n`).
    pub fn update(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        driver: &mut AnimationDriver,
        dt: f32,
    ) -> &[f32] {
        self.events.clear();
        if !self.initialized {
            self.reset_to_body(inst, sim, kin);
        }
        match self.state.clone() {
            LocomotionState::Active => self.step_active(inst, sim, kin, driver, dt),
            LocomotionState::Fallen { time, still } => {
                self.step_fallen(inst, sim, kin, driver, dt, time, still)
            }
            LocomotionState::GettingUp {
                time,
                clip,
                from,
                to_pos,
                to_yaw,
            } => self.step_getting_up(
                inst,
                sim,
                kin,
                driver,
                dt,
                (time, &clip, from, to_pos, to_yaw),
            ),
        }
        &self.excitation
    }

    fn start_fall(&mut self, sim: &mut Sim, driver: &mut AnimationDriver) {
        driver.release_pins(sim);
        self.state = LocomotionState::Fallen {
            time: 0.0,
            still: 0.0,
        };
        self.falls += 1;
        self.knees = Flexao::default();
        self.events.push("caiu".into());
        self.last_root = None;
        for f in &mut self.feet {
            f.swing = None;
        }
        self.vel = Vec3::ZERO;
        self.push_vel = Vec3::ZERO;
        self.yaw_rate = 0.0;
    }

    fn relaxed(&mut self, inst: &BodyInstance, tone: f32) {
        let n = inst.muscles.len();
        self.excitation.clear();
        self.excitation.resize(2 * n, tone);
    }

    fn step_active(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        driver: &mut AnimationDriver,
        dt: f32,
    ) {
        let prm = self.params.clone();
        let up = Vec3::Y;
        // 1. perturbação: o corpo físico longe do alvo do passo anterior
        let root_phys = kin.bones[inst.root].frame;
        if self.last_root.is_none() {
            self.last_dev = Vec3::ZERO;
            self.settle = self.settle.max(0.3);
        }
        self.settle = (self.settle - dt).max(0.0);
        if self.grounded
            && let Some(last) = self.last_root
        {
            // diferença de velocidade do tronco para o movimento rígido da cápsula (translação +
            // guinada em volta do eixo dela), lida das partículas das estações dos ossos do
            // tronco agora (pega empurrões dados entre os passos); o centro de massa do corpo
            // inteiro oscila com as pernas e a carne, e o pescoço de um quadrúpede varre de lado
            // na curva
            let omega = up * self.yaw_rate;
            let v_cap = self.vel + self.push_vel;
            let mut dev = Vec3::ZERO;
            let mut v_n = 0usize;
            for (b, bone) in inst.bones.iter().enumerate() {
                if self.bone_role.get(b) == Some(&-2) {
                    for &i in &bone.particles[..bone.frame_count()] {
                        let k = i as usize;
                        let esperado = v_cap + omega.cross(sim.particles.pos[k] - self.pos);
                        dev += sim.particles.vel[k] - esperado;
                        v_n += 1;
                    }
                }
            }
            let e_pos = horizontal(root_phys.centroid - last.centroid, up);
            let e_vel = horizontal(dev / v_n.max(1) as f32, up);
            let tilt = (root_phys.rotation * up).angle_between(last.rotation * up);
            self.diag[1] = e_pos.length();
            let limite = prm.fall_speed + prm.fall_speed_gain * horizontal(self.vel, up).length();
            let motivo = if e_vel.length() > limite {
                Some(format!("velocidade {:.2} m/s", e_vel.length()))
            } else if e_pos.length() > prm.fall_offset {
                Some(format!("desvio {:.2} m", e_pos.length()))
            } else if tilt > prm.fall_tilt {
                Some(format!("inclinação {:.0}°", tilt.to_degrees()))
            } else {
                None
            };
            self.diag[0] = (e_vel - self.last_dev).length();
            let assentando = self.settle > 0.0;
            if let Some(m) = motivo.filter(|_| !assentando) {
                self.start_fall(sim, driver);
                if let Some(e) = self.events.last_mut() {
                    *e = format!("caiu:{m}");
                }
                self.relaxed(inst, 0.06);
                return;
            }
            // empurrão = salto da diferença de velocidade num passo (o atraso normal do corpo
            // muda devagar e não conta); desvio de posição grande e persistente (algo apertando
            // o corpo) entra na cápsula além da zona morta
            let dzv = prm.push_deadzone[0] + 0.15 * horizontal(self.vel, up).length();
            let dzp = prm.push_deadzone[1];
            if !assentando && (e_vel - self.last_dev).length() > dzv && e_vel.length() > dzv {
                self.push_vel += e_vel * prm.push_follow;
                self.push_vel = crate::geom::clamp_length(self.push_vel, prm.walk_speed * 1.5);
                self.pushes += 1;
            }
            self.last_dev = e_vel;
            let lp = e_pos.length();
            if lp > dzp {
                self.pos += e_pos * ((1.0 - dzp / lp) * 0.3);
            }
        }
        // 2. comando: velocidade e giro com aceleração limitada
        let v_cmd = self.target_speed();
        let fwd = self.heading_world(inst);
        let rate = lerp(
            prm.turn_in_place,
            prm.turn_rate,
            (self.vel.length() / prm.walk_speed.max(1e-3)).min(1.0),
        );
        let w_des = -self.turn.clamp(-1.0, 1.0) * rate;
        let dw = (w_des - self.yaw_rate).clamp(-prm.turn_accel * dt, prm.turn_accel * dt);
        self.yaw_rate += dw;
        self.yaw = wrap_angle(self.yaw + self.yaw_rate * dt);
        // a velocidade acompanha a guinada (curva de personagem, sem derrapar)
        self.vel = Quat::from_rotation_y(self.yaw_rate * dt) * self.vel;
        if self.grounded {
            let v_des = fwd * v_cmd;
            let dv = v_des - self.vel;
            let a = if v_des.length() + 1e-4 >= self.vel.length() && v_des.dot(self.vel) >= 0.0 {
                prm.accel
            } else {
                prm.decel
            };
            self.vel += crate::geom::clamp_length(dv, a * dt);
        }
        self.knees.avancar(dt);
        let mut preparing = self.knees.fase == Fase::Preparo;
        if self.jump && self.grounded && !preparing {
            self.knees.entrar(Fase::Preparo);
            preparing = true;
        }
        self.jump = false;
        // quem saiu da beirada com os joelhos dobrados ainda salta
        if preparing && self.knees.t >= PREPARO_S - 1e-4 {
            self.vy = prm.jump_speed;
            self.grounded = false;
            self.knees.entrar(Fase::Saida);
            self.events.push("pulou".into());
        }
        // 3. deslocamento: obstáculos, degraus e chão
        self.blocked = false;
        let old = self.pos;
        let mut new = self.pos + (self.vel + self.push_vel) * dt;
        self.push_vel *= (-dt / 0.4).exp();
        if self.push_vel.length() < 0.02 {
            self.push_vel = Vec3::ZERO;
        }
        if !self.grounded {
            self.vy += sim.config.gravity.y.min(0.0) * dt;
            new.y += self.vy * dt;
        }
        for _ in 0..2 {
            // a esfera de baixo da cápsula fica acima do degrau que ela sobe
            let push = capsule_push(
                sim,
                new,
                prm.radius,
                new.y + prm.step_height + prm.radius,
                (new.y + prm.height * 0.9).max(new.y + prm.step_height + prm.radius),
                inst.id,
            );
            if push.length_squared() < 1e-8 {
                break;
            }
            new += push;
            let n = push.normalize();
            let vn = self.vel.dot(n);
            if vn < 0.0 {
                self.vel -= n * vn;
            }
            let pn = self.push_vel.dot(n);
            if pn < 0.0 {
                self.push_vel -= n * pn;
            }
            if vn < -0.3 {
                // a cápsula parou de repente: o corpo ainda vem (não é impacto de fora)
                self.settle = self.settle.max(0.25);
            }
            self.blocked = true;
        }
        let g = self.ground_at(inst, sim, new.x, new.z, old.y.max(new.y));
        if self.grounded {
            match g {
                Some(g) if g > old.y + prm.step_height => {
                    // parede: fica onde estava (desliza só pelo empurrão)
                    new = Vec3::new(old.x, old.y, old.z);
                    if self.vel.length() > 0.3 {
                        self.settle = self.settle.max(0.25);
                    }
                    self.vel = Vec3::ZERO;
                    self.push_vel = Vec3::ZERO;
                    self.blocked = true;
                }
                Some(g) if g < old.y - prm.step_height.max(0.25 * self.leg_length) => {
                    // borda: cai
                    self.grounded = false;
                    self.vy = 0.0;
                }
                Some(g) => {
                    let k = (14.0 * dt).min(1.0);
                    new.y = old.y + (g - old.y) * k;
                }
                None => {
                    self.grounded = false;
                    self.vy = 0.0;
                }
            }
        } else if let Some(g) = g
            && new.y <= g
            && self.vy <= 0.0
        {
            new.y = g;
            if self.knees.fase != Fase::Preparo {
                self.knees.pousar(-self.vy);
            }
            self.vy = 0.0;
            self.grounded = true;
            self.last_root = None;
            self.pos = new;
            self.plant_feet_here(inst, sim, kin);
        }
        self.distance += horizontal(new - old, up).length();
        self.diag[2] = horizontal(self.vel + self.push_vel, up).length();
        self.pos = new;
        // 4. fase da marcha e mistura dos clipes pela velocidade (com o empurrão: o corpo
        // empurrado dá passos)
        let v_tot = self.vel + self.push_vel;
        let v_h = horizontal(v_tot, up);
        let speed = v_h.length();
        let v_fwd = v_h.dot(fwd);
        let walk = prm.walk_speed.max(1e-3);
        let w_run = smoothstep((speed - walk) / (prm.run_speed - walk).max(1e-3));
        let w_move = smoothstep(speed / (0.3 * walk));
        let w_turn = (1.0 - w_move) * smoothstep(self.yaw_rate.abs() / 0.6);
        let moving = self.grounded && (w_move > 0.05 || w_turn > 0.05);
        let cad_walk = prm.walk_cadence * (0.55 + 0.45 * (speed / walk).min(1.3));
        let cad_run = prm.run_cadence * (0.85 + 0.15 * (speed / prm.run_speed.max(1e-3)));
        let cad_move = lerp(cad_walk, cad_run, w_run);
        let cadence = if w_move >= w_turn {
            cad_move
        } else {
            lerp(
                cad_move,
                prm.turn_cadence,
                w_turn / (w_move + w_turn).max(1e-3),
            )
        };
        let dir = if v_fwd < -0.05 { -1.0 } else { 1.0 };
        if moving {
            self.phase = (self.phase + dir * cadence * dt).rem_euclid(1.0);
        }
        self.idle_time += dt;
        let duty_move = lerp(prm.duty[0], prm.duty[1], w_run);
        let duty = if w_move >= w_turn {
            duty_move
        } else {
            lerp(duty_move, prm.duty[2], w_turn / (w_move + w_turn).max(1e-3))
        };
        let walk_pose = self.clips.walk.sample(self.phase);
        let run_pose = self.clips.run.sample(self.phase);
        let turn_pose = self.clips.turn.sample(self.phase);
        let idle_pose = self.clips.idle.sample(self.idle_time);
        let mv = walk_pose.blend(&run_pose, w_run);
        let mut pose = idle_pose.blend(&turn_pose, w_turn).blend(&mv, w_move);
        // 5. pés: apoio plantado, balanço até o ponto de toque previsto
        let lift = lerp(prm.lift[0], prm.lift[1], w_run)
            * self.leg_length
            * w_move.max(w_turn * 0.7).max(0.45);
        let swing_time = ((1.0 - duty) / cadence.max(0.2)).clamp(0.12, 0.8);
        let stance_time = duty / cadence.max(0.2);
        let reach_max = 0.75 * self.leg_length;
        let nfeet = self.feet.len();
        let mut swinging = self.feet.iter().filter(|f| f.swing.is_some()).count();
        for k in 0..nfeet {
            let off = lerp_phase(self.feet[k].offsets[0], self.feet[k].offsets[1], w_run);
            let lp = (self.phase + off).rem_euclid(1.0);
            let in_window = lp >= duty;
            let was_in_window = self.feet[k].phase_prev >= duty;
            self.feet[k].phase_prev = lp;
            if self.feet[k].swing.is_some() || !self.grounded {
                continue;
            }
            let neutral = self.neutral_world(inst, &self.feet[k], self.pos, self.yaw);
            let off_d = horizontal(self.feet[k].planted - neutral, up).length();
            let twist = wrap_angle(self.feet[k].planted_yaw - self.yaw).abs();
            let max_swing = match (self.biped, w_run >= 0.5) {
                (true, false) => 1,
                (true, true) => 2,
                (false, false) => (nfeet / 2).max(1),
                (false, true) => nfeet,
            };
            let start = if moving {
                (in_window && !was_in_window) || off_d > reach_max || twist > 0.8
            } else {
                false
            };
            if start && swinging < max_swing {
                let f = &mut self.feet[k];
                f.swing = Some(Swing {
                    t: 0.0,
                    duration: swing_time,
                    from: f.target,
                    from_yaw: f.planted_yaw,
                    to: f.planted,
                    to_yaw: f.planted_yaw,
                });
                swinging += 1;
            }
        }
        // parado: passos de ajuste (um pé por vez) quando um pé ficou fora do lugar
        if !moving && self.grounded && swinging == 0 {
            let mut worst = (1.0f32, None);
            for k in 0..nfeet {
                let neutral = self.neutral_world(inst, &self.feet[k], self.pos, self.yaw);
                let d = horizontal(self.feet[k].planted - neutral, up).length();
                let tw = wrap_angle(self.feet[k].planted_yaw - self.yaw).abs();
                let score = d / (0.08 * self.leg_length.max(0.1)) + tw / 0.3;
                if score > worst.0 {
                    worst = (score, Some(k));
                }
            }
            if let Some(k) = worst.1 {
                let f = &mut self.feet[k];
                f.swing = Some(Swing {
                    t: 0.0,
                    duration: (0.32 * (self.leg_length / 0.9).sqrt()).max(0.15),
                    from: f.planted,
                    from_yaw: f.planted_yaw,
                    to: f.planted,
                    to_yaw: f.planted_yaw,
                });
            }
        }
        for k in 0..nfeet {
            let Some(mut sw) = self.feet[k].swing.clone() else {
                let f = &mut self.feet[k];
                f.target = f.planted;
                f.target_yaw = f.planted_yaw;
                continue;
            };
            sw.t += dt;
            let s = (sw.t / sw.duration.max(1e-3)).clamp(0.0, 1.0);
            if s < 0.75 || sw.t <= dt {
                let t_left = (sw.duration - sw.t).max(0.0);
                let root_land = self.pos + v_tot * t_left;
                let yaw_land = wrap_angle(self.yaw + self.yaw_rate * t_left);
                // toque um pouco à frente do neutro (o pé rola na saída do apoio e alcança
                // mais para trás do que para a frente)
                let ahead = if !moving {
                    Vec3::ZERO
                } else if self.feet[k].toe > 0.0 {
                    v_tot * (0.36 * stance_time)
                } else {
                    v_tot * (0.5 * stance_time)
                };
                let to = self.neutral_world(inst, &self.feet[k], root_land, yaw_land) + ahead;
                let gy = self
                    .ground_at(inst, sim, to.x, to.z, self.pos.y)
                    .unwrap_or(self.pos.y);
                sw.to = Vec3::new(to.x, gy + self.feet[k].end_height, to.z);
                sw.to_yaw = yaw_land;
            }
            let h = smoothstep(s);
            let xz = sw.from + (sw.to - sw.from) * h;
            let base_y = sw.from.y + (sw.to.y - sw.from.y) * smoothstep((s * 1.6).min(1.0));
            let y = base_y + lift * (PI * s).sin().max(0.0);
            let f = &mut self.feet[k];
            f.target = Vec3::new(xz.x, y, xz.z);
            f.target_yaw = sw.from_yaw + wrap_angle(sw.to_yaw - sw.from_yaw) * h;
            if s >= 1.0 {
                f.planted = sw.to;
                f.planted_yaw = sw.to_yaw;
                f.target = f.planted;
                f.swing = None;
                self.events.push(format!("pisou:{k}"));
            } else {
                f.swing = Some(sw);
            }
        }
        if !self.grounded {
            // no ar: pés pendurados embaixo do corpo
            for k in 0..nfeet {
                let n = self.neutral_world(inst, &self.feet[k], self.pos, self.yaw);
                let f = &mut self.feet[k];
                f.target = Vec3::new(n.x, self.pos.y + f.end_height + 0.02, n.z);
                f.target_yaw = self.yaw;
                f.swing = None;
            }
        }
        // 6. raiz: altura sobre o chão + agachamento/sobe-desce do clipe; desce o quadril
        // quando um pé apoiado fica mais baixo (desnível)
        let body_rot = self.body_rotation(inst, self.yaw);
        let root_name = inst.bones[inst.root].name.clone();
        let q_root = pose.get(&root_name);
        let mut centroid = self.pos + up * self.root_height + body_rot * pose.root_translation;
        let root_c = inst.bones[inst.root].rest_centroid;
        // (pé que rola: só a diferença de altura, o alcance à frente e atrás vem do pé rolando;
        // pé que não rola: o alcance inteiro)
        let mut need = 0.0f32;
        for f in &self.feet {
            if f.swing.is_some() || !self.grounded {
                continue;
            }
            let hip = centroid + body_rot * (f.geom.hip_anchor - root_c);
            let reach = 0.96 * (f.geom.lengths[0] + f.geom.lengths[1]);
            let dh = if f.toe > 0.0 {
                0.0
            } else {
                horizontal(f.planted - hip, up).length().min(0.95 * reach)
            };
            let dy_max = (reach * reach - dh * dh).sqrt();
            need = need.max((hip.y - f.planted.y) - dy_max);
        }
        let rate = if need > self.hip_drop { 12.0 } else { 4.0 };
        self.hip_drop += (need.max(0.0) - self.hip_drop) * (rate * dt).min(1.0);
        centroid -= up * self.hip_drop;
        centroid -= up * (self.knees.fundo(PREPARO_S) * JUMP_CROUCH * self.leg_length);
        self.diag[3] = self.hip_drop;
        // 7. cinemática direta da pose e IK das pernas
        let root_rot = (body_rot * q_root).normalize();
        let joint_rot: Vec<Quat> = inst
            .joints
            .iter()
            .map(|j| match j.kind {
                JointKind::Fixed => Quat::IDENTITY,
                _ => pose.get(&inst.bones[j.child].name),
            })
            .collect();
        let frames = forward_kinematics(inst, kin, centroid, root_rot, &joint_rot);
        self.apply_leg_ik(inst, &frames, &mut pose);
        // 8. pinos (força por osso) e alvos
        self.strength.clear();
        self.strength.resize(inst.bones.len(), prm.pin_limb);
        for (b, s) in self.strength.iter_mut().enumerate() {
            let role = self.bone_role[b];
            *s = if role == -2 {
                prm.pin_body
            } else if role >= 0 {
                let f = &self.feet[role as usize];
                if f.swing.is_none() && self.grounded {
                    prm.pin_stance
                } else {
                    prm.pin_limb
                }
            } else {
                prm.pin_limb
            };
        }
        let root_frame = BoneFrame {
            centroid,
            rotation: body_rot,
        };
        let strength = std::mem::take(&mut self.strength);
        let targets = driver.drive_pose(inst, sim, kin, dt, &pose, root_frame, &strength);
        self.strength = strength;
        self.last_root = Some(BoneFrame {
            centroid,
            rotation: root_rot,
        });
        // 9. músculos seguem a pose
        let floor = prm.muscle_floor;
        self.follow_muscles(inst, sim, kin, &targets, floor, 0.5 * floor);
    }

    /// IK das pernas sobre a pose (a partir dos referenciais dos ossos pais em `frames`). Pé
    /// apoiado fora do alcance da perna rola: na ponta quando o quadril já passou do pé (o
    /// calcanhar sobe, a ponta fica plantada), no calcanhar quando o pé está à frente (a ponta
    /// sobe). O efetuador efetivo fica em [`Foot::target`] e a rolagem em [`Foot::roll`].
    fn apply_leg_ik(&mut self, inst: &BodyInstance, frames: &[BoneFrame], pose: &mut Pose) {
        let f0 = horizontal(inst.spawn.rotation * self.forward, Vec3::Y);
        let forward = self.forward;
        for k in 0..self.feet.len() {
            let f = &self.feet[k];
            let lc = &inst.legs[f.geom.leg];
            let parent = inst.joints[lc.joints[0]].parent;
            let pf = frames[parent];
            let pb = &inst.bones[parent];
            let mut target = f.target;
            let mut roll = 0.0f32;
            if f.swing.is_none() && f.toe > 0.0 {
                let hip = pf.to_world(pb, f.geom.hip_anchor);
                let reach = 0.985 * (f.geom.lengths[0] + f.geom.lengths[1]);
                if (target - hip).length() > reach {
                    let fwd_f = horizontal(
                        Quat::from_rotation_y(f.target_yaw) * inst.spawn.rotation * forward,
                        Vec3::Y,
                    )
                    .normalize_or(Vec3::Z);
                    let axis = Vec3::Y.cross(fwd_f).normalize_or(Vec3::X);
                    let atras = (hip - target).dot(fwd_f) > 0.0;
                    let (pivot, a_max, sinal) = if atras {
                        (target + fwd_f * f.toe - Vec3::Y * f.end_height, 1.1, 1.0)
                    } else {
                        (target - fwd_f * f.heel - Vec3::Y * f.end_height, 0.45, -1.0)
                    };
                    let a0 = target - pivot;
                    let at = |a: f32| pivot + Quat::from_axis_angle(axis, sinal * a) * a0;
                    let (mut lo, mut hi) = (0.0f32, a_max);
                    if (hip - at(hi)).length() <= reach {
                        for _ in 0..12 {
                            let mid = 0.5 * (lo + hi);
                            if (hip - at(mid)).length() <= reach {
                                hi = mid;
                            } else {
                                lo = mid;
                            }
                        }
                    }
                    roll = sinal * hi;
                    target = at(hi);
                }
            }
            let want = pb.rest_centroid + pf.rotation.inverse() * (target - pf.centroid);
            let twist = if f.ball_hip {
                let fp = horizontal(pf.rotation * forward, Vec3::Y);
                let parent_yaw = wrap_angle(yaw_of(fp) - yaw_of(f0));
                wrap_angle(f.target_yaw - parent_yaw).clamp(-0.6, 0.6)
            } else {
                0.0
            };
            let mut q = leg_ik(&f.geom, want, twist, f.ball_hip);
            if roll != 0.0 {
                // ponta para baixo = sinal pelo plano da perna (como a estratégia de tornozelo
                // da marcha dos músculos)
                let toe_down = if f.geom.plane_axis.cross(Vec3::Y).dot(forward) >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
                q[2] =
                    (q[2] * Quat::from_axis_angle(f.geom.plane_axis, toe_down * roll)).normalize();
            }
            for (slot, name) in f.bones.iter().enumerate() {
                pose.rotations.insert(name.clone(), q[slot]);
            }
            let f = &mut self.feet[k];
            f.target = target;
            f.roll = roll;
        }
    }

    /// Excitações (`2n`): postura = ativação de ponto de equilíbrio da pose-alvo; força =
    /// postura com o mínimo `stance` nos músculos das pernas apoiadas e `other` nos demais.
    fn follow_muscles(
        &mut self,
        inst: &BodyInstance,
        sim: &Sim,
        kin: &BodyKinematics,
        targets: &PoseTargets,
        stance: f32,
        other: f32,
    ) {
        let nm = inst.muscles.len();
        let mut posture = vec![0.0; nm];
        equilibrium_activations(inst, sim, kin, &targets.rotation, 0.0, &mut posture);
        clamp_activations(&mut posture);
        let stance_joints: Vec<usize> = self
            .feet
            .iter()
            .filter(|f| f.swing.is_none())
            .flat_map(|f| inst.legs[f.geom.leg].joints.iter().copied())
            .collect();
        self.excitation.clear();
        self.excitation.resize(2 * nm, 0.0);
        for (m, mi) in inst.muscles.iter().enumerate() {
            let floor = if mi
                .crossings
                .iter()
                .any(|c| stance_joints.contains(&c.joint))
            {
                stance
            } else {
                other
            };
            self.excitation[m] = posture[m].max(floor).clamp(0.0, 1.0);
            self.excitation[nm + m] = posture[m];
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step_fallen(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        driver: &mut AnimationDriver,
        dt: f32,
        time: f32,
        still: f32,
    ) {
        driver.advance(dt);
        driver.release_pins(sim);
        let time = time + dt;
        let v = inst.com_velocity(sim).length();
        let still = if v < 0.3 { still + dt } else { 0.0 };
        self.relaxed(inst, 0.06);
        if (time > self.params.fallen_min && still > 0.4) || time > 5.0 {
            self.start_getup(inst, sim, kin);
        } else {
            self.state = LocomotionState::Fallen { time, still };
        }
    }

    /// Começa a levantar: clipe `levantar` da pose caída (rotações atuais das articulações)
    /// até agachado e até `parado`; a raiz vai do referencial caído ao ponto de chão embaixo do
    /// centro de massa.
    fn start_getup(&mut self, inst: &BodyInstance, sim: &Sim, kin: &BodyKinematics) {
        let root = kin.bones[inst.root].frame;
        let f = horizontal(root.rotation * self.forward, Vec3::Y);
        let u = horizontal(root.rotation * Vec3::Y, Vec3::Y);
        let to_yaw = if f.length() > 0.35 {
            self.yaw_from_dir(inst, f)
        } else if u.length() > 0.2 {
            self.yaw_from_dir(inst, u)
        } else {
            self.yaw
        };
        let c = kin.com;
        let g = self
            .ground_at(inst, sim, c.x, c.z, c.y)
            .unwrap_or(root.centroid.y - self.root_height);
        let to_pos = Vec3::new(c.x, g, c.z);
        let clip = self.getup_clip(inst, kin);
        self.state = LocomotionState::GettingUp {
            time: 0.0,
            clip,
            from: root,
            to_pos,
            to_yaw,
        };
    }

    /// Clipe `levantar` gerado por código: pose caída (t = 0) → agachado (45%) → `parado`.
    pub fn getup_clip(&self, inst: &BodyInstance, kin: &BodyKinematics) -> AnimationClip {
        let tt = self.params.getup_time.max(0.3);
        let mut c = AnimationClip::new("levantar", tt, false);
        c.interpolation = Interpolation::Smooth;
        c.reference_height = inst.height.max(0.1);
        let crouch = crouch_pose(inst, &self.feet, self.forward, self.leg_length);
        let idle = self.clips.idle.sample(0.0);
        for (j, jt) in inst.joints.iter().enumerate() {
            if matches!(jt.kind, JointKind::Fixed) {
                continue;
            }
            let name = &inst.bones[jt.child].name;
            c.add_rotation(name, 0.0, kin.joint_rel[j]);
            c.add_rotation(name, 0.45 * tt, crouch.get(name));
            c.add_rotation(name, tt, idle.get(name));
        }
        c.add_event(tt, "levantou", "");
        c
    }

    fn step_getting_up(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        kin: &BodyKinematics,
        driver: &mut AnimationDriver,
        dt: f32,
        st: (f32, &AnimationClip, BoneFrame, Vec3, f32),
    ) {
        let (time, clip, from, to_pos, to_yaw) = st;
        let prm = self.params.clone();
        let time = time + dt;
        let tt = prm.getup_time.max(0.3);
        let u = (time / tt).min(1.0);
        let mut pose = clip.sample(time);
        let body_rot = self.body_rotation(inst, to_yaw);
        let rot = from
            .rotation
            .slerp(body_rot, smoothstep((u / 0.6).min(1.0)))
            .normalize();
        let drop = 0.45 * self.leg_length;
        let c_crouch = to_pos + Vec3::Y * (self.root_height - drop);
        let c_stand = to_pos + Vec3::Y * self.root_height;
        let centroid = if u < 0.45 {
            from.centroid + (c_crouch - from.centroid) * smoothstep(u / 0.45)
        } else {
            c_crouch + (c_stand - c_crouch) * smoothstep((u - 0.45) / 0.55)
        };
        // segunda metade: pés plantados embaixo do corpo (IK), a raiz sobe sobre eles
        if u >= 0.45 {
            self.pos = to_pos;
            self.yaw = to_yaw;
            for k in 0..self.feet.len() {
                let n = self.neutral_world(inst, &self.feet[k], to_pos, to_yaw);
                let gy = self
                    .ground_at(inst, sim, n.x, n.z, to_pos.y)
                    .unwrap_or(to_pos.y);
                let f = &mut self.feet[k];
                f.planted = Vec3::new(n.x, gy + f.end_height, n.z);
                f.planted_yaw = to_yaw;
                f.target = f.planted;
                f.target_yaw = to_yaw;
                f.swing = None;
            }
            let joint_rot: Vec<Quat> = inst
                .joints
                .iter()
                .map(|j| match j.kind {
                    JointKind::Fixed => Quat::IDENTITY,
                    _ => pose.get(&inst.bones[j.child].name),
                })
                .collect();
            let frames = forward_kinematics(inst, kin, centroid, rot, &joint_rot);
            let w = smoothstep((u - 0.45) / 0.25);
            let mut ik = pose.clone();
            self.apply_leg_ik(inst, &frames, &mut ik);
            pose = pose.blend(&ik, w);
        }
        let k = smoothstep((u / 0.35).min(1.0));
        self.strength.clear();
        self.strength.resize(inst.bones.len(), 0.0);
        for (b, s) in self.strength.iter_mut().enumerate() {
            let role = self.bone_role[b];
            *s = k * if role == -2 {
                prm.pin_body
            } else if role >= 0 {
                prm.pin_stance
            } else {
                prm.pin_limb
            };
        }
        let strength = std::mem::take(&mut self.strength);
        // o clipe toca aqui (a raiz é a do levantar): o driver só compõe gestos e põe os pinos
        let targets = driver.drive_pose(
            inst,
            sim,
            kin,
            dt,
            &pose,
            BoneFrame {
                centroid,
                rotation: rot,
            },
            &strength,
        );
        self.strength = strength;
        let floor = prm.muscle_floor;
        self.follow_muscles(inst, sim, kin, &targets, floor, 0.5 * floor);
        if u >= 1.0 {
            self.state = LocomotionState::Active;
            self.pos = to_pos;
            self.yaw = to_yaw;
            self.vel = Vec3::ZERO;
            self.push_vel = Vec3::ZERO;
            self.vy = 0.0;
            self.yaw_rate = 0.0;
            self.grounded = true;
            self.hip_drop = 0.0;
            self.phase = 0.0;
            self.last_root = None;
            self.events.push("levantou".into());
        } else {
            self.state = LocomotionState::GettingUp {
                time,
                clip: clip.clone(),
                from,
                to_pos,
                to_yaw,
            };
        }
    }
}

/// Pose agachada (meio do `levantar`): pernas dobradas com o pé embaixo do quadril, tronco
/// inclinado à frente, braços à frente.
fn crouch_pose(inst: &BodyInstance, feet: &[Foot], forward: Vec3, leg_length: f32) -> Pose {
    let mut p = Pose::default();
    let drop = 0.45 * leg_length;
    for f in feet {
        let want = f.geom.end_rest + Vec3::Y * drop + forward * (0.08 * leg_length);
        let q = leg_ik(&f.geom, want, 0.0, false);
        for (slot, name) in f.bones.iter().enumerate() {
            p.rotations.insert(name.clone(), q[slot]);
        }
    }
    for b in &inst.bones {
        let q = match canonical_bone_name(&b.name) {
            Some("spine_01") => Some(Quat::from_rotation_x(0.3)),
            Some("spine_02") => Some(Quat::from_rotation_x(0.25)),
            Some("neck_01") => Some(Quat::from_rotation_x(-0.35)),
            Some("upperarm_l" | "upperarm_r") => Some(Quat::from_rotation_x(-0.6)),
            Some("lowerarm_l" | "lowerarm_r") => Some(Quat::from_rotation_x(-0.5)),
            _ => None,
        };
        if let Some(q) = q
            && !p.rotations.contains_key(&b.name)
        {
            p.rotations.insert(b.name.clone(), q);
        }
    }
    p
}

/// Regime de um clipe de ciclo.
struct Regime {
    /// Passada por ciclo, m (o pé apoiado percorre `duty × stride` em relação ao corpo).
    stride: f32,
    duty: f32,
    lift: f32,
    crouch: f32,
    bob: f32,
    /// Fase do ponto mais baixo da pelve (o sobe-desce tem dois ciclos por volta).
    bob_low: f32,
    arm: f32,
    elbow: [f32; 2],
    lean: f32,
    pelvis_yaw: f32,
    spine_twist: f32,
    /// Índice da defasagem dos pés (0 caminhada, 1 corrida).
    offsets: usize,
    nod: f32,
}

/// Ossos canônicos do corpo (nome canônico → nome no corpo).
fn canonical_map(inst: &BodyInstance) -> BTreeMap<&'static str, String> {
    let mut m = BTreeMap::new();
    for b in &inst.bones {
        if let Some(c) = canonical_bone_name(&b.name) {
            m.entry(c).or_insert_with(|| b.name.clone());
        }
    }
    m
}

fn cycle_clip(
    name: &str,
    inst: &BodyInstance,
    feet: &[Foot],
    forward: Vec3,
    biped: bool,
    rg: &Regime,
) -> AnimationClip {
    let mut c = AnimationClip::new(name, 1.0, true);
    c.interpolation = Interpolation::Linear;
    c.reference_height = inst.height.max(0.1);
    let canon = canonical_map(inst);
    let root_name = inst.bones[inst.root].name.clone();
    let head_joint_child = inst
        .head_bone
        .filter(|&h| h != inst.root)
        .map(|h| inst.bones[h].name.clone());
    let n = 16;
    for s in 0..=n {
        let t = s as f32 / n as f32;
        let ph = TAU * t;
        let root_y = -rg.crouch - rg.bob * (2.0 * TAU * (t - rg.bob_low)).cos();
        c.add_translation(&root_name, t, Vec3::Y * root_y);
        for f in feet {
            let lp = (t + f.offsets[rg.offsets]).rem_euclid(1.0);
            let (x, y) = nominal_foot(lp, rg.duty, rg.stride * rg.duty, rg.lift);
            let want = f.geom.end_rest + forward * x + Vec3::Y * (y - root_y);
            let q = leg_ik(&f.geom, want, 0.0, false);
            for (slot, b) in f.bones.iter().enumerate() {
                c.add_rotation(b, t, q[slot]);
            }
        }
        if biped {
            // pé esquerdo à frente em t = 0: quadril esquerdo à frente, braço esquerdo atrás
            let cph = ph.cos();
            c.add_rotation(&root_name, t, Quat::from_rotation_y(-rg.pelvis_yaw * cph));
            let twist = Quat::from_rotation_y(rg.spine_twist * cph);
            if let Some(b) = canon.get("spine_01") {
                c.add_rotation(b, t, twist * Quat::from_rotation_x(0.5 * rg.lean));
            }
            if let Some(b) = canon.get("spine_02") {
                c.add_rotation(b, t, twist * Quat::from_rotation_x(0.5 * rg.lean));
            }
            if let Some(b) = canon.get("neck_01") {
                let back = rg.pelvis_yaw - 2.0 * rg.spine_twist;
                c.add_rotation(
                    b,
                    t,
                    Quat::from_rotation_y(back * cph) * Quat::from_rotation_x(-0.7 * rg.lean),
                );
            }
            if let Some(b) = canon.get("upperarm_l") {
                c.add_rotation(b, t, Quat::from_rotation_x(rg.arm * cph));
            }
            if let Some(b) = canon.get("upperarm_r") {
                c.add_rotation(b, t, Quat::from_rotation_x(-rg.arm * cph));
            }
            if let Some(b) = canon.get("lowerarm_l") {
                let flex = rg.elbow[0] + rg.elbow[1] * (-cph).max(0.0);
                c.add_rotation(b, t, Quat::from_rotation_x(-flex));
            }
            if let Some(b) = canon.get("lowerarm_r") {
                let flex = rg.elbow[0] + rg.elbow[1] * cph.max(0.0);
                c.add_rotation(b, t, Quat::from_rotation_x(-flex));
            }
        } else {
            // quadrúpede: o tronco arfa de leve e a cabeça acompanha o passo
            c.add_rotation(
                &root_name,
                t,
                Quat::from_rotation_x(0.5 * rg.nod * (2.0 * ph).sin()),
            );
            if let Some(h) = &head_joint_child {
                c.add_rotation(
                    h,
                    t,
                    Quat::from_rotation_x(-rg.nod * (2.0 * ph + 0.6).sin()),
                );
            }
        }
    }
    c
}

/// Gera os clipes `andar`, `correr`, `parado` e `virar` do corpo.
fn build_clips(
    inst: &BodyInstance,
    feet: &[Foot],
    p: &LocomotionParams,
    forward: Vec3,
    biped: bool,
    leg: f32,
) -> LocomotionClips {
    let walk_stride = p.walk_speed / p.walk_cadence.max(1e-3);
    let run_stride = p.run_speed / p.run_cadence.max(1e-3);
    let walk = Regime {
        stride: walk_stride,
        duty: p.duty[0],
        lift: p.lift[0] * leg,
        crouch: if biped { 0.025 } else { 0.06 } * leg,
        bob: 0.012 * leg,
        bob_low: (p.duty[0] - 0.5) * 0.5,
        arm: 0.32,
        elbow: [0.25, 0.25],
        lean: 0.04,
        pelvis_yaw: 0.07,
        spine_twist: 0.05,
        offsets: 0,
        nod: 0.04,
    };
    let run = Regime {
        stride: run_stride,
        duty: p.duty[1],
        lift: p.lift[1] * leg,
        crouch: if biped { 0.07 } else { 0.1 } * leg,
        bob: 0.03 * leg,
        bob_low: 0.5 * p.duty[1],
        arm: 0.55,
        elbow: [1.25, 0.2],
        lean: 0.14,
        pelvis_yaw: 0.1,
        spine_twist: 0.09,
        offsets: 1,
        nod: 0.07,
    };
    let turn = Regime {
        stride: 0.0,
        duty: p.duty[2],
        lift: 0.07 * leg,
        crouch: 0.03 * leg,
        bob: 0.005 * leg,
        bob_low: 0.0,
        arm: 0.06,
        elbow: [0.2, 0.05],
        lean: 0.02,
        pelvis_yaw: 0.0,
        spine_twist: 0.0,
        offsets: 0,
        nod: 0.02,
    };
    let mut walk_clip = cycle_clip("andar", inst, feet, forward, biped, &walk);
    walk_clip.add_event(0.0, "passo", "esquerdo");
    walk_clip.add_event(0.5, "passo", "direito");
    let run_clip = cycle_clip("correr", inst, feet, forward, biped, &run);
    let turn_clip = cycle_clip("virar", inst, feet, forward, biped, &turn);
    // parado: respiração (4 s), pernas em pé com o joelho quase reto
    let mut idle = AnimationClip::new("parado", 4.0, true);
    idle.interpolation = Interpolation::Smooth;
    idle.reference_height = inst.height.max(0.1);
    let canon = canonical_map(inst);
    let root_name = inst.bones[inst.root].name.clone();
    let crouch = 0.012 * leg;
    for s in 0..=4 {
        let t = s as f32;
        let b = (TAU * t / 4.0).sin();
        idle.add_translation(&root_name, t, Vec3::Y * (-crouch + 0.003 * leg * b));
        for f in feet {
            let want = f.geom.end_rest + Vec3::Y * (crouch - 0.003 * leg * b);
            let q = leg_ik(&f.geom, want, 0.0, false);
            for (slot, n) in f.bones.iter().enumerate() {
                idle.add_rotation(n, t, q[slot]);
            }
        }
        if let Some(n) = canon.get("spine_02") {
            idle.add_rotation(n, t, Quat::from_rotation_x(0.015 * b));
        }
        if let Some(n) = canon.get("upperarm_l") {
            idle.add_rotation(n, t, Quat::from_rotation_z(-0.03 - 0.01 * b));
        }
        if let Some(n) = canon.get("upperarm_r") {
            idle.add_rotation(n, t, Quat::from_rotation_z(0.03 + 0.01 * b));
        }
        for side in ["lowerarm_l", "lowerarm_r"] {
            if let Some(n) = canon.get(side) {
                idle.add_rotation(n, t, Quat::from_rotation_x(-0.15));
            }
        }
    }
    LocomotionClips {
        walk: walk_clip,
        run: run_clip,
        idle,
        turn: turn_clip,
    }
}
