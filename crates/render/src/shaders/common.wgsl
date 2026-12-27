// Bloco comum a todos os shaders de cena: uniforms do quadro, ruído, céu, névoa, sombras e
// iluminação. É concatenado no início de cada shader de cena.

const PI: f32 = 3.14159265;

struct Frame {
    view: mat4x4<f32>,
    proj: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    inv_proj: mat4x4<f32>,
    inv_view: mat4x4<f32>,
    cascatas: array<mat4x4<f32>, 4>,
    // distância onde cada cascata termina (m)
    cascata_fim: vec4<f32>,
    // desvio na normal de cada cascata (m)
    cascata_normal: vec4<f32>,
    // desvio de profundidade de cada cascata
    cascata_bias: vec4<f32>,
    // x cascatas em uso, y luzes visíveis, z e w começo e fim da grade de luzes (m)
    grade: vec4<f32>,
    // rgb luz ambiente uniforme da cena; w chuva por perto, que fecha o céu
    ambiente: vec4<f32>,
    // posições do solver: x ligado, y fração entre os passos; zw quanto o vento já levou as nuvens (m)
    posicoes: vec4<f32>,
    // xyz posição da câmera; w tempo de animação (s)
    camera_pos: vec4<f32>,
    // xyz direção ao sol; w visibilidade do disco
    sun_dir: vec4<f32>,
    // rgb radiância do sol; w até onde se desenha (m)
    sun_radiance: vec4<f32>,
    // xyz direção à lua; w fração iluminada
    moon_dir: vec4<f32>,
    // rgb radiância; w visibilidade (acima do horizonte)
    moon_radiance: vec4<f32>,
    // luz principal: xyz direção; w sombras ligadas
    light_dir: vec4<f32>,
    // rgb radiância; w quanto dela o céu fechado espalha, em vezes
    light_radiance: vec4<f32>,
    // rgb zênite; w cobertura de nuvens
    sky_zenith: vec4<f32>,
    // rgb horizonte; w chuva
    sky_horizon: vec4<f32>,
    // rgb luz do chão; w visibilidade das estrelas
    ground: vec4<f32>,
    // x densidade, y queda com a altura, z altura base, w névoa do ambiente
    fog: vec4<f32>,
    // x modo 2D, y depuração (mapa de calor), z peso ortográfico, w passe de sombra
    flags: vec4<f32>,
    // largura, altura, 1/largura, 1/altura
    viewport: vec4<f32>,
    // x 1/resolução da sombra do sol, y raio PCF, z 1/resolução da sombra das luzes
    shadow: vec4<f32>,
    // x oitavas do gás, y oitavas das nuvens, z amostras MSAA, w gás suave
    quality: vec4<f32>,
    // xyz vento (m/s); w escala dos sprites de gás
    wind: vec4<f32>,
    // quanto o vento já levou: xy ondas (rumo × s, volta em 5120), zw gotas (m, volta na caixa delas). Nunca
    // vento × tempo: quando o vento muda, isso salta
    deriva: vec4<f32>,
    // x tempo de animação que dá a volta em 7680 s; yzw cor do horizonte que se vê
    ciclo: vec4<f32>,
};

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;

struct Luz {
    pos_alcance: vec4<f32>,
    // rgb cor × intensidade; w = 1 no holofote
    cor_forma: vec4<f32>,
    // direção do cone; w cosseno da borda
    dir_cos: vec4<f32>,
    // x cosseno do miolo, y primeira face de sombra (-1 = sem), z texel por metro
    sombra: vec4<f32>,
};

struct Luzes {
    luzes: array<Luz, 64>,
    faces: array<mat4x4<f32>, 24>,
    // vista de cima em volta da câmera (última camada do mapa do sol): onde a chuva não chega
    teto: mat4x4<f32>,
    // xy canto da janela do chão molhado, z lado da célula, w 1 = em uso
    janela: vec4<f32>,
    molhado: array<vec4<f32>, 256>,
};

@group(0) @binding(3) var<uniform> luzes: Luzes;
// bits das luzes que alcançam cada célula da grade 16 × 9 × 24
@group(0) @binding(4) var<storage, read> celulas: array<vec2<u32>>;
@group(0) @binding(5) var local_shadow_map: texture_depth_2d_array;

// Pose de peça, osso ou instância: linhas da matriz afim e aparência.
struct Pose {
    l0: vec4<f32>,
    l1: vec4<f32>,
    l2: vec4<f32>,
    cor: vec4<f32>,
    // x multiplica a rugosidade, y soma à emissão, z molhado, w destaque
    params: vec4<f32>,
    // x queimado, y congelado
    estado: vec4<f32>,
};

@group(0) @binding(6) var<storage, read> poses: array<Pose>;
// posições do solver nos dois últimos passos (xyz, raio; raio 0 = livre), por índice do Sim
@group(0) @binding(7) var<storage, read> pos_antes: array<vec4<f32>>;
@group(0) @binding(8) var<storage, read> pos_agora: array<vec4<f32>>;

