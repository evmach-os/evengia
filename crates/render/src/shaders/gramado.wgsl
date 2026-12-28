// Folhas do gramado: cada instância é uma folha, dobrada aqui em segmentos.

const ALTURA_MAX: f32 = 1.2;
const LARGURA_MAX: f32 = 0.02;
// de onde até onde o contraste passa de cada folha para a touceira, m: além disso ele cintilaria a cada passo
const LONGE: vec2<f32> = vec2<f32>(1.5, 9.0);

struct GIn {
    @builtin(vertex_index) vi: u32,
    @location(0) pe: vec3<f32>,
    // rumo, altura, largura, curva
    @location(1) forma: vec4<f32>,
    // cor da ponta (raiz) e quanto está seca
    @location(2) cor: vec4<f32>,
    // cor do chão coberto (raiz) e lugar na ordem sorteada
    @location(3) chao: vec4<f32>,
    // normal do terreno e fase
    @location(4) normal: vec4<f32>,
};

struct GOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // cor já pronta e quanta luz atravessa
    @location(2) cor: vec4<f32>,
    // x: -1..1 de uma beira à outra; y: 0 no pé, 1 na ponta; z: detalhe que cabe no pixel
    @location(3) uv: vec3<f32>,
    // quanto a folha já é só a touceira
    @location(4) longe: f32,
    // o que muda devagar ao longo da folha é contado no vértice: luz do céu, reflexo dele, névoa (cor e quanto) e chuva
    @location(5) ceu: vec3<f32>,
    @location(6) reflexo: vec4<f32>,
    @location(7) nevoa: vec4<f32>,
};

// Ondas do vento que correm com ele. `deriva.xy` dá a volta em 5120: os números de onda são voltas inteiras.
fn rajada(p: vec2<f32>, fase: f32) -> vec2<f32> {
    let k = 2.0 * PI / 5120.0;
    let q = p - frame.deriva.xy * 3.0;
    let torto = noise2(p * 0.09) * 5.0;
    let a = sin(dot(q, vec2<f32>(260.0, 148.0) * k) + torto);
    let b = sin(dot(q, vec2<f32>(-197.0, 431.0) * k) + torto * 1.7);
    let c = sin(dot(q, vec2<f32>(1130.0, 870.0) * k) + fase * 1.5);
    // tremor da folha: voltas inteiras no ciclo de 7680 s
    let t = sin(frame.ciclo.x * (2.0 * PI * 12200.0 / 7680.0) + fase * PI);
    return vec2<f32>(0.62 + 0.24 * a + 0.16 * b * a + 0.10 * c, t);
}

