//! Músculos: distância ativa XPBD com força limitada pelo modelo de Hill.
//!
//! Comprimento-alvo `L* = (ótimo - folga)(1 - ativação × contração máxima) + folga`. A restrição
//! é rígida (compliance 0), mas o multiplicador acumulado λ é limitado pela força máxima
//! efetiva `F = ativação × F_max × f_l(l) × f_v(v) + F_max × f_p(l)` vezes `h²`: o músculo só
//! puxa, nunca empurra, e não passa da força que o modelo de Hill permite. O amortecimento
//! passivo é implícito (estável para qualquer valor). Saídas: `tension` (N) e `length` (m).

use super::Sub;
use super::distance::{SaidaSobra, for_color, for_lotes, solve_sobra};
use super::params::*;
use super::view::{PView, SlicePtr};
use crate::constraint::MuscleConstraint;
use crate::sim::Sim;

/// Curva força-comprimento ativa (gaussiana) para comprimento de fibra normalizado.
#[inline]
pub fn hill_force_length(l_norm: f32) -> f32 {
    let x = (l_norm - 1.0) / MUSCLE_FL_WIDTH;
    (-x * x).exp()
}

/// Curva força-velocidade (Hill): `v_norm < 0` encurtando, `> 0` alongando.
#[inline]
pub fn hill_force_velocity(v_norm: f32) -> f32 {
    if v_norm <= 0.0 {
        let v = v_norm.max(-1.0);
        ((1.0 + v) / (1.0 - v / MUSCLE_AF)).max(0.0)
    } else {
        1.0 + (MUSCLE_FV_ECC - 1.0) * v_norm / (v_norm + 0.18)
    }
}

/// Força passiva normalizada (exponencial) quando a fibra passa do comprimento ótimo.
#[inline]
pub fn hill_passive(l_norm: f32) -> f32 {
    if l_norm <= 1.0 {
        0.0
    } else {
        let x = ((l_norm - 1.0) / MUSCLE_E0).min(3.0);
        ((MUSCLE_KPE * x).exp() - 1.0) / (MUSCLE_KPE.exp() - 1.0)
    }
}

/// Força máxima efetiva do músculo, N, para o comprimento atual e a velocidade de alongamento
/// `v_len` (m/s, positiva alongando; medida pelas velocidades das inserções).
#[inline]
pub fn hill_max_force(m: &MuscleConstraint, length: f32, v_len: f32) -> f32 {
    let slack = m.tendon_slack.clamp(0.0, m.optimal_length * 0.99);
    let fiber_opt = (m.optimal_length - slack).max(1e-6);
    let l_norm = (length - slack) / fiber_opt;
    let v_norm = v_len / (MUSCLE_VMAX * fiber_opt);
    let act = m.activation.clamp(0.0, 1.0);
    let fmax = m.max_force.max(0.0);
    act * fmax * hill_force_length(l_norm) * hill_force_velocity(v_norm)
        + fmax * hill_passive(l_norm)
}

/// Calcula um músculo (mesma conta do kernel WGSL `musculo_calc`) sem mover as inserções. `partes`: ver
/// `distance::calc_distance`.
///
/// # Safety
/// Nenhuma outra thread pode escrever a posição das inserções ao mesmo tempo.
#[inline]
pub(crate) unsafe fn calc_muscle(
    m: &mut MuscleConstraint,
    lambda: &mut f32,
    v: &PView,
    h: f32,
    partes: [u32; 2],
) -> SaidaSobra {
    let mut s = SaidaSobra::default();
    // SAFETY: índices conferidos por `alive`; exclusividade garantida por quem chama.
    unsafe {
        if !v.alive(m.a) || !v.alive(m.b) {
            return s;
        }
        let (a, b) = (m.a as usize, m.b as usize);
        let (wa, wb) = (v.w(a), v.w(b));
        let wsum = wa * partes[0] as f32 + wb * partes[1] as f32;
        let d = v.pos(a) - v.pos(b);
        let l = d.length();
        let lp = (v.prev(a) - v.prev(b)).length();
        if l < 1e-9 {
            m.length = l;
            return s;
        }
        let n = d / l;
        // velocidade de alongamento pelas velocidades previstas das inserções (estável mesmo
        // com as inserções presas a corpos rígidos)
        let v_len = (v.vel(a) - v.vel(b)).dot(n);
        let f_lim = hill_max_force(m, l, v_len);
        let h2 = h * h;
        if wsum > 0.0 {
            // parte ativa + passiva elástica: alvo L*, λ limitado a [-F h², 0] (só puxa)
            let cval = l - m.target_length();
            let lam_new = (*lambda - cval / wsum).clamp(-f_lim * h2, 0.0);
            let dl = lam_new - *lambda;
            *lambda = lam_new;
            s.d = [n * (dl * wa), -(n * (dl * wb))];
            // amortecimento passivo implícito sobre a variação de comprimento no subpasso
            let l2 = (d + s.d[0] - s.d[1]).length();
            let dlen = l2 - lp;
            let k = wsum * m.damping.max(0.0) * h;
            let corr = -dlen * k / (1.0 + k);
            s.d[0] += n * (corr * wa / wsum);
            s.d[1] -= n * (corr * wb / wsum);
        }
        let damp = m.damping.max(0.0) * v_len.max(0.0);
        m.tension = -*lambda / h2 + damp;
        m.length = (d + s.d[0] - s.d[1]).length();
    }
    s
}

/// Fase dos músculos: por lote de ilhas e, em cada um, por cor (mesmo resultado em qualquer número de
/// threads).
pub(crate) fn solve_muscles(sim: &mut Sim, sub: Sub) {
    if sim.constraints.muscle.is_empty() {
        return;
    }
    let cache = &mut sim.cache;
    let view = PView::new(&mut sim.particles, &cache.w, &cache.kind, &mut cache.wake);
    let muscles = SlicePtr::new(&mut sim.constraints.muscle);
    let lam = SlicePtr::new(&mut cache.lambda_muscle);
    if cache.sobra_out.len() < sim.constraints.muscle.len() {
        cache
            .sobra_out
            .resize(sim.constraints.muscle.len(), SaidaSobra::default());
    }
    let correcoes = SlicePtr::new(&mut cache.sobra_out);
    for_lotes(&cache.lotes, sub, |lote, passada| {
        // SAFETY: cada músculo está numa sobra só, e as partículas do lote são só dele.
        unsafe {
            solve_sobra(&lote.sobra_musculos, &view, &correcoes, |k, partes| {
                let m = muscles.get(k);
                match passada.de(&view, &[m.a, m.b]) {
                    Some(h) => calc_muscle(m, lam.get(k), &view, h, partes),
                    None => SaidaSobra::default(),
                }
            });
        }
        for color in &lote.musculos {
            // SAFETY: cada músculo aparece uma vez na cor e os músculos da cor não compartilham
            // partículas não fixas; lotes diferentes também não.
            for_color(color, |k| unsafe {
                let m = muscles.get(k);
                let Some(h) = passada.de(&view, &[m.a, m.b]) else {
                    return;
                };
                let s = calc_muscle(m, lam.get(k), &view, h, [1, 1]);
                if view.alive(m.a) && view.alive(m.b) {
                    view.add_pos(m.a as usize, s.d[0]);
                    view.add_pos(m.b as usize, s.d[1]);
                }
            });
        }
    });
}