// Células grudadas nos modelos (`CelulaSuperficie`): 16 bytes cada; a de índice 0 é a limpa
@group(0) @binding(9) var<storage, read> superficies: array<vec4<u32>>;

// O que o chão lembra em volta da câmera (`world::ext::memoria`): alcance e distância com todas as folhas do gramado
// (f32; 0 = sem folhas desenhadas), duas sobras e as células, 32 × 32 blocos de 32 × 32, cada bloco sempre no mesmo lugar.
@group(0) @binding(10) var<storage, read> memoria: array<u32>;

// camadas de `memoria_em`
const MEMORIA_DEITADO: u32 = 0u;
const MEMORIA_PISOTEIO: u32 = 1u;

fn celula_da_memoria(c: vec2<i32>) -> vec4<f32> {
    let k = c & vec2<i32>(1023);
    let b = k >> vec2<u32>(5u);
    let i = k & vec2<i32>(31);
    let v = memoria[4 + (b.y * 32 + b.x) * 1024 + i.y * 32 + i.x];
    return vec4<f32>(unpack4x8snorm(v).xy, unpack4x8unorm(v).zw);
}

// As camadas todas de uma vez, no ponto (x, z) do chão: deitado em xy, pisoteio em z. Quem lê duas ou mais usa esta.
fn memoria_do_chao(p: vec2<f32>) -> vec4<f32> {
    let longe = abs(floor(p / 4.0) - floor(frame.camera_pos.xz / 4.0));
    if (max(longe.x, longe.y) > 15.0) {
        return vec4<f32>(0.0);
    }
    let q = p * 8.0 - 0.5;
    let i = floor(q);
    let f = q - i;
    let c = vec2<i32>(i);
    return mix(
        mix(celula_da_memoria(c), celula_da_memoria(c + vec2<i32>(1, 0)), f.x),
        mix(celula_da_memoria(c + vec2<i32>(0, 1)), celula_da_memoria(c + vec2<i32>(1, 1)), f.x),
        f.y
    );
}

// Uma camada no ponto (x, z) do chão: o rumo, com comprimento de 0 a 1, ou a quantidade em x (y = 0). Vale com ou sem
// gramado desenhado, até uns 60 m da câmera; além disso, zero.
fn memoria_em(p: vec2<f32>, camada: u32) -> vec2<f32> {
    let m = memoria_do_chao(p);
    if (camada == MEMORIA_DEITADO) {
        return m.xy;
    }
    if (camada == MEMORIA_PISOTEIO) {
        return vec2<f32>(m.z, 0.0);
    }
    return vec2<f32>(0.0);
}

// Luz do sol que atravessa as folhas para quem olha contra ele.
fn luz_na_folha(cor: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let contra = pow(max(dot(-v, frame.light_dir.xyz), 0.0), 3.0);
    return vec3<f32>(1.15, 1.25, 0.42) * cor * frame.light_radiance.rgb * (0.12 + 1.5 * contra);
}

// Posição e raio de uma instância de partícula: prontos, ou lidos do solver (bit 6 do estado, com o
// índice nos bits de x; o bit 31 dele = sem interpolar).
fn posicao_da_instancia(pr: vec4<f32>, estado: u32) -> vec4<f32> {
    if (((estado >> 6u) & 1u) == 0u || frame.posicoes.x < 0.5) {
        return pr;
    }
    let bits = bitcast<u32>(pr.x);
    let i = bits & 0x7fffffffu;
    if (i >= arrayLength(&pos_agora)) {
        return vec4<f32>(0.0);
    }
    let b = pos_agora[i];
    if ((bits >> 31u) == 1u || i >= arrayLength(&pos_antes)) {
        return b;
    }
    let a = pos_antes[i];
    return vec4<f32>(mix(a.xyz, b.xyz, frame.posicoes.y), b.w);
}

struct Afim {
    l0: vec4<f32>,
    l1: vec4<f32>,
    l2: vec4<f32>,
};

// Matriz do vértice: média das poses pelos pesos.
fn matriz_do_vertice(base: u32, juntas: vec4<u32>, pesos: vec4<f32>) -> Afim {
    let soma = max(pesos.x + pesos.y + pesos.z + pesos.w, 1e-4);
    var a: Afim;
    let p0 = base + juntas.x;
    let w0 = pesos.x / soma;
    a.l0 = poses[p0].l0 * w0;
    a.l1 = poses[p0].l1 * w0;
    a.l2 = poses[p0].l2 * w0;
    if (w0 < 0.999) {
        for (var k = 1u; k < 4u; k = k + 1u) {
            let w = pesos[k] / soma;
            if (w > 0.0) {
                let p = base + juntas[k];
                a.l0 = a.l0 + poses[p].l0 * w;
                a.l1 = a.l1 + poses[p].l1 * w;
                a.l2 = a.l2 + poses[p].l2 * w;
            }
        }
    }
    return a;
}

fn afim_ponto(a: Afim, p: vec3<f32>) -> vec3<f32> {
    let v = vec4<f32>(p, 1.0);
    return vec3<f32>(dot(a.l0, v), dot(a.l1, v), dot(a.l2, v));
}

