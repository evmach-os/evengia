// Malhas opacas: terreno, superfícies opacas reconstruídas e malhas visuais com acabamento
// procedural (tijolo, madeira, pedra, telha, pele, tecido, cabelo, folha, casca, couro,
// pelagem). Também o passe de sombra.

struct MIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    // rugosidade, emissão, molhado, tipo (0 superfície, 1 terreno, >= 2 acabamento visual)
    @location(3) params: vec4<f32>,
    // queimado, congelado
    @location(4) state2: vec2<f32>,
    // coordenada do padrão procedural (referencial do objeto)
    @location(5) local: vec3<f32>,
    @location(6) juntas: vec4<u32>,
    @location(7) pesos: vec4<f32>,
    // primeira pose da instância
    @location(8) base: u32,
};

struct MOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) params: vec4<f32>,
    @location(4) state2: vec2<f32>,
    @location(5) local: vec3<f32>,
};

@vertex
fn vs_mesh(inp: MIn) -> MOut {
    var out: MOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    let p = poses[inp.base + inp.juntas.x];
    var w = afim_ponto(m, inp.position);
    var folha = inp.color;
    var estado = inp.state2;
    if (i32(round(inp.params.w)) == 15) {
        // grama: encolhe até sumir no fim do alcance e balança no vento
        let pe = vec3<f32>(inp.local.x, w.y - inp.local.y, inp.local.z);
        let resta = 1.0 - smoothstep(20.0, 31.0, distance(pe, frame.camera_pos.xyz));
        w = mix(pe, w, resta);
        // sem direção normalizada: com o vento passando por zero o capim viraria de lado num quadro
        let inclina = frame.wind.xz * min(0.03, 0.25 / max(length(frame.wind.xz), 1e-3)) + vec2<f32>(0.016, 0.012);
        // 2.6 rad/s, em voltas inteiras no ciclo de 7680 s
        let fase = frame.ciclo.x * (2.0 * PI * 3178.0 / 7680.0) + dot(pe.xz, vec2<f32>(0.7, 0.5)) + noise2(pe.xz * 2.0) * 4.0;
        w = w + vec3<f32>(inclina.x, 0.0, inclina.y) * (inp.local.y * (0.6 + sin(fase)));
        // a folha afina abaixo de um pixel em poucos metros: vai tomando a cor do chão, senão cada
        // uma acende e apaga quando a câmera anda
        let chao = vec3<f32>(floor(inp.state2.x) / 255.0, fract(inp.state2.x), inp.state2.y);
        let xz = pe.xz;
        let grande = fbm2(xz * 0.021 + vec2<f32>(3.1, 8.4), 3);
        let medio = fbm2(xz * 0.47, 3);
        let tom = cor_do_chao(chao, grande, medio, 0.5);
        let longe = smoothstep(2.0, 11.0, distance(pe, frame.camera_pos.xyz));
        folha = vec4<f32>(mix(inp.color.rgb, mix(tom, com_capim(tom, grande, medio, 0.5), 0.9), 0.35 + 0.65 * longe), 1.0);
        estado = vec2<f32>(0.0);
    }
    // queimando, a peça encolhe e desfia antes de virar pó
    let queima = max(estado.x, p.estado.x);
    if (queima > 0.05 && i32(round(inp.params.w)) >= 2) {
        let fio = noise3(inp.local * 38.0) * 0.7 + noise3(inp.local * 9.0) * 0.6;
        w = w - afim_normal(m, inp.normal) * (queima * queima * 0.035 * fio);
    }
    // o terreno fica atrás de um piso feito no nível dele; peça sobre peça tem ordem na pose
    out.clip = clip_na_ordem(w, select(p.estado.w, -1.0, i32(round(inp.params.w)) == 1));
    out.world = w;
    out.normal = afim_normal(m, inp.normal);
    out.color = folha * p.cor;
    out.params = vec4<f32>(inp.params.x * p.params.x, inp.params.y + p.params.y, max(inp.params.z, p.params.z), inp.params.w);
    out.state2 = max(estado, p.estado.xy);
    out.local = inp.local;
    if (i32(round(inp.params.w)) == 10) {
        // folha: o desenho muda de uma para a outra
        out.local = out.local + vec3<f32>(m.l0.w, m.l1.w, m.l2.w);
    }
    return out;
}

