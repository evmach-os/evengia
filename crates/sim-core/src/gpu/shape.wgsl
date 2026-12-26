// Shape matching (solver/shape.rs): um workgroup por grupo com somas na mesma ordem da CPU
// (faixas k % 64 + redução em árvore), extração de rotação de Müller et al. 2016, correções,
// fratura por impacto e projeção.

var<workgroup> sh_a: array<vec4<f32>, GROUP_WG>;
var<workgroup> sh_b: array<vec4<f32>, GROUP_WG>;
var<workgroup> sh_c: array<vec4<f32>, GROUP_WG>;
var<workgroup> sh_rot: vec4<f32>;
var<workgroup> sh_active: u32;
var<workgroup> sh_n: u32;
var<workgroup> sh_m: f32;
var<workgroup> sh_pula: u32;

var<workgroup> gc_movel: atomic<u32>;
var<workgroup> gc_solta: atomic<u32>;

// classe do grupo: a do primeiro membro móvel; NONE_U se todos os que não estão presos dormem. O workgroup inteiro
// procura: num grupo que dorme é preciso olhar todos os membros, e uma invocação só levava mais que o resto do passo
fn grupo_classe(gr: Group, t: u32) -> u32 {
    if (t == 0u) {
        atomicStore(&gc_movel, NONE_U);
        atomicStore(&gc_solta, 0u);
    }
    workgroupBarrier();
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        if (wbuf[p] > 0.0) {
            atomicMin(&gc_movel, k);
            break;
        }
        let presa = is_fixed(p) && (kindb[p] & K_KINEMATIC) == 0u;
        if ((kindb[p] & K_SLEEP) == 0u && !presa) { atomicMax(&gc_solta, k + 1u); }
    }
    workgroupBarrier();
    let movel = atomicLoad(&gc_movel);
    if (movel != NONE_U) { return kindb[gparts[gr.start + movel]]; }
    let solta = atomicLoad(&gc_solta);
    if (solta != 0u) { return kindb[gparts[gr.start + solta - 1u]]; }
    return NONE_U;
}

// lista dos grupos que não dormem: a classe vale o passo inteiro. A ordem da lista muda de uma execução para outra e o
// resultado não: cada grupo só escreve nas partículas de que é dono
@compute @workgroup_size(GROUP_WG)
fn k_grupos(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let g = wid.x + wid.y * DISPATCH_X;
    if (g >= P.n_groups) { return; }
    let classe = grupo_classe(groups[g], lid.x);
    if (lid.x == 0u && classe != NONE_U) {
        frames[g].classe = classe;
        frames[atomicAdd(&ctrl.grupos, 1u)].lista = g;
    }
}

fn guardar_frame(g: u32, origin: vec3<f32>, c: vec3<f32>, r: vec4<f32>, mu: vec4<f32>) {
    frames[g].origin = vec4<f32>(origin, 0.0);
    frames[g].c = vec4<f32>(c, 0.0);
    frames[g].r = r;
    frames[g].mu = mu;
}

fn classe_ativa(c: u32) -> bool {
    return c != NONE_U && (ctrl.completo != 0u || (c & K_RAPIDA) != 0u);
}

fn tree3(t: u32) {
    for (var s = GROUP_WG / 2u; s > 0u; s = s / 2u) {
        if (t < s) {
            sh_a[t] = sh_a[t] + sh_a[t + s];
            sh_b[t] = sh_b[t] + sh_b[t + s];
            sh_c[t] = sh_c[t] + sh_c[t + s];
        }
        workgroupBarrier();
    }
}

fn mass_weight(inv_mass: f32, m_fixed: f32) -> f32 {
    if (inv_mass > 0.0) { return 1.0 / inv_mass; }
    return m_fixed;
}

fn extract_rotation(a0: vec3<f32>, a1: vec3<f32>, a2: vec3<f32>, warm: vec4<f32>) -> vec4<f32> {
    var q = quat_normalize(warm);
    if (!all(q == q)) { q = vec4<f32>(0.0, 0.0, 0.0, 1.0); }
    for (var it = 0u; it < POLAR_ITERS; it = it + 1u) {
        let r = quat_to_mat(q);
        let num = cross(r[0], a0) + cross(r[1], a1) + cross(r[2], a2);
        let den = abs(dot(r[0], a0) + dot(r[1], a1) + dot(r[2], a2)) + 1e-9;
        let omega = num / den;
        let wl = length(omega);
        if (wl < 1e-7) { break; }
        q = quat_normalize(quat_mul(quat_axis_angle(omega / wl, wl), q));
    }
    return q;
}

