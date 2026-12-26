// Linhas de depuração com espessura em pixels (quads expandidos na tela), desenhadas numa
// camada própria que o composite põe por cima da imagem final.

struct LIn {
    @location(0) a: vec3<f32>,
    @location(1) width: f32,
    @location(2) b: vec3<f32>,
    @location(3) color: vec4<f32>,
};

struct LOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) side: f32,
};

@vertex
fn vs_line(@builtin(vertex_index) vi: u32, inp: LIn) -> LOut {
    var out: LOut;
    var cs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0)
    );
    let c = cs[vi];
    var ca = frame.view_proj * vec4<f32>(inp.a, 1.0);
    var cb = frame.view_proj * vec4<f32>(inp.b, 1.0);
    // recorta no plano próximo para pontas atrás da câmera
    let eps = 1e-3;
    if (ca.w < eps && cb.w < eps) {
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    if (ca.w < eps) {
        let t = (eps - ca.w) / (cb.w - ca.w);
        ca = mix(ca, cb, t);
    } else if (cb.w < eps) {
        let t = (eps - cb.w) / (ca.w - cb.w);
        cb = mix(cb, ca, t);
    }
    let res = frame.viewport.xy;
    let sa = ca.xy / ca.w * res * 0.5;
    let sb = cb.xy / cb.w * res * 0.5;
    var d = sb - sa;
    if (dot(d, d) < 1e-8) {
        d = vec2<f32>(1.0, 0.0);
    }
    let dir = normalize(d);
    let nrm = vec2<f32>(-dir.y, dir.x);
    let meia = max(inp.width, 0.5) * 0.5 + 0.5;
    var p = mix(ca, cb, c.x);
    let off = nrm * c.y * meia / (res * 0.5);
    p = vec4<f32>(p.xy + off * p.w, p.z, p.w);
    out.clip = p;
    out.color = inp.color;
    out.side = c.y * meia / max(inp.width * 0.5, 0.25);
    return out;
}

fn line_alpha(in: LOut) -> f32 {
    // borda suave de ~1 px
    let s = abs(in.side);
    return clamp((1.0 - s) / max(fwidth(s), 1e-4) + 0.5, 0.0, 1.0);
}

@fragment
fn fs_line(in: LOut) -> @location(0) vec4<f32> {
    let a = in.color.a * line_alpha(in);
    return vec4<f32>(in.color.rgb * a, a);
}

@fragment
fn fs_line_ghost(in: LOut) -> @location(0) vec4<f32> {
    let a = in.color.a * line_alpha(in) * 0.3;
    return vec4<f32>(in.color.rgb * a, a);
}
