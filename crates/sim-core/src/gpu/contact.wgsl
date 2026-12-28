// Contatos partícula-partícula em duas passadas (contagem e correção com escala simétrica) e
// colisores estáticos (solver/contact.rs).

// fração da penetração que `i` desfaz, por divisão de massa (solver/contact.rs::pair_share)
fn pair_share(wi: f32, wj: f32, ni: u32, nj: u32) -> f32 {
    let dividido = CONTACT_OMEGA / (wi * f32(max(ni, 1u)) + wj * f32(max(nj, 1u)));
    return wi * min(dividido, 1.0 / (wi + wj));
}

fn cohesion_pull(dist: f32, r_sum: f32, coh: f32, share: f32) -> f32 {
    return (dist - r_sum) * coh * GRANULAR_COHESION * share;
}

@compute @workgroup_size(WG)
fn k_contact_count(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let ki = kindb[i];
    let wi = wa(i);
    var n = 0u;
    if ((ki & K_GRID) != 0u && wi > 0.0) {
        let xi = pos[i].xyz;
        let ri = pd[i].radius;
        let base = neighbors_start(i);
        let c0 = nbr_count[i];
        let cnt = c0 + atomicLoad(&ext[i].n);
        let eo = ext[i].off - c0;
        for (var q = 0u; q < cnt; q = q + 1u) {
            let j = vizinha(base, c0, eo, q);
            let kj = kindb[j];
            if (pair_kind(ki, kj, pd[i].body, pd[j].body) != PAIR_CONTACT) { continue; }
            let rsum = ri + pd[j].radius;
            let dd = xi - pos[j].xyz;
            let dist2 = dot(dd, dd);
            if (dist2 < rsum * rsum) {
                n = n + 1u;
            } else if ((ki & kj & K_GRANULAR) != 0u) {
                let range = rsum * INTERACTION_FACTOR;
                if (dist2 < range * range) {
                    let coh = 0.5 * (effective_cohesion(mat_of(pd[i].material), pd[i].moisture)
                        + effective_cohesion(mat_of(pd[j].material), pd[j].moisture));
                    if (coh > 0.0) { n = n + 1u; }
                }
            }
        }
    }
    ccount[i] = n;
    if (n > 0u) { atomicAdd(&ctrl.contatos, n); }
}

// o par é de sólidos de corpos diferentes (solver/contact.rs)
fn entre_corpos(i: u32, j: u32, ki: u32, kj: u32) -> bool {
    return ((ki | kj) & (K_LIQUID | K_GAS | K_GRANULAR)) == 0u && (pd[i].body != pd[j].body || pd[i].body == 0u);
}

// o par já começou o subpasso sobreposto em mais que `parte` do raio menor
fn sobrepostos(i: u32, j: u32, parte: f32) -> bool {
    let a = pd[i].radius;
    let b = pd[j].radius;
    return a + b - distance(prev[i].xyz, prev[j].xyz) > parte * min(a, b);
}

fn ja_sobrepostos(i: u32, j: u32) -> bool {
    return sobrepostos(i, j, SAIU);
}

// o par é de sólidos do mesmo corpo
fn do_mesmo_corpo(i: u32, j: u32, ki: u32, kj: u32) -> bool {
    return ((ki | kj) & (K_LIQUID | K_GAS | K_GRANULAR)) == 0u && pd[i].body == pd[j].body && pd[i].body != 0u;
}

fn mesmo_grupo(i: u32, j: u32) -> bool {
    return group_of[i] != NONE_U && group_of[i] == group_of[j];
}

// um dos dois foi posto dentro do outro; batida não conta
fn postos_dentro(i: u32, j: u32, ki: u32, kj: u32) -> bool {
    let a = pd[i].flags;
    let b = pd[j].flags;
    if (!entre_corpos(i, j, ki, kj)) {
        if (!do_mesmo_corpo(i, j, ki, kj)) { return false; }
        if (mesmo_grupo(i, j)) {
            return (pd[i].solta & pd[j].solta & 2u) != 0u && sobrepostos(i, j, PECA_DENTRO);
        }
        return ((a | b) & F_ENTRE) != 0u && ja_sobrepostos(i, j);
    }
    if (((a | b) & F_ENTRE) != 0u) { return true; }
    return ((a & F_POSTA) == F_POSTA || (b & F_POSTA) == F_POSTA) && ja_sobrepostos(i, j);
}

