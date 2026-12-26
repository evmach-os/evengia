//! Marcha de linha de base: gerador central de padrões (CPG) com cinemática inversa das pernas,
//! executada pelos músculos por ponto de equilíbrio.
//!
//! **Alpha**: é a locomoção *treinada por músculos* (com a política residual da IA por cima);
//! anda com a criatura em chão firme, mas o bípede quase não sai do lugar
//! (`docs/IA-LOCOMOCAO.md`). Personagens jogáveis e NPCs usam a marcha assistida por animação
//! ([`crate::locomotion`]).
//!
//! - **CPG**: um oscilador de fase por perna, acoplados (Kuramoto) para manter as defasagens do
//!   padrão (passo, trote...), com reinício de fase quando o pé toca o chão no fim do balanço.
//! - **Apoio por pose do corpo**: as pernas apoiadas formam cadeias fechadas pelo chão; alvos de
//!   ângulo independentes por perna brigam entre si (um viés de 0,05 rad no joelho já derruba a
//!   criatura) e o músculo, resolvido como distância ativa com teto de força, impõe a briga com
//!   força máxima. Por isso o apoio não segue uma trajetória de ângulos: a cada passo há um alvo
//!   de pose do corpo (o corpo atual avançado `v·dt` na frente, nivelado e com a guinada da
//!   curva) e cada perna apoiada calcula, por cinemática inversa no plano da perna, os ângulos de
//!   quadril e joelho que mantêm o pé onde ele está no chão. Todas as pernas concordam com o
//!   mesmo movimento do corpo, então empurram juntas.
//! - **Balanço**: o pé (ou o tornozelo, em pernas de três segmentos) segue uma trajetória no
//!   espaço do corpo, da decolagem até o ponto de toque (meia passada à frente da posição neutra),
//!   subindo `step_height` no meio; a cinemática inversa dá quadril e joelho. O tornozelo mantém
//!   o pé paralelo ao corpo.
//! - **Bípedes** (2 pernas de três segmentos): o ponto de toque recebe a realimentação do
//!   SIMBICON — `c_d × (centro de massa − pé de apoio) + c_v × velocidade do centro de massa`,
//!   na frente e para o lado — e o tronco é mantido na vertical pelo quadril de apoio (a pose-alvo
//!   do corpo é nivelada).
//!
//! As poses-alvo viram excitações por ponto de equilíbrio sem pré-tensão (com antagonistas
//! co-contraídos as duas distâncias ativas rígidas brigam e vibram). Corpos sem pernas (vermes)
//! ondulam: uma onda de flexão lateral percorre as articulações.

use crate::control::{
    JointServo, MomentArms, PdGains, PoseTargets, add_tone, clamp_activations,
    equilibrium_activations, gravity_torques, hinge_axis_world, torques_to_activations,
};
use crate::def::JointKind;
use crate::geom::{horizontal, smoothstep, wrap_angle};
use crate::instance::BodyInstance;
use crate::kinematics::BodyKinematics;
use crate::muscle::MuscleDriver;
use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::Sim;
use std::f32::consts::{PI, TAU};

/// Padrão de marcha (defasagens entre as pernas).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GaitPattern {
    /// Escolhe pelo número de pernas (2: alternado; 3: sequência; 4+: passo).
    #[default]
    Auto,
    /// Passo: uma perna por vez (estaticamente estável com 4 patas).
    Walk,
    /// Trote: pares diagonais juntos.
    Trot,
    /// Esquipado: pares do mesmo lado juntos.
    Pace,
    /// Salto: pares da frente e de trás juntos.
    Bound,
    /// Ondulação lateral (corpos sem pernas).
    Undulate,
}

/// Dados de uma perna para a marcha.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GaitLeg {
    /// Índice em `BodyInstance::legs`.
    pub leg: usize,
    /// Defasagem desejada (0 a 1).
    pub offset: f32,
    /// Fase atual (0 a 1): `[0, duty_swing)` balanço, resto apoio.
    pub phase: f32,
    /// Eixo de flexão do quadril (espaço do corpo).
    pub hip_axis: Vec3,
    /// Sinal que leva o pé para a frente.
    pub hip_forward: f32,
    /// Eixo do joelho (espaço do corpo).
    pub knee_axis: Vec3,
    /// Sinal de flexão do joelho (levanta o pé).
    pub knee_flex: f32,
    /// Eixo do tornozelo (espaço do corpo).
    pub ankle_axis: Vec3,
    /// Eixo lateral do plano da perna (espaço do corpo): rotação positiva em torno dele leva
    /// "para baixo" na direção `plane_axis × Y`.
    #[serde(default)]
    pub plane_axis: Vec3,
    /// Âncora do quadril, espaço do corpo.
    #[serde(default)]
    pub hip_anchor: Vec3,
    /// Efetuador em repouso (tornozelo nas pernas de três segmentos, sola nas de dois), espaço
    /// do corpo.
    #[serde(default)]
    pub end_rest: Vec3,
    /// Comprimentos da coxa e da canela no plano da perna, m.
    #[serde(default)]
    pub lengths: [f32; 2],
    /// Direções de repouso da coxa e da canela no plano (cima, frente-do-plano).
    #[serde(default)]
    pub rest_dirs: [Vec2; 2],
    /// Sinal do ângulo do joelho que dobra a perna (pelo limite da dobradiça).
    #[serde(default)]
    pub bend: f32,
    /// Efetuador no início do balanço, espaço do corpo.
    #[serde(default)]
    pub lift_from: Vec3,
    /// A perna estava em balanço no passo anterior.
    #[serde(default)]
    pub was_swing: bool,
    /// Alvos calculados no último passo: quadril, joelho e tornozelo (rad, em torno de
    /// `plane_axis`).
    #[serde(default)]
    pub target: [f32; 3],
}

