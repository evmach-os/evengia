// O ar em volta de um fogo próximo, numa grade pequena: o gás sai da superfície que arde, esquenta, sobe e puxa o ar
// frio pelos lados. O pescoço acima da base, os bolsões que se soltam, os redemoinhos da borda e as línguas que se
// juntam saem daqui, e não de um desenho pronto. Toras, chão e paredes são obstáculos.
//
// Os fogos ficam empilhados em z na mesma textura, e cada passo roda em todos de uma vez.

struct Fogo {
    // xyz canto da grade, w célula (m)
    origem: vec4<f32>,
    // xyz vento (m/s), w tempo que o gás leva para queimar (s)
    vento: vec4<f32>,
    // x em uso, y altura (m), z semente, w nasce do campo parado
    jeito: vec4<f32>,
    // de onde vem o estado: canto e célula das grades de antes; w = 0 = nenhuma
    antes_a: vec4<f32>,
    antes_b: vec4<f32>,
    // x e y lugar na pilha das duas; z = tempo (s), w passo (s)
    quais: vec4<f32>,
    // campo parado de que ele nasce; em `campo_atlas.w`, a vazão por volume de superfície que solta gás
    campo_origem: vec4<f32>,
    campo_atlas: vec4<f32>,
};

const N: vec3<i32> = vec3<i32>(40, 64, 40);
const NF: vec3<f32> = vec3<f32>(40.0, 64.0, 40.0);
// Vazão de gás de uma chama de 1 m, m³/s.
const VAZAO: f32 = 0.15;
// Quanto o gás queima entre as peças, em relação ao ar livre.
const ABRIGO: f32 = 0.08;
const CAMPO: vec3<f32> = vec3<f32>(24.0, 40.0, 24.0);

@group(0) @binding(0) var<storage, read> fogos: array<Fogo>;
@group(0) @binding(1) var fonte: texture_3d<f32>;
@group(0) @binding(2) var liso: sampler;
@group(0) @binding(3) var volta: sampler;
@group(0) @binding(4) var ruido_tex: texture_3d<f32>;
@group(0) @binding(5) var campos: texture_3d<f32>;

@group(1) @binding(0) var ar: texture_3d<f32>;
@group(1) @binding(1) var gas: texture_3d<f32>;
@group(1) @binding(2) var giro: texture_3d<f32>;
@group(1) @binding(3) var pressao: texture_3d<f32>;
@group(1) @binding(4) var sobra: texture_3d<f32>;

@group(2) @binding(0) var sai_a: texture_storage_3d<rgba16float, write>;
@group(2) @binding(1) var sai_b: texture_storage_3d<rgba16float, write>;
@group(2) @binding(2) var sai_p: texture_storage_3d<r32float, write>;
@group(2) @binding(3) var sai_d: texture_storage_3d<rg32float, write>;

fn casa(c: vec3<i32>, k: i32) -> vec3<i32> {
    return vec3<i32>(clamp(c, vec3<i32>(0), N - 1)) + vec3<i32>(0, 0, k * N.z);
}

fn solido(c: vec3<i32>, k: i32) -> bool {
    return textureLoad(fonte, casa(c, k), 0).g > 0.5;
}

// Coordenada na pilha de um ponto da grade `k`, sem vazar para a de cima.
fn na_pilha(g: vec3<f32>, k: f32) -> vec3<f32> {
    let c = clamp(g, vec3<f32>(0.5), NF - 0.5) + vec3<f32>(0.0, 0.0, k * NF.z);
    return c / vec3<f32>(textureDimensions(gas));
}

fn dentro(g: vec3<f32>) -> bool {
    return all(g > vec3<f32>(0.0)) && all(g < NF);
}

struct Estado {
    ar: vec4<f32>,
    // combustível, calor, idade (1 = queimou tudo)
    gas: vec4<f32>,
};

