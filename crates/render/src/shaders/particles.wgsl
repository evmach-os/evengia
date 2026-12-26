// Partículas opacas como impostores esféricos instanciados (3D) ou círculos chapados (2D), e o
// passe de sombra das esferas.

struct PIn {
    @location(0) pos_radius: vec4<f32>,
    // cor linear RGBA
    @location(1) color: vec4<f32>,
    // rugosidade, emissão/16, opacidade, destaque/2
    @location(2) material: vec4<f32>,
    // molhado, queimado, congelado (0..255), tipo | depuração << 4
    @location(3) state: vec4<u32>,
};

struct POut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) center_view: vec3<f32>,
    @location(1) @interpolate(flat) radius: f32,
    @location(2) quad_view: vec3<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) material: vec4<f32>,
    @location(5) @interpolate(flat) state: vec4<u32>,
    @location(6) quad_uv: vec2<f32>,
    @location(7) @interpolate(flat) seed: f32,
};

struct FragOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

fn quad_corner(vi: u32) -> vec2<f32> {
    var c = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    return c[vi];
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inp: PIn) -> POut {
    var out: POut;
    let pr = posicao_da_instancia(inp.pos_radius, inp.state.w);
    let corner = quad_corner(vi);
    let r = max(pr.w, 1e-5);
    let c = (frame.view * vec4<f32>(pr.xyz, 1.0)).xyz;
    var right = vec3<f32>(1.0, 0.0, 0.0);
    var up = vec3<f32>(0.0, 1.0, 0.0);
    var size = r;
    let flat2d = frame.flags.x > 0.5;
    if (!flat2d && frame.flags.z < 0.999) {
        let d = length(c);
        if (d <= r * 1.02) {
            // câmera dentro da esfera: descarta o quad
            out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
            return out;
        }
        let f = -c / d;
        let ref_up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(f.y) > 0.99);
        right = normalize(cross(ref_up, f));
        up = cross(f, right);
        size = max(r * d / sqrt(max(d * d - r * r, 1e-10)), r);
    }
    size = size * 1.08;
    let qv = c + (right * corner.x + up * corner.y) * size;
    out.clip = frame.proj * vec4<f32>(qv, 1.0);
    out.center_view = c;
    out.radius = r;
    out.quad_view = qv;
    out.color = inp.color;
    out.material = inp.material;
    out.state = inp.state;
    out.quad_uv = corner * 1.08;
    // com o índice do solver o tom do grão não muda quando ele anda
    out.seed = select(hash_pos(pr.xyz), hash1u(bitcast<u32>(inp.pos_radius.x)), ((inp.state.w >> 6u) & 1u) == 1u);
    return out;
}

fn bayer4(p: vec2<f32>) -> f32 {
    var m = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    let i = u32(p.x) % 4u + (u32(p.y) % 4u) * 4u;
    return (m[i] + 0.5) / 16.0;
}

fn finish_color(in: POut, base_in: vec3<f32>, n_world: vec3<f32>, p_world: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let kind = in.state.w & 15u;
    let dbg = (in.state.w >> 4u) & 1u;
    let hl = u32(round(in.material.w * 2.0));
    let rim = pow(1.0 - max(dot(n_world, v), 0.0), 3.0);
    var col: vec3<f32>;
    if (dbg == 1u || frame.flags.y > 0.5) {
        col = shade_debug(base_in, n_world);
    } else {
        var base = base_in;
        if (kind == 3u) {
            // granular: cada grão com um tom levemente diferente
            base = base * (0.78 + 0.44 * in.seed);
        }
        var rough = in.material.x;
        if (kind == 1u || kind == 4u) {
            rough = select(0.05, 0.35, kind == 4u);
        }
        let wet = f32(in.state.x) / 255.0;
        let burnt = f32(in.state.y) / 255.0;
        let frozen = f32(in.state.z) / 255.0;
        var m = material_state(base, rough, wet, burnt, frozen);
        if (((in.state.w >> 5u) & 1u) == 1u) {
            m = material_state_tinted(base, rough, wet, burnt, frozen);
        }
        let sh = shadow_factor(p_world, n_world);
        // oclusão aproximada: a parte de baixo da esfera recebe menos luz ambiente
        let ao = 0.55 + 0.45 * clamp(n_world.y * 0.5 + 0.6, 0.0, 1.0);
        col = shade(m, n_world, v, p_world, sh, ao);
        let emis = in.material.y * 16.0;
        col = col + base * emis * (1.0 - burnt * 0.5);
        col = apply_fog(col, p_world);
    }
    if (dbg == 1u || frame.flags.y > 0.5) {
        // nos mapas de calor não há contorno de seleção: destaca a própria esfera
        col = col + highlight_color(hl) * (rim * 2.5 + 0.15);
    }
    return col;
}