fn afim_direcao(a: Afim, d: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(a.l0.xyz, d), dot(a.l1.xyz, d), dot(a.l2.xyz, d));
}

// Normal pela matriz dos cofatores (certa com escala desigual e espelhamento).
fn afim_normal(a: Afim, n: vec3<f32>) -> vec3<f32> {
    let m = vec3<f32>(
        dot(cross(a.l1.xyz, a.l2.xyz), n),
        dot(cross(a.l2.xyz, a.l0.xyz), n),
        dot(cross(a.l0.xyz, a.l1.xyz), n)
    );
    let l = length(m);
    if (l < 1e-20) {
        return vec3<f32>(0.0, 1.0, 0.0);
    }
    return m / l;
}

// ---------------------------------------------------------------- ruído

fn pcg(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

fn hash3i(p: vec3<i32>) -> f32 {
    let h = pcg(bitcast<u32>(p.x) ^ pcg(bitcast<u32>(p.y) ^ pcg(bitcast<u32>(p.z))));
    return f32(h) * (1.0 / 4294967295.0);
}

fn hash2i(p: vec2<i32>) -> f32 {
    let h = pcg(bitcast<u32>(p.x) ^ pcg(bitcast<u32>(p.y) + 0x9e3779b9u));
    return f32(h) * (1.0 / 4294967295.0);
}

fn hash1u(v: u32) -> f32 {
    return f32(pcg(v)) * (1.0 / 4294967295.0);
}

fn hash_pos(p: vec3<f32>) -> f32 {
    return hash3i(vec3<i32>(floor(p * 997.0)));
}

fn noise2(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2i(i);
    let b = hash2i(i + vec2<i32>(1, 0));
    let c = hash2i(i + vec2<i32>(0, 1));
    let d = hash2i(i + vec2<i32>(1, 1));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Ruído que repete a cada 256 células: o que se soma à posição pode dar a volta sem corte.
fn noise2_volta(p: vec2<f32>) -> f32 {
    let i = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let m = vec2<i32>(255);
    let a = hash2i(i & m);
    let b = hash2i((i + vec2<i32>(1, 0)) & m);
    let c = hash2i((i + vec2<i32>(0, 1)) & m);
    let d = hash2i((i + vec2<i32>(1, 1)) & m);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn noise3(p: vec3<f32>) -> f32 {
    let i = vec3<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let n000 = hash3i(i);
    let n100 = hash3i(i + vec3<i32>(1, 0, 0));
    let n010 = hash3i(i + vec3<i32>(0, 1, 0));
    let n110 = hash3i(i + vec3<i32>(1, 1, 0));
    let n001 = hash3i(i + vec3<i32>(0, 0, 1));
    let n101 = hash3i(i + vec3<i32>(1, 0, 1));
    let n011 = hash3i(i + vec3<i32>(0, 1, 1));
    let n111 = hash3i(i + vec3<i32>(1, 1, 1));
    let x00 = mix(n000, n100, u.x);
    let x10 = mix(n010, n110, u.x);
    let x01 = mix(n001, n101, u.x);
    let x11 = mix(n011, n111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

fn fbm2(p: vec2<f32>, octaves: i32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    var q = p;
    for (var i = 0; i < octaves; i = i + 1) {
        sum = sum + noise2(q) * amp;
        norm = norm + amp;
        q = q * 2.03 + vec2<f32>(17.1, 9.7);
        amp = amp * 0.5;
    }
    return sum / max(norm, 1e-4);
}

fn fbm3(p: vec3<f32>, octaves: i32) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var norm = 0.0;
    var q = p;
    for (var i = 0; i < octaves; i = i + 1) {
        sum = sum + noise3(q) * amp;
        norm = norm + amp;
        q = q * 2.02 + vec3<f32>(5.3, 1.7, 9.2);
        amp = amp * 0.5;
    }
    return sum / max(norm, 1e-4);
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// ---------------------------------------------------------------- céu

fn safe_normalize(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let l = length(v);
    if (l < 1e-6) {
        return fallback;
    }
    return v / l;
}

// Gradiente do céu (sem disco, nuvens nem estrelas): também serve de luz ambiente e névoa.
fn sky_gradient(dir: vec3<f32>) -> vec3<f32> {
    let mu = dir.y;
    // a rampa começa com inclinação zero: sem isso o horizonte vira uma linha
    let alto = max(mu, 0.0);
    var c = mix(frame.ciclo.yzw, frame.sky_zenith.rgb, pow(alto * alto / (alto + 0.06), 0.55));
    if (mu < 0.0) {
        // abaixo do horizonte: névoa do horizonte puxada só um pouco para a cor do chão. Com
        // a cor do chão quase pura, uma câmera alta (mundo aberto, centenas de metros) via uma
        // faixa escura enorme no céu além do fim do terreno, na frente do sol
        let chao = mix(frame.ciclo.yzw, frame.ground.rgb, 0.3);
        c = mix(frame.ciclo.yzw, chao, clamp(-mu * 2.0, 0.0, 1.0));
    }
    let sd = frame.sun_dir.xyz;
    let cs = max(dot(dir, sd), 0.0);
    let sun_l = frame.sun_radiance.rgb;
    // brilho em volta do sol (espalhamento de Mie)
    c = c + sun_l * (0.03 * pow(cs, 5.0) + 0.10 * pow(cs, 48.0));
    // faixa quente no horizonte do lado do sol (entardecer)
    let horiz = pow(1.0 - min(abs(mu), 1.0), 5.0);
    let dir_h = safe_normalize(vec3<f32>(dir.x, 0.0, dir.z), vec3<f32>(0.0, 0.0, -1.0));
    let sun_h = safe_normalize(vec3<f32>(sd.x, 0.0, sd.z), vec3<f32>(0.0, 0.0, -1.0));
    let lado = pow(max(dot(dir_h, sun_h), 0.0), 2.0);
    let baixo = 1.0 - smoothstep(0.0, 0.45, sd.y);
    c = c + sun_l * horiz * lado * baixo * 0.12;
    return max(c, vec3<f32>(0.0));
}

fn cloud_layer(dir: vec3<f32>) -> vec4<f32> {
    let cover = frame.sky_zenith.w;
    if (cover < 0.01 || dir.y <= 0.0) {
        return vec4<f32>(0.0);
    }
    let altura = 1500.0;
    let p = dir.xz / max(dir.y, 0.035) * altura + frame.posicoes.zw * 4.0;
    let q = p / 1100.0;
    let oct = i32(frame.quality.y);
    let n = fbm2(q, oct);
    let limiar = 1.0 - cover;
    // céu fechado não tem furo: por ele se via o céu claro de trás, um risco solto
    let dens = max(smoothstep(limiar - 0.12, limiar + 0.22, n), 0.98 * smoothstep(0.7, 0.88, cover));
    if (dens <= 0.0) {
        return vec4<f32>(0.0);
    }
    // sombreamento: onde a densidade cai na direção do sol a nuvem fica mais clara
    let n2 = fbm2(q + frame.sun_dir.xz * 0.06, oct);
    let luz = clamp((n - n2) * 4.0 + 0.65, 0.25, 1.15);
    let rain = frame.ambiente.w;
    let ambiente = frame.sky_zenith.rgb * 0.7 + frame.sky_horizon.rgb * 0.5;
    let sol = frame.sun_radiance.rgb * 0.42 * luz + frame.moon_radiance.rgb * 0.6 * luz;
    var cc = ambiente + sol;
    cc = cc * (1.0 - 0.55 * cover * cover * dens) * (1.0 - 0.6 * rain);
    let fade = smoothstep(0.0, 0.1, dir.y);
    return vec4<f32>(cc, dens * fade);
}

// Céu completo: gradiente, estrelas, lua, disco do sol e nuvens.
fn sky_full(dir: vec3<f32>, with_sun_disc: bool) -> vec3<f32> {
    var c = sky_gradient(dir);
    let t = frame.camera_pos.w;
    // estrelas
    let estrelas = frame.ground.w;
    if (estrelas > 0.001 && dir.y > 0.0) {
        let k = 180.0;
        let cell = floor(dir * k);
        let ci = vec3<i32>(cell);
        let h = hash3i(ci);
        if (h > 0.992) {
            let j = vec3<f32>(hash3i(ci + vec3<i32>(7, 1, 3)), hash3i(ci + vec3<i32>(2, 9, 4)), hash3i(ci + vec3<i32>(5, 3, 8)));
            let centro = normalize((cell + 0.2 + 0.6 * j) / k);
            let d = length(dir - centro) * k;
            let cintila = 0.75 + 0.25 * sin(t * (1.3 + 3.0 * j.x) + j.y * 6.28);
            let brilho = (0.4 + 3.0 * j.z * j.z) * cintila;
            let cor = mix(vec3<f32>(1.0, 0.85, 0.7), vec3<f32>(0.75, 0.85, 1.0), j.y);
            c = c + cor * brilho * smoothstep(0.32, 0.0, d) * estrelas * smoothstep(0.0, 0.12, dir.y);
        }
    }
    // lua com fase (iluminada pelo sol)
    let md = frame.moon_dir.xyz;
    let mvis = frame.moon_radiance.w;
    let raio_lua = 0.0125;
    let mc = dot(dir, md);
    if (mvis > 0.0 && mc > cos(raio_lua * 1.3)) {
        let ref_up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(md.y) > 0.99);
        let right = normalize(cross(md, ref_up));
        let up = cross(right, md);
        let off = dir - md * mc;
        let uv = vec2<f32>(dot(off, right), dot(off, up)) / sin(raio_lua);
        let r2 = dot(uv, uv);
        let z = sqrt(max(1.0 - r2, 0.0));
        let n = normalize(right * uv.x + up * uv.y - md * z);
        let lit = smoothstep(-0.08, 0.12, dot(n, frame.sun_dir.xyz));
        let mares = 0.72 + 0.28 * noise2(uv * 3.5 + vec2<f32>(4.0, 7.0));
        let borda = 1.0 - smoothstep(0.92, 1.0, sqrt(r2));
        let disco = vec3<f32>(0.95, 0.95, 1.0) * (0.03 + 1.3 * lit * mares);
        c = mix(c, c * 0.25 + disco, borda * mvis);
        // halo
        c = c + vec3<f32>(0.6, 0.7, 0.9) * 0.02 * frame.moon_dir.w * mvis * pow(max(mc, 0.0), 2000.0);
    }
    // disco do sol
    if (with_sun_disc) {
        let cs = dot(dir, frame.sun_dir.xyz);
        let raio_sol = 0.0115;
        let disco = smoothstep(cos(raio_sol), cos(raio_sol * 0.8), cs);
        c = c + frame.sun_radiance.rgb * disco * 60.0 * frame.sun_dir.w;
    }
    // nuvens na frente de tudo
    let nuvem = cloud_layer(dir);
    c = mix(c, nuvem.rgb, nuvem.a);
    return c;
}

// ---------------------------------------------------------------- névoa

fn fog_amount(p: vec3<f32>) -> f32 {
    let cam = frame.camera_pos.xyz;
    let d = p - cam;
    let dist = length(d);
    let a = frame.fog.x;
    let b = frame.fog.y;
    let base = exp(-b * (cam.y - frame.fog.z));
    var integral = base * dist;
    let k = b * d.y;
    if (abs(k) > 1e-4) {
        integral = base * dist * (1.0 - exp(-max(k, -40.0))) / k;
    }
    return clamp(1.0 - exp(-a * integral), 0.0, 1.0);
}

fn fog_color(dir: vec3<f32>) -> vec3<f32> {
    let plano = normalize(vec3<f32>(dir.x, max(dir.y, 0.0) * 0.3 + 0.03, dir.z));
    return sky_gradient(plano);
}

fn apply_fog(color: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    if (frame.flags.x > 0.5 || frame.flags.y > 0.5) {
        return color;
    }
    let f = fog_amount(p);
    let dir = safe_normalize(p - frame.camera_pos.xyz, vec3<f32>(0.0, 0.0, -1.0));
    return mix(color, fog_color(dir), f);
}

// ---------------------------------------------------------------- sombras

fn sombra_da_cascata(k: i32, p: vec3<f32>, n: vec3<f32>) -> f32 {
    let lc = frame.cascatas[k] * vec4<f32>(p + n * frame.cascata_normal[k], 1.0);
    let ndc = lc.xyz / lc.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0 || ndc.z > 1.0 || ndc.z < 0.0) {
        return 1.0;
    }
    let depth = ndc.z - frame.cascata_bias[k];
    let r = i32(frame.shadow.y);
    let ts = frame.shadow.x;
    var soma = 0.0;
    var cont = 0.0;
    for (var y = -r; y <= r; y = y + 1) {
        for (var x = -r; x <= r; x = x + 1) {
            soma = soma + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(f32(x), f32(y)) * ts, k, depth);
            cont = cont + 1.0;
        }
    }
    return soma / max(cont, 1.0);
}

// Face quase de lado para o sol: o mapa de sombra não tem precisão para ela e alternaria de pixel em
// pixel; a luz direta some aos poucos antes disso.
fn sol_rasante(n: vec3<f32>) -> f32 {
    return smoothstep(0.02, 0.14, dot(n, frame.light_dir.xyz));
}

fn shadow_factor(p: vec3<f32>, n: vec3<f32>) -> f32 {
    if (frame.light_dir.w < 0.5) {
        return 1.0;
    }
    let d = -(frame.view * vec4<f32>(p, 1.0)).z;
    let total = i32(frame.grade.x);
    var k = 0;
    while (k < total - 1 && d > frame.cascata_fim[k]) {
        k = k + 1;
    }
    let fim = frame.cascata_fim[k];
    if (d > fim) {
        return 1.0;
    }
    let s = sombra_da_cascata(k, p, n);
    // perto do fim da cascata passa aos poucos para a seguinte (na última, para sem sombra)
    let t = smoothstep(fim * 0.9, fim, d);
    if (t <= 0.0) {
        return s;
    }
    var depois = 1.0;
    if (k < total - 1) {
        depois = sombra_da_cascata(k + 1, p, n);
    }
    return mix(s, depois, t);
}

// ---------------------------------------------------------------- materiais e iluminação

struct Mat {
    albedo: vec3<f32>,
    roughness: f32,
    f0: vec3<f32>,
};

// Mistura a cor base com os estados molhado, queimado e congelado.
fn material_state(albedo: vec3<f32>, roughness: f32, wet: f32, burnt: f32, frozen: f32) -> Mat {
    var m: Mat;
    var a = mix(albedo, vec3<f32>(0.035, 0.03, 0.028), clamp(burnt, 0.0, 1.0));
    var r = mix(roughness, 0.95, burnt);
    a = mix(a, vec3<f32>(0.66, 0.80, 0.94), clamp(frozen, 0.0, 1.0) * 0.72);
    r = mix(r, 0.16, frozen);
    a = a * (1.0 - 0.5 * clamp(wet, 0.0, 1.0));
    r = mix(r, 0.1, clamp(wet, 0.0, 1.0) * 0.9);
    m.albedo = a;
    m.roughness = clamp(r, 0.03, 1.0);
    m.f0 = vec3<f32>(0.04 + 0.03 * max(wet, frozen));
    return m;
}

// Como `material_state`, mas a cor já vem tingida pelo estado: só rugosidade e brilho mudam.
fn material_state_tinted(albedo: vec3<f32>, roughness: f32, wet: f32, burnt: f32, frozen: f32) -> Mat {
    var m: Mat;
    var r = mix(roughness, 0.95, clamp(burnt, 0.0, 1.0));
    r = mix(r, 0.16, clamp(frozen, 0.0, 1.0));
    r = mix(r, 0.1, clamp(wet, 0.0, 1.0) * 0.9);
    m.albedo = albedo;
    m.roughness = clamp(r, 0.03, 1.0);
    m.f0 = vec3<f32>(0.04 + 0.03 * max(wet, frozen));
    return m;
}

fn ggx_spec(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, roughness: f32, f0: vec3<f32>) -> vec3<f32> {
    let h = safe_normalize(v + l, n);
    let a = max(roughness * roughness, 0.002);
    let a2 = a * a;
    let ndh = max(dot(n, h), 0.0);
    let ndl = max(dot(n, l), 0.0);
    let ndv = max(dot(n, v), 1e-3);
    let dd = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * dd * dd);
    let k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
    let g = (ndl / (ndl * (1.0 - k) + k)) * (ndv / (ndv * (1.0 - k) + k));
    // arredondado, passa de 1, e a potência de um negativo não existe
    let vh = clamp(dot(v, h), 0.0, 1.0);
    let f = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    return min(d * g * f / (4.0 * ndv + 1e-4), vec3<f32>(60.0));
}

// x = quanto está molhado, y = quanto chove agora
fn celula_molhada(c: vec2<i32>) -> vec2<f32> {
    let q = clamp(c, vec2<i32>(0), vec2<i32>(31));
    let i = q.y * 32 + q.x;
    let v = luzes.molhado[i / 4][i % 4];
    return vec2<f32>(fract(v), floor(v) / 64.0);
}

// 1 = a céu aberto; 0 = com algo por cima. Fora do mapa é céu aberto.
fn a_ceu_aberto(p: vec3<f32>) -> f32 {
    let ndc = (luzes.teto * vec4<f32>(p, 1.0)).xyz;
    let borda = max(abs(ndc.x), abs(ndc.y));
    if (luzes.janela.w < 0.5 || borda > 0.98 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let camada = i32(textureNumLayers(shadow_map)) - 1;
    var soma = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            // passos de 20 cm: a chuva entra um pouco pela beira; 25 cm de folga para a própria peça
            let o = vec2<f32>(f32(x), f32(y)) * (0.2 / 72.0);
            soma = soma + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + o, camada, ndc.z - 0.25 / 120.0);
        }
    }
    return mix(soma / 9.0, 1.0, smoothstep(0.85, 0.98, borda));
}

