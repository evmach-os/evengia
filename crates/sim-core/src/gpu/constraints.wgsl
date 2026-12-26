// Restrições por cor (solver/distance.rs e solver/muscle.rs). Cada despacho cobre a faixa de
// uma cor (`R`); restrições da mesma cor não compartilham partículas não fixas.

fn effective_break(bs: f32, da: f32, db: f32) -> f32 {
    return bs * (1.0 - DAMAGE_WEAKEN * clamp(max(da, db), 0.0, 1.0));
}

// correções de uma restrição de duas pontas, ainda não aplicadas
struct Saida {
    a: vec3<f32>,
    b: vec3<f32>,
    dano: f32,
}

fn parte_a(p: u32) -> f32 { return f32(max(p & 0xffffu, 1u)); }
fn parte_b(p: u32) -> f32 { return f32(max(p >> 16u, 1u)); }

// solver/distance.rs::calc_distance: a massa de cada ponta é repartida entre as restrições da sobra em
// que ela está (1 numa cor)
fn distancia_calc(k: u32) -> Saida {
    var s = Saida(vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    let c = dist[k];
    if (c.broken != 0u) { return s; }
    let a = c.a;
    let b = c.b;
    if (is_dead(a) || is_dead(b)) { return s; }
    let cl = kindb[a] | kindb[b];
    if (!restricao_ativa(cl)) { return s; }
    // ninguém acordado: nem corrige nem quebra
    if ((cl & K_SLEEP) != 0u && ((kindb[a] & K_SLEEP) != 0u || is_fixed(a))
        && ((kindb[b] & K_SLEEP) != 0u || is_fixed(b))) { return s; }
    let h = h_de(cl);
    let w_a = wa(a);
    let w_b = wa(b);
    let d = pos[a].xyz - pos[b].xyz;
    let l = length(d);
    if (l < 1e-9) { return s; }
    let rest = max(c.rest, 1e-6);
    let cval = l - c.rest;
    let strain = abs(cval) / rest;
    if (strain > WAKE_STRAIN) {
        if ((kindb[a] & K_SLEEP) != 0u && w_b > 0.0 && !is_fixed(a)) { atomicStore(&wake[a], 1u); }
        if ((kindb[b] & K_SLEEP) != 0u && w_a > 0.0 && !is_fixed(b)) { atomicStore(&wake[b], 1u); }
    }
    // ligante: comprimido não quebra (a compressão vai pelo contato entre as peças)
    if (c.break_strain < BIG && !(c.kind == DK_LIGANTE && cval <= 0.0)) {
        let thr = effective_break(c.break_strain, pd[a].damage, pd[b].damage);
        if (strain > thr) {
            dist[k].broken = 1u;
            atomicOr(&quebras[k >> 5u], 1u << (k & 31u));
            s.dano = DAMAGE_ON_BREAK;
            return s;
        }
        if (strain > 0.5 * thr && thr > 0.0) {
            s.dano = DAMAGE_STRAIN_RATE * (strain / thr - 0.5) * h;
        }
    }
    if (c.kind == DK_TETHER && cval <= 0.0) { return s; }
    let wsum = w_a * parte_a(c.partes) + w_b * parte_b(c.partes);
    if (wsum <= 0.0) { return s; }
    if (!(c.compliance < COMPLIANCE_OFF)) { return s; }
    let alpha = max(c.compliance, 0.0) / (h * h);
    let lam = lambdas[k];
    let dl = (-cval - alpha * lam) / (wsum + alpha);
    lambdas[k] = lam + dl;
    let n = d / l;
    s.a = n * (dl * w_a);
    s.b = -(n * (dl * w_b));
    return s;
}

fn solve_distance_k(k: u32) {
    let s = distancia_calc(k);
    let a = dist[k].a;
    let b = dist[k].b;
    if (s.dano > 0.0) {
        add_damage(a, s.dano);
        add_damage(b, s.dano);
    }
    add_pos(a, s.a, wa(a));
    add_pos(b, s.b, wa(b));
}

fn solve_volume_k(k: u32) {
    let c = vols[k];
    let tetra = c.p.w != NONE_U;
    var cnt = 3u;
    if (tetra) { cnt = 4u; }
    var x: array<vec3<f32>, 4>;
    var ws: array<f32, 4>;
    var ids: array<u32, 4> = array<u32, 4>(c.p.x, c.p.y, c.p.z, c.p.w);
    for (var m = 0u; m < 4u; m = m + 1u) {
        x[m] = vec3<f32>(0.0);
        ws[m] = 0.0;
    }
    var cl = 0u;
    for (var m = 0u; m < cnt; m = m + 1u) {
        if (is_dead(ids[m])) { return; }
        cl = cl | kindb[ids[m]];
        x[m] = pos[ids[m]].xyz;
        ws[m] = wa(ids[m]);
    }
    if (!restricao_ativa(cl)) { return; }
    let e1 = x[1] - x[0];
    let e2 = x[2] - x[0];
    var v = 0.0;
    var g: array<vec3<f32>, 4>;
    if (tetra) {
        let e3 = x[3] - x[0];
        v = dot(e1, cross(e2, e3)) / 6.0;
        let g1 = cross(e2, e3) / 6.0;
        let g2 = cross(e3, e1) / 6.0;
        let g3 = cross(e1, e2) / 6.0;
        g[0] = -(g1 + g2 + g3);
        g[1] = g1;
        g[2] = g2;
        g[3] = g3;
    } else {
        let nrm = cross(e1, e2);
        var nh = vec3<f32>(0.0, 0.0, 1.0);
        if (P.dim2 != 0u) {
            v = 0.5 * nrm.z;
        } else {
            let l = length(nrm);
            if (l < 1e-12) { return; }
            v = 0.5 * l;
            nh = nrm / l;
        }
        let g1 = cross(e2, nh) * 0.5;
        let g2 = cross(nh, e1) * 0.5;
        g[0] = -(g1 + g2);
        g[1] = g1;
        g[2] = g2;
        g[3] = vec3<f32>(0.0);
    }
    var denom = 0.0;
    for (var m = 0u; m < cnt; m = m + 1u) {
        denom = denom + ws[m] * dot(g[m], g[m]);
    }
    let h = h_de(cl);
    let alpha = max(c.compliance, 0.0) / (h * h);
    if (!(c.compliance < COMPLIANCE_OFF)) { return; }
    if (denom + alpha <= 1e-20) { return; }
    let li2 = P.lam_off.x + k;
    let lam = lambdas[li2];
    let dl = (-(v - c.rest) - alpha * lam) / (denom + alpha);
    lambdas[li2] = lam + dl;
    for (var m = 0u; m < cnt; m = m + 1u) {
        let p = ids[m];
        add_pos(p, g[m] * (dl * ws[m]), ws[m]);
    }
}

fn solve_angle_k(k: u32) {
    let c = angles[k];
    if (is_dead(c.a) || is_dead(c.b) || is_dead(c.c)) { return; }
    let cl = kindb[c.a] | kindb[c.b] | kindb[c.c];
    if (!restricao_ativa(cl)) { return; }
    let u = pos[c.a].xyz - pos[c.b].xyz;
    let v = pos[c.c].xyz - pos[c.b].xyz;
    let lu = length(u);
    let lv = length(v);
    if (lu < 1e-9 || lv < 1e-9) { return; }
    let un = u / lu;
    let vn = v / lv;
    let cs = clamp(dot(un, vn), -1.0, 1.0);
    let theta = acos(cs);
    var tgt = 0.0;
    if (theta < c.min_angle) {
        tgt = c.min_angle;
    } else if (theta > c.max_angle) {
        tgt = c.max_angle;
    } else {
        return;
    }
    let sn = max(sqrt(max(1.0 - cs * cs, 0.0)), 1e-3);
    let ga = -(vn - un * cs) / (lu * sn);
    let gc = -(un - vn * cs) / (lv * sn);
    let gb = -(ga + gc);
    let w_a = wa(c.a);
    let w_b = wa(c.b);
    let w_c = wa(c.c);
    let denom = w_a * dot(ga, ga) + w_b * dot(gb, gb) + w_c * dot(gc, gc);
    let h = h_de(cl);
    let alpha = max(c.compliance, 0.0) / (h * h);
    if (!(c.compliance < COMPLIANCE_OFF)) { return; }
    if (denom + alpha <= 1e-20) { return; }
    let li2 = P.lam_off.y + k;
    let lam = lambdas[li2];
    let dl = (-(theta - tgt) - alpha * lam) / (denom + alpha);
    lambdas[li2] = lam + dl;
    add_pos(c.a, ga * (dl * w_a), w_a);
    add_pos(c.b, gb * (dl * w_b), w_b);
    add_pos(c.c, gc * (dl * w_c), w_c);
}

fn solve_pin_k(k: u32) {
    let c = pins[k];
    let i = c.particle;
    if (is_dead(i)) { return; }
    let cl = kindb[i];
    if (!restricao_ativa(cl)) { return; }
    let wi = wa(i);
    let d = pos[i].xyz - c.tgt.xyz;
    let l = length(d);
    if (l < 1e-9 || wi <= 0.0) { return; }
    let h = h_de(cl);
    let alpha = max(c.tgt.w, 0.0) / (h * h);
    if (!(c.tgt.w < COMPLIANCE_OFF)) { return; }
    let li2 = P.lam_off.z + k;
    let lam = lambdas[li2];
    let dl = (-l - alpha * lam) / (wi + alpha);
    lambdas[li2] = lam + dl;
    add_pos(i, (d / l) * (dl * wi), wi);
}

// ---- músculos (modelo de Hill) ----
fn hill_fl(l_norm: f32) -> f32 {
    let x = (l_norm - 1.0) / MUSCLE_FL_WIDTH;
    return exp(-x * x);
}

fn hill_fv(v_norm: f32) -> f32 {
    if (v_norm <= 0.0) {
        let v = max(v_norm, -1.0);
        return max((1.0 + v) / (1.0 - v / MUSCLE_AF), 0.0);
    }
    return 1.0 + (MUSCLE_FV_ECC - 1.0) * v_norm / (v_norm + 0.18);
}

fn hill_fp(l_norm: f32) -> f32 {
    if (l_norm <= 1.0) { return 0.0; }
    let x = min((l_norm - 1.0) / MUSCLE_E0, 3.0);
    return (exp(MUSCLE_KPE * x) - 1.0) / (exp(MUSCLE_KPE) - 1.0);
}

// solver/muscle.rs::calc_muscle
fn musculo_calc(k: u32) -> Saida {
    var s = Saida(vec3<f32>(0.0), vec3<f32>(0.0), 0.0);
    let m = muscles[k];
    let a = m.a;
    let b = m.b;
    if (is_dead(a) || is_dead(b)) { return s; }
    let cl = kindb[a] | kindb[b];
    if (!restricao_ativa(cl)) { return s; }
    let h = h_de(cl);
    let w_a = wa(a);
    let w_b = wa(b);
    let wsum = w_a * parte_a(m.partes) + w_b * parte_b(m.partes);
    let d = pos[a].xyz - pos[b].xyz;
    let l = length(d);
    let lp = length(prev[a].xyz - prev[b].xyz);
    if (l < 1e-9) {
        muscles[k].length = l;
        return s;
    }
    let n = d / l;
    // força máxima de Hill
    let slack = clamp(m.slack, 0.0, m.optimal * 0.99);
    let fiber_opt = max(m.optimal - slack, 1e-6);
    let l_norm = (l - slack) / fiber_opt;
    let v_len = dot(vel[a].xyz - vel[b].xyz, n);
    let v_norm = v_len / (MUSCLE_VMAX * fiber_opt);
    let act = clamp(m.activation, 0.0, 1.0);
    let fmax = max(m.max_force, 0.0);
    let f_lim = act * fmax * hill_fl(l_norm) * hill_fv(v_norm) + fmax * hill_fp(l_norm);
    let h2 = h * h;
    let li2 = P.lam_off.w + k;
    var lam = lambdas[li2];
    if (wsum > 0.0) {
        let tgt = (m.optimal - slack) * (1.0 - act * clamp(m.max_contraction, 0.0, 0.95)) + slack;
        let cval = l - tgt;
        let lam_new = clamp(lam - cval / wsum, -f_lim * h2, 0.0);
        let dl = lam_new - lam;
        lam = lam_new;
        s.a = n * (dl * w_a);
        s.b = -(n * (dl * w_b));
        let l2 = length(d + s.a - s.b);
        let dlen = l2 - lp;
        let kd = wsum * max(m.damping, 0.0) * h;
        let corr = -dlen * kd / (1.0 + kd);
        s.a = s.a + n * (corr * w_a / wsum);
        s.b = s.b - n * (corr * w_b / wsum);
    }
    lambdas[li2] = lam;
    let damp = max(m.damping, 0.0) * max(v_len, 0.0);
    muscles[k].tension = -lam / h2 + damp;
    muscles[k].length = length(d + s.a - s.b);
    return s;
}

@compute @workgroup_size(WG)
fn k_muscle(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let li = lin_id(gid, nwg);
    if (li >= R.dc) { return; }
    let k = R.ds + li;
    let s = musculo_calc(k);
    let a = muscles[k].a;
    let b = muscles[k].b;
    add_pos(a, s.a, wa(a));
    add_pos(b, s.b, wa(b));
}

// sobra da coloração (solver/distance.rs::solve_sobra): todas as correções com as posições atuais...
@compute @workgroup_size(WG)
fn k_sobra_dist(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let li = lin_id(gid, nwg);
    if (li >= R.dc) { return; }
    let k = R.ds + li;
    let s = distancia_calc(k);
    sobra_out[k * 2u] = vec4<f32>(s.a, s.dano);
    sobra_out[k * 2u + 1u] = vec4<f32>(s.b, s.dano);
}

@compute @workgroup_size(WG)
fn k_sobra_mus(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let li = lin_id(gid, nwg);
    if (li >= R.dc) { return; }
    let k = R.ds + li;
    let s = musculo_calc(k);
    sobra_out[k * 2u] = vec4<f32>(s.a, 0.0);
    sobra_out[k * 2u + 1u] = vec4<f32>(s.b, 0.0);
}

// ... e cada partícula soma as suas, em ordem de restrição
@compute @workgroup_size(WG)
fn k_sobra_somar(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let li = lin_id(gid, nwg);
    if (li >= R.dc) { return; }
    let e = sobra_part[R.ds + li];
    var t = vec4<f32>(0.0);
    for (var q = e.y; q < e.z; q = q + 1u) {
        t = t + sobra_out[sobra_ent[q]];
    }
    add_pos(e.x, t.xyz, wa(e.x));
    if (t.w > 0.0) { add_damage(e.x, t.w); }
}

// todas as restrições de uma cor num só despacho: as primeiras `dc` threads resolvem
// distâncias, depois volumes, ângulos e pinos (as faixas vêm de `R`)
@compute @workgroup_size(WG)
fn k_color(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    var t = lin_id(gid, nwg);
    if (t < R.dc) {
        solve_distance_k(R.ds + t);
        return;
    }
    t = t - R.dc;
    if (t < R.vc) {
        solve_volume_k(R.vs + t);
        return;
    }
    t = t - R.vc;
    if (t < R.ac) {
        solve_angle_k(R.as_ + t);
        return;
    }
    t = t - R.ac;
    if (t < R.pc) {
        solve_pin_k(R.ps + t);
    }
}