/// Controlador de marcha.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GaitController {
    /// Servo das articulações (correção em torque, desligada por padrão).
    pub servo: JointServo,
    /// Padrão.
    pub pattern: GaitPattern,
    /// Frequência do ciclo, Hz.
    pub frequency: f32,
    /// Meia abertura angular da passada na velocidade 1, rad (passada = 2·L·sen(amplitude)).
    pub hip_amplitude: f32,
    /// Sem uso desde a marcha por cinemática inversa (a altura do pé no balanço é
    /// `step_height`); mantido no formato.
    pub knee_amplitude: f32,
    /// Agachamento da posição neutra do pé, fração do comprimento da perna (joelho levemente
    /// dobrado: a cinemática inversa fica longe da perna esticada).
    pub stance_knee: f32,
    /// Fração do ciclo em balanço.
    pub duty_swing: f32,
    /// Acoplamento entre osciladores, 1/s.
    pub coupling: f32,
    /// Velocidade relativa (0 a 1,5; escala a passada).
    pub speed: f32,
    /// Curva (−1 a 1; positivo = para a direita, como o eixo x da ação `andar`).
    pub turn: f32,
    /// Velocidade relativa em uso: segue `speed` com no máximo `speed_ramp` por segundo (sair
    /// andando de uma vez, da pose parada, derruba).
    #[serde(default)]
    pub speed_now: f32,
    /// Taxa máxima de mudança da velocidade relativa, 1/s.
    #[serde(default)]
    pub speed_ramp: f32,
    /// Posição neutra do pé à frente do quadril, fração do comprimento da perna.
    #[serde(default)]
    pub hip_bias: f32,
    /// Altura do pé no meio do balanço, fração do comprimento da perna.
    #[serde(default)]
    pub step_height: f32,
    /// Velocidade de guinada com `turn = 1`, rad/s.
    #[serde(default)]
    pub turn_rate: f32,
    /// Ganho da manutenção do rumo sem curva, 1/s (o rumo de referência é o do fim da última
    /// curva; corrige a deriva das passadas assimétricas).
    #[serde(default)]
    pub heading_gain: f32,
    /// Rumo de referência (guinada da raiz, rad) enquanto não há curva.
    #[serde(default)]
    pub heading: Option<f32>,
    /// Fração da inclinação do tronco corrigida por passo pela pose-alvo do corpo.
    #[serde(default)]
    pub level_gain: f32,
    /// Fração do erro de altura do corpo (sobre os pés apoiados) corrigida por passo.
    #[serde(default)]
    pub height_gain: f32,
    /// Inclinação lateral prevista (seno, com 0,15 s de velocidade angular) que dispara o
    /// reflexo de tombo: o pé em balanço do lado que cai desce na hora (0 = desligado).
    #[serde(default)]
    pub roll_reflex: f32,
    /// Mistura do alvo do pé apoiado entre "fica onde está, o corpo vai para a pose-alvo"
    /// (0) e a trajetória nominal do apoio no corpo (1: de meia passada à frente a meia passada
    /// atrás da posição neutra, com velocidade constante). A trajetória ancora a pose (sem ela,
    /// com atrito baixo, as pernas abrem até o corpo deitar); a parte "fica onde está" dá
    /// complacência quando o pé não acompanha.
    #[serde(default)]
    pub stance_pull: f32,
    /// Realimentação do ponto de toque pelo desvio do centro de massa sobre o pé de apoio
    /// (SIMBICON `c_d`, bípedes).
    #[serde(default)]
    pub balance_cd: f32,
    /// Realimentação do ponto de toque pela velocidade do centro de massa, s (SIMBICON `c_v`).
    #[serde(default)]
    pub balance_cv: f32,
    /// Estratégia de tornozelo dos bípedes: rad de flexão plantar por metro do centro de massa à
    /// frente do pé de apoio.
    #[serde(default)]
    pub ankle_gain: f32,
    /// Direção de avanço no espaço do corpo (no plano das pernas).
    #[serde(default)]
    pub forward: Vec3,
    /// Força (ativação mínima) dos músculos das pernas apoiadas: a postura vem da cinemática
    /// inversa e a força do peso que a perna carrega (ver [`MuscleDriver`]).
    #[serde(default)]
    pub stance_strength: f32,
    /// Força mínima dos músculos das pernas em balanço.
    #[serde(default)]
    pub swing_strength: f32,
    /// Força mínima dos demais músculos (tronco, pescoço, braços).
    #[serde(default)]
    pub body_strength: f32,
    /// Co-contração mínima.
    pub tone: f32,
    /// Peso da compensação de gravidade das pernas apoiadas.
    pub gravity_compensation: f32,
    /// Peso do PD em torque sobre o ponto de equilíbrio.
    pub torque_feedback: f32,
    /// Ajuda externa que mantém o tronco na vertical (0 = só músculos, só inclinação: a
    /// guinada fica livre). Ver [`Self::apply_assist`]. Quadrúpedes com patas em dobradiça (sem
    /// abdução) ainda precisam de um pouco (padrão 0,25: o rolamento do trote); bípedes sagitais,
    /// de lado (padrão 1 com `assist_pitch` 0).
    pub assist: f32,
    /// Peso da ajuda na inclinação para a frente (a de lado tem peso 1): bípedes andam com a
    /// frente-trás nos músculos e a ajuda só de lado.
    #[serde(default)]
    pub assist_pitch: f32,
    /// Pré-tensão do ponto de equilíbrio (fração da fibra ótima; padrão 0: co-contração vibra).
    pub pretension: f32,
    /// Comprimento de onda da ondulação, em articulações.
    pub wave_length: f32,
    /// Pernas.
    pub legs: Vec<GaitLeg>,
    /// Correções somadas aos alvos de quadril, joelho e tornozelo de cada perna (rad, 3 por
    /// perna na ordem de `legs`): o canal da política residual da IA sobre este controlador.
    #[serde(default)]
    pub residual: Vec<f32>,
    /// Fase global da ondulação.
    pub wave_phase: f32,
    /// Últimas excitações: a força de cada músculo seguida do comando de postura (`2n`
    /// valores, ver [`MuscleDriver`]).
    pub excitation: Vec<f32>,
    commands: Vec<Vec3>,
}