fn de_antes(f: Fogo, x: vec3<f32>) -> Estado {
    var e: Estado;
    e.ar = vec4<f32>(f.vento.xyz, 0.0);
    e.gas = vec4<f32>(0.0, 0.0, 1.0, 0.0);
    if (f.antes_a.w > 0.0) {
        let g = (x - f.antes_a.xyz) / f.antes_a.w;
        if (dentro(g)) {
            let c = na_pilha(g, f.quais.x);
            e.ar = textureSampleLevel(ar, liso, c, 0.0);
            e.gas = textureSampleLevel(gas, liso, c, 0.0);
        }
    }
    if (f.antes_b.w > 0.0) {
        let g = (x - f.antes_b.xyz) / f.antes_b.w;
        if (dentro(g)) {
            let c = na_pilha(g, f.quais.y);
            let q = textureSampleLevel(gas, liso, c, 0.0);
            // onde os dois fogos se cobrem vale o mais forte
            if (q.r + q.g > e.gas.r + e.gas.g) {
                e.ar = textureSampleLevel(ar, liso, c, 0.0);
                e.gas = q;
            }
        }
    }
    if (f.jeito.w > 0.5) {
        let g = clamp((x - f.campo_origem.xyz) / f.campo_origem.w, vec3<f32>(0.5), CAMPO - 0.5);
        let v = textureSampleLevel(campos, liso, (f.campo_atlas.xyz + g) / vec3<f32>(textureDimensions(campos)), 0.0);
        let forte = v.r * v.g;
        if (forte > 0.02 && e.gas.r < 0.02) {
            e.gas = vec4<f32>(forte, sqrt(forte), 1.0 - v.g, 0.0);
            e.ar = vec4<f32>(0.0, 2.2 * sqrt(f.jeito.y) * sqrt(forte), 0.0, 0.0);
        }
    }
    return e;
}

fn ruido(p: vec3<f32>) -> vec4<f32> {
    let i = floor(p);
    let f = p - i;
    return textureSampleLevel(ruido_tex, volta, (i + f * f * (3.0 - 2.0 * f) + 0.5) / 64.0, 0.0);
}

fn vel(c: vec3<i32>, k: i32) -> vec3<f32> {
    return textureLoad(ar, casa(c, k), 0).xyz;
}

const X: vec3<i32> = vec3<i32>(1, 0, 0);
const Y: vec3<i32> = vec3<i32>(0, 1, 0);
const Z: vec3<i32> = vec3<i32>(0, 0, 1);

/// Redemoinho de cada célula.
@compute @workgroup_size(4, 4, 4)
fn cs_giro(@builtin(global_invocation_id) id: vec3<u32>) {
    let k = i32(id.z) / N.z;
    let c = vec3<i32>(id) - vec3<i32>(0, 0, k * N.z);
    if (fogos[k].jeito.x < 0.5) {
        return;
    }
    let dx = vel(c + X, k) - vel(c - X, k);
    let dy = vel(c + Y, k) - vel(c - Y, k);
    let dz = vel(c + Z, k) - vel(c - Z, k);
    let w = 0.5 * vec3<f32>(dy.z - dz.y, dz.x - dx.z, dx.y - dy.x);
    textureStore(sai_a, vec3<i32>(id), vec4<f32>(w, length(w)));
}

fn forca_do_giro(c: vec3<i32>, k: i32) -> f32 {
    return textureLoad(giro, casa(c, k), 0).w;
}

