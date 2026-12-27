// Controle do passo: início (alvos cinemáticos, explosões, classes, CFL), subpassos ativos e
// fim do passo (alvos, acordar, limites). Espelha solver/forces.rs::begin_step,
// solver/mod.rs::prepare_step/choose_substeps e solver/events.rs.

@compute @workgroup_size(1)
fn k_ctrl_reset() {
    atomicStore(&ctrl.vmax_bits, 0u);
    atomicStore(&ctrl.vmaxr_bits, 0u);
    atomicStore(&ctrl.moved, 0u);
    atomicStore(&ctrl.grupos, 0u);
    atomicStore(&ctrl.contatos, 0u);
    atomicStore(&ctrl.estouro, 0u);
    atomicStore(&ctrl.estouro_agora, 0u);
    atomicStore(&ctrl.nan, 0u);
    atomicStore(&ctrl.dens_soma, 0u);
    atomicStore(&ctrl.dens_n, 0u);
    atomicStore(&ctrl.dens_max, 0u);
    ctrl.grid_builds = 0u;
    ctrl.internas = 0u;
    ctrl.sub_index = 0u;
    ctrl.live = 0u;
}

@compute @workgroup_size(WG)
fn k_step_begin(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    var d = pd[i];
    var v = vel[i].xyz;
    if ((d.flags & F_DEAD) == 0u) {
        // alvo cinemático
        let t = kin[i];
        if (t.w > 0.5) {
            v = (t.xyz - pos[i].xyz) / max(P.dt, 1e-9);
        }
        // explosões (só no primeiro passo da execução)
        if (ctrl.blast != 0u && (d.flags & (F_FIXED | F_KINEMATIC)) == 0u && d.inv_mass > 0.0) {
            for (var k = 0u; k < P.n_blasts; k = k + 1u) {
                let b = blasts[k];
                let radius = b.center.w;
                if (radius <= 0.0) { continue; }
                let dd = pos[i].xyz - b.center.xyz;
                let l = length(dd);
                if (l >= radius) { continue; }
                var dir = vec3<f32>(0.0, 1.0, 0.0);
                if (l > 1e-6) { dir = dd / l; }
                let dv = dir * (b.strength.x * (1.0 - l / radius));
                v = v + dv;
                if ((d.flags & F_SLEEPING) != 0u && length(dv) > P.ambient.w) {
                    d.flags = d.flags & ~F_SLEEPING;
                }
            }
        }
        if (P.dim2 != 0u) { v.z = 0.0; }
        vel[i] = vec4<f32>(v, 0.0);
        pd[i].flags = d.flags;
    }
    // classes e inverso de massa efetivo do passo, com a histerese da fluidez
    let w = effective_w(d.flags, d.inv_mass);
    let mk = mat_of(d.material);
    let granular = mk.granular != 0u && d.phase == 0u;
    var lim = FLUIDITY_LIQUID;
    if ((d.flags & F_FLUIDA) != 0u) { lim = FLUIDITY_SOLID; }
    let fluida = granular && (d.flags & F_DEAD) == 0u && rheo_at(mk, d.moisture).z >= lim;
    d.flags = select(d.flags & ~F_FLUIDA, d.flags | F_FLUIDA, fluida);
    pd[i].flags = d.flags;
    wbuf[i] = w;
    var k = kind_of(d.flags, d.phase, mk.granular != 0u, fluida);
    if (d.rapida != 0u) { k = k | K_RAPIDA; }
    kindb[i] = k;
    atomicStore(&wake[i], 0u);
    impact[i] = vec4<f32>(0.0);
    density[i] = 0.0;
    let cinematica = (k & K_KINEMATIC) != 0u;
    if (w > 0.0 || cinematica) {
        // CFL por partícula: maior velocidade / raio (forces.rs::choose_substeps)
        var rc = d.radius;
        if ((d.flags & F_NO_SELF) != 0u) { rc = max(rc, CFL_BODY_MIN_RADIUS); }
        let q = bitcast<u32>(min(length(v), P.gravity.w) / max(rc, 1e-6));
        if (d.rapida != 0u || (cinematica && P.extra.w != 0u)) {
            atomicMax(&ctrl.vmaxr_bits, q);
        } else {
            atomicMax(&ctrl.vmax_bits, q);
        }
    }
}

