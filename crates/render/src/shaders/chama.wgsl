// Chamas: cada volume é uma caixa, e o fragmento marcha por dentro dela. O campo (`extract::chamas`) diz por onde o gás
// passa e quanto dele ainda queima; o ruído, que sobe com ele, tira daí as línguas. As cores vêm do combustível.

@group(1) @binding(0) var scene_depth: SCENE_DEPTH_TYPE;

struct Volume {
    // xyz canto do campo, w célula (m)
    origem: vec4<f32>,
    // caixa desenhada; w altura da chama (m) e peso
    minimo: vec4<f32>,
    maximo: vec4<f32>,
    // w brilho, pé e semente
    miolo: vec4<f32>,
    borda: vec4<f32>,
    base: vec4<f32>,
    // xy inclinação, z tamanho da língua (m), w velocidade do gás (m/s)
    jeito: vec4<f32>,
    // xyz canto no atlas (células), w passos
    atlas: vec4<f32>,
    // x lugar do ar próprio (-1 = sem), y quanto a chama tapa o fundo, z detalhe, w opacidade por metro
    resto: vec4<f32>,
    // canto e célula do ar próprio
    ar: vec4<f32>,
    // x quanto do desenho é do ar (0 = só o campo parado, 1 = só o ar), y placa fraca, z altura da beira da parede
    // que perdeu o pé para o fogo, w se há uma
    troca: vec4<f32>,
};

@group(2) @binding(0) var<storage, read> volumes: array<Volume>;
@group(2) @binding(1) var campos: texture_3d<f32>;
@group(2) @binding(2) var sam_campo: sampler;
@group(2) @binding(3) var ruido_tex: texture_3d<f32>;
@group(2) @binding(4) var sam_ruido: sampler;
// ar próprio dos fogos próximos: combustível, calor e idade; velocidade
@group(2) @binding(5) var gas: texture_3d<f32>;
@group(2) @binding(6) var vento: texture_3d<f32>;

const CAMPO: vec3<f32> = vec3<f32>(24.0, 40.0, 24.0);
const RUIDO: f32 = 64.0;
const GRADE: vec3<f32> = vec3<f32>(40.0, 64.0, 40.0);

struct CSaida {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) k: u32,
};

@vertex
fn vs_chama(@builtin(vertex_index) vi: u32, @builtin(instance_index) k: u32) -> CSaida {
    // cubo: dois triângulos por face, com o lado de fora no sentido anti-horário
    var cantos = array<u32, 36>(
        0u, 4u, 6u, 0u, 6u, 2u, 1u, 3u, 7u, 1u, 7u, 5u,
        0u, 1u, 5u, 0u, 5u, 4u, 2u, 6u, 7u, 2u, 7u, 3u,
        0u, 2u, 3u, 0u, 3u, 1u, 4u, 5u, 7u, 4u, 7u, 6u
    );
    let c = cantos[vi];
    let f = vec3<f32>(f32(c & 1u), f32((c >> 1u) & 1u), f32((c >> 2u) & 1u));
    let v = volumes[k];
    var out: CSaida;
    out.world = mix(v.minimo.xyz, v.maximo.xyz, f);
    out.clip = frame.view_proj * vec4<f32>(out.world, 1.0);
    out.k = k;
    return out;
}

fn campo(v: Volume, p: vec3<f32>) -> vec2<f32> {
    let g = clamp((p - v.origem.xyz) / v.origem.w, vec3<f32>(0.5), CAMPO - 0.5);
    return textureSampleLevel(campos, sam_campo, (v.atlas.xyz + g) / vec3<f32>(textureDimensions(campos)), 0.0).rg;
}

// Uma leitura por oitava; a curva entre as células tira os vincos da interpolação reta.
fn ruido(p: vec3<f32>) -> vec4<f32> {
    let i = floor(p);
    let f = p - i;
    let s = f * f * (3.0 - 2.0 * f);
    return textureSampleLevel(ruido_tex, sam_ruido, (i + s + 0.5) / RUIDO, 0.0);
}

fn distancia_da_cena(frag: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(scene_depth));
    let d = textureLoad(scene_depth, clamp(vec2<i32>(frag), vec2<i32>(0), dims - vec2<i32>(1)), 0);
    let ndc = vec2<f32>(frag.x * frame.viewport.z * 2.0 - 1.0, 1.0 - frag.y * frame.viewport.w * 2.0);
    let p = frame.inv_proj * vec4<f32>(ndc, d, 1.0);
    // o céu está no infinito
    return select(length(p.xyz / p.w), 1.0e7, d <= 0.0);
}

