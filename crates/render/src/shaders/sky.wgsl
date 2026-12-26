// Céu procedural num triângulo de tela cheia, desenhado no fundo (profundidade 0, a mais distante).

struct SkyOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vi: u32) -> SkyOut {
    var out: SkyOut;
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    out.clip = vec4<f32>(x, y, 0.0, 1.0);
    out.ndc = vec2<f32>(x, y);
    return out;
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let ndc = in.ndc;
    if (frame.flags.y > 0.5) {
        // depuração: fundo neutro
        let g = mix(0.03, 0.09, ndc.y * 0.5 + 0.5);
        return vec4<f32>(g, g, g * 1.1, 1.0);
    }
    if (frame.flags.x > 0.5) {
        // 2D: gradiente vertical simples com as cores do céu
        let t = clamp(ndc.y * 0.5 + 0.5, 0.0, 1.0);
        let c = mix(frame.sky_horizon.rgb, frame.sky_zenith.rgb, t);
        return vec4<f32>(c, 1.0);
    }
    var dir: vec3<f32>;
    if (frame.flags.z > 0.5) {
        // ortográfica: espalha as direções em volta da frente para ainda haver gradiente
        let fwd = -normalize(frame.inv_view[2].xyz);
        let rgt = normalize(frame.inv_view[0].xyz);
        let up = normalize(frame.inv_view[1].xyz);
        let aspect = frame.viewport.x * frame.viewport.w;
        dir = normalize(fwd + rgt * ndc.x * aspect * 0.5 + up * ndc.y * 0.5);
    } else {
        let p = frame.inv_view_proj * vec4<f32>(ndc, 0.0, 1.0);
        dir = normalize(p.xyz / p.w - frame.camera_pos.xyz);
    }
    var c = sky_full(dir, true);
    // névoa densa também esconde o céu perto do horizonte
    let nevoa = clamp(frame.fog.w * 1.2, 0.0, 1.0) * (1.0 - smoothstep(0.0, 0.5, dir.y));
    c = mix(c, fog_color(dir), nevoa);
    return vec4<f32>(c, 1.0);
}