// Quanto do chão é grama no ponto. A mesma conta de `grama_no_chao` em `paisagem.rs`.
fn grama_no_chao(p: vec2<f32>, inclinacao: f32, cobertura: f32) -> f32 {
    let mancha = fbm2(p * 0.035 + vec2<f32>(7.3), 3) * 0.6 + fbm2(p * 0.31, 3) * 0.4;
    let limiar = 0.68 - 0.3 * cobertura;
    return smoothstep(limiar - 0.07, limiar + 0.07, mancha)
        * (1.0 - smoothstep(0.12, 0.3, inclinacao))
        * smoothstep(0.02, 0.2, cobertura);
}

// Terra do terreno com manchas, torrões e grão; tons mais secos nas manchas claras.
fn cor_do_chao(base: vec3<f32>, grande: f32, medio: f32, fino: f32) -> vec3<f32> {
    let c = base * (0.62 + 0.75 * grande) * (0.78 + 0.44 * medio) * (0.88 + 0.24 * fino);
    return c * mix(vec3<f32>(0.92, 0.98, 1.05), vec3<f32>(1.1, 1.02, 0.88), grande);
}

// Cor do chão coberto de capim; material que já é verde (gramado) só ganha textura.
fn com_capim(base: vec3<f32>, grande: f32, medio: f32, fino: f32) -> vec3<f32> {
    let capim = mix(vec3<f32>(0.075, 0.12, 0.028), vec3<f32>(0.17, 0.18, 0.06), grande)
        * (0.6 + 0.5 * medio + 0.35 * fino);
    let ja_verde = smoothstep(1.15, 1.6, base.g / max(base.r, 1e-3));
    return mix(capim, base, ja_verde * 0.85);
}

// Peso de um detalhe de `f` células por metro com `px` metros por pixel: some antes de cintilar.
fn cabe(f: f32, px: f32) -> f32 {
    return 1.0 - smoothstep(0.2, 0.6, f * px);
}

// Ruído que vira a própria média quando a célula fica menor que o pixel.
fn grao3(l: vec3<f32>, f: vec3<f32>, px: f32) -> f32 {
    let peso = cabe(max(f.x, max(f.y, f.z)), px);
    if (peso <= 0.0) {
        return 0.5;
    }
    return mix(0.5, noise3(l * f), peso);
}

struct Acabamento {
    albedo: vec3<f32>,
    rough: f32,
    normal: vec3<f32>,
    // luz que atravessa (pele, folha), 0..1
    translucido: f32,
};

// Relevo: inclina a normal pelo gradiente de um campo (diferenças finitas no espaço local).
fn relevo(n: vec3<f32>, l: vec3<f32>, escala: vec3<f32>, forca: f32) -> vec3<f32> {
    // longe a força já sumiu: são doze ruídos a menos por pixel
    if (forca <= 1e-5) {
        return n;
    }
    let e = 0.012;
    let f0 = fbm3(l * escala, 3);
    let gx = fbm3((l + vec3<f32>(e, 0.0, 0.0)) * escala, 3) - f0;
    let gy = fbm3((l + vec3<f32>(0.0, e, 0.0)) * escala, 3) - f0;
    let gz = fbm3((l + vec3<f32>(0.0, 0.0, e)) * escala, 3) - f0;
    let g = vec3<f32>(gx, gy, gz) / e;
    let t = g - n * dot(g, n);
    return safe_normalize(n - t * forca, n);
}

