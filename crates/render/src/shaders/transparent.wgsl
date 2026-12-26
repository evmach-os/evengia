// Passe transparente: água (superfície reconstruída), gás (sprites volumétricos ordenados de
// trás para frente) e riscos de chuva. Lê a profundidade da cena opaca.

@group(1) @binding(0) var scene_depth: SCENE_DEPTH_TYPE;

fn scene_view_pos(frag: vec2<f32>) -> vec3<f32> {
    let dims = vec2<i32>(textureDimensions(scene_depth));
    let ip = clamp(vec2<i32>(frag), vec2<i32>(0), dims - vec2<i32>(1));
    let d = textureLoad(scene_depth, ip, 0);
    let ndc = vec2<f32>(frag.x * frame.viewport.z * 2.0 - 1.0, 1.0 - frag.y * frame.viewport.w * 2.0);
    let p = frame.inv_proj * vec4<f32>(ndc, d, 1.0);
    return p.xyz / p.w;
}

fn frag_view_pos(frag: vec4<f32>) -> vec3<f32> {
    let ndc = vec2<f32>(frag.x * frame.viewport.z * 2.0 - 1.0, 1.0 - frag.y * frame.viewport.w * 2.0);
    let p = frame.inv_proj * vec4<f32>(ndc, frag.z, 1.0);
    return p.xyz / p.w;
}

// ---------------------------------------------------------------- água

struct WIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // rgb cor do volume, a absorção (1/m)
    @location(2) tint: vec4<f32>,
    // x 0 água limpa, 1 lama; y água batida; z 1/espessura da gota solta, 1/m (0 = volume)
    @location(3) extra: vec3<f32>,
    // coluna que o vértice acompanha: x e z no mundo, altura dela na malha, quanto
    @location(4) amarra: vec4<f32>,
};

// as colunas que a placa refaz entre uma malha e outra
struct Colunas {
    origem: vec2<f32>,
    celula: f32,
    // 0 = não há: vale a malha
    ligado: f32,
    n: vec2<u32>,
    folga: vec2<u32>,
};
@group(2) @binding(0) var<uniform> colunas: Colunas;
// altura, espuma, 1 = achada agora
@group(2) @binding(1) var<storage, read> alturas: array<vec4<f32>>;

const SEM_ALTURA: f32 = -1e8;

fn coluna(c: vec2<i32>) -> vec4<f32> {
    if (any(c < vec2<i32>(0)) || any(c >= vec2<i32>(colunas.n))) {
        return vec4<f32>(-1e9, 0.0, 0.0, 0.0);
    }
    return alturas[u32(c.y) * colunas.n.x + u32(c.x)];
}

fn normal_da_coluna(c: vec2<i32>, y: f32) -> vec3<f32> {
    let v = vec4<f32>(coluna(c - vec2<i32>(1, 0)).x, coluna(c + vec2<i32>(1, 0)).x, coluna(c - vec2<i32>(0, 1)).x, coluna(c + vec2<i32>(0, 1)).x);
    let h = select(v, vec4<f32>(y), v < vec4<f32>(SEM_ALTURA));
    return normalize(vec3<f32>(h.x - h.y, 2.0 * colunas.celula, h.z - h.w));
}

struct WOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) tint: vec4<f32>,
    @location(3) densidade: f32,
    @location(4) espuma: f32,
    @location(5) finura: f32,
};

@vertex
fn vs_water(inp: WIn) -> WOut {
    var out: WOut;
    var p = inp.position;
    out.normal = inp.normal;
    out.espuma = inp.extra.y;
    if (inp.amarra.w > 0.0 && colunas.ligado > 0.5) {
        // numa coluna, ou na aresta entre duas
        let g = (inp.amarra.xy - colunas.origem) / colunas.celula;
        let perto = abs(g - round(g)) < vec2<f32>(0.01);
        let i = select(floor(g), round(g), perto);
        let f = select(g - i, vec2<f32>(0.0), perto);
        let c = vec2<i32>(i);
        let d = c + vec2<i32>(f > vec2<f32>(0.0));
        let a = coluna(c);
        let b = coluna(d);
        if (a.x > SEM_ALTURA && b.x > SEM_ALTURA) {
            let k = max(f.x, f.y);
            p.y = p.y + inp.amarra.w * (mix(a.x, b.x, k) - inp.amarra.z);
            let n = mix(normal_da_coluna(c, a.x), normal_da_coluna(d, b.x), k);
            out.normal = mix(inp.normal, n, inp.amarra.w);
            out.espuma = mix(out.espuma, mix(a.y, b.y, k), inp.amarra.w * min(a.z, b.z));
        }
    }
    out.clip = frame.view_proj * vec4<f32>(p, 1.0);
    out.world = p;
    out.tint = inp.tint;
    out.densidade = inp.extra.x;
    out.finura = inp.extra.z;
    return out;
}