fn hinge_or(kind: &JointKind, fallback: Vec3) -> Vec3 {
    match kind {
        JointKind::Hinge { axis, .. } => *axis,
        _ => fallback,
    }
}

/// Coordenadas de `v` no plano (cima `e1`, `e2`): rotação positiva em torno do eixo do plano
/// multiplica por `e^{iθ}`.
pub(crate) fn to_plane(v: Vec3, e1: Vec3, e2: Vec3) -> Vec2 {
    Vec2::new(v.dot(e1), v.dot(e2))
}

fn arg(v: Vec2) -> f32 {
    v.y.atan2(v.x)
}

/// Cinemática inversa de dois segmentos no plano: ângulos (quadril, joelho) que levam o
/// efetuador a `t` (relativo ao quadril), a partir das direções de repouso, com o joelho
/// dobrando para o lado `bend`.
pub(crate) fn ik2(t: Vec2, l: [f32; 2], rest: [Vec2; 2], bend: f32) -> (f32, f32) {
    let (l1, l2) = (l[0].max(1e-4), l[1].max(1e-4));
    let lo = (l1 - l2).abs() + 1e-4;
    let hi = (l1 + l2 - 1e-4 * (l1 + l2)).max(lo);
    let d = t.length().clamp(lo, hi);
    let base = arg(t);
    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let a = cos_a.acos();
    let tt = Vec2::from_angle(base) * d;
    let sol = |th1: f32| {
        let k = Vec2::from_angle(th1) * l1;
        let hip = wrap_angle(th1 - arg(rest[0]));
        let shin = wrap_angle(arg(tt - k) - arg(rest[1]));
        (hip, wrap_angle(shin - hip))
    };
    let (s1, s2) = (sol(base + a), sol(base - a));
    if s1.1 * bend >= s2.1 * bend { s1 } else { s2 }
}