fn frame_delta(f: Frame, x: vec3<f32>, q: vec3<f32>) -> vec3<f32> {
    return (f.c.xyz + quat_rotate(f.r, q)) - (x - f.origin.xyz) - f.mu.xyz;
}

@compute @workgroup_size(GROUP_WG)
fn k_shape_frame(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = lid.x;
    let ordem = wid.x + wid.y * DISPATCH_X;
    if (ordem >= P.n_groups) { return; }
    if (t == 0u) { sh_active = select(0u, ctrl.live, ordem < atomicLoad(&ctrl.grupos)); }
    if (workgroupUniformLoad(&sh_active) == 0u) { return; }
    let g = frames[ordem].lista;
    let gr = groups[g];
    let classe = frames[g].classe;
    if (t == 0u) {
        // a ilha inteira é rápida ou lenta: fora do subpasso o grupo é pulado
        sh_n = gr.count;
        sh_pula = select(1u, 0u, classe_ativa(classe));
    }
    if (workgroupUniformLoad(&sh_pula) != 0u) { return; }
    let n = workgroupUniformLoad(&sh_n);
    if (n == 0u) {
        if (t == 0u) {
            guardar_frame(g, vec3<f32>(0.0), vec3<f32>(0.0), gr.rot, vec4<f32>(0.0));
        }
        return;
    }
    // 1) massa e quantidade de partículas dinâmicas
    var acc = vec4<f32>(0.0);
    for (var k = t; k < n; k = k + GROUP_WG) {
        let w = pd[gparts[gr.start + k]].inv_mass;
        if (w > 0.0) {
            acc = acc + vec4<f32>(1.0 / w, 1.0, 0.0, 0.0);
        } else {
            acc = acc + vec4<f32>(0.0);
        }
    }
    sh_a[t] = acc;
    sh_b[t] = vec4<f32>(0.0);
    sh_c[t] = vec4<f32>(0.0);
    workgroupBarrier();
    tree3(t);
    let mn = sh_a[0];
    var m_fixed = 1.0;
    if (mn.y > 0.0) { m_fixed = 1000.0 * mn.x / mn.y; }
    workgroupBarrier();
    // 2) centro de massa relativo à primeira partícula
    let origin = pos[gparts[gr.start]].xyz;
    var sv = vec4<f32>(0.0);
    for (var k = t; k < n; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let m = mass_weight(pd[p].inv_mass, m_fixed);
        sv = sv + vec4<f32>((pos[p].xyz - origin) * m, m);
    }
    sh_a[t] = sv;
    workgroupBarrier();
    tree3(t);
    let tot = sh_a[0];
    if (t == 0u) { sh_m = tot.w; }
    let msum = workgroupUniformLoad(&sh_m);
    if (msum <= 0.0) {
        if (t == 0u) {
            guardar_frame(g, origin, vec3<f32>(0.0), gr.rot, vec4<f32>(0.0));
        }
        return;
    }
    let c = tot.xyz / msum;
    // 3) matriz de covariância A = Σ m (x - c) qᵀ
    var c0 = vec3<f32>(0.0);
    var c1 = vec3<f32>(0.0);
    var c2 = vec3<f32>(0.0);
    for (var k = t; k < n; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let m = mass_weight(pd[p].inv_mass, m_fixed);
        let d = (pos[p].xyz - origin - c) * m;
        let q = rest_off[gr.start + k].xyz;
        c0 = c0 + d * q.x;
        c1 = c1 + d * q.y;
        c2 = c2 + d * q.z;
    }
    sh_a[t] = vec4<f32>(c0, 0.0);
    sh_b[t] = vec4<f32>(c1, 0.0);
    sh_c[t] = vec4<f32>(c2, 0.0);
    workgroupBarrier();
    tree3(t);
    if (t == 0u) {
        let a0 = sh_a[0].xyz;
        let a1 = sh_b[0].xyz;
        let a2 = sh_c[0].xyz;
        var r: vec4<f32>;
        if (P.dim2 != 0u) {
            let theta = atan2(a0.y - a1.x, a0.x + a1.y);
            r = vec4<f32>(0.0, 0.0, sin(theta * 0.5), cos(theta * 0.5));
        } else {
            r = extract_rotation(a0, a1, a2, gr.rot);
        }
        sh_rot = r;
    }
    workgroupBarrier();
    let r = sh_rot;
    // 4) correção média (conserva a quantidade de movimento)
    var f = Frame(vec4<f32>(origin, 0.0), vec4<f32>(c, 0.0), r, vec4<f32>(0.0), 0u, 0u, 0u, 0u);
    var mu = vec3<f32>(0.0);
    for (var k = t; k < n; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let m = mass_weight(pd[p].inv_mass, m_fixed);
        mu = mu + frame_delta(f, pos[p].xyz, rest_off[gr.start + k].xyz) * m;
    }
    workgroupBarrier();
    sh_a[t] = vec4<f32>(mu, 0.0);
    sh_b[t] = vec4<f32>(0.0);
    sh_c[t] = vec4<f32>(0.0);
    workgroupBarrier();
    tree3(t);
    if (t == 0u) {
        guardar_frame(g, origin, c, r, vec4<f32>(sh_a[0].xyz / msum, msum));
        groups[g].rot = r;
    }
}