// Inclinação de um campo de ruído que anda com o vento.
fn inclinacao(p: vec2<f32>, e: f32) -> vec2<f32> {
    let h = noise2(p);
    return vec2<f32>(noise2(p + vec2<f32>(e, 0.0)) - h, noise2(p + vec2<f32>(0.0, e)) - h) / e;
}

// O mesmo, com o ruído que dá a volta.
fn inclinacao_volta(p: vec2<f32>, e: f32) -> vec2<f32> {
    let h = noise2_volta(p);
    return vec2<f32>(noise2_volta(p + vec2<f32>(e, 0.0)) - h, noise2_volta(p + vec2<f32>(0.0, e)) - h) / e;
}

// Ondas: três tamanhos de marola sem direção fixa (senos fazem listras num rio longo). As pequenas
// somem com a distância, antes de virarem cintilação.
fn ondas(p: vec2<f32>, dist: f32) -> vec2<f32> {
    let anda = frame.deriva.xy;
    var g = inclinacao_volta(p * 0.55 - anda * 0.35, 0.3) * 0.045 * (1.0 - smoothstep(60.0, 220.0, dist));
    g = g + inclinacao_volta(p * 1.7 + anda.yx * 0.5 + 13.0, 0.25) * 0.04 * (1.0 - smoothstep(18.0, 70.0, dist));
    g = g + inclinacao_volta(p * 5.1 - anda * 1.1 + 41.0, 0.2) * 0.03 * (1.0 - smoothstep(5.0, 24.0, dist));
    let rain = frame.sky_horizon.w;
    if (rain > 0.01 && dist < 25.0) {
        // pingos
        let r = p * 14.0 + vec2<f32>(3.1, -2.3) * frame.ciclo.x;
        g = g + inclinacao_volta(r, 0.3) * 0.12 * rain * (1.0 - dist / 25.0);
    }
    return g;
}