impl GaitController {
    /// Novo controlador para o corpo, com o padrão escolhido.
    pub fn new(inst: &BodyInstance, pattern: GaitPattern) -> Self {
        let mut legs = Vec::new();
        // pernas de verdade têm de 2 a 4 articulações (cadeias longas são corpos segmentados)
        let candidates: Vec<usize> = if inst.species == crate::def::Species::Worm {
            Vec::new()
        } else {
            (0..inst.legs.len())
                .filter(|&l| (2..=4).contains(&inst.legs[l].joints.len()))
                .collect()
        };
        let n = candidates.len();
        let pattern = match pattern {
            GaitPattern::Auto if n == 0 => GaitPattern::Undulate,
            // com quatro patas em dobradiça (sem abdução) o passo, de três apoios, tomba de lado
            // quando o centro de massa passa da borda do triângulo; o trote a 1,5 Hz se segura
            GaitPattern::Auto if n >= 4 => GaitPattern::Trot,
            GaitPattern::Auto => GaitPattern::Walk,
            p => p,
        };
        // ordena: frente para trás, esquerda antes da direita
        let mut order = candidates.clone();
        order.sort_by(|&a, &b| {
            let (la, lb) = (&inst.legs[a], &inst.legs[b]);
            lb.front
                .total_cmp(&la.front)
                .then(lb.side.total_cmp(&la.side))
        });
        let max_front = order
            .iter()
            .map(|&l| inst.legs[l].front)
            .fold(f32::NEG_INFINITY, f32::max);
        let min_front = order
            .iter()
            .map(|&l| inst.legs[l].front)
            .fold(f32::INFINITY, f32::min);
        let mid_front = 0.5 * (max_front + min_front);
        let mut fwd_acc = Vec3::ZERO;
        for (rank, &l) in order.iter().enumerate() {
            let leg = &inst.legs[l];
            let is_front = leg.front >= mid_front || (max_front - min_front) < 1e-3;
            let left = leg.side >= 0.0;
            let offset = match (pattern, n) {
                (_, 1) => 0.0,
                (_, 2) => {
                    if left {
                        0.0
                    } else {
                        0.5
                    }
                }
                (GaitPattern::Trot, _) => {
                    if left == is_front {
                        0.0
                    } else {
                        0.5
                    }
                }
                (GaitPattern::Pace, _) => {
                    if left {
                        0.0
                    } else {
                        0.5
                    }
                }
                (GaitPattern::Bound, _) => {
                    if is_front {
                        0.0
                    } else {
                        0.5
                    }
                }
                (_, 4) => match (is_front, left) {
                    // sequência lateral: TE, DE(frente), TD, DD
                    (false, true) => 0.0,
                    (true, true) => 0.25,
                    (false, false) => 0.5,
                    (true, false) => 0.75,
                },
                _ => rank as f32 / n as f32,
            };
            let hip_j = &inst.joints[leg.joints[0]];
            let hip_axis = hinge_or(&hip_j.kind, Vec3::X);
            let foot_c = inst.bones[leg.foot].rest_centroid;
            let lever = foot_c - hip_j.anchor_body;
            let fwd = hip_axis.cross(lever).dot(inst.forward_body);
            let knee_j = &inst.joints[leg.joints[1]];
            let knee_axis = hinge_or(&knee_j.kind, Vec3::X);
            let knee_flex = match knee_j.kind {
                JointKind::Hinge { min, max, .. } => {
                    if max.abs() >= min.abs() {
                        1.0
                    } else {
                        -1.0
                    }
                }
                _ => {
                    let lk = foot_c - knee_j.anchor_body;
                    if knee_axis.cross(lk).dot(-inst.forward_body) >= 0.0 {
                        1.0
                    } else {
                        -1.0
                    }
                }
            };
            let ankle_axis = leg
                .joints
                .get(2)
                .map(|&j| hinge_or(&inst.joints[j].kind, Vec3::X))
                .unwrap_or(Vec3::X);
            // plano da perna: eixo lateral da dobradiça (quadril, senão joelho)
            let lateral = match (&hip_j.kind, &knee_j.kind) {
                (JointKind::Hinge { axis, .. }, _) | (_, JointKind::Hinge { axis, .. }) => *axis,
                _ => Vec3::X,
            };
            let plane_axis = horizontal(lateral, Vec3::Y).normalize_or(Vec3::X);
            let (e1, e2) = (Vec3::Y, plane_axis.cross(Vec3::Y));
            let hip_anchor = hip_j.anchor_body;
            let knee_anchor = knee_j.anchor_body;
            let foot = &inst.bones[leg.foot];
            let end_rest = match leg.joints.get(2) {
                Some(&ja) => inst.joints[ja].anchor_body,
                None => {
                    let low = if foot.tail_body.y <= foot.head_body.y {
                        foot.tail_body
                    } else {
                        foot.head_body
                    };
                    low - Vec3::Y * foot.outer_radius
                }
            };
            if leg.joints.len() >= 3 {
                fwd_acc += horizontal(foot.tail_body - foot.head_body, Vec3::Y);
            }
            let s1 = to_plane(knee_anchor - hip_anchor, e1, e2);
            let s2 = to_plane(end_rest - knee_anchor, e1, e2);
            let knee_sign = if knee_axis.dot(plane_axis) >= 0.0 {
                1.0
            } else {
                -1.0
            };
            legs.push(GaitLeg {
                leg: l,
                offset,
                phase: offset,
                hip_axis,
                hip_forward: if fwd >= 0.0 { 1.0 } else { -1.0 },
                knee_axis,
                knee_flex,
                ankle_axis,
                plane_axis,
                hip_anchor,
                end_rest,
                lengths: [s1.length(), s2.length()],
                rest_dirs: [s1.normalize_or(-Vec2::X), s2.normalize_or(-Vec2::X)],
                bend: knee_flex * knee_sign,
                lift_from: end_rest,
                was_swing: false,
                target: [0.0; 3],
            });
        }
        // frente: a do corpo, se estiver no plano das pernas; senão calcanhar → ponta do pé
        let plane = legs.first().map_or(Vec3::X, |g| g.plane_axis);
        let mut forward = horizontal(inst.forward_body, Vec3::Y);
        forward -= plane * forward.dot(plane);
        if forward.length() < 0.5 {
            forward = if fwd_acc.length() > 1e-4 {
                fwd_acc - plane * fwd_acc.dot(plane)
            } else {
                plane.cross(Vec3::Y)
            };
        }
        let forward = forward.normalize_or(Vec3::Z);
        let biped = n == 2 && order.iter().all(|&l| inst.legs[l].joints.len() >= 3);
        let scale = (inst.height / 0.5).clamp(0.3, 4.0);
        Self {
            servo: JointServo::with_load_scale(
                inst,
                PdGains {
                    kp: 2.0,
                    kd: 0.2,
                    ki: 0.0,
                    integral_limit: 0.0,
                },
                9.81,
            ),
            pattern,
            frequency: if biped {
                0.9 * (1.75 / inst.height.max(0.3)).sqrt()
            } else {
                1.5 / scale.sqrt()
            },
            hip_amplitude: 0.25,
            knee_amplitude: 0.0,
            stance_knee: if biped { 0.03 } else { 0.04 },
            duty_swing: if n >= 4 {
                0.2
            } else if biped {
                0.4
            } else {
                0.35
            },
            coupling: 4.0,
            speed: 1.0,
            turn: 0.0,
            speed_now: 0.0,
            speed_ramp: 1.0,
            hip_bias: 0.0,
            step_height: if biped { 0.08 } else { 0.12 },
            turn_rate: 0.8,
            heading_gain: 0.5,
            heading: None,
            level_gain: 0.2,
            height_gain: 0.3,
            // bípedes: metade "pose do corpo" (a pelve nivelada pelo quadril de apoio)
            stance_pull: if biped { 0.5 } else { 1.0 },
            roll_reflex: 0.03,
            balance_cd: if biped { 0.5 } else { 0.0 },
            balance_cv: if biped { 0.2 } else { 0.0 },
            ankle_gain: if biped { 3.0 } else { 0.0 },
            forward,
            stance_strength: 0.6,
            swing_strength: 0.15,
            body_strength: 0.3,
            tone: 0.0,
            gravity_compensation: 0.0,
            torque_feedback: 0.0,
            // quatro patas em dobradiça não corrigem o rolamento no trote: sobra um pouco de ajuda
            // (só inclinação); bípedes sagitais precisam dela de lado
            assist: if n >= 3 { 0.25 } else { 1.0 },
            assist_pitch: if biped { 0.0 } else { 1.0 },
            pretension: 0.0,
            wave_length: 6.0,
            residual: Vec::new(),
            legs,
            wave_phase: 0.0,
            excitation: vec![0.0; inst.muscles.len()],
            commands: Vec::new(),
        }
    }

