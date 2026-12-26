// Modelos com malha e textura: PBR de metálico e rugosidade, mapas de normal, oclusão e emissão,
// recorte, transparência, dois lados e pele.

struct Material {
    cor: vec4<f32>,
    // rgb emissão; w limiar do recorte
    emissivo: vec4<f32>,
    // metálico, rugosidade, força da normal, força da oclusão
    params: vec4<f32>,
    // x tem mapa de normais, y modo (0 opaco, 1 recorte, 2 mistura), z canal da emissão, w sem luz
    sinais: vec4<f32>,
    // canal de UV da cor, do metálico, da normal e da oclusão
    canais: vec4<f32>,
    // x sem imagem: aceita a textura procedural
    extra: vec4<f32>,
};

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var tex_cor: texture_2d<f32>;
@group(1) @binding(2) var sam_cor: sampler;
@group(1) @binding(3) var tex_metal_rug: texture_2d<f32>;
@group(1) @binding(4) var sam_metal_rug: sampler;
@group(1) @binding(5) var tex_normal: texture_2d<f32>;
@group(1) @binding(6) var sam_normal: sampler;
@group(1) @binding(7) var tex_oclusao: texture_2d<f32>;
@group(1) @binding(8) var sam_oclusao: sampler;
@group(1) @binding(9) var tex_emissivo: texture_2d<f32>;
@group(1) @binding(10) var sam_emissivo: sampler;

struct VIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // w = sinal da bitangente; 0 = sem tangente
    @location(2) tangente: vec4<f32>,
    // canais de UV 0 e 1; 2 e 3
    @location(3) uv01: vec4<f32>,
    @location(5) uv23: vec4<f32>,
    @location(4) cor: vec4<f32>,
    @location(6) juntas: vec4<u32>,
    @location(7) pesos: vec4<f32>,
    @location(8) base: u32,
    @location(9) celula: u32,
};

fn uv_do_canal(uv01: vec4<f32>, uv23: vec4<f32>, canal: f32) -> vec2<f32> {
    if (canal < 0.5) {
        return uv01.xy;
    }
    if (canal < 1.5) {
        return uv01.zw;
    }
    if (canal < 2.5) {
        return uv23.xy;
    }
    return uv23.zw;
}

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tangente: vec4<f32>,
    @location(3) uv01: vec4<f32>,
    @location(6) uv23: vec4<f32>,
    @location(4) cor: vec4<f32>,
    // 1 = a cor do objeto pede mistura; 2 = desfaz-se colado à lente
    @location(5) @interpolate(flat) mistura: f32,
    // posição no objeto em metros e a textura procedural
    @location(7) local: vec3<f32>,
    @location(8) @interpolate(flat) superficie: f32,
    @location(9) nlocal: vec3<f32>,
    // lama, poeira, molhado, fuligem; neve, arranhão, extra, vinco; cor do extra e 1 se há algo
    @location(10) sujo_a: vec4<f32>,
    @location(11) sujo_b: vec4<f32>,
    // w = 1 + dano da carroceria
    @location(12) sujo_cor: vec4<f32>,
    // cor da lama seca, linear
    @location(13) sujo_tom: vec3<f32>,
};

@vertex
fn vs_modelo(inp: VIn) -> VOut {
    var out: VOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    let p = poses[inp.base + inp.juntas.x];
    let w = afim_ponto(m, inp.position);
    // nos modelos o primeiro parâmetro da pose é a ordem entre faces no mesmo plano
    out.clip = clip_na_ordem(w, p.params.x);
    out.world = w;
    out.normal = afim_normal(m, inp.normal);
    out.tangente = vec4<f32>(afim_direcao(m, inp.tangente.xyz), inp.tangente.w);
    out.uv01 = inp.uv01;
    out.uv23 = inp.uv23;
    out.cor = inp.cor * p.cor;
    out.mistura = p.estado.z;
    // metros no objeto: a escala não estica o desenho
    let escala = vec3<f32>(
        length(vec3<f32>(m.l0.x, m.l1.x, m.l2.x)),
        length(vec3<f32>(m.l0.y, m.l1.y, m.l2.y)),
        length(vec3<f32>(m.l0.z, m.l1.z, m.l2.z))
    );
    out.local = inp.position * escala;
    out.nlocal = inp.normal;
    out.superficie = p.estado.w * material.extra.x;
    out.sujo_a = vec4<f32>(0.0);
    out.sujo_b = vec4<f32>(0.0);
    out.sujo_cor = vec4<f32>(0.0);
    out.sujo_tom = vec3<f32>(0.0);
    if (p.params.y > 0.5) {
        let c = superficies[u32(p.params.y + 0.5) + inp.celula];
        out.sujo_a = unpack4x8unorm(c.x);
        out.sujo_b = unpack4x8unorm(c.y);
        let cor = unpack4x8unorm(c.z).rgb;
        out.sujo_cor = vec4<f32>(cor * cor * (cor * 0.305 + 0.682) + cor * 0.0125, 1.0 + p.params.z);
        let t = unpack4x8unorm(c.w).yzw;
        out.sujo_tom = t * t * (t * 0.305 + 0.682) + t * 0.0125;
    }
    return out;
}

