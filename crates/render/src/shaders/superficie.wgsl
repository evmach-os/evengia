// Camadas do que está grudado no modelo, e o amassado fino. Os canais chegam interpolados entre as células; o
// contorno sai do ruído preso ao objeto, então a mancha não anda com a câmera nem com o carro.

struct Pele {
    albedo: vec3<f32>,
    metal: f32,
    rough: f32,
    n: vec3<f32>,
};

// Cobertura com borda recortada: canal cheio cobre tudo, meio canal deixa ilhas.
fn cobre(canal: f32, ruido: f32) -> f32 {
    return smoothstep(0.0, 0.22, canal * 1.5 - ruido);
}

// Película de água sobre qualquer material, `agua` de 0 a 1: escurece, alisa e, com pouca água, vira gotas. `l`
// é a posição presa à superfície, m; `px`, metros por pixel; `gotas`, 0 no que absorve (terra), 1 no
// que é liso (lataria, piso). Serve ao objeto e ao chão: este arquivo não tem binding nenhum.
fn pele_molhada(base: Pele, agua: f32, gotas: f32, l: vec3<f32>, px: f32) -> Pele {
    var o = base;
    if (agua < 0.004) {
        return o;
    }
    let miudo = 1.0 - smoothstep(0.002, 0.007, px);
    // de longe, a média das gotas: senão a lataria pareceria mais molhada que de perto
    let pingo = mix(0.4, smoothstep(0.45, 0.6, noise3(l * 70.0)), miudo);
    let gota = mix(1.0, pingo, gotas * (1.0 - smoothstep(0.5, 0.9, agua)));
    let w = clamp(agua * 1.3, 0.0, 1.0) * gota;
    o.albedo = o.albedo * (1.0 - 0.3 * w * (1.0 - o.metal));
    o.rough = mix(o.rough, 0.07, w);
    return o;
}

// Cor e rugosidade da lama de cor `cor` (linear, seca): escura e lisa molhada, clara e fosca seca. `fino` = grão, 0 a 1.
fn lama_em(cor: vec3<f32>, agua: f32, fino: f32) -> vec4<f32> {
    let seca = cor * (0.75 + 0.5 * fino);
    return vec4<f32>(seca * mix(1.0, 0.42, agua), mix(0.95, 0.3, agua));
}