// Cor do gás: `quente` = quanto passou do corte, `idade` = quanto já queimou.
fn cor_da_chama(v: Volume, passou: f32, idade: f32) -> vec4<f32> {
    let quente = clamp(passou * 1.5 - 0.12 - 0.35 * idade, 0.0, 1.0);
    let pe = v.borda.w;
    let no_pe = 1.0 - smoothstep(pe * 0.4, pe * 1.6 + 0.03, idade);
    let azul = max(no_pe, step(0.995, pe));
    var cor = mix(v.borda.rgb, v.miolo.rgb, quente);
    // a ponta esfria; o miolo brilha mais que a borda
    cor = cor * (0.5 + 1.2 * quente) * (1.0 - 0.3 * idade);
    // no gás que queima inteiro a borda, onde ele encontra o ar, é o que mais brilha
    let cor_azul = mix(v.base.rgb, v.miolo.rgb, 0.35 * quente) * (1.15 - 0.75 * quente);
    cor = mix(cor, cor_azul * select(0.35, 1.0, pe > 0.5), azul);
    // e fica rala: escura e cheia, pareceria fumaça vermelha
    return vec4<f32>(cor, mix(1.0, 0.4, azul) * (1.0 - 0.45 * idade * idade));
}

fn no_ar(v: Volume, p: vec3<f32>) -> vec3<f32> {
    let g = clamp((p - v.ar.xyz) / v.ar.w, vec3<f32>(0.5), GRADE - 0.5) + vec3<f32>(0.0, 0.0, v.resto.x * GRADE.z);
    return g / vec3<f32>(textureDimensions(gas));
}

