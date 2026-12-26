// Bloom: pré-filtro com limiar suave, cadeia de redução e de ampliação (filtro tenda).

struct Bloom {
    // x limiar, y joelho, z filtro de 13 amostras (1) ou 4 (0), w peso da ampliação
    params: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> bloom: Bloom;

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

fn tap(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, uv, 0.0).rgb;
}

fn downsample(uv: vec2<f32>) -> vec3<f32> {
    let ts = 1.0 / vec2<f32>(textureDimensions(src));
    if (bloom.params.z < 0.5) {
        let a = tap(uv + ts * vec2<f32>(-0.5, -0.5));
        let b = tap(uv + ts * vec2<f32>(0.5, -0.5));
        let c = tap(uv + ts * vec2<f32>(-0.5, 0.5));
        let d = tap(uv + ts * vec2<f32>(0.5, 0.5));
        return (a + b + c + d) * 0.25;
    }
    // 13 amostras (Jimenez, "Next Generation Post Processing in Call of Duty")
    let a = tap(uv + ts * vec2<f32>(-2.0, -2.0));
    let b = tap(uv + ts * vec2<f32>(0.0, -2.0));
    let c = tap(uv + ts * vec2<f32>(2.0, -2.0));
    let d = tap(uv + ts * vec2<f32>(-2.0, 0.0));
    let e = tap(uv);
    let f = tap(uv + ts * vec2<f32>(2.0, 0.0));
    let g = tap(uv + ts * vec2<f32>(-2.0, 2.0));
    let h = tap(uv + ts * vec2<f32>(0.0, 2.0));
    let i = tap(uv + ts * vec2<f32>(2.0, 2.0));
    let j = tap(uv + ts * vec2<f32>(-1.0, -1.0));
    let k = tap(uv + ts * vec2<f32>(1.0, -1.0));
    let l = tap(uv + ts * vec2<f32>(-1.0, 1.0));
    let m = tap(uv + ts * vec2<f32>(1.0, 1.0));
    var o = e * 0.125;
    o = o + (a + c + g + i) * 0.03125;
    o = o + (b + d + f + h) * 0.0625;
    o = o + (j + k + l + m) * 0.125;
    return o;
}

@fragment
fn fs_prefilter(in: VOut) -> @location(0) vec4<f32> {
    var c = min(downsample(in.uv), vec3<f32>(80.0));
    let limiar = bloom.params.x;
    let joelho = max(bloom.params.y, 1e-4);
    let br = max(c.r, max(c.g, c.b));
    var rq = clamp(br - limiar + joelho, 0.0, 2.0 * joelho);
    rq = rq * rq / (4.0 * joelho);
    let peso = max(rq, br - limiar) / max(br, 1e-4);
    c = c * peso;
    return vec4<f32>(c, 1.0);
}

@fragment
fn fs_down(in: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(downsample(in.uv), 1.0);
}

@fragment
fn fs_up(in: VOut) -> @location(0) vec4<f32> {
    let ts = 1.0 / vec2<f32>(textureDimensions(src));
    var o = tap(uv_off(in.uv, ts, -1.0, -1.0)) * 1.0;
    o = o + tap(uv_off(in.uv, ts, 0.0, -1.0)) * 2.0;
    o = o + tap(uv_off(in.uv, ts, 1.0, -1.0)) * 1.0;
    o = o + tap(uv_off(in.uv, ts, -1.0, 0.0)) * 2.0;
    o = o + tap(in.uv) * 4.0;
    o = o + tap(uv_off(in.uv, ts, 1.0, 0.0)) * 2.0;
    o = o + tap(uv_off(in.uv, ts, -1.0, 1.0)) * 1.0;
    o = o + tap(uv_off(in.uv, ts, 0.0, 1.0)) * 2.0;
    o = o + tap(uv_off(in.uv, ts, 1.0, 1.0)) * 1.0;
    return vec4<f32>(o / 16.0 * bloom.params.w, 1.0);
}

fn uv_off(uv: vec2<f32>, ts: vec2<f32>, x: f32, y: f32) -> vec2<f32> {
    return uv + ts * vec2<f32>(x, y);
}