@compute @workgroup_size(WG)
fn k_contact_delta(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let ki = kindb[i];
    delta[i] = vec4<f32>(0.0);
    let wi = wa(i);
    // uma cinemática não é corrigida, mas acorda quem ela empurra
    if ((ki & (K_GRID | K_SLEEP)) != K_GRID || (wi <= 0.0 && (ki & K_KINEMATIC) == 0u)) { return; }
    var d = vec3<f32>(0.0);
    let xi = pos[i].xyz;
    let ri = pd[i].radius;
    let mi = mat_of(pd[i].material);
    let dxi = xi - prev[i].xyz;
    let ni = ccount[i];
    let base = neighbors_start(i);
    let c0 = nbr_count[i];
    let cnt = c0 + atomicLoad(&ext[i].n);
    let eo = ext[i].off - c0;
    for (var q = 0u; q < cnt; q = q + 1u) {
        let j = vizinha(base, c0, eo, q);
        let kj = kindb[j];
        // sem par de contato, só interessa quem dorme (pode acordar)
        let pk = pair_kind(ki, kj, pd[i].body, pd[j].body);
        if (pk == PAIR_NONE && (kj & K_SLEEP) == 0u) { continue; }
        let rj = pd[j].radius;
        let rsum = ri + rj;
        let range = rsum * INTERACTION_FACTOR;
        let dv = xi - pos[j].xyz;
        let dist2 = dot(dv, dv);
        if (dist2 >= range * range) { continue; }
        let dist = sqrt(dist2);
        var n = fallback_normal(i, j);
        if (dist > 1e-6 * rsum) { n = dv / dist; }
        // numa poça as vizinhas não se encostam: a que escorre acorda até onde a lista alcança
        let toca = select(1.0 + 2.0 * CONTACT_SLOP, INTERACTION_FACTOR, (ki & kj & K_LIQUID) != 0u);
        if ((kj & K_SLEEP) != 0u && dist < rsum * toca) {
            let depressa = -dot(vel[i].xyz, n) > P.ambient.w;
            // grão, pedra ou gota que bate numa estrutura: quem decide é o impulso, na CPU (sono.rs)
            let solta = solta_em_ligada(i, j);
            let bate = depressa && !solta;
            let afunda = pk == PAIR_CONTACT && !(solta && depressa)
                && rsum - dist > WAKE_PENETRATION * min(ri, rj);
            // o apoio de quem dorme em cima está saindo do lugar
            // (num líquido, qualquer vizinha que escorre abre espaço)
            let pinga = solta && (ki & K_LIQUID) != 0u && density[i] < 1.0 - LIQUID_SURFACE_DENSITY;
            let apoio = !pinga && (dot(n, P.gravity.xyz) > 0.3 * length(P.gravity.xyz) || (kj & K_LIQUID) != 0u)
                && length(vel[i].xyz) > 2.0 * P.fluid.w;
            if (bate || afunda || apoio) { atomicStore(&wake[j], 1u); }
            // a água que dorme só responde no passo seguinte (solver/contact.rs)
            if (bate && (kj & K_LIQUID) != 0u) { continue; }
        }
        if (pk == PAIR_NONE || wi <= 0.0) { continue; }
        let wj = wa(j);
        if (pk == PAIR_GAS) {
            d = d + n * ((range - dist) * GAS_REPULSION * (wi / (wi + wj)));
            continue;
        }
        let s = pair_share(wi, wj, ni, ccount[j]);
        if (dist < rsum) {
            let dx = dxi - (pos[j].xyz - prev[j].xyz);
            let dn = dot(dx, n);
            let pen = rsum - dist;
            let mj = mat_of(pd[j].material);
            // quem foi posto dentro de outro se afasta devagar; o atrito segue o da sobreposição inteira
            // (solver/contact.rs)
            var empurra = pen;
            if (postos_dentro(i, j, ki, kj)) {
                let antes = dot(vel[i].xyz - vel[j].xyz, n);
                let abre = max(max(antes, -0.5 * (mi.restitution + mj.restitution) * antes), DEPENETRATION_SPEED);
                empurra = min(pen, max(abre * min(h_de(ki), h_de(kj)) - dn, 0.0));
            }
            d = d + n * (empurra * s);
            let mu_k = pair_friction(particle_mu(mi, pd[i].moisture), particle_mu(mj, pd[j].moisture), ((ki | kj) & K_LIQUID) != 0u);
            let mu_s = mu_k * STATIC_FRICTION_FACTOR;
            let dt = dx - n * dn;
            let tl = length(dt);
            if (tl > 1e-12) {
                if (tl < mu_s * pen) {
                    d = d - dt * s;
                } else {
                    d = d - dt * (min(mu_k * pen / tl, 1.0) * s);
                }
            }
        } else if ((ki & kj & K_GRANULAR) != 0u) {
            let mj = mat_of(pd[j].material);
            let coh = 0.5 * (effective_cohesion(mi, pd[i].moisture) + effective_cohesion(mj, pd[j].moisture));
            if (coh > 0.0) {
                d = d - n * cohesion_pull(dist, rsum, coh, s);
            }
        }
    }
    delta[i] = vec4<f32>(d, 0.0);
}

@compute @workgroup_size(WG)
fn k_contact_apply(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    if (wa(i) <= 0.0) { return; }
    var x = pos[i].xyz + delta[i].xyz;
    var sobra = vec3<f32>(0.0);
    if ((kindb[i] & K_GRID) != 0u) {
        x = colidir(i, x, particle_mu(mat_of(pd[i].material), pd[i].moisture));
        sobra = firme;
    }
    if (P.dim2 != 0u) { x.z = P.plane_z; }
    // o atrito que sobrou vai até o fim do subpasso nos `w` livres (k_vel_segura)
    pos[i] = vec4<f32>(x, sobra.x);
    prev[i].w = sobra.y;
    vel[i].w = sobra.z;
}
