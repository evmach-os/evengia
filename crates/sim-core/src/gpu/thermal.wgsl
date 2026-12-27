// Calor e umidade (solver/thermal.rs): fluxos por par juntados por partícula (antissimétricos bit a
// bit: conservam energia e massa de água), troca com o ambiente e evaporação.

// líquido de verdade (não um granular que escoa)
fn puro(k: u32) -> bool {
    return (k & (K_LIQUID | K_GRANULAR)) == K_LIQUID;
}

// água que o absorvente `s` tira do líquido `l` num passo, kg (a mesma conta dos dois lados)
fn molhar(s: u32, l: u32, massa_s: f32, a: f32) -> f32 {
    if (pd[l].inv_mass <= 0.0 || pd[l].radius <= WETTING_MIN_RADIUS * pd[s].radius) { return 0.0; }
    let f = min(WETTING_RATE * P.dt, 1.0) * clamp(pd[l].moisture, 0.0, 1.0)
        * max(a - pd[s].moisture, 0.0) * WATER_FRACTION * massa_s;
    return min(f, WETTING_MAX_FRACTION / pd[l].inv_mass);
}

@compute @workgroup_size(WG)
fn k_thermal_gather(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let ki = kindb[i];
    therm[i] = vec2<f32>(0.0);
    if ((ki & (K_GRID | K_SLEEP)) != K_GRID) { return; }
    let dt = P.dt;
    let mi = mat_of(pd[i].material);
    let ri = pd[i].radius;
    let massa_i = thermal_mass(pd[i].inv_mass, ri, mi.density);
    let ci = massa_i * max(mi.specific_heat, 1.0);
    let ti = pd[i].temperature;
    let ai = clamp(mi.absorption, 0.0, 1.0);
    let wi = pd[i].moisture;
    var si = 0.0;
    if (ai > 0.0) { si = wi / ai; }
    let puro_i = puro(ki);
    let xi = pos[i].xyz;
    var de = 0.0;
    var dw = 0.0;
    let base = neighbors_start(i);
    let c0 = nbr_count[i];
    let cnt = c0 + atomicLoad(&ext[i].n);
    let eo = ext[i].off - c0;
    for (var q = 0u; q < cnt; q = q + 1u) {
        let j = vizinha(base, c0, eo, q);
        let rj = pd[j].radius;
        let range = (ri + rj) * INTERACTION_FACTOR;
        let dd = xi - pos[j].xyz;
        let d2 = dot(dd, dd);
        if (d2 >= range * range) { continue; }
        let mj = mat_of(pd[j].material);
        let kj = kindb[j];
        let aj = clamp(mj.absorption, 0.0, 1.0);
        let puro_j = puro(kj);
        if ((kj & K_SLEEP) != 0u) {
            // não há troca com quem dorme; diferença grande a acorda
            var sj = si;
            if (aj > 0.0) { sj = pd[j].moisture / aj; }
            var molha = false;
            // a estrutura que dorme se molha e troca calor dormindo, na CPU (solver/thermal.rs::trocar)
            if (!puro_j && aj > 0.0 && !ligada(j)) {
                if (puro_i) {
                    molha = wi > 0.0 && 1.0 - sj > WAKE_MOISTURE;
                } else {
                    molha = ai > 0.0 && abs(sj - si) > WAKE_MOISTURE;
                }
            }
            if (molha || abs(pd[j].temperature - ti) > WAKE_HEAT) { atomicStore(&wake[j], 1u); }
            continue;
        }
        let dist = max(sqrt(d2), 0.5 * (ri + rj));
        let massa_j = thermal_mass(pd[j].inv_mass, rj, mj.density);
        let kic = max(mi.conductivity, 0.0);
        let kjc = max(mj.conductivity, 0.0);
        if (kic + kjc > 0.0) {
            let k = 2.0 * kic * kjc / (kic + kjc);
            let rmin = min(ri, rj);
            let g = k * PI * rmin * rmin / dist;
            let cj = massa_j * max(mj.specific_heat, 1.0);
            let ceq = ci * cj / (ci + cj);
            let frac = min(1.0 - exp(-g * dt / ceq), THERMAL_MAX_FRACTION);
            de = de + (pd[j].temperature - ti) * ceq * frac;
        }
        if (!puro_i && !puro_j) {
            if (ai > 0.0 && aj > 0.0) {
                let sj = pd[j].moisture / aj;
                let cap = min(ai * massa_i, aj * massa_j) * WATER_FRACTION;
                dw = dw + (sj - si) * cap * min(MOISTURE_DIFFUSION * dt, 0.25);
            }
        } else if (!puro_i && ai > 0.0) {
            dw = dw + molhar(i, j, massa_i, ai);
        } else if (puro_i && !puro_j && aj > 0.0) {
            dw = dw - molhar(j, i, massa_j, aj);
        }
    }
    therm[i] = vec2<f32>(de, dw);
}

@compute @workgroup_size(WG)
fn k_thermal_apply(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let ki = kindb[i];
    // quem dorme troca só com o ambiente, na CPU (solver/thermal.rs::dormentes)
    if (is_dead(i) || (ki & K_SLEEP) != 0u) { return; }
    let mi = mat_of(pd[i].material);
    let calor = max(mi.specific_heat, 1.0);
    let massa = thermal_mass(pd[i].inv_mass, pd[i].radius, mi.density);
    let tr = therm[i];
    var tn = pd[i].temperature + tr.x / (massa * calor);
    var mn = pd[i].moisture;
    let liquido = puro(ki);
    if (liquido) {
        if (tr.y < 0.0 && pd[i].inv_mass > 0.0) {
            // a gota encolhe com a mesma densidade
            let q = max(1.0 + tr.y * pd[i].inv_mass, 0.1);
            pd[i].inv_mass = pd[i].inv_mass / q;
            pd[i].radius = pd[i].radius * pow(q, 1.0 / 3.0);
        }
    } else {
        mn = mn + tr.y / (WATER_FRACTION * massa);
    }
    let r = pd[i].radius;
    let exch = max(P.ambient.y, 0.0);
    let dt = P.dt;
    if (exch > 0.0) {
        var hc = H_CONV;
        if ((ki & K_GAS) != 0u) { hc = H_CONV_GAS; }
        let k = hc * exch * (4.0 * PI * r * r) / (massa * calor);
        tn = P.ambient.x + (tn - P.ambient.x) * exp(-k * dt);
    }
    if (!liquido) {
        mn = clamp(mn, 0.0, clamp(mi.absorption, 0.0, 1.0));
        if (mn > 0.0 && exch > 0.0) {
            let hum = clamp(P.ambient.z, 0.0, 1.0);
            let rate = EVAP_BASE * (1.0 - hum) + EVAP_HEAT * (max(tn - 20.0, 0.0) / 80.0);
            let ev = min(rate * dt, 1.0) * mn;
            mn = mn - ev;
            tn = tn - LATENT_HEAT * ev * WATER_FRACTION / calor;
        }
    }
    pd[i].temperature = tn;
    pd[i].moisture = mn;
}
