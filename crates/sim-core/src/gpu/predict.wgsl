// Forças aerodinâmicas e predição (solver/forces.rs).

@compute @workgroup_size(WG)
fn k_face_force(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let fi = lin_id(gid, nwg);
    if (fi >= P.counts.y) { return; }
    let f = aeros[fi];
    var out = vec3<f32>(0.0);
    let rho = P.wind.w;
    if (!is_dead(f.p0) && !is_dead(f.p1) && !is_dead(f.p2) && rho > 0.0) {
        let a = pos[f.p0].xyz;
        let b = pos[f.p1].xyz;
        let c = pos[f.p2].xyz;
        let n = cross(b - a, c - a);
        let l = length(n);
        if (l >= 1e-12) {
            let nh = n / l;
            let area = 0.5 * l;
            let centroid = (a + b + c) * (1.0 / 3.0);
            let vf = (vel[f.p0].xyz + vel[f.p1].xyz + vel[f.p2].xyz) * (1.0 / 3.0);
            let rel = wind_at(centroid + P.salas[pd[f.p0].sala].xyz) - vf;
            let vn = dot(rel, nh);
            let normal = nh * (vn * abs(vn));
            let tang = (rel - nh * vn) * abs(vn);
            out = (normal * f.drag + tang * f.lift) * (0.5 * rho * area);
        }
    }
    face_force[fi] = vec4<f32>(out, 0.0);
}

@compute @workgroup_size(WG)
fn k_aero_gather(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    var f = vec3<f32>(0.0);
    for (var k = aero_off[i]; k < aero_off[i + 1u]; k = k + 1u) {
        f = f + face_force[aero_list[k]].xyz * (1.0 / 3.0);
    }
    aero_force[i] = vec4<f32>(f, 0.0);
}

@compute @workgroup_size(WG)
fn k_predict(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let d = pd[i];
    if ((d.flags & F_DEAD) != 0u) { return; }
    var h = ctrl.h;
    let is2d = P.dim2 != 0u;
    var x = pos[i].xyz;
    prev[i] = vec4<f32>(x, 0.0);
    if ((d.flags & F_KINEMATIC) != 0u) {
        x = x + vel[i].xyz * h;
        if (is2d) { x.z = P.plane_z; }
        pos[i] = vec4<f32>(x, 0.0);
        mark_moved(i, x, d.radius);
        return;
    }
    let w = d.inv_mass;
    if (w <= 0.0 || (d.flags & F_FIXED) != 0u || (d.flags & F_SLEEPING) != 0u) {
        vel[i] = vec4<f32>(0.0);
        return;
    }
    // fora deste subpasso: obstáculo parado (`prev` = posição)
    if (!restricao_ativa(kindb[i])) { return; }
    h = h_de(kindb[i]);
    let has_aero = P.counts.y > 0u;
    var aero = vec3<f32>(0.0);
    if (has_aero) {
        aero = aero_force[i].xyz * w;
    }
    var nv = vel[i].xyz;
    let wind = wind_at(x + P.salas[d.sala].xyz);
    let g = P.gravity.xyz;
    let rho_air = P.wind.w;
    if ((kindb[i] & K_GAS) != 0u) {
        let t_k = max(d.temperature + 273.15, 1.0);
        let ta_k = max(P.ambient.x + 273.15, 1.0);
        let rho_g = max(mat_of(d.material).density, 1e-3) * ta_k / t_k;
        var ratio = 0.0;
        if (rho_air > 0.0) {
            ratio = clamp(rho_air / rho_g, 0.0, GAS_BUOYANCY_MAX);
        }
        var turb = noise3(oid[i], step_seed(ctrl.step)) * GAS_TURBULENCE;
        if (is2d) { turb.z = 0.0; }
        let a = g * (1.0 - ratio) + turb + aero;
        nv = nv + a * h;
        nv = wind + (nv - wind) / (1.0 + GAS_DRAG * h);
    } else {
        nv = nv + (g + aero) * h;
        let has_faces = has_aero && aero_off[i + 1u] > aero_off[i];
        if (rho_air > 0.0 && !has_faces) {
            let r = d.radius;
            let k = 0.5 * rho_air * AIR_DRAG_CD * PI * r * r * w;
            let rel = wind - nv;
            nv = wind - rel / (1.0 + k * length(rel) * h);
        }
    }
    let s = length(nv);
    if (s > P.gravity.w) {
        nv = nv * (P.gravity.w / s);
    }
    if (is2d) { nv.z = 0.0; }
    vel[i] = vec4<f32>(nv, 0.0);
    x = x + nv * h;
    if (is2d) { x.z = P.plane_z; }
    pos[i] = vec4<f32>(x, 0.0);
    mark_moved(i, x, d.radius);
}

// avisa (atomic inteiro, idempotente) se a partícula saiu da folga da lista de vizinhos
fn mark_moved(i: u32, x: vec3<f32>, r: f32) {
    if ((kindb[i] & (K_GRID | K_SLEEP)) != K_GRID) { return; }
    let lim = margem(r, kindb[i]);
    let dd = x - build_pos[i].xyz;
    if (dot(dd, dd) > lim * lim) {
        atomicOr(&ctrl.moved, 1u);
    }
}