var<workgroup> sr_active: u32;
var<workgroup> sr_n: u32;
var<workgroup> sr_h: f32;

// correções, fratura por impacto e projeção de um grupo (um workgroup por grupo), só nas
// partículas de que o grupo é dono (solver/shape.rs::solve_shapes, fase 2)
@compute @workgroup_size(GROUP_WG)
fn k_shape_rest(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = lid.x;
    let ordem = wid.x + wid.y * DISPATCH_X;
    if (ordem >= P.n_groups) { return; }
    if (t == 0u) { sr_active = select(0u, ctrl.live, ordem < atomicLoad(&ctrl.grupos)); }
    if (workgroupUniformLoad(&sr_active) == 0u) { return; }
    let g = frames[ordem].lista;
    let gr = groups[g];
    let classe = frames[g].classe;
    if (t == 0u) {
        sr_n = gr.count;
        sr_h = 0.0;
        if (classe_ativa(classe)) { sr_h = h_de(classe); }
    }
    let h = workgroupUniformLoad(&sr_h);
    if (h <= 0.0) { return; }
    let n = workgroupUniformLoad(&sr_n);
    let f = frames[g];
    // 1) correções-alvo
    for (var k = t; k < n; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        if (group_of[p] == g) {
            goal[p] = vec4<f32>(frame_delta(f, pos[p].xyz, rest_off[gr.start + k].xyz), 0.0);
        }
    }
    storageBarrier();
    workgroupBarrier();
    // 2) ligações internas: deformação de impacto
    let b0 = group_bond_off[g];
    let b1 = group_bond_off[g + 1u];
    for (var q = b0 + t; q < b1; q = q + GROUP_WG) {
        let k = group_bonds[q];
        let d = dist[k];
        if (d.broken != 0u || d.break_strain >= BIG) { continue; }
        let dev = goal[d.a].xyz - goal[d.b].xyz;
        let eps = length(dev) / max(d.rest, 1e-6) * (FRACTURE_REF_H / h);
        let thr = effective_break(d.break_strain, pd[d.a].damage, pd[d.b].damage);
        if (eps > thr) {
            dist[k].broken = 1u;
            atomicOr(&quebras[k >> 5u], 1u << (k & 31u));
        }
    }
    storageBarrier();
    workgroupBarrier();
    // 3) projeção
    var s = clamp(gr.stiffness, 0.0, 1.0);
    if (s < 1.0) {
        s = 1.0 - pow(1.0 - s, h / SHAPE_REF_DT);
    }
    for (var k = t; k < n; k = k + GROUP_WG) {
        let i = gparts[gr.start + k];
        if (group_of[i] != g || wa(i) <= 0.0) { continue; }
        let dev = goal[i].xyz;
        if (gr.allow_fracture != 0u) {
            let eps = length(dev) / max(2.0 * pd[i].radius, 1e-6) * (FRACTURE_REF_H / h);
            if (eps > DAMAGE_IMPACT_STRAIN) {
                pd[i].damage = min(pd[i].damage + (eps - DAMAGE_IMPACT_STRAIN) * DAMAGE_IMPACT_STRAIN_RATE * h, 1.0);
            }
        }
        pos[i] = vec4<f32>(pos[i].xyz + dev * s, pos[i].w);
    }
}