fn sphere(in: POut) -> FragOut {
    var out: FragOut;
    let c = in.center_view;
    let r = in.radius;
    // raio da câmera pelo fragmento (perspectiva, ortográfica ou mista)
    let ndc = vec2<f32>(in.clip.x * frame.viewport.z * 2.0 - 1.0, 1.0 - in.clip.y * frame.viewport.w * 2.0);
    // profundidade invertida: 1 perto, 0 longe
    let a = frame.inv_proj * vec4<f32>(ndc, 1.0, 1.0);
    let b = frame.inv_proj * vec4<f32>(ndc, 0.0, 1.0);
    let pa = a.xyz / a.w;
    let pb = b.xyz / b.w;
    let rd_m = normalize(pb - pa);
    let ro_m = pa;
    let rd_p = normalize(in.quad_view);
    let ro_o = vec3<f32>(in.quad_view.xy, c.z + r * 4.0);
    let w = frame.flags.z;
    let persp = w < 0.001;
    let orto = w > 0.999;
    let rd = select(select(rd_m, vec3<f32>(0.0, 0.0, -1.0), orto), rd_p, persp);
    let ro = select(select(ro_m, ro_o, orto), vec3<f32>(0.0), persp);
    let oc = ro - c;
    let bb = dot(oc, rd);
    let cc = dot(oc, oc) - r * r;
    let disc = bb * bb - cc;
    let q = sqrt(max(dot(oc, oc) - bb * bb, 0.0)) / r;
    let fw = max(fwidth(q), 1e-4);
    let alpha = clamp((1.0 - q) / fw + 0.5, 0.0, 1.0);
    let samples = frame.quality.z;
    if (alpha <= 0.0 || (samples < 1.5 && alpha < 0.5)) {
        discard;
    }
    let opacity = in.material.z;
    if (opacity < 0.999 && opacity < bayer4(in.clip.xy)) {
        discard;
    }
    let t = -bb - sqrt(max(disc, 0.0));
    let hit = ro + rd * t;
    let n = normalize(hit - c);
    let clip = frame.proj * vec4<f32>(hit, 1.0);
    out.depth = clamp(clip.z / clip.w, 0.0, 1.0);
    let n_world = normalize((frame.inv_view * vec4<f32>(n, 0.0)).xyz);
    let p_world = (frame.inv_view * vec4<f32>(hit, 1.0)).xyz;
    let v = -normalize((frame.inv_view * vec4<f32>(rd, 0.0)).xyz);
    let col = finish_color(in, in.color.rgb, n_world, p_world, v);
    out.color = vec4<f32>(col, alpha);
    return out;
}

fn flat_disc(in: POut) -> FragOut {
    var out: FragOut;
    let q = length(in.quad_uv);
    let fw = max(fwidth(q), 1e-4);
    let alpha = clamp((1.0 - q) / fw + 0.5, 0.0, 1.0);
    let samples = frame.quality.z;
    if (alpha <= 0.0 || (samples < 1.5 && alpha < 0.5)) {
        discard;
    }
    let hl = u32(round(in.material.w * 2.0));
    let dbg = (in.state.w >> 4u) & 1u;
    var col = in.color.rgb;
    let tingida = ((in.state.w >> 5u) & 1u) == 1u;
    if (dbg == 0u && tingida) {
        col = col + in.color.rgb * in.material.y * 16.0;
    } else if (dbg == 0u) {
        let burnt = f32(in.state.y) / 255.0;
        let frozen = f32(in.state.z) / 255.0;
        let wet = f32(in.state.x) / 255.0;
        col = mix(col, vec3<f32>(0.035, 0.03, 0.028), burnt);
        col = mix(col, vec3<f32>(0.66, 0.80, 0.94), frozen * 0.72);
        col = col * (1.0 - 0.4 * wet);
        col = col + in.color.rgb * in.material.y * 16.0;
    }
    // aro escuro para separar partículas vizinhas
    col = col * (1.0 - 0.28 * smoothstep(0.62, 0.98, q));
    if (hl > 0u) {
        col = mix(col, highlight_color(hl) * 1.5, smoothstep(0.7, 0.85, q));
    }
    out.depth = clamp(in.clip.z, 0.0, 1.0);
    out.color = vec4<f32>(col, alpha);
    return out;
}

@fragment
fn fs_main(in: POut) -> FragOut {
    if (frame.flags.x > 0.5) {
        return flat_disc(in);
    }
    return sphere(in);
}

// ---------------------------------------------------------------- sombra

@vertex
fn vs_shadow(@builtin(vertex_index) vi: u32, inp: PIn) -> POut {
    var out: POut;
    let pr = posicao_da_instancia(inp.pos_radius, inp.state.w);
    let corner = quad_corner(vi);
    let r = max(pr.w, 1e-5);
    let c = (frame.view * vec4<f32>(pr.xyz, 1.0)).xyz;
    let qv = c + vec3<f32>(corner * r, 0.0);
    out.clip = frame.proj * vec4<f32>(qv, 1.0);
    out.center_view = c;
    out.radius = r;
    out.quad_view = qv;
    out.color = inp.color;
    out.material = inp.material;
    out.state = inp.state;
    out.quad_uv = corner;
    out.seed = 0.0;
    return out;
}

@fragment
fn fs_shadow(in: POut) -> @builtin(frag_depth) f32 {
    let q2 = dot(in.quad_uv, in.quad_uv);
    if (q2 > 1.0) {
        discard;
    }
    let z = in.center_view.z + sqrt(1.0 - q2) * in.radius;
    let clip = frame.proj * vec4<f32>(in.quad_view.xy, z, 1.0);
    return clamp(clip.z / clip.w, 0.0, 1.0);
}

// ---------------------------------------------------------------- contorno de seleção

@fragment
fn fs_mascara(in: POut) -> @location(0) vec4<f32> {
    if (dot(in.quad_uv, in.quad_uv) > 1.0 || in.material.w < 0.25) {
        discard;
    }
    return vec4<f32>(round(in.material.w * 2.0) * 0.5, 0.0, 0.0, 1.0);
}