@fragment
fn fs_water(cru: WOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // com várias amostras por pixel, um triângulo menor que ele não cobre o centro, e ali os valores das pontas
    // são extrapolados: opacidade negativa faria a exponencial da espessura estourar
    var in = cru;
    in.tint = max(cru.tint, vec4<f32>(0.0));
    in.densidade = max(cru.densidade, 0.0);
    in.espuma = clamp(cru.espuma, 0.0, 1.0);
    in.finura = max(cru.finura, 0.0);
    // acima de 1, a densidade leva a emissão do material (lava)
    let brilho = max(in.densidade - 1.0, 0.0);
    let denso = min(in.densidade, 1.0);
    let px = max(length(dpdx(in.world)), length(dpdy(in.world)));
    var n = safe_normalize(in.normal, vec3<f32>(0.0, 1.0, 0.0));
    // quanto a normal vira dentro do pixel: na beira fina o reflexo do sol seria um ponto branco que pisca
    let dnx = dpdx(n);
    let dny = dpdy(n);
    let vira = dot(dnx, dnx) + dot(dny, dny);
    if (!front) {
        n = -n;
    }
    let v = -view_dir_to(in.world);
    // o lado de trás de uma onda, visto de cima: a crista está na frente dele
    if (!front && in.normal.y > 0.0 && v.y > 0.0) {
        discard;
    }
    // espessura atravessada até o fundo opaco
    let sv = scene_view_pos(in.clip.xy);
    let wv = frag_view_pos(in.clip);
    let ate_o_fundo = max(length(sv - wv), 0.0);
    // atrás da água há parede, e não piso: ali a água encosta, e a espessura curta não é beira
    let fundo = frame.camera_pos.xyz - v * length(sv);
    let nf = cross(dpdx(fundo), dpdy(fundo));
    let parede = (1.0 - smoothstep(0.35, 0.6, abs(nf.y) / max(length(nf), 1e-12))) * (1.0 - denso);
    // película no chão: a beira desce em rampa, mas o que se vê é um filme deitado. Sem isto a rampa de
    // trás reflete o horizonte num contorno azul, e a da frente o sol num risco branco
    let filme = (1.0 - smoothstep(0.03, 0.14, ate_o_fundo * max(v.y, 0.0)))
        * smoothstep(0.75, 0.92, n.y) * (1.0 - denso);
    n = normalize(mix(n, vec3<f32>(0.0, 1.0, 0.0), 0.96 * filme));
    let t = frame.camera_pos.w;
    // lama inteira: nada da água aparece, e a conta dela é a metade cara
    let so_lama = denso > 0.999;
    if (frame.flags.y < 0.5 && n.y > 0.4 && !so_lama) {
        let g = ondas(in.world.xz, distance(in.world, frame.camera_pos.xyz));
        let plano = smoothstep(0.4, 0.9, n.y) * (1.0 - denso) * (1.0 - 0.7 * filme);
        n = normalize(n - vec3<f32>(g.x, 0.0, g.y) * plano);
    }
    // a normal suavizada pode virar as costas para a câmera numa beira fina: sem isto o reflexo estoura
    // em pontos brancos
    let de_frente = dot(n, v);
    if (de_frente < 0.08) {
        n = normalize(n + v * (0.08 - de_frente));
    }
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    let fres = mix(0.02, 0.05, filme) + mix(0.98, 0.95, filme) * pow(1.0 - ndv, 5.0);
    // solta no ar: o fundo está bem mais longe que a grossura dela. Pousada, é água como a da poça
    let solta = smoothstep(1.5, 4.0, ate_o_fundo * in.finura);
    let espessura = mix(ate_o_fundo, min(ate_o_fundo, 1.0 / max(in.finura, 0.001)), solta);
    // milímetros de água não têm cor
    let absorb = 1.0 - exp(-espessura * in.tint.a * (1.0 - 0.85 * filme * (1.0 - solta)));
    if (frame.flags.y > 0.5) {
        let c = shade_debug(vec3<f32>(0.2, 0.45, 0.8), n);
        return vec4<f32>(c * 0.6, 0.6);
    }
    let sh = shadow_factor(in.world, n);
    let l = frame.light_dir.xyz;
    var rgb = vec3<f32>(0.0);
    var a = 0.0;
    if (!so_lama) {
        let corpo = in.tint.rgb * (sky_ambient() * 1.2 + frame.ambiente.rgb + luz_espalhada() + luzes_difusas(in.world) + frame.light_radiance.rgb * max(l.y, 0.0) * 0.6 * sh);
        let liso = mix(0.06, 0.1, filme);
        let aspero = pow(liso * liso * liso * liso + min(0.5 * vira, 0.18), 0.25);
        let r = reflect(-v, n);
        var refl = sky_full(r, false);
        refl = refl + frame.light_radiance.rgb * ggx_spec(n, v, l, aspero, vec3<f32>(0.02)) * sh * 2.0 * brilho_do_sol(in.world);
        rgb = corpo * absorb * (1.0 - fres) + refl * fres;
        a = absorb * (1.0 - fres) + fres;
        // piso molhado: o que se vê é o chão, tanto mais escuro quanto mais água há em cima dele
        let altura = mix(ate_o_fundo * max(v.y, 0.0), 0.015, parede);
        let molhado = 0.38 * (1.0 - exp(-altura / 0.015));
        a = 1.0 - (1.0 - a) * (1.0 - molhado * filme * (1.0 - solta));
        if (solta > 0.0) {
            // gota ou fio no ar: risco claro e translúcido, que junta a luz do céu em volta
            let claro = mix(sky_ambient() * 1.35 + frame.ambiente.rgb + luz_espalhada() + luzes_difusas(in.world), refl, 0.35 + 0.4 * fres);
            // só o miolo aparece: a malha não chega à finura de um risco, e a beira some antes dela
            let miolo = smoothstep(0.45, 0.95, ndv);
            let forca = (0.34 + 0.5 * fres) * miolo;
            rgb = mix(rgb, claro * forca + corpo * absorb * 0.3 * miolo, solta);
            a = mix(a, forca + absorb * 0.3 * miolo, solta);
        }
        // água batida: bolhas brancas que correm com ela
        let bolha = in.espuma * (1.0 - denso) * smoothstep(0.35, 0.75, fbm3(in.world * 16.0 + vec3<f32>(0.0, t * 3.0, 0.0), 3) + in.espuma * 0.25);
        if (bolha > 0.001) {
            let branco = vec3<f32>(0.85, 0.9, 0.92) * (sky_ambient() + frame.ambiente.rgb + luz_espalhada() + luzes_difusas(in.world) + frame.light_radiance.rgb * (0.35 + 0.4 * max(dot(n, l), 0.0)) * sh);
            rgb = mix(rgb, branco * 0.6, bolha * 0.8);
            a = mix(a, 1.0, bolha * 0.8);
        }
    }
    if (denso > 0.001) {
        // lama e areia líquidas: superfície molhada com a cor do material, opaca em centímetros
        var m: Mat;
        // brilho quebrado: poças de barro molhado entre trechos que já perderam a água, e grão miúdo que
        // some antes de ficar menor que o pixel
        let umido = smoothstep(0.38, 0.62, fbm3(in.world * vec3<f32>(2.7, 1.2, 2.7), 4));
        let torrao = 1.0 - smoothstep(0.012, 0.036, px);
        let miudo = 1.0 - smoothstep(0.003, 0.0085, px);
        let grumo = 1.0 - smoothstep(0.0015, 0.004, px);
        let g = inclinacao(in.world.xz * 7.0, 0.3) * 0.16 * torrao
            + inclinacao(in.world.xz * 29.0 + 3.1, 0.3) * 0.2 * miudo
            + inclinacao(in.world.xz * 83.0 + 7.7, 0.3) * 0.16 * grumo;
        // torrões e pedrinhas: mais escuro no fundo do grão
        let cor = mix(0.5, noise3(in.world * 47.0), 1.0 - smoothstep(0.002, 0.006, px));
        let nl = normalize(n - vec3<f32>(g.x, 0.0, g.y) * mix(1.0, 0.35, umido) * max(n.y, 0.0));
        m.albedo = in.tint.rgb * mix(1.1, 0.78, umido) * (0.88 + 0.24 * fbm3(in.world * 9.0, 2)) * (0.8 + 0.4 * cor);
        m.roughness = mix(0.78, 0.34, umido);
        m.f0 = vec3<f32>(mix(0.025, 0.04, umido));
        let lama = shade(m, nl, v, in.world, sh, 1.0);
        rgb = mix(rgb, (lama + in.tint.rgb * brilho) * absorb, denso);
        a = mix(a, absorb, denso);
    }
    // a beira é onde a espessura acaba: sem linha dura que ande com cada ondinha
    var beira = max(smoothstep(0.0, mix(0.06, 0.024, filme), ate_o_fundo), parede);
    if (denso > 0.001) {
        // o filme fino de lama se rompe em línguas e salpicos, em vez de sumir por igual
        let fino = ate_o_fundo * max(v.y, 0.2);
        let mancha = mix(0.5, fbm3(in.world * 17.0, 3), 1.0 - smoothstep(0.02, 0.08, px));
        beira = mix(beira, smoothstep(mancha - 0.1, mancha + 0.1, fino / 0.03), denso);
    }
    beira = select(beira, 1.0, frame.flags.x > 0.5);
    rgb = rgb * beira;
    a = a * beira;
    let f = select(fog_amount(in.world), 0.0, frame.flags.x > 0.5);
    let dir = safe_normalize(in.world - frame.camera_pos.xyz, vec3<f32>(0.0, 0.0, -1.0));
    rgb = mix(rgb, fog_color(dir) * a, f);
    return vec4<f32>(rgb, clamp(a, 0.0, 1.0));
}