fn camadas(base: Pele, a: vec4<f32>, b: vec4<f32>, extra: vec3<f32>, tom: vec3<f32>, l: vec3<f32>, cima: f32, px: f32) -> Pele {
    var o = base;
    // limpo e liso: nada a pintar, e nenhum ruído a calcular
    if (max(max(max(a.x, a.y), max(a.z, a.w)), max(max(b.x, b.y), max(b.z, b.w))) < 0.004) {
        return o;
    }
    let lama = a.x;
    let poeira = a.y;
    let agua = a.z;
    let fuligem = a.w;
    let miudo = 1.0 - smoothstep(0.002, 0.007, px);
    // cada ruído some para a média antes de a mancha dele ficar menor que dois pixels: senão cintila
    let largo = mix(0.5, fbm3(l * 7.0, 4), 1.0 - smoothstep(0.008, 0.05, px));
    let fino = mix(0.5, noise3(l * 45.0), miudo);
    let ruido = clamp(largo * 0.95 + (fino - 0.5) * 0.35, 0.02, 1.2);

    if (b.w > 0.01) {
        // vinco: a chapa enruga onde a pancada pegou
        let q = l * 16.0;
        let g = vec3<f32>(noise3(q), noise3(q + 17.3), noise3(q + 41.9)) - 0.5;
        o.n = safe_normalize(o.n + g * b.w * 0.9 * (1.0 - smoothstep(0.012, 0.03, px)), o.n);
        // a tinta lasca só na crista das dobras, em riscos: nunca a célula inteira
        let crista = 1.0 - abs(2.0 * noise3(l * vec3<f32>(9.0, 13.0, 9.0)) - 1.0);
        let lascou = smoothstep(0.9, 0.98, crista) * smoothstep(0.35, 0.85, b.w) * (1.0 - smoothstep(0.01, 0.035, px));
        o.albedo = mix(o.albedo, vec3<f32>(0.2, 0.2, 0.21), lascou * 0.8);
        o.rough = mix(o.rough, 0.5, lascou);
    }
    if (b.y > 0.01) {
        // risco fino: a pintura continua aparecendo entre um e outro, e de longe só perde um pouco da cor
        let fio = smoothstep(0.62, 0.82, noise2(vec2<f32>(l.y * 120.0 + l.x * 9.0, l.z * 3.0 + l.x * 2.0)));
        let k = b.y * mix(0.22, fio, 1.0 - smoothstep(0.0015, 0.004, px));
        o.albedo = mix(o.albedo, vec3<f32>(0.2, 0.2, 0.21), k * 0.8);
        o.rough = mix(o.rough, 0.5, k);
    }
    let pena = clamp(poeira * (0.45 + 0.4 * max(cima, 0.0)) * (0.7 + 0.6 * largo), 0.0, 0.85);
    // molhada, a poeira quase some
    let p = pena * (1.0 - 0.7 * agua);
    o.albedo = mix(o.albedo, vec3<f32>(0.36, 0.29, 0.21), p);
    o.rough = mix(o.rough, 0.95, p);
    o.metal = o.metal * (1.0 - p);
    let f = clamp(fuligem * (0.6 + 0.8 * largo), 0.0, 0.95);
    o.albedo = mix(o.albedo, vec3<f32>(0.018), f);
    o.rough = mix(o.rough, 0.92, f);
    o.metal = o.metal * (1.0 - f);
    let x = cobre(b.z, ruido);
    o.albedo = mix(o.albedo, extra, x);
    o.rough = mix(o.rough, 0.35, x);
    o.metal = o.metal * (1.0 - x);
    // crosta com beira rala em volta: o recorte duro lia como bloco
    let d = lama * 1.5 - ruido;
    let k = 0.6 * smoothstep(0.0, 0.3, d) + 0.4 * smoothstep(-0.35, 0.2, d) * min(lama * 5.0, 1.0);
    if (k > 0.0) {
        let barro = lama_em(tom, agua, fino);
        o.albedo = mix(o.albedo, barro.rgb, k);
        o.rough = mix(o.rough, barro.a, k);
        o.metal = o.metal * (1.0 - k);
        let q = l * 28.0;
        let g = vec3<f32>(noise3(q + 3.1), noise3(q + 23.7), noise3(q + 51.2)) - 0.5;
        o.n = safe_normalize(o.n + g * 0.55 * k * miudo, o.n);
    }
    // película de água no que a lama não cobriu
    let m = pele_molhada(o, agua, 1.0, l, px);
    o.albedo = mix(m.albedo, o.albedo, k);
    o.rough = mix(m.rough, o.rough, k);
    let nv = cobre(b.x * (0.7 + 0.5 * max(cima, 0.0)), ruido);
    o.albedo = mix(o.albedo, vec3<f32>(0.88, 0.91, 0.95), nv);
    o.rough = mix(o.rough, 0.8, nv);
    o.metal = o.metal * (1.0 - nv);
    return o;
}

// Vidro rachado: as divisas entre cacos irregulares, 0 no caco e 1 na trinca. Some de longe para um véu.
fn rachado(l: vec3<f32>, px: f32) -> f32 {
    let q = l * vec3<f32>(6.0, 9.0, 6.0);
    let base = floor(q);
    var perto = 9.0;
    var segundo = 9.0;
    for (var k = 0; k < 27; k = k + 1) {
        let v = base + vec3<f32>(f32(k % 3), f32((k / 3) % 3), f32(k / 9)) - 1.0;
        let sorte = fract(sin(vec3<f32>(
            dot(v, vec3<f32>(127.1, 311.7, 74.7)),
            dot(v, vec3<f32>(269.5, 183.3, 246.1)),
            dot(v, vec3<f32>(113.5, 271.9, 124.6)))) * 43758.547);
        let d = distance(q, v + sorte);
        if (d < perto) {
            segundo = perto;
            perto = d;
        } else if (d < segundo) {
            segundo = d;
        }
    }
    let largura = 0.035 + px * 6.0;
    let linha = 1.0 - smoothstep(largura * 0.4, largura, segundo - perto);
    return mix(linha, 0.25, smoothstep(0.012, 0.04, px));
}
