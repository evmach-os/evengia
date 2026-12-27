// Projeção nos colisores parados e móveis (solver/contact.rs::colidir) e impulso devolvido aos móveis.

// soma `v` ao inteiro de 64 bits `k` (ponto fixo; a soma não depende da ordem)
fn acum_somar(k: u32, v: f32) {
    let s = v * ACUM_ESCALA;
    let hi = floor(s / 4294967296.0);
    let lo = u32(clamp(s - hi * 4294967296.0, 0.0, 4294967040.0));
    let antes = atomicAdd(&acum[k * 2u], lo);
    let vai = select(0u, 1u, antes + lo < antes);
    atomicAdd(&acum[k * 2u + 1u], bitcast<u32>(i32(hi)) + vai);
}

fn acumular(m: u32, c: Col, t: f32, ponto: vec3<f32>, j: vec3<f32>, contato: u32) {
    let b = m * 7u;
    let tq = cross(ponto - (c.centro.xyz + c.vel.xyz * t), j);
    acum_somar(b, j.x);
    acum_somar(b + 1u, j.y);
    acum_somar(b + 2u, j.z);
    acum_somar(b + 3u, tq.x);
    acum_somar(b + 4u, tq.y);
    acum_somar(b + 5u, tq.z);
    if (contato != 0u) {
        let antes = atomicAdd(&acum[(b + 6u) * 2u], contato);
        if (antes + contato < antes) { atomicAdd(&acum[(b + 6u) * 2u + 1u], 1u); }
    }
}

// o atrito que sobrou nos colisores parados
var<private> firme: vec3<f32>;

fn colidir(i: u32, x0: vec3<f32>, mu_i: f32) -> vec3<f32> {
    var x = x0;
    firme = vec3<f32>(0.0);
    let ki = kindb[i];
    let liquid = (ki & K_LIQUID) != 0u;
    let h = h_de(ki);
    let pv = prev[i].xyz;
    let r = pd[i].radius;
    let sai = select(DEPENETRATION_RATE * h, 1.0, (ki & (K_LIQUID | K_GRANULAR)) != 0u);
    let posta = (pd[i].flags & F_POSTA) != 0u;
    let sala = pd[i].sala;
    for (var k = 0u; k < P.n_colliders; k = k + 1u) {
        let c = cols[k];
        if (c.sala != sala || col_longe(c, pv, x, r)) { continue; }
        x = resolver(c, x, pv, r, pair_friction(mu_i, mat_of(c.material).friction, liquid), sai, posta);
        firme = firme + sobra_atrito;
    }
    for (var m = 0u; m < P.extra.x; m = m + 1u) {
        let c0 = cols[P.n_colliders + m];
        if (c0.sala != sala) { continue; }
        let t1 = ctrl.t + h;
        let c = col_em(c0, t1);
        // ponto preso ao colisor: onde estaria no fim do subpasso
        let pc = c0.centro.xyz + c0.vel.xyz * t1
            + quat_rotate(giro(c0.ang.xyz, h), pv - (c0.centro.xyz + c0.vel.xyz * ctrl.t));
        let antes = x;
        x = resolver(c, x, pc, r, pair_friction(mu_i, mat_of(c.material).friction, liquid), 1.0, false);
        // a troca com líquidos vem da pressão e do arrasto (solver/flutuacao.rs, na CPU)
        if (!liquid && any(x != antes)) {
            acumular(m, c0, t1, x, (x - antes) * (-1.0 / (pd[i].inv_mass * h)), 1u);
        }
    }
    return x;
}