@compute @workgroup_size(1)
fn k_choose_substeps() {
    let base = max(P.sub.x, 1u);
    var n = base;
    var taxa = max(P.extra.y, 1u);
    if ((P.opts & OPT_ADAPTIVE) != 0u) {
        // maior velocidade / raio entre as partículas (CFL de cada uma pelo próprio raio)
        let cap = f32(max(P.sub.y, base));
        let q = bitcast<f32>(atomicLoad(&ctrl.vmax_bits));
        n = u32(clamp(ceil(q * P.dt / CFL_FACTOR), f32(base), cap));
        if (P.extra.w != 0u) {
            let qr = bitcast<f32>(atomicLoad(&ctrl.vmaxr_bits));
            let nr = max(u32(min(ceil(qr * P.dt / CFL_FACTOR), cap)), max(P.extra.z, n));
            taxa = (nr + n - 1u) / n;
        }
    }
    ctrl.n_sub = n;
    ctrl.taxa = taxa;
    ctrl.h = P.dt / f32(n * taxa);
    ctrl.hl = ctrl.h * f32(taxa);
    ctrl.sub_index = 0u;
}

// marca a vaga de subpasso como ativa ou não e escreve os argumentos dos despachos indiretos
// da vaga (zero grupos quando inativa)
@compute @workgroup_size(1)
fn k_substep_begin() {
    let live = ctrl.sub_index < ctrl.n_sub * ctrl.taxa;
    ctrl.live = select(0u, 1u, live);
    ctrl.completo = select(0u, 1u, ctrl.sub_index % ctrl.taxa == 0u);
    ctrl.t = f32(ctrl.sub_index) * ctrl.h;
    ctrl.sub_index = ctrl.sub_index + 1u;
    if (live) { atomicStore(&ctrl.contatos, 0u); }
    for (var c = 0u; c < P.counts3.x; c = c + 1u) {
        if (live) {
            ind[c * 3u] = ind_base[c * 3u];
            ind[c * 3u + 1u] = ind_base[c * 3u + 1u];
        } else {
            ind[c * 3u] = 0u;
            ind[c * 3u + 1u] = 1u;
        }
        ind[c * 3u + 2u] = 1u;
    }
    // os grupos que dormem ficam fora
    let grupos = atomicLoad(&ctrl.grupos);
    if (live && grupos < P.n_groups) {
        ind[GRUPOS_CLASS * 3u] = min(grupos, DISPATCH_X);
        ind[GRUPOS_CLASS * 3u + 1u] = max(1u, (grupos + DISPATCH_X - 1u) / DISPATCH_X);
    }
}

@compute @workgroup_size(WG)
fn k_lambda_reset(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.counts2.z) { return; }
    lambdas[i] = 0.0;
}

// fim do passo: alvos cinemáticos chegam e param; pedidos de acordar
@compute @workgroup_size(WG)
fn k_step_end(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    if (is_dead(i)) { return; }
    let t = kin[i];
    if (t.w > 0.5) {
        pos[i] = vec4<f32>(t.xyz, 0.0);
        prev[i] = vec4<f32>(t.xyz, 0.0);
        vel[i] = vec4<f32>(0.0);
        kin[i] = vec4<f32>(0.0);
    }
    if (atomicLoad(&wake[i]) != 0u) {
        pd[i].flags = pd[i].flags & ~F_SLEEPING;
    }
    // estatística da densidade dos líquidos (solver/fluid.rs::density_stats)
    let rho = density[i];
    if ((kindb[i] & K_LIQUID) != 0u && rho > 0.0) {
        atomicAdd(&ctrl.dens_soma, u32(clamp(rho - 1.0, 0.0, 1.0) * 4096.0));
        atomicAdd(&ctrl.dens_n, 1u);
        atomicMax(&ctrl.dens_max, bitcast<u32>(rho));
    }
}

// grupo meio acordado acorda inteiro (um workgroup por grupo)
var<workgroup> wk_awake: atomic<u32>;
var<workgroup> wk_sleep: atomic<u32>;