// ---------------------------------------------------------------- gás

struct GIn {
    @location(0) pos_radius: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) material: vec4<f32>,
    @location(3) state: vec4<u32>,
};

struct GOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) material: vec4<f32>,
    @location(3) @interpolate(flat) lit: vec3<f32>,
    @location(4) @interpolate(flat) center_view: vec3<f32>,
    @location(5) @interpolate(flat) size: f32,
    @location(6) @interpolate(flat) seed: f32,
    @location(7) @interpolate(flat) world: vec3<f32>,
    @location(8) @interpolate(flat) dbg: u32,
    // coluna em pé: altura sobre largura; 0 = bola
    @location(9) @interpolate(flat) coluna: f32,
};

@vertex
fn vs_gas(@builtin(vertex_index) vi: u32, inp: GIn) -> GOut {
    var out: GOut;
    var cs = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let corner = cs[vi];
    let seed = hash_pos(inp.pos_radius.xyz);
    let size = max(inp.pos_radius.w, 1e-4) * frame.wind.w;
    let c = (frame.view * vec4<f32>(inp.pos_radius.xyz, 1.0)).xyz;
    // gira o sprite para variar o desenho
    let ang = seed * 6.2831;
    let rot = mat2x2<f32>(cos(ang), sin(ang), -sin(ang), cos(ang));
    let qc = rot * corner;
    var qv = c + vec3<f32>(qc * size, 0.0);
    out.coluna = select(0.0, inp.color.a * 64.0, (inp.state.w & 15u) == 5u);
    if (out.coluna > 0.0) {
        let cima = (frame.view * vec4<f32>(0.0, 1.0, 0.0, 0.0)).xyz;
        qv = c + vec3<f32>(corner.x * size, 0.0, 0.0) + cima * corner.y * size * out.coluna;
    }
    out.clip = frame.proj * vec4<f32>(qv, 1.0);
    out.uv = corner;
    out.color = inp.color;
    out.material = inp.material;
    out.center_view = c;
    out.size = size;
    out.seed = seed;
    out.world = inp.pos_radius.xyz;
    out.dbg = (inp.state.w >> 4u) & 1u;
    // iluminação por sprite (no vértice): sombra da cena no centro + ambiente
    let sh = shadow_factor(inp.pos_radius.xyz, frame.light_dir.xyz);
    let l = frame.light_radiance.rgb * sh * (0.35 + 0.65 * max(frame.light_dir.y, 0.0));
    out.lit = sky_ambient() * 0.9 + frame.ambiente.rgb + luz_espalhada() + luzes_difusas(inp.pos_radius.xyz) + l * 0.75;
    return out;
}