fn chuva_no_lugar(p: vec3<f32>) -> vec2<f32> {
    let f = (p.xz - luzes.janela.xy) / luzes.janela.z - 0.5;
    let i = floor(f);
    let t = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), f - i);
    let c = vec2<i32>(i);
    let a = mix(celula_molhada(c), celula_molhada(c + vec2<i32>(1, 0)), t.x);
    let b = mix(celula_molhada(c + vec2<i32>(0, 1)), celula_molhada(c + vec2<i32>(1, 1)), t.x);
    return mix(a, b, t.y);
}

// Quanto a chuva molhou o que está em `p`, 0..1.
fn molhado_em(p: vec3<f32>) -> f32 {
    if (luzes.janela.w < 0.5) {
        return frame.sky_horizon.w;
    }
    let m = chuva_no_lugar(p).x;
    if (m < 0.004) {
        return 0.0;
    }
    return m * a_ceu_aberto(p);
}

// Quanto do brilho do sol passa pelas nuvens. A luz difusa atravessa o céu fechado; o reflexo do disco, não.
// Onde chove há nuvem por cima, mesmo que o resto do céu esteja aberto.
fn brilho_do_sol(p: vec3<f32>) -> f32 {
    let ceu = 1.0 - smoothstep(0.55, 0.92, frame.sky_zenith.w);
    if (luzes.janela.w < 0.5 || ceu <= 0.0) {
        return ceu;
    }
    return ceu * (1.0 - smoothstep(0.0, 0.3, chuva_no_lugar(p).y));
}