// Fogo com ar próprio: a forma vem da grade; o ruído só dá os fios que ela não alcança, e corre com o ar dali.
// `bate` = onde o raio para, `sai` = onde ele sairia do volume se nada estivesse na frente.
fn fogo_com_ar(v: Volume, olho: vec3<f32>, rd: vec3<f32>, a0: f32, bate: f32, sai: f32, frag: vec2<f32>) -> vec4<f32> {
    var a1 = bate;
    // logo acima do vão que o fogo abriu, a chama de trás aparece por cima da parede e some aos poucos, com ruído:
    // sem isso ela acabaria numa linha reta. Só onde há gás na frente também
    var furo = 0.0;
    if (v.troca.w > 0.5 && bate < sai) {
        let p = olho + rd * bate;
        let alto = p.y - v.troca.z;
        if (alto > -0.35 && alto < 0.9) {
            let n = ruido(vec3<f32>(p.x, p.y - frame.camera_pos.w * 0.8, p.z) * 1.7).x - 0.5;
            let na_frente = textureSampleLevel(gas, sam_campo, no_ar(v, p - rd * v.ar.w * 0.7), 0.0).r;
            furo = (1.0 - smoothstep(0.1, 0.65, alto + n * 0.6)) * smoothstep(0.02, 0.12, na_frente) * smoothstep(-0.35, -0.15, alto);
            a1 = min(bate + 0.9 * step(0.01, furo), sai);
        }
    }
    let h = v.ar.w;
    let leve = v.troca.y > 0.5;
    let olhadas = select(14.0, 6.0, leve);
    let salto = (a1 - a0) / olhadas;
    var de = 1.0e9;
    var ate = -1.0;
    for (var i = 0.0; i < olhadas; i = i + 1.0) {
        let x = a0 + (i + 0.5) * salto;
        if (textureSampleLevel(gas, sam_campo, no_ar(v, olho + rd * x), 0.0).r > 0.02) {
            de = min(de, x);
            ate = x;
        }
    }
    if (ate < 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let t0 = max(a0, de - salto);
    let t1 = min(a1, ate + salto);
    let n = clamp(ceil((t1 - t0) / (h * 0.6)), 2.0, v.atlas.w * 1.4);
    let dt = (t1 - t0) / n;
    let tempo = frame.camera_pos.w;
    let grao = fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))) + floor(tempo * 60.0) * 0.618034);
    var t = t0 + dt * grao;
    // duas camadas de fios que se revezam: cada uma corre com o ar e volta antes de se esticar demais
    let ritmo = 2.2;
    let f1 = fract(tempo * ritmo);
    let f2 = fract(tempo * ritmo + 0.5);
    let troca = abs(2.0 * f1 - 1.0);
    let s1 = hash1u(u32(floor(tempo * ritmo)) + 7u) * 61.0;
    let s2 = hash1u(u32(floor(tempo * ritmo + 0.5)) + 91u) * 61.0;
    let fino = max(0.055 * v.minimo.w, h);

    var luz = vec3<f32>(0.0);
    var passa = 1.0;
    for (var i = 0; i < i32(n); i = i + 1) {
        let p = olho + rd * t;
        let onde = t;
        t = t + dt;
        let c = no_ar(v, p);
        let q = textureSampleLevel(gas, sam_campo, c, 0.0);
        // a grade acaba ali, a chama não pode acabar num corte reto
        let g = (p - v.ar.xyz) / h;
        let beira = min(min(g.x, GRADE.x - g.x), min(min(g.z, GRADE.z - g.z), GRADE.y - g.y));
        let comb = q.r * smoothstep(0.5, 5.0, beira);
        // o menor corte
        if (comb <= 0.05) {
            continue;
        }
        let e = vec3<f32>(1.0, 0.45, 1.0) / fino;
        var r: f32;
        if (leve) {
            // um ruído só, que sobe na velocidade média em vez de correr com o ar dali
            r = ruido(vec3<f32>(p.x, p.y - tempo * v.jeito.w * 0.7, p.z) * e + vec3<f32>(0.37, 0.0, -0.29) * tempo).x;
        } else {
            let u = textureSampleLevel(vento, sam_campo, c, 0.0).xyz;
            let r1 = ruido((p - u * (f1 - 0.5) / ritmo) * e + s1);
            let r2 = ruido((p - u * (f2 - 0.5) / ritmo) * e + s2);
            // a mistura das duas achata o contraste: devolve
            r = (mix(r1.x, r2.x, troca) - 0.5) * (1.0 + 0.4 * (1.0 - abs(2.0 * troca - 1.0))) + 0.5;
        }
        let idade = clamp(q.b, 0.0, 1.0);
        let fio = clamp((r - 0.2) / 0.6, 0.0, 1.0);
        let corta = 0.05 + fio * (0.26 + 0.3 * idade);
        let d = smoothstep(0.0, 0.13, comb - corta) * select(1.0, furo, onde > bate);
        if (d <= 0.0) {
            continue;
        }
        var cor = cor_da_chama(v, comb - corta, idade);
        cor = vec4<f32>(cor.rgb * (1.25 - 0.6 * fio), cor.a);
        let some = 1.0 - exp(-d * cor.a * v.resto.w * dt);
        luz = luz + passa * some * cor.rgb;
        passa = passa * (1.0 - some);
        if (passa < 0.02) {
            break;
        }
    }
    return vec4<f32>(luz, passa);
}

fn saida_da_chama(v: Volume, luz: vec3<f32>, passa: f32, onde: vec3<f32>) -> vec4<f32> {
    let cheio = 1.0 - passa;
    let peso = v.maximo.w;
    if (frame.flags.y > 0.5) {
        return vec4<f32>(vec3<f32>(cheio * 0.5) * peso, cheio * 0.5 * peso);
    }
    // a névoa tira parte da luz, sem pôr a cor dela
    let cor = luz * v.miolo.w * (1.0 - fog_amount(onde));
    return vec4<f32>(cor, cheio * v.resto.y) * peso;
}