@fragment
fn fs_gas(in: GOut) -> @location(0) vec4<f32> {
    let em_pe = in.coluna > 0.0;
    let q2 = select(dot(in.uv, in.uv), in.uv.x * in.uv.x, em_pe);
    if (q2 >= 1.0) {
        discard;
    }
    var dens = pow(1.0 - q2, 1.6);
    let oct = i32(frame.quality.x);
    let t = frame.camera_pos.w;
    if (em_pe) {
        // véu de chuva: faixas compridas que descem, e que somem dentro da nuvem
        let y = in.uv.y * in.coluna;
        let faixas = noise2_volta(vec2<f32>(in.uv.x * 5.0 + in.seed * 61.0, y * 0.7 + frame.ciclo.x * 1.5 + in.seed * 23.0));
        let largas = noise2_volta(vec2<f32>(in.uv.x * 1.7 + in.seed * 37.0, y * 0.25 + frame.ciclo.x * 0.5));
        dens = dens * (0.1 + 1.0 * faixas + 0.6 * largas) * (1.0 - smoothstep(0.6, 1.0, in.uv.y));
    } else if (oct > 0) {
        let n = fbm3(vec3<f32>(in.uv * 1.6 + vec2<f32>(in.seed * 31.0, in.seed * 17.0), t * 0.25 + in.seed * 5.0), oct);
        dens = dens * clamp(0.25 + 1.5 * (n - 0.25), 0.0, 1.6);
    }
    // a nuvem que a câmera atravessa não pode tapar a tela
    dens = dens * in.material.z * smoothstep(0.6, 3.5, -in.center_view.z / max(in.size, 1e-3));
    // suavização contra a geometria opaca
    if (frame.quality.w > 0.5) {
        let sv = scene_view_pos(in.clip.xy);
        let fv = frag_view_pos(in.clip);
        let dist = fv.z - sv.z;
        dens = dens * clamp(dist / max(in.size * 0.6, 1e-3), 0.0, 1.0);
    }
    let a = clamp(dens, 0.0, 1.0);
    if (a < 0.002) {
        discard;
    }
    var col: vec3<f32>;
    if (in.dbg == 1u || frame.flags.y > 0.5) {
        col = in.color.rgb;
        return vec4<f32>(col * min(a * 1.5, 1.0), min(a * 1.5, 1.0));
    }
    // falso auto-sombreamento: base do sprite mais escura
    let autossombra = select(0.62 + 0.38 * (in.uv.y * 0.5 + 0.5), 0.85, em_pe);
    col = in.color.rgb * in.lit * autossombra + in.color.rgb * in.material.y * 16.0 * (1.0 - q2);
    // nuvem grande e o véu dela tomam só parte da névoa: de longe sumiriam na cor do horizonte. A cor não passa
    // de 1, então é aqui que o topo dela fica claro
    var nevoa = in.color.a;
    if (em_pe) {
        nevoa = 1.0 - 0.6 * smoothstep(6.0, 20.0, in.size) * (1.0 - smoothstep(0.55, 0.9, frame.sky_zenith.w));
    } else {
        let topo = mix(0.85, 3.4, smoothstep(0.3, 0.6, in.color.g));
        col = col * mix(1.0, topo, clamp((1.0 - nevoa) / 0.65, 0.0, 1.0));
    }
    col = mix(col, apply_fog(col, in.world), nevoa);
    return vec4<f32>(col * a, a);
}