fn sky_ambient() -> vec3<f32> {
    // o céu inteiro ilumina, não só o azul do zênite: menos saturado que a cor que se vê
    let c = mix(frame.sky_horizon.rgb, frame.sky_zenith.rgb, 0.35) * 1.5;
    return mix(c, vec3<f32>(luminance(c)) * vec3<f32>(1.0, 1.0, 1.04), 0.6);
}

// Luz do sol que o céu fechado espalhou, num chão plano.
fn luz_espalhada() -> vec3<f32> {
    return frame.light_radiance.rgb * frame.light_radiance.w;
}

// A mesma, numa superfície de normal `n`.
fn luz_espalhada_em(n: vec3<f32>) -> vec3<f32> {
    return luz_espalhada() * (0.1 + 0.9 * pow(clamp(n.y * 0.5 + 0.5, 0.0, 1.0), 1.5));
}

// Quanto da luz espalhada chega a `p`: menos debaixo de casa e de laje, sem borda, pelo mapa do teto da chuva.
fn abrigo_da_espalhada(p: vec3<f32>) -> f32 {
    if (frame.light_radiance.w < 0.01 || luzes.janela.w < 0.5) {
        return 1.0;
    }
    let ndc = (luzes.teto * vec4<f32>(p, 1.0)).xyz;
    let borda = max(abs(ndc.x), abs(ndc.y));
    if (borda > 0.95 || ndc.z <= 0.0 || ndc.z >= 1.0) {
        return 1.0;
    }
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let camada = i32(textureNumLayers(shadow_map)) - 1;
    var soma = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            // passos de 45 cm; a folga cresce com eles, senão a água do telhado taparia a si mesma
            let o = vec2<f32>(f32(x), f32(y)) * 0.45;
            soma = soma + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + o / 72.0, camada, ndc.z - (0.25 + 0.6 * length(o)) / 120.0);
        }
    }
    return mix(soma / 25.0, 1.0, smoothstep(0.75, 0.95, borda));
}