// Fogo distante: a forma vem do campo montado na CPU, e as línguas, do ruído que sobe por ele.
fn chama_parada(v: Volume, olho: vec3<f32>, rd: vec3<f32>, a0: f32, a1: f32, frag: vec2<f32>) -> vec4<f32> {
    let h = v.origem.w;
    // quase toda a caixa é vazia: procura o trecho com gás e gasta os passos nele
    let olhadas = 8.0;
    let salto = (a1 - a0) / olhadas;
    var de = 1.0e9;
    var ate = -1.0;
    for (var i = 0.0; i < olhadas; i = i + 1.0) {
        let x = a0 + (i + 0.5) * salto;
        if (campo(v, olho + rd * x).x > 0.004) {
            de = min(de, x);
            ate = x;
        }
    }
    if (ate < 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    // as línguas passam um pouco da beira do campo
    let folga = salto + v.jeito.z * 0.5;
    let t0 = max(a0, de - folga);
    let t1 = min(a1, ate + folga);
    let n = clamp(ceil((t1 - t0) / (h * 0.35)), 2.0, v.atlas.w);
    let dt = (t1 - t0) / n;
    let tempo = frame.camera_pos.w;
    // começo variado de pixel em pixel e de quadro em quadro: sem ele os passos apareceriam em fatias
    let grao = fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))) + floor(tempo * 60.0) * 0.618034);
    var t = t0 + dt * grao;

    let lingua = v.jeito.z;
    let vel = v.jeito.w;
    let semente = v.base.w;
    let altura = v.minimo.w;
    // o ruído anda também de lado, em rumos que não se repetem juntos
    let deriva1 = vec3<f32>(0.137, 0.0, 0.211) * tempo + vec3<f32>(semente * 17.0, semente * 7.0, semente * 29.0);
    let deriva2 = vec3<f32>(-0.293, 0.0, 0.181) * tempo + vec3<f32>(semente * 41.0, 11.3, semente * 5.0);
    let deriva3 = vec3<f32>(0.373, 0.0, -0.467) * tempo + vec3<f32>(3.7, semente * 13.0, 21.1);

    var luz = vec3<f32>(0.0);
    var passa = 1.0;
    for (var i = 0; i < i32(n); i = i + 1) {
        let p = olho + rd * t;
        t = t + dt;
        let c0 = campo(v, p);
        if (c0.x * c0.y < 0.012) {
            continue;
        }
        let idade0 = 1.0 - c0.y;
        // o ruído deita com a chama
        let sobe = p.y - v.origem.y;
        let q = vec3<f32>(p.x - v.jeito.x * sobe, p.y, p.z - v.jeito.y * sobe) / lingua;
        let n1 = ruido(vec3<f32>(q.x, q.y * 0.42 - tempo * vel / lingua * 0.42, q.z) + deriva1);
        // sopros largos que dobram a chama inteira, mais no alto
        let dobra = (n1.xyz - 0.5) * vec3<f32>(1.0, 0.5, 1.0) * lingua * (0.12 + 1.5 * idade0);
        let c = campo(v, p + dobra);
        if (c.x < 0.004) {
            continue;
        }
        let idade = 1.0 - c.y;
        let corpo = c.x * (1.0 - idade * idade * 0.55) * smoothstep(0.0, 0.16, c.y);
        let corte = 0.36 + 1.05 * idade;
        // o que o primeiro ruído já corta não precisa dos outros
        if (corpo <= clamp((n1.w * 0.45 - 0.22) / 0.56, 0.0, 1.0) * corte) {
            continue;
        }
        let n2 = ruido(vec3<f32>(q.x * 2.1, q.y * 0.95 - tempo * vel / lingua * 1.15, q.z * 2.1) + dobra * 2.0 / lingua + deriva2);
        var fio = n1.w * 0.55 + n2.w * 0.45;
        if (v.resto.z > 0.5) {
            let n3 = ruido(vec3<f32>(q.x * 4.7, q.y * 2.3 - tempo * vel / lingua * 2.9, q.z * 4.7) + (n2.xyz - 0.5) * 1.6 + deriva3);
            fio = fio * 0.82 + n3.w * 0.18;
        }
        fio = clamp((fio - 0.22) / 0.56, 0.0, 1.0);
        let corta = fio * corte;
        // o corte amacia com o passo: borda mais fina que ele viraria pontilhado
        let d = smoothstep(0.0, 0.26 + 0.5 * clamp(dt / lingua - 0.25, 0.0, 0.6), corpo - corta);
        if (d <= 0.0) {
            continue;
        }
        let cor = cor_da_chama(v, corpo - corta, idade);
        let some = 1.0 - exp(-d * cor.a * v.resto.w * dt);
        luz = luz + passa * some * cor.rgb;
        passa = passa * (1.0 - some);
        if (passa < 0.02) {
            break;
        }
    }
    return vec4<f32>(luz, passa);
}