// quem mais saiu, em bits: entre números sem sinal a ordem é a mesma
var<workgroup> sv_mais: atomic<u32>;
var<workgroup> sv_outro: atomic<u32>;
var<workgroup> sv_marca: atomic<u32>;

// I⁻¹ b (solver/contact.rs::resolver_inercia)
fn resolver_inercia(diag: vec3<f32>, fora: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    let t = diag.x + diag.y + diag.z;
    if (t <= 0.0) { return vec3<f32>(0.0); }
    let d = diag / t + vec3<f32>(1e-4);
    let f = fora / t;
    let c0 = vec3<f32>(d.x, f.x, f.y);
    let c1 = vec3<f32>(f.x, d.y, f.z);
    let c2 = vec3<f32>(f.y, f.z, d.z);
    let r = vec3<f32>(dot(cross(c1, c2), b), dot(cross(c2, c0), b), dot(cross(c0, c1), b));
    return r / (dot(c0, cross(c1, c2)) * t);
}

// tira de cada corpo rígido a velocidade que sair de sobreposições lhe deu, como um impulso no ponto por onde ele sai
// (solver/contact.rs::devolver_grupos); `goal` traz a de cada partícula e `delta` a velocidade nova
@compute @workgroup_size(GROUP_WG)
fn k_vel_grupo(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let t = lid.x;
    let ordem = wid.x + wid.y * DISPATCH_X;
    if (ordem >= P.n_groups) { return; }
    if (t == 0u) { sh_active = select(0u, ctrl.live, ordem < atomicLoad(&ctrl.grupos)); }
    if (workgroupUniformLoad(&sh_active) == 0u) { return; }
    let g = frames[ordem].lista;
    let gr = groups[g];
    let origem = pos[gparts[gr.start]].xyz;
    if (t == 0u) { atomicStore(&sv_marca, 0u); }
    workgroupBarrier();
    var marca = 0u;
    var a = vec4<f32>(0.0);
    var b = vec4<f32>(0.0);
    var c = vec4<f32>(0.0);
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let w = wa(p);
        if (w <= 0.0 || group_of[p] != g) { continue; }
        a = a + vec4<f32>(goal[p].xyz, 1.0) / w;
        b = b + vec4<f32>(delta[p].xyz, length(goal[p].xyz)) / w;
        c = c + vec4<f32>(vel[p].xyz, 0.0) / w;
        marca = marca | (pd[p].flags & (F_POSTA | F_DENTRO | F_ENTRE));
    }
    if (marca != 0u) { atomicOr(&sv_marca, marca); }
    sh_a[t] = a;
    sh_b[t] = b;
    sh_c[t] = c;
    workgroupBarrier();
    tree3(t);
    // a marca acaba para o corpo inteiro quando ninguém mais está dentro
    marca = atomicLoad(&sv_marca);
    if (marca != 0u) {
        let tira = select(F_POSTA, 0u, (marca & F_DENTRO) != 0u) | F_DENTRO;
        for (var k = t; k < gr.count; k = k + GROUP_WG) {
            let p = gparts[gr.start + k];
            if (wa(p) <= 0.0 || group_of[p] != g) { continue; }
            // um corpo rígido está dentro de outro por inteiro, e não só pela camada que toca
            let resta = pd[p].flags & ~tira;
            pd[p].flags = resta | select(0u, marca & F_ENTRE, (resta & F_POSTA) != 0u);
        }
    }
    let m = sh_a[0].w;
    let peso = sh_b[0].w;
    let soma = length(sh_a[0].xyz);
    if (t == 0u) { sh_m = select(0.0, m, soma > 0.0); }
    if (workgroupUniformLoad(&sh_m) <= 0.0) { return; }
    let n = sh_a[0].xyz / soma;
    let v = sh_b[0].xyz / m;
    let antes = sh_c[0].xyz / m;
    if (t == 0u) {
        atomicStore(&sv_mais, 0u);
        atomicStore(&sv_outro, 0u);
    }
    workgroupBarrier();
    // centro de massa, ponto por onde sai e quem mais saiu
    a = vec4<f32>(0.0);
    b = vec4<f32>(0.0);
    var mais = 0.0;
    var outro = 0.0;
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let w = wa(p);
        if (w <= 0.0 || group_of[p] != g) { continue; }
        let x = pos[p].xyz - origem;
        a = a + vec4<f32>(x / w, 0.0);
        b = b + vec4<f32>(x * (length(goal[p].xyz) / w), 0.0);
        mais = max(mais, dot(goal[p].xyz, n));
        outro = max(outro, goal[p].w);
    }
    sh_a[t] = a;
    sh_b[t] = b;
    sh_c[t] = vec4<f32>(0.0);
    atomicMax(&sv_mais, bitcast<u32>(mais));
    atomicMax(&sv_outro, bitcast<u32>(outro));
    workgroupBarrier();
    tree3(t);
    let centro = sh_a[0].xyz / m;
    let braco = cross(sh_b[0].xyz / peso - centro, n);
    workgroupBarrier();
    // momento angular de agora e de antes, e a inércia
    a = vec4<f32>(0.0);
    b = vec4<f32>(0.0);
    c = vec4<f32>(0.0);
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let w = wa(p);
        if (w <= 0.0 || group_of[p] != g) { continue; }
        let x = pos[p].xyz - origem - centro;
        a = a + vec4<f32>(cross(x, delta[p].xyz), x.y * x.y + x.z * x.z) / w;
        b = b + vec4<f32>(cross(x, vel[p].xyz), x.x * x.x + x.z * x.z) / w;
        c = c + vec4<f32>(-x.x * x.y, -x.x * x.z, -x.y * x.z, x.x * x.x + x.y * x.y) / w;
    }
    sh_a[t] = a;
    sh_b[t] = b;
    sh_c[t] = c;
    workgroupBarrier();
    tree3(t);
    let diag = vec3<f32>(sh_a[0].w, sh_b[0].w, sh_c[0].w);
    let fora = sh_c[0].xyz;
    let gira = resolver_inercia(diag, fora, braco);
    let agora = dot(v, n) + dot(sh_a[0].xyz, gira);
    let certa = max(max(dot(antes, n) + dot(sh_b[0].xyz, gira), bitcast<f32>(atomicLoad(&sv_outro))), 0.0);
    let j = clamp(agora - certa, 0.0, bitcast<f32>(atomicLoad(&sv_mais))) / (1.0 / m + dot(braco, gira));
    let dv = n * (j / m);
    let dw = gira * j;
    // o que quem saiu ainda tem além do corpo é tremor de dentro, e volta para o corpo como o mesmo impulso
    let corpo = v - dv;
    let volta = resolver_inercia(diag, fora, sh_a[0].xyz) - dw;
    let serve = !(ruim(corpo) || ruim(volta));
    workgroupBarrier();
    a = vec4<f32>(0.0);
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let w = wa(p);
        if (!serve || w <= 0.0 || group_of[p] != g) { continue; }
        let x = pos[p].xyz - origem - centro;
        let nova = delta[p].xyz - dv - cross(dw, x);
        let u = clamp(dot(nova - corpo - cross(volta, x), n), 0.0, max(dot(goal[p].xyz, n), 0.0));
        delta[p] = vec4<f32>(nova - n * u, delta[p].w);
        a = a + vec4<f32>(x, 1.0) * (u / w);
    }
    sh_a[t] = a;
    sh_b[t] = vec4<f32>(0.0);
    sh_c[t] = vec4<f32>(0.0);
    workgroupBarrier();
    tree3(t);
    let solto = sh_a[0];
    if (solto.w <= 0.0) { return; }
    let dw2 = resolver_inercia(diag, fora, cross(solto.xyz, n));
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        if (wa(p) <= 0.0 || group_of[p] != g) { continue; }
        delta[p] = vec4<f32>(delta[p].xyz + n * (solto.w / m) + cross(dw2, pos[p].xyz - origem - centro), delta[p].w);
    }
}

