// Acúmulo no tempo: mistura o quadro com o anterior, levado ao lugar certo pela profundidade e pelas
// câmeras. Fios mais finos que um pixel e bordas de sombra deixam de acender e apagar. A cor antiga
// é presa à vizinhança da atual, então o que se mexe ou aparece não deixa rastro.

struct Temporal {
    // do espaço de recorte de agora para o do quadro anterior
    volta: mat4x4<f32>,
    // x peso do passado (0 = sem passado), y exposição
    p: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Temporal;
@group(0) @binding(1) var agora_tex: texture_2d<f32>;
@group(0) @binding(2) var antes_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var fundo_tex: SCENE_DEPTH_TYPE;

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> VOut {
    var out: VOut;
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

// Compressão reversível: um ponto muito claro não domina a média.
fn comprime(c: vec3<f32>) -> vec3<f32> {
    let e = c * u.p.y;
    return e / (1.0 + max(e.r, max(e.g, e.b)));
}

fn expande(c: vec3<f32>) -> vec3<f32> {
    return c / (max(1.0 - max(c.r, max(c.g, c.b)), 1e-4) * u.p.y);
}

// Catmull-Rom em cinco leituras: o bilinear repetido borraria a imagem com a câmera andando.
fn antes(uv: vec2<f32>, dim: vec2<f32>) -> vec3<f32> {
    let p = uv * dim;
    let c = floor(p - 0.5) + 0.5;
    let f = p - c;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let t0 = (c - 1.0) / dim;
    let t3 = (c + 2.0) / dim;
    let t12 = (c + w2 / w12) / dim;
    var s = vec4<f32>(0.0);
    s = s + vec4<f32>(comprime(textureSampleLevel(antes_tex, samp, vec2<f32>(t12.x, t0.y), 0.0).rgb), 1.0) * (w12.x * w0.y);
    s = s + vec4<f32>(comprime(textureSampleLevel(antes_tex, samp, vec2<f32>(t0.x, t12.y), 0.0).rgb), 1.0) * (w0.x * w12.y);
    s = s + vec4<f32>(comprime(textureSampleLevel(antes_tex, samp, vec2<f32>(t12.x, t12.y), 0.0).rgb), 1.0) * (w12.x * w12.y);
    s = s + vec4<f32>(comprime(textureSampleLevel(antes_tex, samp, vec2<f32>(t3.x, t12.y), 0.0).rgb), 1.0) * (w3.x * w12.y);
    s = s + vec4<f32>(comprime(textureSampleLevel(antes_tex, samp, vec2<f32>(t12.x, t3.y), 0.0).rgb), 1.0) * (w12.x * w3.y);
    return max(s.rgb / s.w, vec3<f32>(0.0));
}

@fragment
fn fs_temporal(in: VOut) -> @location(0) vec4<f32> {
    let dim = vec2<i32>(textureDimensions(agora_tex));
    let ip = vec2<i32>(in.clip.xy);
    let cru = textureLoad(agora_tex, ip, 0);
    if (u.p.x <= 0.0) {
        return cru;
    }
    let c = comprime(cru.rgb);
    var menor = c;
    var maior = c;
    var soma = vec3<f32>(0.0);
    var quad = vec3<f32>(0.0);
    // profundidade invertida: a maior é a mais perto; a borda anda com o objeto da frente
    var z = 0.0;
    // coberto por chuva, fumaça, sprite ou faísca (o alfa da cena): muda depressa de propósito
    var solto = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let q = clamp(ip + vec2<i32>(x, y), vec2<i32>(0), dim - vec2<i32>(1));
            let t = textureLoad(agora_tex, q, 0);
            let v = comprime(t.rgb);
            solto = max(solto, t.a);
            menor = min(menor, v);
            maior = max(maior, v);
            soma = soma + v;
            quad = quad + v * v;
            // cinco leituras bastam para achar a borda da frente
            if ((x == 0) == (y == 0)) {
                z = max(z, textureLoad(fundo_tex, q, 0));
            }
        }
    }
    let ndc = vec2<f32>(in.uv.x * 2.0 - 1.0, 1.0 - in.uv.y * 2.0);
    let h = u.volta * vec4<f32>(ndc, z, 1.0);
    var uv = vec2<f32>(h.x / h.w * 0.5 + 0.5, 0.5 - h.y / h.w * 0.5);
    // o que está preso à câmera não anda na tela com ela
    if (z >= 0.9) {
        uv = in.uv;
    }
    if ((h.w <= 0.0 && z < 0.9) || any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0))) {
        return cru;
    }
    let media = soma / 9.0;
    let desvio = sqrt(max(quad / 9.0 - media * media, vec3<f32>(0.0)));
    // folga de meio desvio além da vizinhança: o fio que sumiu neste quadro ainda conta
    let velho = clamp(antes(uv, vec2<f32>(dim)), min(menor, media - desvio * 1.5), max(maior, media + desvio * 1.5));
    // em movimento rápido o passado pesa menos
    let andou = length((uv - in.uv) * vec2<f32>(dim));
    let peso = u.p.x * mix(1.0, 0.85, clamp(andou / 24.0, 0.0, 1.0)) * (1.0 - smoothstep(0.04, 0.4, solto));
    return vec4<f32>(expande(mix(c, velho, peso)), cru.a);
}
