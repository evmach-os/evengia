// Composição final: bloom, exposição, tonemapping ACES, correção de cor, camada de
// depuração, vinheta, codificação sRGB (quando o alvo não é sRGB) e pontilhado.

struct Post {
    // x exposição, y intensidade do bloom, z contraste, w saturação
    a: vec4<f32>,
    // x temperatura, y vinheta, z tonemapping ligado, w codificar sRGB
    b: vec4<f32>,
    // x camada de depuração presente, y pontilhado, z contorno presente, w cena em resolução menor
    c: vec4<f32>,
    // x visão noturna
    d: vec4<f32>,
};

@group(0) @binding(0) var hdr: texture_2d<f32>;
@group(0) @binding(1) var bloom_tex: texture_2d<f32>;
@group(0) @binding(2) var overlay_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;
@group(0) @binding(4) var<uniform> post: Post;
@group(0) @binding(5) var mascara_tex: texture_2d<f32>;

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

fn rrt_odt(v: vec3<f32>) -> vec3<f32> {
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.4329510) + 0.238081;
    return a / b;
}

// ACES ajustado (Stephen Hill)
fn aces(c: vec3<f32>) -> vec3<f32> {
    let ent = mat3x3<f32>(
        vec3<f32>(0.59719, 0.07600, 0.02840),
        vec3<f32>(0.35458, 0.90834, 0.13383),
        vec3<f32>(0.04823, 0.01566, 0.83777)
    );
    let sai = mat3x3<f32>(
        vec3<f32>(1.60475, -0.10208, -0.00327),
        vec3<f32>(-0.53108, 1.10813, -0.07276),
        vec3<f32>(-0.07367, -0.00605, 1.07602)
    );
    return clamp(sai * rrt_odt(ent * c), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    let x = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = x * 12.92;
    let hi = 1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(hi, lo, x <= vec3<f32>(0.0031308));
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 = p3 + dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

// Cena ampliada da resolução interna: bilinear com realce limitado às cores vizinhas.
fn cena_ampliada(uv: vec2<f32>) -> vec3<f32> {
    let px = 1.0 / vec2<f32>(textureDimensions(hdr));
    let c = textureSampleLevel(hdr, samp, uv, 0.0).rgb;
    let e = textureSampleLevel(hdr, samp, uv - vec2<f32>(px.x, 0.0), 0.0).rgb;
    let d = textureSampleLevel(hdr, samp, uv + vec2<f32>(px.x, 0.0), 0.0).rgb;
    let b = textureSampleLevel(hdr, samp, uv - vec2<f32>(0.0, px.y), 0.0).rgb;
    let a = textureSampleLevel(hdr, samp, uv + vec2<f32>(0.0, px.y), 0.0).rgb;
    let menor = min(c, min(min(e, d), min(a, b)));
    let maior = max(c, max(max(e, d), max(a, b)));
    return clamp(c + (c - (e + d + a + b) * 0.25) * 0.6, menor, maior);
}

// Contorno: fora do objeto, a até dois pixels da borda dele.
fn contorno(uv: vec2<f32>) -> vec4<f32> {
    let px = vec2<f32>(dpdx(uv.x), dpdy(uv.y)) * 2.0;
    let eu = textureSampleLevel(mascara_tex, samp, uv, 0.0).r;
    var maior = 0.0;
    for (var k = 0; k < 8; k = k + 1) {
        let ang = f32(k) * 0.7853982;
        let o = vec2<f32>(cos(ang), sin(ang)) * px;
        maior = max(maior, textureSampleLevel(mascara_tex, samp, uv + o, 0.0).r);
    }
    let forca = clamp((maior - eu) * 2.0, 0.0, 1.0) * step(0.02, maior);
    let cor = select(vec3<f32>(0.6, 0.8, 1.0), vec3<f32>(1.0, 0.45, 0.05), maior > 0.6);
    return vec4<f32>(cor, forca);
}

@fragment
fn fs_composite(in: VOut) -> @location(0) vec4<f32> {
    let marca = contorno(in.uv);
    var c: vec3<f32>;
    if (post.c.w > 0.5) {
        c = cena_ampliada(in.uv);
    } else {
        let dims = vec2<i32>(textureDimensions(hdr));
        let ip = clamp(vec2<i32>(in.clip.xy), vec2<i32>(0), dims - vec2<i32>(1));
        c = textureLoad(hdr, ip, 0).rgb;
    }
    let bl = textureSampleLevel(bloom_tex, samp, in.uv, 0.0).rgb;
    c = c + bl * post.a.y;
    if (post.b.z > 0.5) {
        c = c * post.a.x;
        // balanço de branco: temperatura positiva aquece, negativa esfria
        let t = post.b.x;
        c = c * vec3<f32>(1.0 + 0.12 * t, 1.0, 1.0 - 0.12 * t);
        if (post.d.x > 0.0) {
            // no escuro o olho quase não vê cor e puxa para o azul; perto de lâmpada, vê
            let lum = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
            let escuro = post.d.x * (1.0 - smoothstep(0.1, 0.6, lum));
            c = mix(c, lum * vec3<f32>(0.72, 0.95, 1.5), escuro * 0.78);
        }
        c = aces(c);
        // contraste e saturação em espaço perceptual
        var g = pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
        g = (g - 0.5) * post.a.z + 0.5;
        let l = dot(g, vec3<f32>(0.2126, 0.7152, 0.0722));
        g = mix(vec3<f32>(l), g, post.a.w);
        c = pow(clamp(g, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
    } else {
        c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    // vinheta
    let d = length(in.uv - vec2<f32>(0.5)) * 1.41421;
    c = c * (1.0 - post.b.y * smoothstep(0.45, 1.15, d));
    if (post.c.z > 0.5) {
        c = mix(c, marca.rgb, marca.a);
    }
    // camada de depuração (pré-multiplicada)
    if (post.c.x > 0.5) {
        let ov = textureSampleLevel(overlay_tex, samp, in.uv, 0.0);
        c = c * (1.0 - ov.a) + ov.rgb;
    }
    // saída: 0 = alvo sRGB (o hardware codifica), 1 = alvo unorm (codifica aqui), 2 = float
    let modo = post.b.w;
    if (modo > 1.5) {
        return vec4<f32>(c, 1.0);
    }
    // pontilhado em espaço sRGB contra degraus de 8 bits
    let s = to_srgb(c) + (hash12(in.clip.xy) - 0.5) * post.c.y;
    if (modo > 0.5) {
        return vec4<f32>(s, 1.0);
    }
    return vec4<f32>(from_srgb(s), 1.0);
}

fn from_srgb(s: vec3<f32>) -> vec3<f32> {
    let x = clamp(s, vec3<f32>(0.0), vec3<f32>(1.0));
    let lo = x / 12.92;
    let hi = pow((x + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, x <= vec3<f32>(0.04045));
}