@vertex
fn vs_grama(in: GIn) -> GOut {
    var out: GOut;
    let nivel = in.vi / 16u;
    let i = in.vi % 16u;
    var seg = 4.0;
    if (nivel == 1u) {
        seg = 2.0;
    } else if (nivel == 2u) {
        seg = 1.0;
    }
    let t = f32(i / 2u) / seg;
    let lado = select(select(1.0, -1.0, i % 2u == 0u), 0.0, t > 0.999);

    let olho = frame.camera_pos.xyz;
    let d = distance(in.pe, olho);
    let alcance = bitcast<f32>(memoria[0]);
    let cheio = bitcast<f32>(memoria[1]);
    // a folha cresce ou some pelo lugar dela na ordem: mesma conta de `fracao` em `extract/gramado.rs`
    let fracao = pow(cheio / max(d, cheio), 1.5) * (1.0 - smoothstep(alcance * 0.6, alcance, d));
    let nasce = clamp((fracao - in.chao.w * 0.735) / max(fracao * 0.265, 0.004), 0.0, 1.0);
    if (nasce <= 0.0) {
        // fora do volume visível
        out.clip = vec4<f32>(0.0, 0.0, -1.0, 1.0);
        return out;
    }

    let n = normalize(in.normal.xyz);
    let giro = in.forma.x * 2.0 * PI;
    let rumo = vec2<f32>(cos(giro), sin(giro));
    let fase = in.normal.w;
    // a leitura do mapa treme um pouco de folha em folha: a beira da célula não aparece
    let est = memoria_do_chao(in.pe.xz + rumo * 0.05 * (0.5 + 0.5 * fase));
    let gasto = smoothstep(0.08, 0.7, est.z);
    let deitada = est.xy;
    let quanto = min(length(deitada), 1.0);

    let alto = in.forma.y * ALTURA_MAX * nasce * (1.0 - 0.72 * gasto * (0.6 + 0.4 * abs(fase)));
    // vento: a folha alta se dobra mais; a deitada quase não mexe
    let v = length(frame.wind.xz);
    let sopro = rajada(in.pe.xz, fase);
    let forca = v / (v + 7.0) * (0.35 + 0.65 * min(alto / 0.35, 1.0));
    let vento = frame.wind.xz / max(v, 1e-3) * forca * (sopro.x + 0.09 * sopro.y);
    var inclina = rumo * in.forma.w * 0.8 + vento;
    // amassada: segue quem passou, com um leque para os lados
    let leque = vec2<f32>(-deitada.y, deitada.x) * fase * 0.45 + rumo * 0.18 * quanto;
    // o que se guarda é a fração do caminho até o chão: vira ângulo, senão meia folha deitada mal baixaria
    let deita = sin(min(quanto * 1.12, 1.0) * 1.5) / max(quanto, 1e-3);
    inclina = mix(inclina, deitada * deita + leque, smoothstep(0.0, 0.45, quanto));
    let li = length(inclina);
    inclina = inclina * (min(li, 0.985) / max(li, 1e-4));
    let em_pe = sqrt(1.0 - min(li, 0.985) * min(li, 0.985));

    // o rumo da ponta, encostado no terreno
    let plano = normalize(vec3<f32>(inclina.x, 0.0, inclina.y) + vec3<f32>(1e-5, 0.0, 0.0));
    let no_chao = normalize(plano - n * dot(plano, n));
    let li2 = min(li, 0.985);
    let p1 = n * alto * (0.12 + 0.46 * em_pe) + no_chao * alto * li2 * 0.22;
    let p2 = n * alto * max(em_pe * 0.95, 0.045 + 0.05 * abs(fase)) + no_chao * alto * li2;
    let u = 1.0 - t;
    let eixo = p1 * (2.0 * u * t) + p2 * (t * t);
    let tangente = normalize(p1 * (u - t) + (p2) * t + n * 1e-4);

    var larga = in.forma.z * LARGURA_MAX;
    // menos folhas ao longe, mais largas, para cobrir igual
    larga = larga * min(1.0 / sqrt(max(fracao, 0.05)), 3.2);
    var ao_lado = normalize(cross(tangente, vec3<f32>(rumo.x, 0.35, rumo.y)) + vec3<f32>(1e-4, 0.0, 0.0));
    // de quina a folha sumiria e voltaria: gira um pouco para quem olha
    let vista = (olho - in.pe) / max(d, 1e-3);
    let de_frente = safe_normalize(cross(tangente, vista), ao_lado);
    let sinal = select(-1.0, 1.0, dot(de_frente, ao_lado) >= 0.0);
    ao_lado = normalize(mix(ao_lado, de_frente * sinal, 0.35 + 0.65 * smoothstep(5.0, 25.0, d)));
    // alargar a fina até um pixel cintila mais, e não menos: ela passa a cobrir o que não cobre
    let pixel = 2.0 * d / (frame.proj[1][1] * frame.viewport.y);
    
    let fio = larga * 0.5 * pow(max(1.0 - t * t, 0.0), 0.6) * (0.72 + 0.28 * min(t * 6.0, 1.0));
    let w = in.pe + eixo + ao_lado * (lado * fio);

    let face = normalize(cross(ao_lado, tangente));
    let virada = face * select(-1.0, 1.0, dot(face, vista) >= 0.0);
    let redonda = normalize(virada + ao_lado * lado * 0.55);
    // longe a luz é a do campo, não a de cada folha
    let longe = smoothstep(LONGE.x, LONGE.y, d);
    out.longe = longe;
    out.normal = normalize(mix(redonda * 0.55 + n * 0.75, n, longe));

    var ponta = in.cor.rgb * in.cor.rgb;
    let chao = in.chao.rgb * in.chao.rgb;
    let seca = in.cor.a;
    // pé mais escuro e amarelado; a ponta das folhas velhas é palha
    let palha = vec3<f32>(0.34, 0.28, 0.14);
    var cor = mix(ponta * vec3<f32>(0.62, 0.55, 0.5), ponta * 1.15, smoothstep(0.0, 0.75, t));
    cor = mix(cor, palha, smoothstep(0.72, 1.0, t) * (0.25 + 0.6 * seca));
    cor = mix(cor, palha * 0.75, gasto * 0.55);
    // entre as folhas chega menos luz
    let fundo = mix(0.38, 1.0, smoothstep(0.0, 0.65, t + 0.55 * quanto));
    cor = cor * mix(fundo, 1.0, longe);
    cor = mix(cor, chao, 0.15 + 0.85 * longe);
    // deitada, mostra o verso claro a quem a vê de costas e o lado de baixo, escuro, a quem a vê de frente
    let de_costas = dot(deitada, normalize(in.pe.xz - olho.xz + vec2<f32>(1e-4, 0.0)));
    cor = cor * (1.0 + 0.55 * de_costas - 0.2 * quanto);
    
    out.uv = vec3<f32>(lado, t, 1.0 - smoothstep(0.12, 0.4, pixel / larga));
    out.world = w;
    let nv = out.normal;
    let molhada = molhado_em(w) * 0.42;
    let m = material_state(cor, mix(0.62, 0.8, longe), molhada, 0.0, 0.0);
    out.ceu = luz_ambiente(nv) - luz_espalhada_em(nv) * (1.0 - abrigo_da_espalhada(w));
    let r = reflect(-vista, nv);
    let borrado = luz_ambiente(r) * 0.6;
    let espelho = mix(sky_gradient(r), borrado, smoothstep(0.1, 0.8, m.roughness));
    out.reflexo = vec4<f32>(espelho * brdf_do_ambiente(m.f0, m.roughness, max(dot(nv, vista), 0.0)), molhada);
    out.cor = vec4<f32>(cor, 1.0 - 0.55 * seca);
    out.nevoa = vec4<f32>(fog_color(safe_normalize(w - olho, vec3<f32>(0.0, 0.0, -1.0))), fog_amount(w));
    out.clip = frame.view_proj * vec4<f32>(w, 1.0);
    return out;
}