// Luz do céu e do chão que chega a uma superfície fosca com esta normal.
fn luz_ambiente(n: vec3<f32>) -> vec3<f32> {
    // o chão ao sol devolve bastante luz para as faces na sombra
    return mix(frame.ground.rgb * 2.2, sky_ambient(), n.y * 0.5 + 0.5) + frame.ambiente.rgb + luz_espalhada_em(n);
}

// Parcela do reflexo do ambiente por ângulo e rugosidade (aproximação de Karis).
fn brdf_do_ambiente(f0: vec3<f32>, rough: f32, ndv: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = rough * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * ndv)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + ab.y;
}

fn sombra_da_luz(l: Luz, p: vec3<f32>, n: vec3<f32>) -> f32 {
    if (l.sombra.y < 0.0) {
        return 1.0;
    }
    let d = p - l.pos_alcance.xyz;
    var face = i32(l.sombra.y);
    if (l.cor_forma.w < 0.5) {
        let a = abs(d);
        if (a.x >= a.y && a.x >= a.z) {
            face = face + select(1, 0, d.x > 0.0);
        } else if (a.y >= a.z) {
            face = face + select(3, 2, d.y > 0.0);
        } else {
            face = face + select(5, 4, d.z > 0.0);
        }
    }
    let q = p + n * (l.sombra.z * length(d) * 1.5 + 0.005);
    let c = luzes.faces[face] * vec4<f32>(q, 1.0);
    if (c.w <= 0.0) {
        return 1.0;
    }
    let ndc = c.xyz / c.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    var soma = 0.0;
    for (var y = 0; y < 2; y = y + 1) {
        for (var x = 0; x < 2; x = x + 1) {
            let o = (vec2<f32>(f32(x), f32(y)) - 0.5) * frame.shadow.z;
            soma = soma + textureSampleCompareLevel(local_shadow_map, shadow_sampler, uv + o, face, ndc.z - 0.0002);
        }
    }
    return soma * 0.25;
}

