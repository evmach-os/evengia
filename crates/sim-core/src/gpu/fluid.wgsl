// Position Based Fluids (solver/fluid.rs): densidade e λ por partícula, correção de posição.

// densidade (w) e gradiente (xyz) que os colisores em volta dão ao líquido (fluid.rs::contorno)
fn contorno(x: vec3<f32>, r: f32, h: f32, sala: u32) -> vec4<f32> {
    let alcance = (FLUID_KERNEL_FACTOR - 1.0) * r;
    var soma = vec4<f32>(0.0);
    var normais: array<vec3<f32>, 3>;
    var n = 0u;
    for (var k = 0u; k < P.n_colliders + P.extra.x; k = k + 1u) {
        var c = cols[k];
        if (c.sala != sala) { continue; }
        if (k >= P.n_colliders) {
            c = col_em(c, ctrl.t + h);
        } else if (col_longe(c, x, x, alcance)) {
            continue;
        }
        let s = collider_sdf(c, x);
        if (s.x >= alcance) { continue; }
        let w = camada_fantasma(s.x, r);
        if (w.x <= 0.0) { continue; }
        var novo = 1.0;
        for (var m = 0u; m < n; m = m + 1u) {
            novo = min(novo, 1.0 - clamp(dot(normais[m], s.yzw), 0.0, 1.0));
        }
        soma = soma + vec4<f32>(s.yzw * w.y, w.x) * novo;
        if (n < 3u) {
            normais[n] = s.yzw;
            n = n + 1u;
        }
    }
    return soma;
}

@compute @workgroup_size(WG)
fn k_pbf_lambda(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    pbf_lambda[i] = 0.0;
    // o gradiente do contorno fica em `delta` até a correção de posição
    delta[i] = vec4<f32>(0.0);
    let ki = kindb[i];
    // quem não se move neste subpasso não precisa de λ (a correção dela não é aplicada)
    if ((ki & (K_LIQUID | K_GRID | K_SLEEP)) != (K_LIQUID | K_GRID) || wa(i) <= 0.0) { return; }
    let xi = pos[i].xyz;
    let ri = pd[i].radius;
    let mi = pmass(pd[i].inv_mass);
    let s_i = fluid_rest(ri);
    var rho = poly6(0.0, FLUID_KERNEL_FACTOR * ri) / s_i;
    let borda = contorno(xi, ri, h_de(ki), pd[i].sala);
    rho = rho + borda.w;
    delta[i] = borda;
    var grad_i = borda.xyz;
    var sum_g2 = 0.0;
    let base = neighbors_start(i);
    let c0 = nbr_count[i];
    let cnt = c0 + atomicLoad(&ext[i].n);
    let eo = ext[i].off - c0;
    for (var q = 0u; q < cnt; q = q + 1u) {
        let j = vizinha(base, c0, eo, q);
        let kj = kindb[j];
        var weight = 0.0;
        if ((kj & K_LIQUID) != 0u) {
            weight = pmass(pd[j].inv_mass) / mi;
        } else if ((kj & K_GAS) == 0u && pair_kind(ki, kj, pd[i].body, pd[j].body) == PAIR_CONTACT) {
            weight = peso_solido(ri, pd[j].radius);
        } else {
            continue;
        }
        let hk = pair_kernel(ri, pd[j].radius);
        let d = xi - pos[j].xyz;
        let r2 = dot(d, d);
        if (r2 >= hk * hk) { continue; }
        rho = rho + weight * poly6(r2, hk) / s_i;
        let r = sqrt(r2);
        if (r > 1e-9 * hk) {
            let g = d * (weight * spiky_grad(r, hk) / (s_i * r));
            grad_i = grad_i + g;
            if ((kj & K_LIQUID) != 0u) {
                sum_g2 = sum_g2 + wa(j) * dot(g, g);
            }
        }
    }
    density[i] = rho;
    let cval = rho - 1.0;
    let wi = wa(i);
    if (cval <= 0.0 || wi <= 0.0) { return; }
    let denom = wi * dot(grad_i, grad_i) + sum_g2 + PBF_RELAXATION * wi * fluid_grad_scale(ri);
    if (denom > 0.0) {
        pbf_lambda[i] = -cval / denom;
    }
}