/// Leva o ar e o gás, solta gás novo, queima e empurra.
@compute @workgroup_size(4, 4, 4)
fn cs_leva(@builtin(global_invocation_id) id: vec3<u32>) {
    let k = i32(id.z) / N.z;
    let c = vec3<i32>(id) - vec3<i32>(0, 0, k * N.z);
    let f = fogos[k];
    if (f.jeito.x < 0.5) {
        return;
    }
    let s = textureLoad(fonte, vec3<i32>(id), 0);
    if (s.g > 0.5) {
        textureStore(sai_a, vec3<i32>(id), vec4<f32>(0.0));
        textureStore(sai_b, vec3<i32>(id), vec4<f32>(0.0, 0.0, 1.0, 0.0));
        return;
    }
    let h = f.origem.w;
    let dt = f.quais.w;
    let p = f.origem.xyz + (vec3<f32>(c) + 0.5) * h;
    // volta pelo caminho do ar, com o meio do caminho corrigido
    let u0 = de_antes(f, p).ar.xyz;
    let u1 = de_antes(f, p - 0.5 * dt * u0).ar.xyz;
    var e = de_antes(f, p - dt * u1);
    var u = e.ar.xyz;
    var comb = e.gas.r;
    var calor = e.gas.g;
    var idade = e.gas.b;

    // a superfície solta gás em sopros desiguais
    let tempo = f.quais.z;
    let sopro = ruido(vec3<f32>(p.x * 5.0, p.y * 5.0 - tempo * 1.3, p.z * 5.0) + f.jeito.z * 37.0);
    let sai = s.r * (0.3 + 0.7 * smoothstep(0.25, 0.6, sopro.x));
    let novo = clamp(sai * dt * 45.0, 0.0, 1.0);
    comb = min(comb + novo * (1.1 - min(comb, 1.1)), 1.1);
    idade = mix(idade, 0.0, novo);

    // queima: o que sobra diminui no mesmo passo em qualquer lugar, e a língua acaba em ponta
    // no meio do gás e entre as peças falta ar: ele queima devagar e só acende de verdade ao sair dali
    var perto = 0.0;
    var lados = array<vec3<i32>, 6>(X, -X, Y, -Y, Z, -Z);
    for (var j = 0; j < 6; j = j + 1) {
        perto = perto + select(0.0, 0.5, solido(c + lados[j] * 3, k));
        perto = perto + select(0.0, 0.25, solido(c + lados[j] * 6, k));
    }
    let falta = (1.7 - 1.35 * min(comb, 1.0)) * mix(1.0, ABRIGO, min(perto, 1.0));
    let queima = dt / (f.vento.w * 1.5) * falta;
    idade = min(idade + queima, 1.0);
    comb = max(comb - queima * (0.45 + 0.9 * idade), 0.0);
    calor = calor + 5.2 * clamp(comb * 3.0, 0.0, 1.0) * dt;
    calor = calor / (1.0 + dt * (1.0 + 3.4 * calor));

    // empuxo, vento e um pouco de turbulência que a grade não alcança
    u.y = u.y + 20.0 * calor * dt;
    u = u * exp(-0.35 * dt);
    let frio = 1.0 - clamp(calor * 2.5, 0.0, 1.0);
    u = mix(u, f.vento.xyz, (1.0 - exp(-1.2 * dt)) * frio);
    let l = max(0.16 * f.jeito.y, 3.0 * h);
    let r = ruido(vec3<f32>(p.x, p.y - tempo * 1.6, p.z) / l + vec3<f32>(0.31, 0.0, -0.23) * tempo + f.jeito.z * 11.0);
    u = u + (r.yzw - 0.5) * vec3<f32>(26.0, 10.0, 26.0) * clamp(calor * 1.5, 0.0, 1.0) * dt;

    // devolve aos redemoinhos o que a grade grossa amacia
    let w = textureLoad(giro, vec3<i32>(id), 0);
    let g = vec3<f32>(
        forca_do_giro(c + X, k) - forca_do_giro(c - X, k),
        forca_do_giro(c + Y, k) - forca_do_giro(c - Y, k),
        forca_do_giro(c + Z, k) - forca_do_giro(c - Z, k),
    );
    let gl = length(g);
    if (gl > 1e-4) {
        u = u + cross(g / gl, w.xyz) * 9.0 * dt;
    }
    let teto = 0.45 * h * 8.0 / dt;
    u = clamp(u, vec3<f32>(-teto), vec3<f32>(teto));
    textureStore(sai_a, vec3<i32>(id), vec4<f32>(u, 0.0));
    textureStore(sai_b, vec3<i32>(id), vec4<f32>(comb, calor, idade, 0.0));
}