    /// Fração da guinada feita girando o corpo sobre as pernas apoiadas: 1 com quadris
    /// esféricos (bípedes, quadrúpedes do gerador), 0 com quadril em dobradiça (a curva sai só da
    /// diferença de passada).
    fn yaw_share(&self) -> f32 {
        if self.legs.iter().all(|g| {
            (g.hip_axis - g.plane_axis).length() < 1e-3
                || (g.hip_axis + g.plane_axis).length() < 1e-3
        }) {
            0.0
        } else {
            1.0
        }
    }

    /// A marcha está parada (sem passada nem curva): as pernas ficam todas apoiadas.
    fn standing(&self) -> bool {
        self.speed_now.abs() < 0.02 && self.turn.abs() < 0.02
    }

    /// Avança os osciladores por `dt` (acoplamento + reinício de fase no toque do pé).
    fn advance(&mut self, inst: &BodyInstance, kin: &BodyKinematics, dt: f32) {
        if self.standing() && self.pattern != GaitPattern::Undulate {
            return;
        }
        let n = self.legs.len();
        let phases: Vec<f32> = self.legs.iter().map(|l| l.phase).collect();
        // reflexo de tombo: inclinação lateral prevista (inclinação + 0,15 s de velocidade
        // angular) acima do limite põe no chão o pé em balanço do lado que cai
        let up = inst.spawn.rotation * Vec3::Y;
        let root = &kin.bones[inst.root];
        let fwd = horizontal(root.frame.rotation * self.forward, up).normalize_or_zero();
        let lat = up.cross(fwd);
        let root_up = root.frame.rotation * Vec3::Y;
        let roll = root_up.dot(lat) - 0.15 * root.angular_velocity.dot(fwd);
        let falling = if roll.abs() > self.roll_reflex && self.roll_reflex > 0.0 {
            roll.signum()
        } else {
            0.0
        };
        for i in 0..n {
            let mut dphi = self.frequency;
            for j in 0..n {
                if i == j {
                    continue;
                }
                let want = self.legs[j].offset - self.legs[i].offset;
                let diff = phases[j] - phases[i] - want;
                dphi += self.coupling / (TAU * n as f32) * (TAU * diff).sin();
            }
            let leg = &mut self.legs[i];
            let mut ph = leg.phase + dphi.max(0.0) * dt;
            // reflexo: pé tocou o chão no fim do balanço → começa o apoio
            let in_late_swing = ph > self.duty_swing * 0.7 && ph < self.duty_swing;
            if in_late_swing && kin.contact[inst.legs[leg.leg].foot] > 0.0 {
                ph = self.duty_swing;
            }
            // reflexo de tombo: o pé do lado que cai desce já (a partir da metade do balanço)
            if falling != 0.0
                && inst.legs[leg.leg].side * falling > 0.0
                && ph > self.duty_swing * 0.4
                && ph < self.duty_swing
            {
                ph = self.duty_swing;
            }
            leg.phase = ph.rem_euclid(1.0);
        }
        self.wave_phase = (self.wave_phase + self.frequency * dt).rem_euclid(1.0);
    }