@compute @workgroup_size(GROUP_WG)
fn k_group_wake(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let g = wid.x + wid.y * DISPATCH_X;
    if (g >= P.n_groups) { return; }
    let t = lid.x;
    if (t == 0u) {
        atomicStore(&wk_awake, 0u);
        atomicStore(&wk_sleep, 0u);
    }
    workgroupBarrier();
    let gr = groups[g];
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        // partícula presa não dorme nem conta (solver/events.rs)
        let f = pd[p].flags;
        let presa = (f & F_FIXED) != 0u || (pd[p].inv_mass <= 0.0 && (f & F_KINEMATIC) == 0u);
        if (!is_dead(p) && !presa) {
            if ((f & F_SLEEPING) != 0u) {
                atomicOr(&wk_sleep, 1u);
            } else {
                atomicOr(&wk_awake, 1u);
            }
        }
    }
    workgroupBarrier();
    let both = atomicLoad(&wk_awake) != 0u && atomicLoad(&wk_sleep) != 0u;
    if (both) {
        for (var k = t; k < gr.count; k = k + GROUP_WG) {
            let p = gparts[gr.start + k];
            pd[p].flags = pd[p].flags & ~F_SLEEPING;
        }
    }
}

// partículas fora dos limites do mundo morrem (a CPU remove as restrições no download)
@compute @workgroup_size(WG)
fn k_bounds(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = lin_id(gid, nwg);
    if (i >= P.n || (P.opts & OPT_BOUNDS) == 0u) { return; }
    if (is_dead(i)) { return; }
    let x = pos[i].xyz + P.salas[pd[i].sala].xyz;
    if (any(x < P.bmin.xyz) || any(x > P.bmax.xyz)) {
        pd[i].flags = F_DEAD;
        pd[i].inv_mass = 0.0;
        pd[i].body = 0u;
        vel[i] = vec4<f32>(0.0);
    }
}

@compute @workgroup_size(1)
fn k_step_finish() {
    ctrl.step = ctrl.step + 1u;
    ctrl.blast = 0u;
    ctrl.live = 0u;
    atomicMax(&ctrl.estouro, atomicLoad(&ctrl.estouro_agora));
}

// decide se a grade e as listas de vizinhos são refeitas neste subpasso: sempre no primeiro
// subpasso do passo e quando alguma partícula andou mais que NEIGHBOR_MARGIN × r desde a
// última construção (solver/mod.rs::refazer_listas). Zera os despachos da grade se não.
@compute @workgroup_size(1)
fn k_grid_decide() {
    let live = ctrl.live != 0u;
    let rebuild = live && (ctrl.sub_index == 1u || atomicLoad(&ctrl.moved) != 0u);
    atomicStore(&ctrl.moved, 0u);
    if (rebuild) {
        ctrl.grid_builds = ctrl.grid_builds + 1u;
        atomicMax(&ctrl.estouro, atomicLoad(&ctrl.estouro_agora));
        atomicStore(&ctrl.estouro_agora, 0u);
        atomicStore(&ctrl.extra_total, 0u);
    }
    for (var c = GRID_CLASS_FIRST; c < GRID_CLASS_FIRST + GRID_CLASSES; c = c + 1u) {
        if (rebuild) {
            ind[c * 3u] = ind_base[c * 3u];
            ind[c * 3u + 1u] = ind_base[c * 3u + 1u];
        } else {
            ind[c * 3u] = 0u;
            ind[c * 3u + 1u] = 1u;
        }
        ind[c * 3u + 2u] = 1u;
    }
}

// depois dos subpassos: as listas são completadas para o calor (solver/mod.rs::listas_do_calor)
@compute @workgroup_size(1)
fn k_calor_listas() {
    atomicMax(&ctrl.estouro, atomicLoad(&ctrl.estouro_agora));
    atomicStore(&ctrl.estouro_agora, 0u);
    atomicStore(&ctrl.extra_total, 0u);
    ctrl.internas = 1u;
    ctrl.live = 1u;
}

@compute @workgroup_size(WG)
fn k_publicar(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    saida[oid[i]] = vec4<f32>(pos[i].xyz + P.salas[pd[i].sala].xyz, select(pd[i].radius, 0.0, is_dead(i)));
}