/// Quanto ar sobra ou falta em cada célula. `g` leva, em bits, quais vizinhas são parede e quais são o ar livre.
@compute @workgroup_size(4, 4, 4)
fn cs_sobra(@builtin(global_invocation_id) id: vec3<u32>) {
    let k = i32(id.z) / N.z;
    let c = vec3<i32>(id) - vec3<i32>(0, 0, k * N.z);
    if (fogos[k].jeito.x < 0.5) {
        return;
    }
    if (solido(c, k)) {
        textureStore(sai_d, vec3<i32>(id), vec4<f32>(0.0, 4096.0, 0.0, 0.0));
        return;
    }
    var lados = array<vec3<i32>, 6>(X, -X, Y, -Y, Z, -Z);
    var d = 0.0;
    var bits = 0u;
    for (var i = 0u; i < 6u; i = i + 1u) {
        let v = c + lados[i];
        if (any(v < vec3<i32>(0)) || any(v >= N)) {
            // embaixo é chão; dos lados e em cima o ar entra e sai
            bits = bits | select(64u << i, 1u << i, i == 3u);
            if (i != 3u) {
                d = d + dot(vel(c, k), vec3<f32>(lados[i]));
            }
        } else if (solido(v, k)) {
            bits = bits | (1u << i);
        } else {
            d = d + dot(vel(v, k), vec3<f32>(lados[i]));
        }
    }
    // o gás que sai da superfície ocupa lugar, e o que queima se expande
    let q = textureLoad(gas, vec3<i32>(id), 0);
    let sai = textureLoad(fonte, casa(c, k), 0).r * fogos[k].campo_atlas.w * VAZAO;
    let abre = min(sai, 30.0) + 1.5 * clamp(q.r * 2.0, 0.0, 1.0) * (1.0 - q.b);
    textureStore(sai_d, vec3<i32>(id), vec4<f32>(0.5 * d - abre * fogos[k].origem.w, f32(bits), 0.0, 0.0));
}

/// Pressão que acerta as sobras.
@compute @workgroup_size(4, 4, 4)
fn cs_pressao(@builtin(global_invocation_id) id: vec3<u32>) {
    let k = i32(id.z) / N.z;
    if (fogos[k].jeito.x < 0.5) {
        return;
    }
    let i = vec3<i32>(id);
    let s = textureLoad(sobra, i, 0).rg;
    let bits = u32(s.g);
    if (bits >= 4096u) {
        textureStore(sai_p, i, vec4<f32>(0.0));
        return;
    }
    let aqui = textureLoad(pressao, i, 0).r;
    var lados = array<vec3<i32>, 6>(X, -X, Y, -Y, Z, -Z);
    var soma = 0.0;
    for (var j = 0u; j < 6u; j = j + 1u) {
        if ((bits & (1u << j)) != 0u) {
            soma = soma + aqui;
        } else if ((bits & (64u << j)) == 0u) {
            soma = soma + textureLoad(pressao, i + lados[j], 0).r;
        }
    }
    textureStore(sai_p, i, vec4<f32>((soma - s.r) / 6.0, 0.0, 0.0, 0.0));
}

/// Tira do ar o que a pressão empurra.
@compute @workgroup_size(4, 4, 4)
fn cs_acerta(@builtin(global_invocation_id) id: vec3<u32>) {
    let k = i32(id.z) / N.z;
    if (fogos[k].jeito.x < 0.5) {
        return;
    }
    let i = vec3<i32>(id);
    let bits = u32(textureLoad(sobra, i, 0).g);
    if (bits >= 4096u) {
        textureStore(sai_a, i, vec4<f32>(0.0));
        return;
    }
    let aqui = textureLoad(pressao, i, 0).r;
    var lados = array<vec3<i32>, 6>(X, -X, Y, -Y, Z, -Z);
    var p = array<f32, 6>(0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for (var j = 0u; j < 6u; j = j + 1u) {
        if ((bits & (1u << j)) != 0u) {
            p[j] = aqui;
        } else if ((bits & (64u << j)) == 0u) {
            p[j] = textureLoad(pressao, i + lados[j], 0).r;
        }
    }
    var u = textureLoad(ar, i, 0).xyz - 0.5 * vec3<f32>(p[0] - p[1], p[2] - p[3], p[4] - p[5]);
    // nada entra na parede
    if ((bits & 1u) != 0u) { u.x = min(u.x, 0.0); }
    if ((bits & 2u) != 0u) { u.x = max(u.x, 0.0); }
    if ((bits & 4u) != 0u) { u.y = min(u.y, 0.0); }
    if ((bits & 8u) != 0u) { u.y = max(u.y, 0.0); }
    if ((bits & 16u) != 0u) { u.z = min(u.z, 0.0); }
    if ((bits & 32u) != 0u) { u.z = max(u.z, 0.0); }
    textureStore(sai_a, i, vec4<f32>(u, 0.0));
}