    /// Comprimento médio das pernas (coxa + canela), m.
    fn leg_length(&self) -> f32 {
        let n = self.legs.len().max(1) as f32;
        self.legs
            .iter()
            .map(|g| g.lengths[0] + g.lengths[1])
            .sum::<f32>()
            / n
    }

    /// Velocidade de avanço comandada, m/s.
    pub fn commanded_speed(&self) -> f32 {
        let sw = self.duty_swing.clamp(0.05, 0.95);
        let t_stance = (1.0 - sw) / self.frequency.max(1e-3);
        let stride = 2.0 * self.leg_length() * self.hip_amplitude.sin();
        self.speed_now.clamp(0.0, 1.5) * stride / t_stance.max(1e-3)
    }

    /// Calcula os alvos das pernas (cinemática inversa) para este passo.
    fn leg_targets(&mut self, inst: &BodyInstance, kin: &BodyKinematics, dt: f32) {
        let sw = self.duty_swing.clamp(0.05, 0.95);
        let standing = self.standing();
        let len = self.leg_length();
        let t_stance = (1.0 - sw) / self.frequency.max(1e-3);
        let v = self.commanded_speed();
        let stride = v * t_stance;
        let up = inst.spawn.rotation * Vec3::Y;
        let root = kin.bones[inst.root].frame;
        // guinada atual da frente do corpo (em torno de `up`, a partir do spawn)
        let f_now = horizontal(root.rotation * self.forward, up);
        let f_spawn = horizontal(inst.spawn.rotation * self.forward, up);
        let yaw_now = f_spawn.cross(f_now).dot(up).atan2(f_spawn.dot(f_now));
        // curva pela diferença de passada entre os lados (pernas em dobradiça não giram o corpo
        // no apoio); sem curva pedida, a mesma diferença mantém o rumo
        let mut turn = self.turn.clamp(-1.0, 1.0);
        if self.turn.abs() > 0.02 || standing {
            self.heading = None;
        } else {
            let h = *self.heading.get_or_insert(yaw_now);
            turn = (-wrap_angle(h - yaw_now) * self.heading_gain).clamp(-0.3, 0.3);
        }
        // giro do corpo na pose-alvo: só o que as pernas conseguem (com quadril esférico)
        let yaw_rate = -turn * self.turn_rate * self.yaw_share();
        // correção da pose do corpo neste passo: avança, nivela e gira
        let root_up = root.rotation * Vec3::Y;
        let tilt_axis = root_up.cross(up);
        let tilt = tilt_axis.length().atan2(root_up.dot(up));
        let d_tilt = if tilt > 1e-5 {
            Quat::from_axis_angle(tilt_axis.normalize(), tilt * self.level_gain)
        } else {
            Quat::IDENTITY
        };
        let d_rot = Quat::from_axis_angle(up, yaw_rate * dt) * d_tilt;
        let fwd_world = horizontal(root.rotation * self.forward, up).normalize_or_zero();
        // altura: o centro da raiz vai para a altura de repouso (menos o agachamento) acima dos
        // pés apoiados
        let end_world_of = |g: &GaitLeg| {
            let leg = &inst.legs[g.leg];
            match leg.joints.get(2) {
                Some(&ja) => kin.joint_pos[ja],
                None => kin.bones[leg.foot]
                    .frame
                    .to_world(&inst.bones[leg.foot], g.end_rest),
            }
        };
        let support: Vec<f32> = self
            .legs
            .iter()
            .filter(|g| standing || g.phase >= sw)
            .map(|g| end_world_of(g).dot(up))
            .collect();
        let rest_end_y =
            self.legs.iter().map(|g| g.end_rest.y).sum::<f32>() / self.legs.len().max(1) as f32;
        let rest_h = inst.bones[inst.root].rest_centroid.y - rest_end_y - self.stance_knee * len;
        let height_err = if support.is_empty() {
            0.0
        } else {
            support.iter().sum::<f32>() / support.len() as f32 + rest_h - root.centroid.dot(up)
        };
        let d_pos = fwd_world * (v * dt) + up * (height_err * self.height_gain);
        // bípedes: realimentação do ponto de toque pelo centro de massa (SIMBICON)
        let stance_feet: Vec<Vec3> = self
            .legs
            .iter()
            .filter(|g| g.phase >= sw)
            .map(|g| {
                let leg = &inst.legs[g.leg];
                let b = leg.foot;
                kin.bones[b].frame.to_world(&inst.bones[b], g.end_rest)
            })
            .collect();
        let balance =
            if (self.balance_cd != 0.0 || self.balance_cv != 0.0) && !stance_feet.is_empty() {
                let c = stance_feet.iter().copied().sum::<Vec3>() / stance_feet.len() as f32;
                horizontal(kin.com - c, up) * self.balance_cd
                    + horizontal(kin.com_vel, up) * self.balance_cv
            } else {
                Vec3::ZERO
            };
        // estratégia de tornozelo (bípedes): o centro de massa à frente do pé de apoio (mais a
        // velocidade além da comandada) leva o alvo do tornozelo apoiado para a ponta do pé para
        // baixo, que empurra o corpo de volta
        let ankle_push = if self.ankle_gain != 0.0 && !stance_feet.is_empty() {
            let c = stance_feet.iter().copied().sum::<Vec3>() / stance_feet.len() as f32;
            let ahead = (kin.com - c).dot(fwd_world) + 0.3 * (kin.com_vel.dot(fwd_world) - v);
            (self.ankle_gain * ahead).clamp(-0.35, 0.35)
        } else {
            0.0
        };
        for k in 0..self.legs.len() {
            let gl = &self.legs[k];
            let leg = &inst.legs[gl.leg];
            let parent = inst.joints[leg.joints[0]].parent;
            let pb = &inst.bones[parent];
            let pf = kin.bones[parent].frame;
            let (e1, e2) = (Vec3::Y, gl.plane_axis.cross(Vec3::Y));
            let side_scale = (1.0 + turn * leg.side).clamp(0.0, 2.0);
            let neutral = gl.end_rest - Vec3::Y * (self.stance_knee * len)
                + self.forward * (self.hip_bias * len);
            let in_swing = !standing && gl.phase < sw;
            // efetuador medido (mundo)
            let end_world = if let Some(&ja) = leg.joints.get(2) {
                kin.joint_pos[ja]
            } else {
                kin.bones[leg.foot]
                    .frame
                    .to_world(&inst.bones[leg.foot], gl.end_rest)
            };
            let want = if in_swing {
                // decolagem: o efetuador no referencial atual do osso pai
                let lift_from = if gl.was_swing {
                    gl.lift_from
                } else {
                    pb.rest_centroid + pf.rotation.inverse() * (end_world - pf.centroid)
                };
                let x = (gl.phase / sw).clamp(0.0, 1.0);
                // toque: meia passada à frente do neutro, girado pela guinada de meio apoio
                let half_yaw = Quat::from_axis_angle(Vec3::Y, yaw_rate * 0.5 * t_stance);
                let c_body = pb.rest_centroid;
                let mut touch = c_body
                    + half_yaw * (neutral - c_body)
                    + self.forward * (0.5 * stride * side_scale);
                if balance != Vec3::ZERO {
                    touch += pf.rotation.inverse() * balance;
                }
                let lift = self.step_height * len * (3.0 * self.speed_now.abs()).min(1.0);
                let p = lift_from
                    + (touch - lift_from) * smoothstep(x)
                    + Vec3::Y * (lift * (PI * x).sin());
                self.legs[k].lift_from = lift_from;
                p
            } else {
                // apoio: o pé fica onde está no mundo; o corpo vai para a pose-alvo
                let c_d = root.centroid + d_pos + d_rot * (pf.centroid - root.centroid);
                let r_d = d_rot * pf.rotation;
                let hold = pb.rest_centroid + r_d.inverse() * (end_world - c_d);
                // trajetória nominal do apoio: de +meia passada a −meia passada
                let x = if standing {
                    0.5
                } else {
                    ((gl.phase - sw) / (1.0 - sw)).clamp(0.0, 1.0)
                };
                let yaw = Quat::from_axis_angle(Vec3::Y, -yaw_rate * (x - 0.5) * t_stance);
                let c_body = pb.rest_centroid;
                let traj = c_body
                    + yaw * (neutral - c_body)
                    + self.forward * (stride * side_scale * (0.5 - x));
                // nivelamento: os pés-alvo giram no corpo ao contrário da correção de
                // inclinação (o lado baixo estende as pernas)
                let tilt_body = pf.rotation.inverse() * d_tilt.inverse() * pf.rotation;
                let traj = c_body + tilt_body * (traj - c_body);
                let mut p = hold + (traj - hold) * self.stance_pull.clamp(0.0, 1.0);
                // lateral: o pé fica onde está (sem abdução comandada)
                p += gl.plane_axis * (hold - p).dot(gl.plane_axis);
                p
            };
            let gl = &mut self.legs[k];
            gl.was_swing = in_swing;
            let t = to_plane(want - gl.hip_anchor, e1, e2);
            let (hip, knee) = ik2(t, gl.lengths, gl.rest_dirs, gl.bend);
            // tornozelo: pé paralelo ao corpo (+ estratégia de tornozelo no apoio)
            let toe_down = if gl.plane_axis.cross(Vec3::Y).dot(self.forward) >= 0.0 {
                1.0
            } else {
                -1.0
            };
            let push = if in_swing { 0.0 } else { toe_down * ankle_push };
            gl.target = [hip, knee, -(hip + knee) + push];
        }
    }

