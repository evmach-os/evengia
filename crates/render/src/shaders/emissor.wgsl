// Emissores de efeito: cada partícula sai da idade e da semente dela, sem estado guardado. O
// rastro do emissor dá o ponto onde cada uma nasceu. `centro_da_particula` em `efeitos.rs` faz a
// mesma conta para ordenar: mudou aqui, muda lá.

struct Emissor {
    // posição passada; w = há quanto tempo (s), crescente
    rastro: array<vec4<f32>, 16>,
    rotacao: vec4<f32>,
    // vida mínima e máxima, velocidade mínima e máxima
    vida_vel: vec4<f32>,
    // cosseno do cone, raio, gravidade (m/s²), arrasto (1/s)
    forma: vec4<f32>,
    // tamanho inicial e final, aditivo, tem textura
    tamanho: vec4<f32>,
    cor_inicio: vec4<f32>,
    cor_fim: vec4<f32>,
    // idade da mais nova, intervalo entre nascimentos (0 = rajada)
    tempo: vec4<f32>,
    // semente da mais nova, pontos do rastro, quantidade
    conta: vec4<u32>,
};

@group(1) @binding(0) var<uniform> em: Emissor;
@group(1) @binding(1) var tex: texture_2d<f32>;
@group(1) @binding(2) var sam: sampler;

struct EOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) cor: vec4<f32>,
    @location(2) world: vec3<f32>,
};

fn girar(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

fn origem(idade: f32) -> vec3<f32> {
    let n = max(em.conta.y, 1u);
    var antes = em.rastro[0];
    for (var i = 1u; i < n; i = i + 1u) {
        let r = em.rastro[i];
        if (idade <= r.w) {
            return mix(antes.xyz, r.xyz, clamp((idade - antes.w) / max(r.w - antes.w, 1e-5), 0.0, 1.0));
        }
        antes = r;
    }
    return antes.xyz;
}

@vertex
fn vs_emissor(@builtin(vertex_index) vi: u32, @location(0) k: u32) -> EOut {
    var out: EOut;
    out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    let idade = em.tempo.x + f32(k) * em.tempo.y;
    // numa rajada todas têm a mesma idade e a semente anda com o número
    let s = (em.conta.x - select(0u, k, em.tempo.y > 0.0) + select(k, 0u, em.tempo.y > 0.0)) * 8u;
    let vida = mix(em.vida_vel.x, em.vida_vel.y, hash1u(s));
    if (idade < 0.0 || idade >= vida) {
        return out;
    }
    let plano = frame.flags.x > 0.5;
    // direção num cone em volta de +Y do emissor
    let phi = hash1u(s + 1u) * 2.0 * PI;
    let cosseno = mix(1.0, em.forma.x, hash1u(s + 2u));
    let seno = sqrt(max(1.0 - cosseno * cosseno, 0.0));
    var dir = vec3<f32>(seno * cos(phi), cosseno, seno * sin(phi));
    if (plano) {
        let a = acos(clamp(em.forma.x, -1.0, 1.0)) * (hash1u(s + 2u) * 2.0 - 1.0);
        dir = vec3<f32>(sin(a), cos(a), 0.0);
    }
    dir = girar(em.rotacao, dir);
    let r = em.forma.y * pow(hash1u(s + 3u), 1.0 / 3.0);
    let cz = hash1u(s + 4u) * 2.0 - 1.0;
    let az = hash1u(s + 5u) * 2.0 * PI;
    let sz = sqrt(max(1.0 - cz * cz, 0.0));
    var ini = vec3<f32>(sz * cos(az), sz * sin(az), cz) * r;
    if (plano) {
        ini.z = 0.0;
    }
    let v0 = dir * mix(em.vida_vel.z, em.vida_vel.w, hash1u(s + 6u));
    let g = vec3<f32>(0.0, em.forma.z, 0.0);
    let d = em.forma.w;
    var desloc: vec3<f32>;
    if (d > 1e-3) {
        // arrasto linear: solução exata
        let q = (1.0 - exp(-d * idade)) / d;
        desloc = v0 * q + g * (idade - q) / d;
    } else {
        desloc = v0 * idade + g * idade * idade * 0.5;
    }
    let p = origem(idade) + ini + desloc;
    let t = idade / vida;
    let meia = max(mix(em.tamanho.x, em.tamanho.y, t), 0.0) * 0.5;
    var cs = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let c = cs[vi];
    let giro = hash1u(s + 7u) * 2.0 * PI;
    let cg = vec2<f32>(c.x * cos(giro) - c.y * sin(giro), c.x * sin(giro) + c.y * cos(giro));
    let w = p + (normalize(frame.inv_view[0].xyz) * cg.x + normalize(frame.inv_view[1].xyz) * cg.y) * meia;
    out.clip = frame.view_proj * vec4<f32>(w, 1.0);
    out.uv = c;
    out.world = p;
    var cor = mix(em.cor_inicio, em.cor_fim, t);
    if (em.tamanho.z < 0.5 && !plano) {
        // efeito que não brilha recebe a luz do lugar
        cor = vec4<f32>(cor.rgb * (luz_ambiente(vec3<f32>(0.0, 0.5, 0.0)) + luzes_difusas(p)
            + frame.light_radiance.rgb * 0.4), cor.a);
    }
    out.cor = cor;
    return out;
}

@fragment
fn fs_emissor(in: EOut) -> @location(0) vec4<f32> {
    let t = textureSample(tex, sam, vec2<f32>(in.uv.x * 0.5 + 0.5, 0.5 - in.uv.y * 0.5));
    var c = in.cor;
    if (em.tamanho.w > 0.5) {
        c = c * t;
    } else {
        let q = max(1.0 - dot(in.uv, in.uv), 0.0);
        c.a = c.a * q * q;
    }
    if (c.a < 0.002) {
        discard;
    }
    if (em.tamanho.z > 0.5) {
        // aditivo: não cobre o que está atrás; a névoa só enfraquece
        let resta = 1.0 - select(fog_amount(in.world), 0.0, frame.flags.x > 0.5 || frame.flags.y > 0.5);
        return vec4<f32>(c.rgb * c.a * resta, 0.0);
    }
    return vec4<f32>(apply_fog(c.rgb, in.world) * c.a, c.a);
}