fn celula_de(p: vec3<f32>) -> u32 {
    let v = frame.view * vec4<f32>(p, 1.0);
    let c = frame.proj * v;
    let ndc = c.xy / max(c.w, 1e-4);
    let xy = clamp((ndc * 0.5 + 0.5) * vec2<f32>(16.0, 9.0), vec2<f32>(0.0), vec2<f32>(15.0, 8.0));
    let perto = frame.grade.z;
    let z = log(max(-v.z, perto) / perto) / log(frame.grade.w / perto) * 24.0;
    return (u32(clamp(z, 0.0, 23.0)) * 9u + u32(xy.y)) * 16u + u32(xy.x);
}

// Luz que chega ao ponto por uma luz de cena, sem a sombra (0 fora do alcance ou do cone).
fn alcance_da_luz(l: Luz, dir: vec3<f32>, dist: f32) -> f32 {
    let q = dist / l.pos_alcance.w;
    let janela = clamp(1.0 - q * q * q * q, 0.0, 1.0);
    var a = janela * janela / max(dist * dist, 0.01);
    if (l.cor_forma.w > 0.5) {
        a = a * smoothstep(l.dir_cos.w, max(l.sombra.x, l.dir_cos.w + 1e-4), dot(-dir, l.dir_cos.xyz));
    }
    return a;
}