    /// Alvos de pose da marcha calculados no último passo.
    pub fn targets(&self, inst: &BodyInstance) -> PoseTargets {
        let mut t = PoseTargets::rest(inst);
        let amp = self.speed.clamp(0.0, 1.5);
        if self.pattern == GaitPattern::Undulate || self.legs.is_empty() {
            let mut k = 0.0f32;
            for (j, jt) in inst.joints.iter().enumerate() {
                if jt.dof() == 0 {
                    continue;
                }
                let axis = match jt.kind {
                    JointKind::Hinge { axis, .. } => axis,
                    _ => Vec3::Y,
                };
                let a = self.hip_amplitude
                    * amp
                    * (TAU * (self.wave_phase - k / self.wave_length.max(1.0))).sin();
                let a = a + self.turn * 0.2;
                t.rotation[j] = Quat::from_axis_angle(axis, a);
                k += 1.0;
            }
            return t;
        }
        for (k, gl) in self.legs.iter().enumerate() {
            let leg = &inst.legs[gl.leg];
            for (slot, &j) in leg.joints.iter().take(3).enumerate() {
                let r = self.residual.get(3 * k + slot).copied().unwrap_or(0.0);
                let r = if r.is_finite() { r } else { 0.0 };
                t.rotation[j] = Quat::from_axis_angle(gl.plane_axis, gl.target[slot] + r);
            }
        }
        t
    }