struct Desenho {
    // multiplica a cor
    cor: vec3<f32>,
    // soma à rugosidade
    rough: f32,
};

// Junta de placas ou tábuas: 0 na linha, 1 fora, sumindo quando fica mais fina que um pixel.
fn junta(x: f32, passo: f32, largura: f32, px: f32) -> f32 {
    let d = abs(fract(x / passo + 0.5) - 0.5) * passo;
    return mix(smoothstep(largura * 0.5, largura * 0.5 + max(px, 0.002), d), 1.0, smoothstep(largura, largura * 6.0, px));
}

// Textura leve do material no plano da face que mais encara a normal. `px` = metros por pixel.
fn desenho_do_material(codigo: i32, l: vec3<f32>, nl: vec3<f32>, px: f32) -> Desenho {
    var o: Desenho;
    o.cor = vec3<f32>(1.0);
    o.rough = 0.0;
    let a = abs(nl);
    var uv = l.xz;
    if (a.x > a.y && a.x > a.z) {
        uv = l.zy;
    } else if (a.z > a.y) {
        uv = l.xy;
    }
    // o grão miúdo some antes de cintilar
    let miudo = 1.0 - smoothstep(0.006, 0.03, px);
    let mancha = fbm3(l * 0.55, 4);
    let grao = mix(0.5, noise3(l * 42.0), miudo);
    switch codigo {
        // concreto: manchas de umidade, poros e juntas de placa a cada 2,4 m
        case 1: {
            let poro = mix(1.0, smoothstep(0.1, 0.26, noise3(l * 46.0)), miudo);
            let linha = min(junta(uv.x, 2.4, 0.014, px), junta(uv.y, 2.4, 0.014, px));
            let escorrido = fbm2(vec2<f32>(uv.x * 2.2, uv.y * 0.25), 3);
            let v = (0.74 + 0.38 * mancha) * (0.94 + 0.12 * grao) * (0.9 + 0.1 * poro) * (0.92 + 0.14 * escorrido);
            o.cor = vec3<f32>(v) * mix(0.62, 1.0, linha);
            o.rough = 0.12;
        }
        // madeira: tábuas de 16 cm ao longo do primeiro eixo, veio e tom por tábua
        case 2: {
            let tabua = floor(uv.y / 0.16 + 0.5);
            let tom = hash1u(bitcast<u32>(i32(tabua)) + 71u);
            let q = vec3<f32>(uv.x * 1.6 + tom * 40.0, uv.y * 22.0, tom * 9.0);
            let veio = mix(0.5, fbm3(q, 3), 1.0 - smoothstep(0.01, 0.06, px));
            let linha = junta(uv.y + 0.08, 0.16, 0.007, px);
            o.cor = vec3<f32>((0.7 + 0.22 * tom + 0.42 * (veio - 0.2)) * mix(0.45, 1.0, linha));
        }
        // metal: escovado fino e marcas de uso
        case 3: {
            let risco = mix(0.5, noise2(vec2<f32>(uv.x * 4.0, uv.y * 260.0)), miudo);
            o.cor = vec3<f32>(0.86 + 0.12 * risco + 0.12 * (mancha - 0.5));
            o.rough = (mancha - 0.5) * 0.3 + (risco - 0.5) * 0.12;
        }
        // chão natural
        case 4: {
            let medio = fbm2(uv * 1.1, 4);
            o.cor = vec3<f32>((0.6 + 0.4 * fbm2(uv * 0.12, 3) + 0.38 * medio) * (0.9 + 0.2 * grao));
            o.rough = 0.1;
        }
        // tijolo: fiadas de 7 cm com rejunte
        case 5: {
            let fiada = floor(uv.y / 0.07);
            let x = uv.x + select(0.0, 0.1, fract(fiada * 0.5) > 0.25);
            let linha = min(junta(uv.y, 0.07, 0.009, px), junta(x, 0.2, 0.009, px));
            let tom = hash2i(vec2<i32>(vec2<f32>(floor(x / 0.2 + 0.5), fiada)));
            o.cor = mix(vec3<f32>(1.05, 1.15, 1.2) * 0.8, vec3<f32>(0.75 + 0.35 * tom), linha) * (0.92 + 0.16 * grao);
        }
        // asfalto: brita de 1 cm, que some a poucos metros, e remendos largos
        case 6: {
            let brita = mix(0.5, noise3(l * 110.0), 1.0 - smoothstep(0.002, 0.008, px));
            let remendo = fbm2(uv * 0.35, 3);
            o.cor = vec3<f32>((0.8 + 0.3 * remendo) * (0.8 + 0.4 * brita));
            o.rough = 0.1;
        }
        default: {}
    }
    return o;
}