// ---------------------------------------------------------------- chuva

struct ROut {
    @builtin(position) clip: vec4<f32>,
    @location(0) u: f32,
    @location(1) fade: f32,
};

@vertex
fn vs_rain(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> ROut {
    var out: ROut;
    let cam = frame.camera_pos.xyz;
    // em 192 s toda gota deu um número inteiro de voltas na caixa: a queda é múltipla de 1/8 m/s
    let t = frame.ciclo.x - floor(frame.ciclo.x / 192.0) * 192.0;
    let lado = 36.0;
    let alto = 24.0;
    let h1 = hash1u(ii * 4u + 1u);
    let h2 = hash1u(ii * 4u + 2u);
    let h3 = hash1u(ii * 4u + 3u);
    let h4 = hash1u(ii * 4u + 4u);
    let vel = vec3<f32>(frame.wind.x * 0.35, -9.0 - floor(h4 * 16.0) / 8.0, frame.wind.z * 0.35);
    // o vento muda: somar o que ele já levou, e não o de agora vezes o tempo, que saltaria
    let levou = vec3<f32>(frame.deriva.z * 0.35, vel.y * t, frame.deriva.w * 0.35);
    let base = vec3<f32>(h1 * lado, h2 * alto, h3 * lado) + levou;
    // posição presa ao mundo, repetida numa caixa em volta da câmera
    let rel = base - cam + vec3<f32>(lado, alto, lado) * 0.5;
    let caixa = vec3<f32>(lado, alto, lado);
    let p = cam + (rel - floor(rel / caixa) * caixa) - caixa * 0.5;
    let eixo = normalize(vel);
    let comp = 0.45 + 0.35 * h4;
    let to_cam = safe_normalize(cam - p, vec3<f32>(0.0, 0.0, 1.0));
    let side = safe_normalize(cross(eixo, to_cam), vec3<f32>(1.0, 0.0, 0.0));
    let dist = length(cam - p);
    let largura = max(0.006, dist * 0.0012);
    var cs = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let c = cs[vi];
    let wp = p + side * c.x * largura + eixo * c.y * comp;
    out.clip = frame.view_proj * vec4<f32>(wp, 1.0);
    out.u = c.x;
    out.fade = smoothstep(lado * 0.5, lado * 0.3, dist) * smoothstep(0.8, 5.0, dist) * a_ceu_aberto(p);
    return out;
}

@fragment
fn fs_rain(in: ROut) -> @location(0) vec4<f32> {
    let a = 0.22 * (1.0 - abs(in.u)) * in.fade * frame.sky_horizon.w;
    let col = sky_ambient() * 1.3 + frame.light_radiance.rgb * 0.15;
    return vec4<f32>(col * a, a);
}