    /// Calcula as excitações deste passo.
    pub fn compute(
        &mut self,
        inst: &BodyInstance,
        sim: &Sim,
        kin: &BodyKinematics,
        dt: f32,
    ) -> &[f32] {
        let r = self.speed_ramp.max(0.0) * dt.max(0.0);
        self.speed_now = if self.speed_ramp > 0.0 {
            self.speed_now + (self.speed - self.speed_now).clamp(-r, r)
        } else {
            self.speed
        };
        self.advance(inst, kin, dt);
        if self.pattern != GaitPattern::Undulate && !self.legs.is_empty() {
            self.leg_targets(inst, kin, dt);
        }
        let t = self.targets(inst);
        let mut commands = std::mem::take(&mut self.commands);
        self.servo
            .command(inst, kin, &t.rotation, &t.gain_scale, dt, &mut commands);
        for c in commands.iter_mut() {
            *c *= self.torque_feedback;
        }
        if self.gravity_compensation > 0.0 {
            let stance: Vec<usize> = (0..inst.legs.len())
                .filter(|&l| kin.contact[inst.legs[l].foot] > 0.0)
                .collect();
            let torques = gravity_torques(inst, kin, sim.config.gravity, &stance);
            for (c, tq) in commands.iter_mut().zip(torques) {
                *c += tq * self.gravity_compensation;
            }
        }
        for (j, c) in commands.iter_mut().enumerate() {
            if let Some(k) = hinge_axis_world(inst, kin, j) {
                *c = k * c.dot(k);
            }
        }
        let arms = MomentArms::compute(inst, sim, kin);
        let nm = inst.muscles.len();
        let mut posture = vec![0.0; nm];
        equilibrium_activations(inst, sim, kin, &t.rotation, self.pretension, &mut posture);
        torques_to_activations(inst, kin, &arms, &commands, &mut posture);
        add_tone(inst, &arms, self.tone, &mut posture);
        clamp_activations(&mut posture);
        // força: a das pernas apoiadas segura o peso; balanço e corpo, só o necessário
        let sw = self.duty_swing.clamp(0.05, 0.95);
        let standing = self.standing();
        let legged = self.pattern != GaitPattern::Undulate && !self.legs.is_empty();
        self.excitation.clear();
        self.excitation.resize(2 * nm, 0.0);
        for (m, mi) in inst.muscles.iter().enumerate() {
            let floor = if !legged {
                self.body_strength
            } else {
                let leg = self.legs.iter().find(|g| {
                    mi.crossings
                        .iter()
                        .any(|c| inst.legs[g.leg].joints.contains(&c.joint))
                });
                match leg {
                    Some(g) if standing || g.phase >= sw => self.stance_strength,
                    Some(_) => self.swing_strength,
                    None => self.body_strength,
                }
            };
            self.excitation[m] = posture[m].max(floor).clamp(0.0, 1.0);
            self.excitation[nm + m] = posture[m];
        }
        self.commands = commands;
        &self.excitation
    }

    /// Passo completo: cinemática, excitações e ativação aplicada ao `Sim`.
    pub fn update(
        &mut self,
        inst: &BodyInstance,
        sim: &mut Sim,
        driver: &mut MuscleDriver,
        dt: f32,
    ) {
        let kin = BodyKinematics::compute(inst, sim);
        self.compute(inst, sim, &kin, dt);
        driver.drive(inst, sim, &self.excitation, dt);
        self.apply_assist(inst, sim, &kin, dt);
    }

    /// Ajuda externa com os ganhos desta marcha (se `assist > 0`): tronco na vertical, só
    /// inclinação (a guinada fica livre para a curva), com peso `assist_pitch` na frente-trás.
    pub fn apply_assist(&self, inst: &BodyInstance, sim: &mut Sim, kin: &BodyKinematics, dt: f32) {
        if self.assist <= 0.0 {
            return;
        }
        crate::balance::assist_upright_axes(
            inst,
            sim,
            kin,
            dt,
            &crate::balance::AssistGains {
                amount: self.assist,
                upright: 150.0,
                com: 0.0,
                damping: 1.0,
            },
            inst.spawn.rotation,
            self.forward,
            self.assist_pitch,
            1.0,
        );
    }

    /// Volta a marcha ao início (fases nas defasagens, sem rumo de referência nem correções).
    pub fn reset(&mut self) {
        for gl in &mut self.legs {
            gl.phase = gl.offset;
            gl.was_swing = false;
            gl.target = [0.0; 3];
        }
        self.heading = None;
        self.residual.clear();
        self.wave_phase = 0.0;
        self.speed_now = 0.0;
    }
}