fn acabamento(codigo: i32, base: vec3<f32>, rough: f32, l: vec3<f32>, n: vec3<f32>, px: f32) -> Acabamento {
    var a: Acabamento;
    a.albedo = base;
    a.rough = rough;
    a.normal = n;
    a.translucido = 0.0;
    switch codigo {
        // tijolo: tom irregular, poros, manchas de queima
        case 3: {
            let m = fbm3(l * 7.0, 3);
            let poro = grao3(l, vec3<f32>(85.0), px);
            a.albedo = base * (0.78 + 0.38 * m) * (0.9 + 0.18 * poro);
            a.rough = max(rough, 0.85);
            a.normal = relevo(n, l, vec3<f32>(40.0), 0.0025 * cabe(120.0, px));
        }
        // madeira: veios ao longo de X, anéis e nós suaves
        case 4: {
            let g = fbm3(l * vec3<f32>(0.9, 7.0, 7.0), 3);
            let veio = 0.5 + 0.5 * sin((l.y * 0.8 + l.z) * 95.0 + g * 9.0) * cabe(34.0, px);
            let fino = grao3(l, vec3<f32>(3.0, 140.0, 140.0), px);
            a.albedo = base * (0.72 + 0.3 * veio) * (0.9 + 0.16 * fino);
            a.rough = clamp(rough, 0.55, 0.85);
            a.normal = relevo(n, l, vec3<f32>(2.0, 60.0, 60.0), 0.0015 * cabe(180.0, px));
        }
        // pedra: manchas, grãos e relevo
        case 5: {
            let m = fbm3(l * 3.2, 4);
            let grao = grao3(l, vec3<f32>(110.0), px);
            a.albedo = base * (0.62 + 0.55 * m) * (0.86 + 0.26 * grao);
            a.rough = max(rough, 0.88);
            a.normal = relevo(n, l, vec3<f32>(9.0), 0.012 * cabe(27.0, px));
        }
        // telha de barro: queima irregular
        case 6: {
            let m = fbm3(l * 6.0, 3);
            a.albedo = base * (0.75 + 0.42 * m) * (0.92 + 0.12 * grao3(l, vec3<f32>(70.0), px));
            a.rough = clamp(rough, 0.6, 0.85);
            a.normal = relevo(n, l, vec3<f32>(30.0), 0.002 * cabe(90.0, px));
        }
        // pele: poros finos, luz que atravessa
        case 7: {
            a.albedo = base * (0.96 + 0.08 * grao3(l, vec3<f32>(160.0), px));
            a.rough = 0.5;
            a.translucido = 0.35;
            a.normal = relevo(n, l, vec3<f32>(180.0), 0.0004 * cabe(540.0, px));
        }
        // tecido: trama fina e fosca
        case 8: {
            let t = 0.5 + 0.25 * (sin(l.x * 700.0) + sin(l.y * 700.0)) * cabe(250.0, px);
            a.albedo = base * (0.86 + 0.14 * t) * (0.92 + 0.14 * grao3(l, vec3<f32>(60.0), px));
            a.rough = 0.93;
        }
        // cabelo: fios
        case 9: {
            let f = grao3(l, vec3<f32>(260.0, 18.0, 260.0), px);
            a.albedo = base * (0.7 + 0.6 * f);
            a.rough = 0.45;
        }
        // folha: nervuras e translucidez
        case 10: {
            let v = grao3(l, vec3<f32>(55.0), px);
            a.albedo = base * (0.8 + 0.35 * v);
            a.rough = 0.6;
            a.translucido = 0.6;
        }
        // casca: sulcos verticais (eixo Y local)
        case 11: {
            let s = mix(0.47, fbm3(l * vec3<f32>(28.0, 2.5, 28.0), 4), cabe(40.0, px));
            a.albedo = base * (0.5 + 0.75 * s);
            a.rough = 0.95;
            a.normal = relevo(n, l, vec3<f32>(28.0, 2.5, 28.0), 0.018 * cabe(84.0, px));
        }
        // grama: a cor já vem pronta
        case 15: {
            a.translucido = 0.5;
        }
        // grãos: pontos claros e escuros de milímetros, torrões e a normal arrepiada
        case 16: {
            let miudo = grao3(l, vec3<f32>(260.0), px);
            let grao = grao3(l, vec3<f32>(95.0), px);
            let torrao = fbm3(l * 9.0, 3);
            a.albedo = base * (0.7 + 0.3 * miudo) * (0.72 + 0.42 * grao) * (0.86 + 0.3 * torrao);
            a.rough = 0.95;
            a.normal = relevo(n, l, vec3<f32>(24.0, 24.0, 24.0), 0.012 * cabe(72.0, px));
            a.normal = relevo(a.normal, l, vec3<f32>(110.0, 110.0, 110.0), 0.004 * cabe(330.0, px));
        }
        // couro
        case 12: {
            a.albedo = base * (0.9 + 0.12 * grao3(l, vec3<f32>(90.0), px));
            a.rough = 0.42;
        }
        // alvenaria: tijolo com rejunte; l.xy = distância às bordas da face (m), l.z = semente
        case 14: {
            let borda = min(l.x, l.y);
            let rejunte = 1.0 - smoothstep(0.004, 0.008, borda);
            let q = vec3<f32>(l.x * 3.0 + l.z, l.y * 3.0 - l.z, l.z);
            let m = fbm3(q * 4.0, 3);
            let poro = grao3(q, vec3<f32>(60.0), px);
            let tijolo = base * (0.78 + 0.38 * m) * (0.9 + 0.18 * poro);
            let arg = vec3<f32>(0.33, 0.31, 0.28) * (0.82 + 0.25 * grao3(q, vec3<f32>(40.0), px));
            a.albedo = mix(tijolo, arg, rejunte);
            a.rough = max(rough, 0.85);
            // o rejunte fica rebaixado: escurece um pouco a borda
            a.albedo = a.albedo * (1.0 - 0.25 * rejunte * (1.0 - smoothstep(0.0, 0.004, borda)));
        }
        // pelagem
        case 13: {
            let f = grao3(l, vec3<f32>(180.0, 50.0, 180.0), px);
            a.albedo = base * (0.72 + 0.5 * f);
            a.rough = 0.85;
        }
        default: {}
    }
    return a;
}