// Soma das luzes de ponto e holofotes da célula do ponto.
fn luzes_de_cena(m: Mat, n: vec3<f32>, v: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    if (frame.grade.y < 0.5) {
        return vec3<f32>(0.0);
    }
    let bits = celulas[celula_de(p)];
    var soma = vec3<f32>(0.0);
    for (var g = 0u; g < 2u; g = g + 1u) {
        var b = bits[g];
        while (b != 0u) {
            let i = firstTrailingBit(b);
            b = b & (b - 1u);
            let l = luzes.luzes[g * 32u + i];
            let d = l.pos_alcance.xyz - p;
            let dist = max(length(d), 1e-3);
            let dir = d / dist;
            let ndl = max(dot(n, dir), 0.0);
            let a = alcance_da_luz(l, dir, dist);
            if (ndl * a <= 1e-5) {
                continue;
            }
            let luz = l.cor_forma.rgb * a * sombra_da_luz(l, p, n);
            soma = soma + (m.albedo * ndl + ggx_spec(n, v, dir, m.roughness, m.f0)) * luz;
        }
    }
    return soma;
}

// Luz de cena sem direção preferida (gás, sprites, efeitos).
fn luzes_difusas(p: vec3<f32>) -> vec3<f32> {
    if (frame.grade.y < 0.5) {
        return vec3<f32>(0.0);
    }
    let bits = celulas[celula_de(p)];
    var soma = vec3<f32>(0.0);
    for (var g = 0u; g < 2u; g = g + 1u) {
        var b = bits[g];
        while (b != 0u) {
            let i = firstTrailingBit(b);
            b = b & (b - 1u);
            let l = luzes.luzes[g * 32u + i];
            let d = l.pos_alcance.xyz - p;
            let dist = max(length(d), 1e-3);
            soma = soma + l.cor_forma.rgb * alcance_da_luz(l, d / dist, dist) * 0.5;
        }
    }
    return soma;
}

// Iluminação completa: luz principal com sombra, luzes de cena, ambiente e reflexo do céu.
fn shade(m: Mat, n: vec3<f32>, v: vec3<f32>, p: vec3<f32>, shadow: f32, ao: f32) -> vec3<f32> {
    let l = frame.light_dir.xyz;
    let lr = frame.light_radiance.rgb;
    let ndl = max(dot(n, l), 0.0);
    let diff = m.albedo * ndl * lr * shadow;
    let spec = ggx_spec(n, v, l, m.roughness, m.f0) * lr * shadow * brilho_do_sol(p);
    let hemi = luz_ambiente(n) - luz_espalhada_em(n) * (1.0 - abrigo_da_espalhada(p));
    let amb = m.albedo * hemi * ao;
    let r = reflect(-v, n);
    // superfície áspera reflete uma média do céu em volta do reflexo
    let borrado = luz_ambiente(r) * 0.6;
    let ceu = mix(sky_gradient(r), borrado, smoothstep(0.1, 0.8, m.roughness));
    let refl = ceu * brdf_do_ambiente(m.f0, m.roughness, max(dot(n, v), 0.0)) * ao;
    return diff + spec + amb + refl + luzes_de_cena(m, n, v, p);
}

// Sombreamento simples dos modos de depuração (forma legível, cor fiel ao mapa de cores).
fn shade_debug(c: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    let l = normalize(vec3<f32>(0.35, 0.85, 0.4));
    return c * (0.5 + 0.5 * max(dot(n, l), 0.0));
}

// Direção da câmera para o ponto (funciona em perspectiva e ortográfica).
fn view_dir_to(p: vec3<f32>) -> vec3<f32> {
    let fwd = -normalize(frame.inv_view[2].xyz);
    let persp = safe_normalize(p - frame.camera_pos.xyz, fwd);
    return safe_normalize(mix(persp, fwd, frame.flags.z), fwd);
}

// Clip de um ponto afastado `ordem` fios na direção da câmera (negativo = para longe): resolve quem
// aparece entre faces no mesmo plano sem mudar o lugar na tela.
fn clip_na_ordem(p: vec3<f32>, ordem: f32) -> vec4<f32> {
    if (ordem == 0.0) {
        return frame.view_proj * vec4<f32>(p, 1.0);
    }
    if (ordem > 100.0) {
        // preso à câmera: campo de visão próprio e a faixa de profundidade da frente (0,9 a 1), que o
        // cenário só alcança a 5 cm do olho. Não entra na parede
        let c = frame.view_proj * vec4<f32>(p, 1.0);
        let k = ordem - 100.0;
        return vec4<f32>(c.xy * k, c.w * 0.9 + c.z * 0.1, c.w);
    }
    let fio = 0.0006 + distance(p, frame.camera_pos.xyz) * 0.00005;
    return frame.view_proj * vec4<f32>(p - view_dir_to(p) * (fio * ordem), 1.0);
}

fn highlight_color(code: u32) -> vec3<f32> {
    if (code == 1u) {
        return vec3<f32>(0.6, 0.8, 1.0);
    }
    if (code == 2u) {
        return vec3<f32>(1.0, 0.55, 0.1);
    }
    return vec3<f32>(0.0);
}