// segura no lugar o corpo rígido apoiado em colisores parados enquanto o atrito basta
// (solver/contact.rs::segurar_grupos)
@compute @workgroup_size(GROUP_WG)
fn k_vel_segura(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let t = lid.x;
    let ordem = wid.x + wid.y * DISPATCH_X;
    if (ordem >= P.n_groups) { return; }
    if (t == 0u) { sh_active = select(0u, ctrl.live, ordem < atomicLoad(&ctrl.grupos)); }
    if (workgroupUniformLoad(&sh_active) == 0u) { return; }
    let g = frames[ordem].lista;
    let gr = groups[g];
    let origem = pos[gparts[gr.start]].xyz;
    // atrito que sobrou, N·s
    var a = vec4<f32>(0.0);
    var b = vec4<f32>(0.0);
    var c = vec4<f32>(0.0);
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let w = wa(p);
        if (w <= 0.0 || group_of[p] != g) { continue; }
        let f = vec3<f32>(pos[p].w, prev[p].w, vel[p].w) / (w * h_de(kindb[p]));
        let fl = length(f);
        a = a + vec4<f32>(f, 1.0 / w);
        b = b + vec4<f32>(delta[p].xyz / w, fl);
        c = c + vec4<f32>((pos[p].xyz - origem) * fl, length(P.gravity.xyz) * h_de(kindb[p]) / w);
    }
    sh_a[t] = a;
    sh_b[t] = b;
    sh_c[t] = c;
    workgroupBarrier();
    tree3(t);
    // o apoio não segura mais que o peso: a entrada forçada por um empurrão não é carga
    let segura = length(sh_a[0].xyz);
    let teto = min(segura, sh_c[0].w);
    if (t == 0u) { sh_m = teto; }
    if (workgroupUniformLoad(&sh_m) <= 0.0) { return; }
    let n = sh_a[0].xyz / segura;
    let m = sh_a[0].w;
    let v = sh_b[0].xyz / m;
    let ponto = sh_c[0].xyz / sh_b[0].w;
    workgroupBarrier();
    // centro de massa e quanto o apoio resiste a girar
    a = vec4<f32>(0.0);
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let w = wa(p);
        if (w <= 0.0 || group_of[p] != g) { continue; }
        let x = pos[p].xyz - origem;
        let f = length(vec3<f32>(pos[p].w, prev[p].w, vel[p].w)) / (w * h_de(kindb[p]));
        a = a + vec4<f32>(x / w, f * length(x - ponto));
    }
    sh_a[t] = a;
    sh_b[t] = vec4<f32>(0.0);
    sh_c[t] = vec4<f32>(0.0);
    workgroupBarrier();
    tree3(t);
    let centro = sh_a[0].xyz / m;
    let torce = sh_a[0].w * (teto / segura);
    workgroupBarrier();
    a = vec4<f32>(0.0);
    b = vec4<f32>(0.0);
    c = vec4<f32>(0.0);
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        let w = wa(p);
        if (w <= 0.0 || group_of[p] != g) { continue; }
        let x = pos[p].xyz - origem - centro;
        a = a + vec4<f32>(cross(x, delta[p].xyz), 0.0) / w;
        b = b + vec4<f32>(x.y * x.y + x.z * x.z, x.x * x.x + x.z * x.z, x.x * x.x + x.y * x.y, 0.0) / w;
        c = c + vec4<f32>(-x.x * x.y, -x.x * x.z, -x.y * x.z, 0.0) / w;
    }
    sh_a[t] = a;
    sh_b[t] = b;
    sh_c[t] = c;
    workgroupBarrier();
    tree3(t);
    let diag = sh_b[0].xyz;
    let fora = sh_c[0].xyz;
    let volta = resolver_inercia(diag, fora, sh_a[0].xyz);
    let braco = ponto - centro;
    var u = v + cross(volta, braco);
    u = u - n * dot(u, n);
    let ul = length(u);
    var dv = vec3<f32>(0.0);
    var dw = vec3<f32>(0.0);
    var resta = 1.0;
    if (ul > 1e-9) {
        let rumo = u / ul;
        let alavanca = cross(braco, rumo);
        let gira = resolver_inercia(diag, fora, alavanca);
        let j = min(ul / (1.0 / m + dot(alavanca, gira)), teto);
        dv = rumo * (j / m);
        dw = gira * j;
        resta = 1.0 - j / teto;
    }
    let gira_n = resolver_inercia(diag, fora, n);
    let solto = dot(n, gira_n);
    if (solto > 0.0) {
        dw = dw + gira_n * clamp(dot(volta - dw, n) / solto, -torce * resta, torce * resta);
    }
    if (ruim(dv) || ruim(dw)) { return; }
    for (var k = t; k < gr.count; k = k + GROUP_WG) {
        let p = gparts[gr.start + k];
        if (wa(p) <= 0.0 || group_of[p] != g) { continue; }
        let d = dv + cross(dw, pos[p].xyz - origem - centro);
        // (quem já estava parada também recebe: a média do corpo é que tem de parar)
        let x = select(pos[p].xyz, prev[p].xyz, delta[p].w > 0.5);
        delta[p] = vec4<f32>(delta[p].xyz - d, 0.0);
        pos[p] = vec4<f32>(x - d * h_de(kindb[p]), 0.0);
    }
}
