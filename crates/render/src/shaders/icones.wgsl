// Ícones do editor: desenho por distância, tamanho fixo na tela.

struct IIn {
    // xyz posição, w lado em pixels
    @location(0) pos_lado: vec4<f32>,
    @location(1) cor: vec4<f32>,
    // x forma, y destaque
    @location(2) forma: vec4<f32>,
};

struct IOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) p: vec2<f32>,
    @location(1) @interpolate(flat) cor: vec4<f32>,
    @location(2) @interpolate(flat) forma: vec2<f32>,
};

@vertex
fn vs_icone(@builtin(vertex_index) vi: u32, inp: IIn) -> IOut {
    var out: IOut;
    var cs = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let c = cs[vi];
    var q = frame.view_proj * vec4<f32>(inp.pos_lado.xyz, 1.0);
    if (q.w <= 1e-3) {
        out.clip = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        return out;
    }
    let xy = q.xy + c * inp.pos_lado.w * frame.viewport.zw * q.w;
    out.clip = vec4<f32>(xy, q.z, q.w);
    out.p = c * 1.1;
    out.cor = inp.cor;
    out.forma = inp.forma.xy;
    return out;
}

fn caixa(p: vec2<f32>, m: vec2<f32>) -> f32 {
    let d = abs(p) - m;
    return length(max(d, vec2<f32>(0.0))) + min(max(d.x, d.y), 0.0);
}

fn segmento(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let h = clamp(dot(p - a, b - a) / dot(b - a, b - a), 0.0, 1.0);
    return length(p - a - (b - a) * h);
}

fn desenho(forma: i32, p: vec2<f32>) -> f32 {
    switch forma {
        // luz: disco com raios
        case 1: {
            let a = atan2(p.y, p.x);
            let k = floor(a / 0.7853982 + 0.5) * 0.7853982;
            let q = vec2<f32>(cos(k), sin(k));
            return min(length(p) - 0.38, segmento(p, q * 0.58, q * 0.85) - 0.07);
        }
        // câmera: corpo e lente
        case 2: {
            let corpo = caixa(p + vec2<f32>(0.18, 0.0), vec2<f32>(0.5, 0.38));
            let lente = max(abs(p.y) - 0.12 - max(p.x - 0.3, 0.0) * 0.6, abs(p.x - 0.58) - 0.28);
            return min(corpo, lente);
        }
        // som: alto-falante e onda
        case 3: {
            let corpo = max(abs(p.y) - 0.18 - max(p.x + 0.45, 0.0) * 0.7, abs(p.x + 0.35) - 0.35);
            let onda = max(abs(length(p) - 0.62) - 0.07, 0.35 - p.x);
            return min(corpo, onda);
        }
        // emissor: três partículas subindo
        case 4: {
            let a = length(p - vec2<f32>(0.0, -0.45)) - 0.32;
            let b = length(p - vec2<f32>(-0.35, 0.2)) - 0.22;
            let c = length(p - vec2<f32>(0.3, 0.5)) - 0.16;
            return min(a, min(b, c));
        }
        // nascimento: bandeira
        case 5: {
            let mastro = segmento(p, vec2<f32>(-0.45, -0.85), vec2<f32>(-0.45, 0.85)) - 0.07;
            let pano = max(abs(p.y - 0.42) - 0.42 + max(p.x + 0.4, 0.0) * 0.45, abs(p.x - 0.1) - 0.55);
            return min(mastro, pano);
        }
        // marcador: alfinete
        default: {
            let cabeca = length(p - vec2<f32>(0.0, 0.3)) - 0.52;
            let ponta = max(abs(p.x) - (p.y + 0.9) * 0.45, max(p.y - 0.1, -p.y - 0.9));
            return max(min(cabeca, ponta), 0.2 - length(p - vec2<f32>(0.0, 0.3)));
        }
    }
}

@fragment
fn fs_icone(in: IOut) -> @location(0) vec4<f32> {
    let d = desenho(i32(round(in.forma.x)), in.p);
    let fw = max(fwidth(in.p.x), 1e-4);
    let dentro = clamp(0.5 - d / fw, 0.0, 1.0);
    // borda escura para aparecer sobre qualquer fundo; clara ou laranja no destaque
    let borda = clamp(0.5 - (d - 0.1) / fw, 0.0, 1.0);
    let cor_borda = select(vec3<f32>(0.02), highlight_color(u32(in.forma.y)), in.forma.y > 0.5);
    let a = max(dentro, borda * 0.85) * in.cor.a;
    return vec4<f32>(mix(cor_borda, in.cor.rgb, dentro) * a, a);
}
