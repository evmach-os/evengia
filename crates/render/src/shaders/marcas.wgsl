// Marcas em superfícies (bala, queimado, respingo, poça, pegada, pneu): uma caixa projetada sobre o que
// já foi desenhado. A cor do que está embaixo aparece entre os furos do desenho; a marca tem luz própria.

@group(1) @binding(0) var scene_depth: SCENE_DEPTH_TYPE;

struct KIn {
    // do mundo para a caixa unitária (−0,5..0,5; z = para fora da superfície), linhas
    @location(0) l0: vec4<f32>,
    @location(1) l1: vec4<f32>,
    @location(2) l2: vec4<f32>,
    // da caixa para o mundo, linhas
    @location(3) m0: vec4<f32>,
    @location(4) m1: vec4<f32>,
    @location(5) m2: vec4<f32>,
    // rgb cor linear, w tipo
    @location(6) cor: vec4<f32>,
    // x força 0..1, y idade s, z semente 0..1, w seco 0..1
    @location(7) p: vec4<f32>,
};

struct KOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) l0: vec4<f32>,
    @location(1) @interpolate(flat) l1: vec4<f32>,
    @location(2) @interpolate(flat) l2: vec4<f32>,
    @location(3) @interpolate(flat) cor: vec4<f32>,
    @location(4) @interpolate(flat) p: vec4<f32>,
    @location(5) @interpolate(flat) fora: vec3<f32>,
};

@vertex
fn vs_marca(@builtin(vertex_index) vi: u32, inp: KIn) -> KOut {
    // cubo de 36 vértices
    var cantos = array<u32, 36>(
        0u, 2u, 1u, 1u, 2u, 3u, 4u, 5u, 6u, 5u, 7u, 6u, 0u, 1u, 4u, 1u, 5u, 4u,
        2u, 6u, 3u, 3u, 6u, 7u, 0u, 4u, 2u, 2u, 4u, 6u, 1u, 3u, 5u, 3u, 7u, 5u
    );
    let k = cantos[vi];
    let c = vec4<f32>(f32(k & 1u) - 0.5, f32((k >> 1u) & 1u) - 0.5, f32((k >> 2u) & 1u) - 0.5, 1.0);
    let w = vec3<f32>(dot(inp.m0, c), dot(inp.m1, c), dot(inp.m2, c));
    var out: KOut;
    out.clip = frame.view_proj * vec4<f32>(w, 1.0);
    out.l0 = inp.l0;
    out.l1 = inp.l1;
    out.l2 = inp.l2;
    out.cor = inp.cor;
    out.p = inp.p;
    out.fora = normalize(vec3<f32>(inp.m0.z, inp.m1.z, inp.m2.z));
    return out;
}

fn mundo_no_pixel(ip: vec2<i32>) -> vec4<f32> {
    let dims = vec2<i32>(textureDimensions(scene_depth));
    let q = clamp(ip, vec2<i32>(0), dims - vec2<i32>(1));
    let d = textureLoad(scene_depth, q, 0);
    let f = vec2<f32>(q) + 0.5;
    let ndc = vec2<f32>(f.x * frame.viewport.z * 2.0 - 1.0, 1.0 - f.y * frame.viewport.w * 2.0);
    let p = frame.inv_view_proj * vec4<f32>(ndc, d, 1.0);
    return vec4<f32>(p.xyz / p.w, d);
}

// Mancha irregular: distância 0 no meio e 1 na borda, com dedos que saem dela.
fn mancha(uv: vec2<f32>, s: f32, dedos: f32) -> f32 {
    let r = length(uv);
    let a = atan2(uv.y, uv.x);
    let volta = vec2<f32>(cos(a), sin(a));
    let borda = 0.62 + 0.3 * (noise2(volta * dedos + s * 37.0) - 0.5) + 0.12 * (noise2(volta * dedos * 3.1 + s * 91.0) - 0.5);
    return r / borda;
}