@fragment
fn fs_chama(in: CSaida) -> @location(0) vec4<f32> {
    let v = volumes[in.k];
    let olho = frame.camera_pos.xyz;
    let rd = normalize(in.world - olho);
    let inv = 1.0 / select(rd, vec3<f32>(1e-6), abs(rd) < vec3<f32>(1e-6));
    let a = (v.minimo.xyz - olho) * inv;
    let b = (v.maximo.xyz - olho) * inv;
    let menor = min(a, b);
    let maior = max(a, b);
    let t0 = max(max(max(menor.x, menor.y), menor.z), 0.03);
    let t1 = min(min(min(maior.x, maior.y), maior.z), distancia_da_cena(in.clip.xy));
    if (t1 <= t0) {
        discard;
    }
    var r = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if (v.troca.x < 1.0) {
        r = chama_parada(v, olho, rd, t0, t1, in.clip.xy);
    }
    if (v.troca.x > 0.0) {
        r = mix(r, fogo_com_ar(v, olho, rd, t0, t1, min(min(maior.x, maior.y), maior.z), in.clip.xy), v.troca.x);
    }
    if (r.a > 0.997) {
        discard;
    }
    return saida_da_chama(v, r.rgb, r.a, in.world);
}

// ---------------------------------------------------------------- fagulhas

const FAGULHAS: u32 = 48u;

struct FSaida {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) cor: vec3<f32>,
};

@vertex
fn vs_fagulha(@builtin(vertex_index) vi: u32, @builtin(instance_index) inst: u32) -> FSaida {
    var out: FSaida;
    out.clip = vec4<f32>(0.0, 0.0, 2.0, 1.0);
    let v = volumes[inst / FAGULHAS];
    let k = inst % FAGULHAS;
    let vida = 0.7 + 1.5 * hash1u(k * 7u + 3u);
    let fase = frame.camera_pos.w / vida + hash1u(k * 13u + 5u);
    let volta = u32(floor(fase));
    let u = fract(fase);
    let s = pcg(k * 1973u + volta * 9277u + u32(v.base.w * 4096.0));
    // nem toda volta solta uma
    if (hash1u(s) > 0.4) {
        return out;
    }
    let canto = vec3<f32>(hash1u(s + 1u), 0.0, hash1u(s + 2u));
    let altura = v.minimo.w;
    var p = mix(v.minimo.xyz, v.maximo.xyz, canto);
    p.y = v.minimo.y + (0.1 + 0.35 * hash1u(s + 3u)) * altura;
    // só nasce dentro do fogo
    if (campo(v, p).x < 0.25) {
        return out;
    }
    let idade = u * vida;
    let sobe = v.jeito.w * (0.55 + 0.6 * hash1u(s + 4u));
    let giro = hash1u(s + 5u) * 6.28;
    let raio = 0.05 + 0.12 * altura * u;
    let onda = idade * (3.0 + 4.0 * hash1u(s + 6u)) + giro;
    let anda = vec3<f32>(cos(onda) * raio + v.jeito.x * sobe * idade * 1.3, sobe * idade * (1.0 - 0.25 * u), sin(onda * 0.8) * raio + v.jeito.y * sobe * idade * 1.3);
    p = p + anda;
    let vel = normalize(vec3<f32>(-sin(onda) * 0.5 + v.jeito.x, 1.0, cos(onda) * 0.5 + v.jeito.y));
    let d = distance(p, frame.camera_pos.xyz);
    var cs = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let corner = cs[vi];
    // menor que um pixel vira um pixel mais fraco
    let pixel = d * 2.0 / (abs(frame.proj[1][1]) * frame.viewport.y);
    let real = 0.0022 + 0.0022 * hash1u(s + 7u);
    let r = max(real, pixel * 0.75);
    let olhar = normalize(p - frame.camera_pos.xyz);
    let lado = normalize(cross(olhar, vel));
    let w = p + lado * corner.x * r + vel * corner.y * (r + sobe * 0.006);
    out.clip = frame.view_proj * vec4<f32>(w, 1.0);
    out.uv = corner;
    let apaga = smoothstep(0.0, 0.06, u) * (1.0 - u) * (1.0 - u);
    out.cor = mix(v.borda.rgb, v.miolo.rgb, 0.5 * (1.0 - u)) * v.miolo.w * 2.2 * apaga * min(real * real / (r * r) * 1.6, 1.0) * v.maximo.w;
    return out;
}

@fragment
fn fs_fagulha(in: FSaida) -> @location(0) vec4<f32> {
    let q = dot(in.uv, in.uv);
    if (q >= 1.0) {
        discard;
    }
    return vec4<f32>(in.cor * (1.0 - q), 0.0);
}