fn normal_do_mapa(in: VOut, n: vec3<f32>, lado: f32) -> vec3<f32> {
    // derivadas fora de qualquer desvio
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let uv = uv_do_canal(in.uv01, in.uv23, material.canais.z);
    let du1 = dpdx(uv);
    let du2 = dpdy(uv);
    let amostra = textureSample(tex_normal, sam_normal, uv).xyz * 2.0 - 1.0;
    if (material.sinais.x < 0.5) {
        return n;
    }
    var t = in.tangente.xyz;
    var b: vec3<f32>;
    if (abs(in.tangente.w) > 0.5) {
        t = safe_normalize(t - n * dot(n, t), vec3<f32>(1.0, 0.0, 0.0));
        b = cross(n, t) * in.tangente.w * lado;
    } else {
        let p1 = cross(dp2, n);
        let p2 = cross(n, dp1);
        t = p1 * du1.x + p2 * du2.x;
        b = -(p1 * du1.y + p2 * du2.y);
        let k = max(dot(t, t), dot(b, b));
        if (k < 1e-20) {
            return n;
        }
        let esc = inverseSqrt(k);
        t = t * esc;
        b = b * esc;
    }
    let xy = amostra.xy * material.params.z;
    return safe_normalize(t * xy.x + b * xy.y + n * max(amostra.z, 0.05), n);
}