// Contorno quebrado em facetas: 0 no meio, 1 na borda de raio médio `raio`, em metros. O número de
// pontas e o tamanho de cada uma mudam com a semente.
fn caco(q: vec2<f32>, s: f32, raio: f32, pontas: f32) -> f32 {
    let base = u32(s * 65521.0) * 17u;
    let n = pontas + floor(5.0 * hash1u(base + 401u));
    let a = (atan2(q.y, q.x) / 6.2831853 + 0.5) * n;
    let k = floor(a);
    let r0 = hash1u(base + u32(k) % u32(n));
    let r1 = hash1u(base + (u32(k) + 1u) % u32(n));
    return length(q) / (raio * (0.72 + 0.56 * mix(r0, r1, fract(a))));
}

// Contorno arredondado e irregular, sem pontas: o de terra solta.
fn cavado(q: vec2<f32>, s: f32, raio: f32) -> f32 {
    let r = length(q);
    let volta = q / max(r, 1e-6);
    let largo = noise2(volta * 1.1 + s * 173.0) - 0.5;
    let miudo = noise2(volta * 4.3 + s * 311.0) - 0.5;
    return r / (raio * (1.0 + 0.42 * largo + 0.2 * miudo));
}

// Pedaços miúdos espalhados: 1 em cima de um deles. `passo` = distância entre eles, m.
fn migalhas(q: vec2<f32>, s: f32, passo: f32, fracao: f32) -> f32 {
    let g = q / passo + s * 91.0;
    let k = vec2<i32>(floor(g));
    let h = hash2i(k + 13);
    let meio = 0.3 + 0.4 * vec2<f32>(hash2i(k + 57), hash2i(k + 101));
    let tam = 0.14 + 0.24 * hash2i(k + 211);
    return step(1.0 - fracao, h) * (1.0 - smoothstep(tam * 0.7, tam, length(fract(g) - meio)));
}