@compute @workgroup_size(WG)
fn k_pbf_delta(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let ki = kindb[i];
    let wi = wa(i);
    if ((ki & K_LIQUID) == 0u || (ki & K_GRID) == 0u || wi <= 0.0) {
        delta[i] = vec4<f32>(0.0);
        return;
    }
    let xi = pos[i].xyz;
    let ri = pd[i].radius;
    let mi = pmass(pd[i].inv_mass);
    let s_i = fluid_rest(ri);
    let g_i = fluid_grad_scale(ri);
    let li = pbf_lambda[i];
    // tensão superficial só na superfície (ver LIQUID_COHESION em solver/params.rs)
    let sup_i = clamp((1.0 - density[i]) / LIQUID_SURFACE_DENSITY, 0.0, 1.0);
    let rh_i = rheo_at(mat_of(pd[i].material), pd[i].moisture);
    let coh_i = rh_i.x * sup_i * capilar(ri);
    let el_i = rh_i.w;
    // filme raso com algo sólido embaixo (fluid.rs)
    var filme = 0.0;
    if (any(delta[i].xyz != vec3<f32>(0.0)) && el_i <= 0.0
        && rheo_yield_at(mat_of(pd[i].material), pd[i].moisture) <= 0.0) {
        let h = h_de(ki);
        let raso = clamp((FILM_DENSITY - density[i]) / LIQUID_SURFACE_DENSITY, 0.0, 1.0);
        filme = raso * FILM_PULL * max(dot(P.gravity.xyz, normalize(delta[i].xyz)), 0.0) * h * h / ri;
    }
    var acc = delta[i].xyz * li;
    var coh = vec3<f32>(0.0);
    let base = neighbors_start(i);
    let c0 = nbr_count[i];
    let cnt = c0 + atomicLoad(&ext[i].n);
    let eo = ext[i].off - c0;
    for (var q = 0u; q < cnt; q = q + 1u) {
        let j = vizinha(base, c0, eo, q);
        let kj = kindb[j];
        let liquid_j = (kj & K_LIQUID) != 0u;
        if (!liquid_j && ((kj & K_GAS) != 0u || pair_kind(ki, kj, pd[i].body, pd[j].body) != PAIR_CONTACT)) {
            continue;
        }
        let rj = pd[j].radius;
        let hk = pair_kernel(ri, rj);
        let d = xi - pos[j].xyz;
        let r2 = dot(d, d);
        if (r2 >= hk * hk) { continue; }
        let r = sqrt(r2);
        if (r <= 1e-9 * hk) { continue; }
        let gw = d * (spiky_grad(r, hk) / r);
        var coef = 0.0;
        if (liquid_j) {
            let mj = pmass(pd[j].inv_mass);
            let s_j = fluid_rest(rj);
            let dq = PBF_SCORR_DQ * hk;
            let wq = poly6(r2, hk) / poly6(dq * dq, hk);
            let wq2 = wq * wq;
            let scorr = -PBF_SCORR_K * wq2 * wq2 / (wi * g_i);
            let rs = ri + rj;
            let share = wi / max(wi + wa(j), 1e-12);
            let folga = max(r - rs * FILM_REST, 0.0) + min(r - rs, 0.0);
            coh = coh - d * (folga / r * filme * share);
            if (r > rs) {
                let rh_j = rheo_at(mat_of(pd[j].material), pd[j].moisture);
                // tensão superficial (superfície, alcance curto) + elasticidade (volume);
                // frações por SHAPE_REF_DT convertidas para o subpasso (ver fluid.rs)
                var cc = 0.0;
                if (coh_i > 0.0 && r < rs * INTERACTION_FACTOR) {
                    cc = cc + 0.5 * (coh_i + rh_j.x * capilar(rj)) * LIQUID_COHESION;
                }
                if (el_i > 0.0) {
                    cc = cc + 0.5 * (el_i + rh_j.w) * LIQUID_ELASTICITY;
                }
                if (cc > 0.0) {
                    let kc = 1.0 - pow(1.0 - cc, h_de(ki) / SHAPE_REF_DT);
                    coh = coh - d * ((r - rs) / r * kc * share);
                }
            }
            // a vizinha que dorme responde com a mesma pressão (fluid.rs)
            let lj = select(pbf_lambda[j], li, (kj & K_SLEEP) != 0u);
            coef = (li + scorr) * (mj / mi) / s_i + lj * (mi / mj) / s_j;
        } else {
            coef = li * peso_solido(ri, rj) / s_i;
        }
        acc = acc + gw * coef;
    }
    delta[i] = vec4<f32>(acc * wi + coh, 0.0);
}

@compute @workgroup_size(WG)
fn k_pbf_apply(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    if ((kindb[i] & K_LIQUID) == 0u || wa(i) <= 0.0) { return; }
    let x0 = pos[i].xyz;
    var x = x0 + delta[i].xyz;
    // tira dos colisores o que a pressão empurrou para dentro deles, sem atrito
    if ((kindb[i] & K_GRID) != 0u) { x = colidir(i, x, 0.0); }
    if (P.dim2 != 0u) { x.z = P.plane_z; }
    pos[i] = vec4<f32>(x, 0.0);
    // o que passa do que a pressão pode acelerar só muda a posição (fluid.rs)
    let h = h_de(kindb[i]);
    let d = x - x0;
    let teto = length(x0 - prev[i].xyz) + PBF_MAX_ACCEL * max(length(P.gravity.xyz), 1.0) * h * h;
    let l = length(d);
    if (l > teto) { prev[i] = vec4<f32>(prev[i].xyz + d * (1.0 - teto / l), prev[i].w); }
}