// Sombra do sol com uma leitura só, que a placa já suaviza: nove em cada folha de longe custariam mais que o resto dela.
fn sombra_curta(p: vec3<f32>, n: vec3<f32>) -> f32 {
    if (frame.light_dir.w < 0.5) {
        return 1.0;
    }
    let d = -(frame.view * vec4<f32>(p, 1.0)).z;
    let total = i32(frame.grade.x);
    var k = 0;
    while (k < total - 1 && d > frame.cascata_fim[k]) {
        k = k + 1;
    }
    let c = (frame.cascatas[k] * vec4<f32>(p + n * frame.cascata_normal[k], 1.0)).xyz;
    let uv = vec2<f32>(c.x * 0.5 + 0.5, 0.5 - c.y * 0.5);
    if (d > frame.cascata_fim[k] || any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) || c.z < 0.0 || c.z > 1.0) {
        return 1.0;
    }
    return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, k, c.z - frame.cascata_bias[k]);
}

@fragment
fn fs_grama(in: GOut) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    if (frame.flags.y > 0.5) {
        return vec4<f32>(shade_debug(vec3<f32>(luminance(in.cor.rgb) * 0.6 + 0.12), n), 1.0);
    }
    let v = -view_dir_to(in.world);
    let l = frame.light_dir.xyz;
    var cor = in.cor.rgb;
    // nervura clara no meio e as duas metades em tons diferentes
    let nervo = 1.0 - smoothstep(0.0, 0.22, abs(in.uv.x));
    cor = cor * (1.0 + in.uv.z * (0.22 * nervo + 0.09 * sign(in.uv.x) - 0.05));
    
    // ao longe, a conta é a do terreno: a folha tem de ter a cor do chão que aparece entre elas
    let m = material_state(cor, mix(0.62, 0.8, in.longe), in.reflexo.a, 0.0, 0.0);
    let cima = vec3<f32>(0.0, 1.0, 0.0);
    var sh = 1.0;
    if (in.longe < 0.95) {
        sh = shadow_factor(in.world, cima);
    } else {
        sh = sombra_curta(in.world, cima);
    }
    // a mesma conta de `shade`, com o céu já pronto
    let sol = frame.light_radiance.rgb * sh;
    var col = m.albedo * (max(dot(n, l), 0.0) * sol + in.ceu) + in.reflexo.rgb
        + ggx_spec(n, v, l, m.roughness, m.f0) * sol * brilho_do_sol(in.world)
        + luzes_de_cena(m, n, v, in.world);
    // contra o sol a folha acende por dentro
    let ponta = mix(in.cor.a * smoothstep(0.02, 0.5, in.uv.y), 0.45, in.longe);
    col = col + luz_na_folha(cor, v) * sh * ponta;
    return vec4<f32>(mix(col, in.nevoa.rgb, in.nevoa.a), 1.0);
}