@fragment
fn fs_marca(in: KOut) -> @location(0) vec4<f32> {
    let ip = vec2<i32>(in.clip.xy);
    let w = mundo_no_pixel(ip);
    // derivadas pela profundidade: a normal da superfície de baixo
    let dx = mundo_no_pixel(ip + vec2<i32>(1, 0)).xyz - w.xyz;
    let dy = mundo_no_pixel(ip + vec2<i32>(0, 1)).xyz - w.xyz;
    let h = vec4<f32>(w.xyz, 1.0);
    let c = vec3<f32>(dot(in.l0, h), dot(in.l1, h), dot(in.l2, h));
    if (w.w <= 0.0 || any(abs(c) > vec3<f32>(0.5))) {
        discard;
    }
    var n = safe_normalize(cross(dy, dx), in.fora);
    n = n * sign(dot(n, -view_dir_to(w.xyz)) + 1e-6);
    // face de lado (quina, objeto na frente) não recebe
    let de_frente = smoothstep(0.25, 0.6, dot(n, in.fora));
    if (de_frente <= 0.0) {
        discard;
    }
    let uv = c.xy * 2.0;
    let r = length(uv);
    let s = in.p.z;
    let tipo = i32(round(in.cor.w));
    let grao = noise2(uv * 9.0 + s * 53.0);
    // o mesmo ponto em metros: o estrago tem o tamanho do material, não o da caixa
    let pm = uv * (0.5 / max(length(in.l0.xyz), 1e-6));
    let dist = length(pm);
    // para onde o ponto fica do centro, no mundo: inclina a normal nas bordas do buraco
    let radial = (normalize(in.l0.xyz) * pm.x + normalize(in.l1.xyz) * pm.y) / max(dist, 1e-5);
    var m: Mat;
    m.albedo = in.cor.rgb;
    m.roughness = 0.85;
    m.f0 = vec3<f32>(0.04);
    var a = 0.0;
    var ns = n;
    switch tipo {
        // pedra e tijolo: furo, lasca clara em facetas (6 a 9 cm) e pó em volta
        case 0: {
            let furo = 1.0 - smoothstep(0.34, 0.5, mancha(pm * 14.5, s, 2.6));
            // contorno quebrado: facetas grandes com dentes miúdos por cima, sem mudar o tamanho médio
            let volta = atan2(pm.y, pm.x) / 6.2831853 + 0.5;
            let dente = hash1u(u32(volta * 23.0) + u32(s * 5003.0));
            let c0 = caco(pm, s, 0.043, 7.0) * (0.88 + 0.24 * dente);
            let lasca = 1.0 - smoothstep(0.94, 1.03, c0);
            // cada faceta pega a luz de um jeito, e a de dentro é um degrau mais fundo e escuro
            let degrau = 1.0 - smoothstep(0.92, 1.04, caco(pm, s + 0.37, 0.028, 6.0));
            let faceta = mix(
                0.68 + 0.5 * hash1u(u32(volta * 11.0 + s * 3.0) + u32(s * 977.0)),
                0.42 + 0.26 * hash1u(u32(volta * 7.0) + u32(s * 1409.0)),
                degrau
            );
            let claro = min((in.cor.rgb * 1.5 + 0.06) * faceta * (0.85 + 0.3 * grao), vec3<f32>(0.9));
            let risco = smoothstep(0.98, 1.03, c0) * (1.0 - smoothstep(1.06, 1.16, c0));
            let po = (1.0 - smoothstep(0.03, 0.10, dist)) * (0.2 + 0.4 * grao) * 0.7;
            let solta = migalhas(pm, s, 0.013, 0.3) * (1.0 - smoothstep(0.075, 0.105, dist)) * smoothstep(0.042, 0.052, dist);
            m.albedo = mix(in.cor.rgb * 1.25, in.cor.rgb * 0.3, risco);
            m.albedo = mix(m.albedo, claro, max(lasca, solta));
            m.albedo = mix(m.albedo, vec3<f32>(0.012), furo);
            a = max(max(lasca, risco * 0.6), max(po, solta * 0.9));
            ns = normalize(n - radial * 0.6 * lasca * (1.0 - furo) * smoothstep(0.15, 0.7, c0));
        }
        // madeira: farpas claras no sentido da tábua (x da caixa), 5 a 8 cm
        case 1: {
            let fibra = floor(pm.y / 0.0042 + s * 50.0);
            let lado = select(0u, 911u, pm.x > 0.0);
            let h = hash1u(u32(i32(fibra) + 4096) * 7u + lado + u32(s * 733.0));
            let largo = sqrt(max(1.0 - (pm.y / 0.018) * (pm.y / 0.018), 0.0));
            let ate = (0.022 + 0.022 * h) * pow(largo, 0.7);
            // fora da largura não há farpa nenhuma: sem isto sobra um risco no meio
            let farpa = (1.0 - smoothstep(ate * 0.9, ate + 0.0015, abs(pm.x))) * step(abs(pm.y), 0.0175);
            let sulco = smoothstep(0.0, 0.25, abs(fract(pm.y / 0.0042 + s * 50.0) - 0.5) * 2.0);
            let sombra = (1.0 - smoothstep(ate, ate + 0.006, abs(pm.x))) * step(abs(pm.y), 0.021);
            let furo = 1.0 - smoothstep(0.32, 0.48, mancha(pm * 17.3, s, 2.0));
            let claro = min(in.cor.rgb * (1.6 + 0.6 * h), vec3<f32>(0.92)) * mix(1.0, 0.55, 1.0 - sulco);
            m.albedo = mix(in.cor.rgb * 0.16, claro, farpa);
            m.albedo = mix(m.albedo, vec3<f32>(0.02, 0.014, 0.01), furo);
            a = max(max(farpa, sombra * 0.75), furo);
        }
        // ferro: afundado para dentro, 4 a 6 cm. A pintura escurece no fundo, mais do lado de cima, onde a borda faz
        // sombra; na quina, um fio de metal exposto que falha. Nada escuro por fora: leria como peça saliente
        case 2: {
            let c2 = caco(pm, s, 0.027, 10.0);
            let dentro = 1.0 - smoothstep(0.86, 1.0, c2);
            // o alto do mundo no plano da marca; em chão e teto não há lado de cima
            let alto = vec2<f32>(normalize(in.l0.xyz).y, normalize(in.l1.xyz).y);
            let lado = dot(pm / max(dist, 1e-5), alto);
            let sombra = dentro * clamp(0.62 + 0.3 * lado - 0.25 * smoothstep(0.3, 0.95, c2) * (0.5 - 0.5 * lado), 0.0, 0.92);
            let falha = noise2(vec2<f32>(atan2(pm.y, pm.x) * 2.3, s * 71.0));
            let fio = smoothstep(0.8, 0.9, c2) * (1.0 - smoothstep(0.97, 1.05, c2)) * smoothstep(0.22, 0.6, falha + 0.22 - 0.22 * lado);
            m.albedo = mix(vec3<f32>(0.02), vec3<f32>(0.66, 0.67, 0.68), fio);
            m.f0 = mix(vec3<f32>(0.04), vec3<f32>(0.4), fio);
            m.roughness = 0.45;
            a = max(sombra, fio * 0.95);
            ns = normalize(n - radial * 0.7 * dentro * smoothstep(0.1, 0.7, c2));
        }
        // estilhaço em vidro: furo, anéis e raios brancos
        case 3: {
            let ang = atan2(uv.y, uv.x);
            let k = floor((ang + 3.1416) / 6.2832 * 11.0);
            let raio = abs(fract((ang + 3.1416) / 6.2832 * 11.0 + 0.35 * (noise2(vec2<f32>(k, r * 3.0) + s * 7.0) - 0.5)) - 0.5);
            let fio = (1.0 - smoothstep(0.0, 0.09 / max(r, 0.08), raio)) * (1.0 - smoothstep(0.4 + 0.6 * hash1u(u32(k) + u32(s * 999.0)), 1.0, r));
            let anel = 1.0 - smoothstep(0.0, 0.05, abs(r - 0.32 - 0.05 * noise2(vec2<f32>(k, s * 9.0))));
            m.albedo = vec3<f32>(0.85, 0.9, 0.92);
            m.roughness = 0.2;
            a = clamp(fio * 0.8 + anel * 0.35, 0.0, 0.9);
            let furo = 1.0 - smoothstep(0.05, 0.08, r);
            m.albedo = mix(m.albedo, vec3<f32>(0.01), furo);
            a = max(a, furo);
        }
        // queimado: fuligem que some para fora
        case 4: {
            let d = mancha(uv, s, 1.8);
            a = pow(clamp(1.0 - d, 0.0, 1.0), 0.6) * (0.65 + 0.35 * grao) * 0.95;
            m.albedo = mix(vec3<f32>(0.01), vec3<f32>(0.05, 0.04, 0.035), d);
        }
        // respingo (sangue, lama): gotas alongadas no rumo do golpe (x da caixa)
        case 5: {
            let q = vec2<f32>(uv.x * 0.75 - 0.18 * uv.x * uv.x, uv.y);
            let nucleo = 1.0 - smoothstep(0.85, 1.0, mancha(q * 2.1, s, 3.2));
            let cel = floor(uv * 6.0);
            let fr = fract(uv * 6.0) - 0.5 - 0.5 * (vec2<f32>(hash2i(vec2<i32>(cel) + i32(s * 977.0)), hash2i(vec2<i32>(cel) + i32(s * 577.0) + 31)) - 0.5);
            let tam = 0.4 * hash2i(vec2<i32>(cel) + i32(s * 311.0) + 7) * (1.0 - r);
            let gota = 1.0 - smoothstep(tam * 0.7, tam, length(fr * vec2<f32>(0.6, 1.0)));
            a = max(nucleo, gota * step(0.02, tam));
            m.roughness = mix(0.12, 0.7, in.p.w);
            m.albedo = in.cor.rgb * mix(0.55, 0.3, in.p.w);
        }
        // poça: lisa, brilhante, seca da borda para o meio
        case 6: {
            let d = mancha(uv, s, 1.5);
            let seca = in.p.w;
            let molhada = 1.0 - smoothstep(0.9 - seca * 0.9, 1.0 - seca * 0.8, d);
            a = 1.0 - smoothstep(0.93, 1.0, d);
            m.albedo = in.cor.rgb * mix(0.35, 0.5, molhada);
            m.roughness = mix(0.75, 0.07, molhada);
            a = a * mix(0.75, 0.97, molhada);
            // superfície de líquido é plana
            ns = normalize(mix(n, in.fora, 0.8 * molhada));
        }
        // pegada: sola com sulcos (y = comprimento)
        case 7: {
            let q = vec2<f32>(uv.x * 2.1, uv.y);
            let sola = max(length((q - vec2<f32>(0.0, 0.38)) / vec2<f32>(0.8, 0.52)), 0.0);
            let salto = length((q - vec2<f32>(0.0, -0.62)) / vec2<f32>(0.62, 0.32));
            let forma = 1.0 - smoothstep(0.9, 1.0, min(sola, salto));
            let sulco = 0.55 + 0.45 * smoothstep(-0.2, 0.3, sin(uv.y * 26.0 + uv.x * 3.0));
            // sola cheia tapa os sulcos; quase limpa, só as cristas pintam
            let cheia = smoothstep(0.45, 0.95, in.p.x);
            a = forma * mix(sulco * (0.55 + 0.4 * grao), 0.9 + 0.1 * grao, cheia);
            m.roughness = mix(0.35, 0.9, in.p.w);
        }
        // terra, areia e neve: cova escura, beirada erguida e torrões em volta, 8 a 10 cm
        case 9: {
            let c9 = cavado(pm, s, 0.036);
            let cova = 1.0 - smoothstep(0.7, 1.0, c9);
            let beira = smoothstep(0.8, 1.05, c9) * (1.0 - smoothstep(1.1, 1.6, c9));
            // terra revirada, mais clara e falhada, que rareia para fora
            let monte = noise2(pm * 95.0 + s * 401.0);
            let solta = smoothstep(0.9, 1.1, c9) * (1.0 - smoothstep(1.2, 2.0, c9)) * smoothstep(0.3, 0.62, monte);
            let torrao = migalhas(pm, s, 0.021, 0.6) * (1.0 - smoothstep(0.064, 0.087, dist)) * smoothstep(0.036, 0.046, dist);
            let clara = migalhas(pm + 0.0071, s, 0.016, 0.45) * (1.0 - smoothstep(0.06, 0.084, dist)) * smoothstep(0.038, 0.048, dist);
            m.albedo = mix(min(in.cor.rgb * (1.7 + 0.6 * grao), vec3<f32>(0.9)), in.cor.rgb * 0.22, cova);
            m.albedo = mix(m.albedo, in.cor.rgb * 0.25, torrao * (1.0 - clara));
            a = max(max(cova * 0.97, max(beira * (0.4 + 0.45 * grao), solta * 0.8)), max(torrao * 0.9, clara * 0.85));
            ns = normalize(n + radial * (0.3 * beira - 0.6 * cova));
        }
        // pneu: duas faixas de borracha com blocos (y = rumo do carro)
        default: {
            let larg = 1.0 - smoothstep(0.82, 0.98, abs(uv.x));
            let bloco = smoothstep(-0.4, 0.1, sin(uv.y * 34.0 + abs(uv.x) * 7.0)) * smoothstep(0.02, 0.07, abs(abs(uv.x) - 0.42));
            let ponta = 1.0 - smoothstep(0.85, 1.0, abs(uv.y));
            a = larg * ponta * (0.45 + 0.4 * bloco) * (0.6 + 0.5 * grao);
        }
    }
    a = clamp(a * in.p.x * de_frente, 0.0, 1.0);
    // a caixa termina aos poucos para dentro e para fora da superfície
    a = a * (1.0 - smoothstep(0.35, 0.5, abs(c.z)));
    if (a < 0.004) {
        discard;
    }
    let sh = shadow_factor(w.xyz, n) * sol_rasante(n);
    let v = -view_dir_to(w.xyz);
    var col = shade(m, ns, v, w.xyz, sh, 1.0);
    col = apply_fog(col, w.xyz);
    return vec4<f32>(col * a, a);
}