@fragment
fn fs_modelo(in: VOut) -> @location(0) vec4<f32> {
    var base = textureSample(tex_cor, sam_cor, uv_do_canal(in.uv01, in.uv23, material.canais.x)) * material.cor * in.cor;
    let px = max(length(dpdx(in.local)), length(dpdy(in.local)));
    let mr = textureSample(tex_metal_rug, sam_metal_rug, uv_do_canal(in.uv01, in.uv23, material.canais.y));
    let oc = textureSample(tex_oclusao, sam_oclusao, uv_do_canal(in.uv01, in.uv23, material.canais.w)).r;
    let em = textureSample(tex_emissivo, sam_emissivo, uv_do_canal(in.uv01, in.uv23, material.sinais.z)).rgb * material.emissivo.rgb;
    let largura = max(fwidth(base.a), 1e-4);
    // a normal acompanha a face que se vê. A volta dos triângulos não serve: o espelhamento a inverte
    // e há arquivos com ela trocada
    let gx = dpdx(in.world);
    let gy = dpdy(in.world);
    let plana = cross(gx, gy);
    let para_ca = plana * sign(dot(plana, -view_dir_to(in.world)));
    let lado = select(-1.0, 1.0, dot(in.normal, para_ca) >= 0.0);
    let ng = normalize(in.normal) * lado;
    var n = normal_do_mapa(in, ng, lado);
    let modo = max(material.sinais.y, select(0.0, 2.0, in.mistura > 0.5 && in.mistura < 1.5));
    if (in.mistura > 1.5) {
        // rede de pontos fixa na tela: some aos poucos sem passar pela mistura, que erraria a ordem das partes
        let fica = smoothstep(0.35, 1.1, distance(in.world, frame.camera_pos.xyz));
        if (fica < fract(52.9829189 * fract(dot(floor(in.clip.xy), vec2<f32>(0.06711056, 0.00583715))))) {
            discard;
        }
    }
    var alfa = 1.0;
    if (modo > 1.5) {
        alfa = clamp(base.a, 0.0, 1.0);
    } else if (modo > 0.5) {
        // borda do recorte com um pixel de largura (com MSAA vira cobertura)
        alfa = clamp((base.a - material.emissivo.w) / largura + 0.5, 0.0, 1.0);
        if (alfa <= 0.0 || (frame.quality.z < 1.5 && alfa < 0.5)) {
            discard;
        }
    }
    if (frame.flags.y > 0.5) {
        let g = luminance(base.rgb) * 0.6 + 0.12;
        return vec4<f32>(shade_debug(vec3<f32>(g), ng), 1.0);
    }
    if (frame.flags.x > 0.5 || material.sinais.w > 0.5) {
        // 2D ou material sem luz: cor chapada
        let c = base.rgb + em;
        return vec4<f32>(c * select(1.0, alfa, modo > 1.5), alfa);
    }
    var aspero = 0.0;
    if (in.superficie > 0.5) {
        let d = desenho_do_material(i32(round(in.superficie)), in.local, in.nlocal, px);
        base = vec4<f32>(base.rgb * d.cor, base.a);
        aspero = d.rough;
    }
    var metal = clamp(material.params.x * mr.b, 0.0, 1.0);
    var molhado = 0.0;
    if (n.y > 0.3) {
        molhado = molhado_em(in.world) * 0.5 * smoothstep(0.3, 0.8, n.y);
    }
    var rough = clamp(material.params.y * mr.g + aspero, 0.04, 1.0);
    if (in.sujo_cor.a > 0.5) {
        // o mais molhado dos dois, a chuva da cena ou o objeto, e uma vez só
        let a = vec4<f32>(in.sujo_a.xy, max(in.sujo_a.z, molhado), in.sujo_a.w);
        molhado = 0.0;
        let s = camadas(Pele(base.rgb, metal, rough, n), a, in.sujo_b, in.sujo_cor.rgb, in.sujo_tom, in.local, n.y, px);
        base = vec4<f32>(s.albedo, base.a);
        metal = s.metal;
        rough = clamp(s.rough, 0.04, 1.0);
        n = s.n;
    }
    rough = mix(rough, 0.12, molhado);
    var m: Mat;
    m.albedo = base.rgb * (1.0 - metal) * (1.0 - 0.3 * molhado);
    m.roughness = rough;
    m.f0 = mix(vec3<f32>(0.04), base.rgb, metal);
    let ao = mix(1.0, oc, material.params.w);
    let v = -view_dir_to(in.world);
    let sh = shadow_factor(in.world, ng) * sol_rasante(ng);
    var col: vec3<f32>;
    if (modo > 1.5) {
        if (in.sujo_cor.a > 1.15) {
            let r = rachado(in.local, px) * smoothstep(0.15, 0.3, in.sujo_cor.a - 1.0);
            m.albedo = mix(m.albedo, vec3<f32>(0.75, 0.8, 0.82), r);
            m.roughness = mix(m.roughness, 0.6, r);
            alfa = max(alfa, r * 0.85);
        }
        // vidro: o brilho não some com a transparência
        var so_brilho = m;
        so_brilho.albedo = vec3<f32>(0.0);
        let brilho = shade(so_brilho, n, v, in.world, sh, ao);
        let tudo = shade(m, n, v, in.world, sh, ao);
        let forca = clamp(luminance(brdf_do_ambiente(m.f0, rough, max(dot(n, v), 0.0))), 0.0, 1.0);
        let a = clamp(alfa + (1.0 - alfa) * forca, 0.0, 1.0);
        col = (tudo - brilho + em) * alfa + brilho;
        return vec4<f32>(apply_fog(col / max(a, 1e-3), in.world) * a, a);
    }
    col = shade(m, n, v, in.world, sh, ao) + em;
    return vec4<f32>(apply_fog(col, in.world), alfa);
}

struct SOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alfa: f32,
    @location(2) @interpolate(flat) destaque: f32,
};

@vertex
fn vs_modelo_sombra(inp: VIn) -> SOut {
    var out: SOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    let p = poses[inp.base + inp.juntas.x];
    out.clip = frame.view_proj * vec4<f32>(afim_ponto(m, inp.position), 1.0);
    out.uv = uv_do_canal(inp.uv01, inp.uv23, material.canais.x);
    out.alfa = inp.cor.a * p.cor.a;
    out.destaque = p.params.w;
    return out;
}

@fragment
fn fs_modelo_sombra(in: SOut) {
    let a = textureSample(tex_cor, sam_cor, in.uv).a * material.cor.a * in.alfa;
    if (a < material.emissivo.w) {
        discard;
    }
}

@fragment
fn fs_modelo_mascara(in: SOut) -> @location(0) vec4<f32> {
    let a = textureSample(tex_cor, sam_cor, in.uv).a * material.cor.a * in.alfa;
    if (in.destaque < 0.5 || (material.sinais.y > 0.5 && a < 0.1)) {
        discard;
    }
    return vec4<f32>(in.destaque * 0.5, 0.0, 0.0, 1.0);
}