@fragment
fn fs_mesh(in: MOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var n = normalize(in.normal);
    let tipo = i32(round(in.params.w));
    // a folha de grama é um fio: os dois lados recebem a luz do chão
    if (!front && tipo != 15) {
        n = -n;
    }
    // a sombra usa a face, não o relevo
    let ng = n;
    let v = -view_dir_to(in.world);
    let terreno = tipo == 1;
    var base = in.color.rgb;
    // derivadas fora de desvio
    let px = max(length(dpdx(in.world)), length(dpdy(in.world)));
    let dc1 = dpdx(in.color.rgb);
    let dc2 = dpdy(in.color.rgb);
    let dt1 = dpdx(in.state2.x);
    let dt2 = dpdy(in.state2.x);
    if (frame.flags.y > 0.5) {
        // depuração: terreno em cinza para destacar as partículas coloridas
        let g = luminance(base) * 0.6 + 0.12;
        return vec4<f32>(shade_debug(vec3<f32>(g), n), 1.0);
    }
    if (frame.flags.x > 0.5) {
        // 2D: chão cheio, com um grão leve e a borda de cima mais clara
        let d = fbm2(in.world.xy * 1.7, 3);
        return vec4<f32>(base * (0.62 + 0.35 * d), 1.0);
    }
    var wet = in.params.z;
    var chovido = 0.0;
    var relva = 0.0;
    if (terreno) {
        // onde dois materiais se encontram (terra e areia da margem) a malha só tem a cor nos
        // vértices, metros à parte: refaz a passagem com uma borda irregular de um palmo. Dentro do
        // triângulo a cor é linear na mistura, então a derivada diz a cor de cada lado
        var margem = in.state2.x;
        let dt = dt1 * dt1 + dt2 * dt2;
        if (dt > 1e-12 && margem > 0.001 && margem < 0.999) {
            let recorte = (fbm2(in.world.xz * 1.4, 4) - 0.5) * 0.7;
            margem = smoothstep(0.42, 0.58, in.state2.x + recorte);
            base = max(base + (dc1 * dt1 + dc2 * dt2) / dt * (margem - in.state2.x), vec3<f32>(0.01));
        }
        // variação em três escalas: manchas de dezenas de metros, torrões e grão
        let xz = in.world.xz;
        let dist = distance(in.world, frame.camera_pos.xyz);
        let grande = fbm2(xz * 0.021 + vec2<f32>(3.1, 8.4), 3);
        let medio = fbm2(xz * 0.47, 3);
        let fino = mix(noise2(xz * 9.0), 0.5, smoothstep(15.0, 60.0, dist));
        base = cor_do_chao(base, grande, medio, fino);
        let cob = clamp(margem, 0.0, 1.0) * in.state2.y;
        if (cob > 0.01) {
            let inclinacao = 1.0 - n.y;
            // pedra onde a encosta não segura a terra
            let pedra = smoothstep(0.24, 0.4, inclinacao + (medio - 0.5) * 0.16);
            let rocha = vec3<f32>(0.23, 0.205, 0.18) * (0.55 + 0.9 * fbm2(xz * 1.3 + in.world.y * 0.9, 3));
            base = mix(base, rocha, pedra);
            let verde = grama_no_chao(xz, inclinacao, cob);
            let terra = base;
            base = mix(base, com_capim(base, grande, medio, fino), verde * 0.92);
            if (verde > 0.01 && memoria[0] != 0u) {
                let est = memoria_do_chao(xz);
                // a trilha mostra a terra batida; a grama deitada brilha para quem a vê de costas
                let trilha = smoothstep(0.12, 0.75, est.z + (medio - 0.5) * 0.12);
                base = mix(base, terra * 0.92, trilha * 0.8);
                let deita = dot(est.xy, normalize(in.world.xz - frame.camera_pos.xz + vec2<f32>(1e-4, 0.0)));
                base = base * (1.0 + 0.22 * deita * (1.0 - trilha));
                // debaixo das folhas chega menos luz
                let folhas = 1.0 - smoothstep(1.5, 9.0, dist);
                base = base * (1.0 - 0.38 * verde * folhas * (1.0 - 0.7 * trilha));
                // palha e raízes entre as folhas: riscos finos em dois rumos, só onde cabem no pixel
                // o chão entre as folhas, e além delas, recebe a mesma luz: sem isso o fim do alcance seria um anel
                relva = verde * (1.0 - trilha) * (1.0 - folhas);
                let risco = cabe(70.0, px) * verde * (1.0 - trilha) * folhas;
                if (risco > 0.01) {
                    let fios = noise2(vec2<f32>(xz.x + xz.y * 0.4, xz.y - xz.x * 0.4) * vec2<f32>(14.0, 70.0))
                        + noise2(vec2<f32>(xz.x - xz.y * 0.7, xz.y + xz.x * 0.7) * vec2<f32>(60.0, 12.0));
                    base = mix(base, base * vec3<f32>(1.25, 1.05, 0.8) * (0.25 + 0.8 * fios), risco * 0.8);
                }
            }
        }
        // chuva molha o que está virado para cima
        if (n.y > 0.3) {
            chovido = molhado_em(in.world) * smoothstep(0.3, 0.8, n.y);
            wet = max(wet, chovido * 0.85);
        }
    }
    var m: Mat;
    var translucido = 0.0;
    if (tipo >= 2) {
        // malha visual: cor já tingida pelo estado (molhado, queimado, congelado)
        var a = acabamento(tipo, base, in.params.x, in.local, n, px);
        n = a.normal;
        translucido = a.translucido;
        // a borda da terra solta se pinta como o terreno em volta, e a emenda some
        let como_o_chao = clamp(-in.color.a, 0.0, 1.0);
        if (como_o_chao > 0.01) {
            let xz = in.world.xz;
            let fino = mix(noise2(xz * 9.0), 0.5, smoothstep(15.0, 60.0, distance(in.world, frame.camera_pos.xyz)));
            let tom = cor_do_chao(base, fbm2(xz * 0.021 + vec2<f32>(3.1, 8.4), 3), fbm2(xz * 0.47, 3), fino);
            a.albedo = mix(a.albedo, tom, como_o_chao);
            a.rough = mix(a.rough, in.params.x, como_o_chao);
            n = normalize(mix(n, ng, como_o_chao));
        }
        // chuva molha o que está virado para cima
        if (n.y > 0.3) {
            wet = max(wet, molhado_em(in.world) * 0.6 * smoothstep(0.3, 0.8, n.y));
        }
        m = material_state_tinted(a.albedo, a.rough, wet, in.state2.x, in.state2.y);
    } else {
        // no terreno os dois campos são a cobertura e o clima
        let estado = select(in.state2, vec2<f32>(0.0), terreno);
        m = material_state(base, in.params.x, wet, estado.x, estado.y);
        if (terreno) {
            // de longe o chão molhado é a média de muitas inclinações: escurece, mas não espelha o céu
            let longe = chovido * smoothstep(8.0, 40.0, distance(in.world, frame.camera_pos.xyz));
            m.roughness = mix(m.roughness, max(m.roughness, 0.75), longe);
            m.f0 = mix(m.f0, vec3<f32>(0.03), longe);
        }
    }
    // folha recebe sol dos dois lados
    let sh = shadow_factor(in.world, ng) * select(sol_rasante(ng), 1.0, tipo == 10 || tipo == 15);
    var col = shade(m, n, v, in.world, sh, 1.0);
    if (relva > 0.0) {
        col = col + luz_na_folha(base, v) * sh * 0.45 * relva;
    }
    if (translucido > 0.0) {
        // luz do sol atravessando por trás (folha) ou espalhada sob a pele
        let l = frame.light_dir.xyz;
        let atras = max(dot(-n, l), 0.0);
        let envolve = max(dot(n, l) * 0.5 + 0.5, 0.0);
        let tom = m.albedo * vec3<f32>(1.0, 0.55, 0.42);
        col = col + tom * frame.light_radiance.rgb * translucido * (0.6 * atras + 0.12 * envolve) * max(sh, 0.35);
    }
    col = col + base * in.params.y;
    col = apply_fog(col, in.world);
    return vec4<f32>(col, 1.0);
}

@vertex
fn vs_mesh_shadow(inp: MIn) -> @builtin(position) vec4<f32> {
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    return frame.view_proj * vec4<f32>(afim_ponto(m, inp.position), 1.0);
}

// Contorno de seleção: escreve o código do destaque.

struct KOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) @interpolate(flat) destaque: f32,
};

@vertex
fn vs_mesh_mascara(inp: MIn) -> KOut {
    var out: KOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    out.clip = frame.view_proj * vec4<f32>(afim_ponto(m, inp.position), 1.0);
    out.destaque = poses[inp.base + inp.juntas.x].params.w;
    return out;
}

@fragment
fn fs_mesh_mascara(in: KOut) -> @location(0) vec4<f32> {
    if (in.destaque < 0.5) {
        discard;
    }
    return vec4<f32>(in.destaque * 0.5, 0.0, 0.0, 1.0);
}
