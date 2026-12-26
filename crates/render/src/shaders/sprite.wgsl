// Sprites: imagem num plano, fixa no mundo ou voltada para a câmera.

@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var sam: sampler;

struct SIn {
    // w = destaque
    @location(0) centro: vec4<f32>,
    // meia largura; w = voltado para a câmera
    @location(1) direita: vec4<f32>,
    @location(2) cima: vec4<f32>,
    // canto superior esquerdo e inferior direito
    @location(3) uv: vec4<f32>,
    @location(4) cor: vec4<f32>,
};

struct SOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) cor: vec4<f32>,
    @location(2) world: vec3<f32>,
    @location(3) @interpolate(flat) luz: vec3<f32>,
    @location(4) @interpolate(flat) destaque: f32,
};

@vertex
fn vs_sprite(@builtin(vertex_index) vi: u32, inp: SIn) -> SOut {
    var out: SOut;
    var cs = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let c = cs[vi];
    var d = inp.direita.xyz;
    var u = inp.cima.xyz;
    if (inp.direita.w > 0.5) {
        d = normalize(frame.inv_view[0].xyz) * length(d);
        u = normalize(frame.inv_view[1].xyz) * length(u);
    }
    let w = inp.centro.xyz + d * c.x + u * c.y;
    out.clip = frame.view_proj * vec4<f32>(w, 1.0);
    out.uv = vec2<f32>(mix(inp.uv.x, inp.uv.z, c.x * 0.5 + 0.5), mix(inp.uv.w, inp.uv.y, c.y * 0.5 + 0.5));
    out.cor = inp.cor;
    out.world = w;
    out.destaque = inp.centro.w;
    if (frame.flags.x > 0.5) {
        out.luz = vec3<f32>(1.0) + luzes_difusas(inp.centro.xyz);
    } else {
        let sh = shadow_factor(inp.centro.xyz, frame.light_dir.xyz);
        out.luz = luz_ambiente(vec3<f32>(0.0, 0.5, 0.0)) + luzes_difusas(inp.centro.xyz)
            + frame.light_radiance.rgb * sh * (0.25 + 0.35 * max(frame.light_dir.y, 0.0));
    }
    return out;
}

@fragment
fn fs_sprite(in: SOut) -> @location(0) vec4<f32> {
    let t = textureSample(tex, sam, in.uv) * in.cor;
    if (t.a < 0.004) {
        discard;
    }
    if (frame.flags.y > 0.5) {
        return vec4<f32>(vec3<f32>(luminance(t.rgb) * 0.6 + 0.1) * t.a, t.a);
    }
    let c = apply_fog(t.rgb * in.luz, in.world);
    return vec4<f32>(c * t.a, t.a);
}

@fragment
fn fs_sprite_mascara(in: SOut) -> @location(0) vec4<f32> {
    let a = textureSample(tex, sam, in.uv).a * in.cor.a;
    if (in.destaque < 0.5 || a < 0.1) {
        discard;
    }
    return vec4<f32>(in.destaque * 0.5, 0.0, 0.0, 1.0);
}
