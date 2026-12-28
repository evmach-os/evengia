// Árvores: tronco e galhos (casca por espécie, musgo no pé) e copa (cartões com ramos de folhas
// recortados). Os cartões saem aos poucos com a distância e os que ficam crescem, sem troca visível.
// Também os passes de sombra e do contorno de seleção.

@group(1) @binding(0) var tex_folhas: texture_2d_array<f32>;
@group(1) @binding(1) var tex_casca: texture_2d_array<f32>;
@group(1) @binding(2) var amostrador: sampler;

struct AIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    // tronco: multiplicador da cor e altura sobre o pé (m); copa: multiplicador e quanto balança
    @location(2) color: vec4<f32>,
    // rugosidade, emissão, ordem de saída do cartão (0 = o último a sair), camada da textura
    @location(3) params: vec4<f32>,
    // copa: coordenada na textura
    @location(4) state2: vec2<f32>,
    // tronco: volta e comprimento em repetições da casca, e quanto balança; copa: o pé do ramo
    @location(5) local: vec3<f32>,
    @location(6) juntas: vec4<u32>,
    @location(7) pesos: vec4<f32>,
    @location(8) base: u32,
};

struct AOut {
    // a copa passa duas vezes e a segunda exige a mesma profundidade
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    // rugosidade, emissão, molhado
    @location(3) params: vec3<f32>,
    // queimado, congelado
    @location(4) estado: vec2<f32>,
    @location(5) uv: vec3<f32>,
    @location(6) @interpolate(flat) camada: u32,
};

// Fração dos cartões que fica a esta distância. A mesma conta de `fracao_da_copa` em
// `extract/malhas/arvore.rs`.
fn fracao_da_copa(d: f32) -> f32 {
    return clamp(pow(10.0 / max(d, 0.1), 0.8), 0.04, 1.0);
}

// Quanto sobra do menor resto da copa: cai pela metade de 500 m a 1 km.
fn piso_ao_longe(d: f32) -> f32 {
    return max(500.0 / max(d, 500.0), 0.5);
}

// O mesmo numa árvore de mata, que rareia mais depressa além de 25 m, até `piso`. A mesma conta de
// `fracao_na_mata` em `extract/malhas/arvore.rs`.
fn fracao_na_mata(d: f32, piso: f32) -> f32 {
    let f = fracao_da_copa(min(d, 25.0)) * pow(25.0 / max(d, 25.0), 1.55);
    return max(f, piso * piso_ao_longe(d));
}

// Balanço da árvore inteira: `k` cresce com a altura; `vento` (m/s) já vem com o peso do balanço que o
// mundo dá à planta em repouso (0 = a física a move). As frequências são fixas e o vento só muda a
// amplitude: trocar o vento não salta a fase.
fn balanco(w: vec3<f32>, k: f32, vento: vec2<f32>) -> vec3<f32> {
    let t = frame.camera_pos.w;
    let fase = dot(w.xz, vec2<f32>(0.13, 0.17));
    let vai = 0.6 + 0.4 * sin(t * 1.3 + fase) + 0.15 * sin(t * 2.9 + fase * 2.1);
    let lado = 0.25 * sin(t * 1.7 + fase * 1.3);
    let d = vento * vai + vec2<f32>(-vento.y, vento.x) * lado;
    return vec3<f32>(d.x, 0.0, d.y) * (0.003 * k);
}

// Até onde os ramos se afastam de quem passa, m, e até que distância da câmera isso é feito.
const ABRE: f32 = 0.34;
const ABRE_ATE: f32 = 22.0;

// O arbusto de cenário abre passagem: o ramo foge dos pés que pisam ali perto agora e volta quando o chão começa a
// esquecer deles. `cor.a` = 2 marca a pose desses arbustos; a planta simulada cede de verdade. A folha se move
// menos rente ao chão, e nada acima da cabeça de quem passa.
fn abre_passagem(w: vec3<f32>, m: Afim, p: Pose) -> vec3<f32> {
    // numa mata, onde `cor.a` é outra coisa, o arbusto vem com -1
    let abre = select(p.cor.a > 1.5, p.cor.a < 0.0, p.params.w < 0.0);
    if (!abre || distance(w.xz, frame.camera_pos.xz) > ABRE_ATE) {
        return vec3<f32>(0.0);
    }
    let h = w.y - afim_ponto(m, vec3<f32>(0.0)).y;
    let quanto = smoothstep(0.0, 0.3, h) * (1.0 - 0.85 * smoothstep(1.5, 2.3, h));
    var empurra = vec2<f32>(0.0);
    let meio = memoria_em(w.xz, MEMORIA_DEITADO);
    empurra = meio * smoothstep(0.6, 0.95, length(meio));
    for (var k = 0u; k < 8u; k = k + 1u) {
        let a = f32(k) * 0.7853982;
        let fora = vec2<f32>(cos(a), sin(a));
        let longe = select(0.5, 0.25, (k & 1u) == 0u);
        let pisa = length(memoria_em(w.xz + fora * longe, MEMORIA_DEITADO));
        empurra = empurra - fora * (smoothstep(0.6, 0.95, pisa) * (0.75 - longe) * 1.5);
    }
    let l = length(empurra);
    let d = empurra * (min(l, 1.0) / max(l, 1e-4) * ABRE * quanto);
    // o ramo gira em volta do pé: quem vai para o lado baixa um pouco
    return vec3<f32>(d.x, -0.25 * length(d), d.y);
}

fn aparencia(inp: AIn, out: ptr<function, AOut>) {
    let p = poses[inp.base + inp.juntas.x];
    (*out).color = vec4<f32>(inp.color.rgb * p.cor.rgb, inp.color.a);
    (*out).params = vec3<f32>(inp.params.x * p.params.x, p.params.y, p.params.z);
    (*out).estado = p.estado.xy;
    (*out).camada = u32(inp.params.w + 0.5);
    if (e_flor((*out).camada)) {
        (*out).color = inp.color;
    }
}

fn ponto_do_tronco(inp: AIn, m: Afim) -> vec3<f32> {
    let w = afim_ponto(m, inp.position);
    let p = poses[inp.base + inp.juntas.x];
    return w + balanco(w, inp.local.z, p.estado.zw) + abre_passagem(w, m, p);
}

// Camada dos folíolos do coqueiro (`CAMADA_FOLIOLOS` em `gpu/arvores.rs`).
const FOLIOLOS: f32 = 6.0;
// Primeira camada dos arbustos (`CAMADA_ARBUSTOS` em `gpu/arvores.rs`): três por espécie, a última de flor.
const ARBUSTOS: u32 = 7u;

// Flor, fruto e fronde seca têm cor própria, e não a da folha da planta.
fn e_flor(camada: u32) -> bool {
    return camada >= ARBUSTOS && (camada - ARBUSTOS) % 3u == 2u;
}

// Folha do coqueiro: malha inteira, sem cartões que saem. Aqui `params.z` é o quanto a folha cede (0 no pé, 1 na
// ponta), `state2.y` vai de 1 no pé a 0 na ponta do folíolo, e `local` é o pé da folha.
fn ponto_da_folha_longa(inp: AIn, m: Afim, pe: vec3<f32>, vento: vec2<f32>) -> vec3<f32> {
    let w = afim_ponto(m, inp.position);
    let cede = inp.params.z;
    let v = clamp(length(frame.wind.xz) / 7.0, 0.08, 1.0);
    let t = frame.camera_pos.w;
    // cada folha tem o seu passo
    let fase = dot(inp.local, vec3<f32>(5.1, 7.3, 6.2)) + dot(pe.xz, vec2<f32>(0.7, 0.9));
    let sobe = 0.65 * sin(t * 1.5 + fase) + 0.35 * sin(t * 2.7 + fase * 1.9);
    let lado = sin(t * 1.1 + fase * 1.4);
    let r = w.xz - pe.xz;
    let d = r / max(length(r), 0.05);
    var x = vec3<f32>(-d.y * lado * 0.7, sobe, d.x * lado * 0.7) * (0.2 * cede * v);
    x = x + vec3<f32>(vento.x, 0.0, vento.y) * (0.022 * cede);
    // o folíolo tremula na ponta
    let ponta = clamp(1.0 - inp.state2.y, 0.0, 1.0);
    let anda = t * 5.3 + dot(w, vec3<f32>(5.9, 3.7, 6.7));
    x = x + vec3<f32>(sin(anda), cos(anda * 0.83), sin(anda * 1.13)) * (0.035 * ponta * ponta * v);
    return w + x + balanco(pe, inp.color.a, vento);
}

// Até que distância o arbusto está inteiro (0 = é árvore), a menor fração da folhagem que aparece e quanto ela pode
// crescer. A mesma tabela de `Rareia` em `extract/malhas/arvore.rs`.
fn rareia(camada: f32) -> vec3<f32> {
    if (camada < f32(ARBUSTOS) - 0.5) {
        return vec3<f32>(0.0, 0.0, 1.0e6);
    }
    switch ((u32(camada + 0.5) - ARBUSTOS) / 3u) {
        case 0u: { return vec3<f32>(4.0, 0.4, 1.25); }
        case 3u, 4u: { return vec3<f32>(4.0, 0.0, 1.0e6); }
        case 1u, 5u, 6u: { return vec3<f32>(4.5, 0.0, 1.0e6); }
        default: { return vec3<f32>(7.0, 0.0, 1.0e6); }
    }
}

// Além disto o arbusto não faz sombra, m (`sem_sombra` em `gpu/quadro.rs`).
const SOMBRA_DO_ARBUSTO_ATE: f32 = 48.0;
// Além disto o arbusto de uma mata não é desenhado, m (`Rareia::ATE_NA_MATA`).
const SUB_BOSQUE_ATE: f32 = 90.0;

// A mesma conta de `fracao_no_arbusto` em `extract/malhas/arvore.rs`.
fn fracao_no_arbusto(d: f32, inteiro: f32) -> f32 {
    let r = inteiro / max(d, 0.1);
    return clamp(r * r, 0.015, 1.0);
}

// `parte` = fração dos cartões que fica além da que a distância já tira (a sombra usa menos e maiores).
fn ponto_da_copa(inp: AIn, m: Afim, parte: f32) -> vec3<f32> {
    let p = poses[inp.base + inp.juntas.x];
    let pe = afim_ponto(m, inp.local);
    if (abs(inp.params.w - FOLIOLOS) < 0.5) {
        return ponto_da_folha_longa(inp, m, pe, p.estado.zw);
    }
    let d = distance(pe, frame.camera_pos.xyz);
    let jeito = rareia(inp.params.w);
    var f = fracao_da_copa(d);
    var cresce = jeito.z;
    var some = 1.0;
    if (p.params.w < 0.0) {
        // mata: `params.w` é o menor resto da copa e `cor.a` quanto o cartão pode crescer
        f = fracao_na_mata(d, -p.params.w);
        // metade dos cartões, cada um com o dobro da área
        cresce = p.cor.a / sqrt(piso_ao_longe(d));
        // no fim do alcance a árvore encolhe até sumir
        some = 1.0 - smoothstep(0.8, 0.97, d / max(frame.sun_radiance.w, 1.0));
    }
    if (jeito.x > 0.0) {
        f = fracao_no_arbusto(d, jeito.x);
        cresce = jeito.z;
        if (p.params.w < 0.0) {
            some = 1.0 - smoothstep(0.65, 0.95, d / SUB_BOSQUE_ATE);
        }
    }
    f = f * parte;
    if (jeito.x > 0.0 && parte < 0.9) {
        // a sombra do arbusto encolhe até sumir
        some = some * (1.0 - smoothstep(0.75, 0.98, d / SOMBRA_DO_ARBUSTO_ATE));
    }
    // sem orçamento a malha vem com menos cartões: os que ela tem crescem
    if (p.params.w > 0.0) {
        f = min(f, p.params.w);
    }
    f = max(f, jeito.y * min(2.0 * parte, 1.0));
    // sai quem passa de 1,3 f; até f o cartão está inteiro
    let fica = clamp((f * 1.3 - inp.params.z) / (f * 0.3), 0.0, 1.0);
    // queimando, o ramo encolhe
    let murcha = 1.0 - 0.45 * clamp(p.estado.x, 0.0, 1.0);
    var braco = (afim_ponto(m, inp.position) - pe) * (fica * min(pow(f, -0.45), cresce) * murcha * some);
    let v = clamp(length(frame.wind.xz) / 7.0, 0.08, 1.0);
    let t = frame.camera_pos.w;
    let fase = dot(inp.local, vec3<f32>(5.1, 7.3, 6.2));
    let treme = vec3<f32>(sin(t * 2.7 + fase), sin(t * 3.9 + fase * 1.7), cos(t * 3.1 + fase * 0.6));
    braco = braco + treme * (length(braco) * 0.07 * v);
    return pe + braco + balanco(pe, inp.color.a, p.estado.zw) + abre_passagem(pe, m, p);
}

@vertex
fn vs_tronco(inp: AIn) -> AOut {
    var out: AOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    out.world = ponto_do_tronco(inp, m);
    out.clip = frame.view_proj * vec4<f32>(out.world, 1.0);
    out.normal = afim_normal(m, inp.normal);
    out.uv = inp.local;
    aparencia(inp, &out);
    // na mata a pose é uma só, com a cor da copa
    if (poses[inp.base + inp.juntas.x].params.w < 0.0) {
        out.color = inp.color;
    }
    return out;
}

@vertex
fn vs_copa(inp: AIn) -> AOut {
    var out: AOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    out.world = ponto_da_copa(inp, m, 1.0);
    out.clip = frame.view_proj * vec4<f32>(out.world, 1.0);
    out.normal = afim_normal(m, inp.normal);
    out.uv = vec3<f32>(inp.state2, fract(dot(inp.local, vec3<f32>(3.7, 5.9, 4.3))));
    aparencia(inp, &out);
    return out;
}

@fragment
fn fs_tronco(in: AOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    var ng = normalize(in.normal);
    let v = -view_dir_to(in.world);
    if (dot(ng, v) < -0.2) {
        ng = -ng;
    }
    // altura do relevo, normal no plano da casca, mancha escura
    var c = textureSample(tex_casca, amostrador, in.uv.xy, in.camada);
    // a mesma casca, maior e fora de passo, por cima: o olho não acha a repetição
    let larga = textureSample(tex_casca, amostrador, in.uv.xy * vec2<f32>(1.0, 0.31) + vec2<f32>(0.37, 0.61), in.camada);
    c = vec4<f32>(c.x * (0.6 + 0.55 * larga.x), mix(c.yz, larga.yz, 0.3), max(c.w, larga.w * 0.6));
    // eixos da textura no mundo
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let du1 = dpdx(in.uv.xy);
    let du2 = dpdy(in.uv.xy);
    let a = cross(dp2, ng);
    let b = cross(ng, dp1);
    let tu = a * du1.x + b * du2.x;
    let tv = a * du1.y + b * du2.y;
    let escala = inverseSqrt(max(max(dot(tu, tu), dot(tv, tv)), 1e-20));
    let q = c.yz * 2.0 - 1.0;
    let n = safe_normalize(ng + (tu * q.x + tv * q.y) * escala, ng);
    if (frame.flags.y > 0.5) {
        return vec4<f32>(shade_debug(vec3<f32>(luminance(in.color.rgb) * 0.6 + 0.12), n), 1.0);
    }
    let queima = clamp(in.estado.x, 0.0, 1.0);
    var base = in.color.rgb * (0.5 + 0.8 * c.x) * (1.0 - 0.86 * c.w);
    // terra respingada e musgo no pé
    let h = in.color.a;
    let mancha = noise3(in.world * 9.0) * 0.6 + noise3(in.world * 31.0) * 0.4;
    let terra = (1.0 - smoothstep(0.0, 0.16, h + (mancha - 0.5) * 0.14)) * (1.0 - queima);
    let musgo = (1.0 - smoothstep(0.05, 0.75, h + (mancha - 0.35) * 0.9)) * smoothstep(0.35, 0.7, mancha + c.x * 0.2) * (1.0 - queima);
    base = mix(base, vec3<f32>(0.052, 0.068, 0.022) * (0.6 + 0.8 * c.x), musgo * 0.75);
    base = mix(base, vec3<f32>(0.085, 0.052, 0.032), terra * 0.8);
    let molhado = max(in.params.z, frame.sky_horizon.w * 0.5);
    let m = material_state_tinted(base, 0.92, molhado, queima, in.estado.y);
    let sh = shadow_factor(in.world, ng) * sol_rasante(ng);
    var col = shade(m, n, v, in.world, sh, 0.55 + 0.45 * c.x);
    col = col + base * in.params.y;
    return vec4<f32>(apply_fog(col, in.world), 1.0);
}

// Limiar do recorte: a folha queimada é comida aos poucos, das falhas do desenho para fora.
fn limiar(in: AOut) -> f32 {
    let q = clamp(in.estado.x, 0.0, 1.0);
    if (q <= 0.0) {
        return 0.5;
    }
    return 0.5 + 0.49 * q * noise2(in.uv.xy * 14.0 + vec2<f32>(in.uv.z * 40.0));
}

// Sombra com uma leitura só: de longe, a folhagem já esconde o serrilhado.
fn sombra_simples(p: vec3<f32>) -> f32 {
    if (frame.light_dir.w < 0.5) {
        return 1.0;
    }
    let d = -(frame.view * vec4<f32>(p, 1.0)).z;
    let total = i32(frame.grade.x);
    var k = 0;
    while (k < total - 1 && d > frame.cascata_fim[k]) {
        k = k + 1;
    }
    let lc = frame.cascatas[k] * vec4<f32>(p, 1.0);
    let ndc = lc.xyz / lc.w;
    if (d > frame.cascata_fim[k] || any(abs(ndc.xy) > vec2<f32>(1.0)) || ndc.z > 1.0 || ndc.z < 0.0) {
        return 1.0;
    }
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let s = textureSampleCompareLevel(shadow_map, shadow_sampler, uv, k, ndc.z - frame.cascata_bias[k]);
    if (k == total - 1) {
        return mix(s, 1.0, smoothstep(frame.cascata_fim[k] * 0.9, frame.cascata_fim[k], d));
    }
    return s;
}

// Só a profundidade, com o recorte da folha: a luz fica para `fs_copa`, uma vez por pixel.
@fragment
fn fs_copa_fundo(in: AOut) -> @location(0) vec4<f32> {
    let a = textureSample(tex_folhas, amostrador, in.uv.xy, in.camada).a;
    // borda de um pixel (com MSAA vira cobertura)
    let alfa = clamp((a - limiar(in)) / max(fwidth(a), 1e-4) + 0.5, 0.0, 1.0);
    if (alfa <= 0.0 || (frame.quality.z < 1.5 && alfa < 0.5)) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, alfa);
}

@fragment
fn fs_copa(in: AOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex_folhas, amostrador, in.uv.xy, in.camada);
    let plana = safe_normalize(cross(dpdx(in.world), dpdy(in.world)), vec3<f32>(0.0, 1.0, 0.0));
    let v = -view_dir_to(in.world);
    let ncopa = normalize(in.normal);
    if (frame.flags.y > 0.5) {
        return vec4<f32>(shade_debug(vec3<f32>(luminance(in.color.rgb) * 0.6 + 0.12), ncopa), 1.0);
    }
    // a copa dá o volume; a face do cartão, a variação de folha para folha
    let face = plana * sign(dot(plana, v) + 1e-6);
    let n = safe_normalize(ncopa + face * 0.35, ncopa);
    let base = in.color.rgb * c.rgb * 2.7;
    let molhado = max(in.params.z, frame.sky_horizon.w * 0.5);
    let m = material_state_tinted(base, 0.62, molhado, in.estado.x, in.estado.y);
    let l = frame.light_dir.xyz;
    // a sombra é lida um pouco para dentro da luz: as folhas de fora não se apagam umas às outras
    let longe = distance(in.world, frame.camera_pos.xyz);
    var sh: f32;
    // na folha miúda a borda macia da sombra some mais perto
    if (longe > select(25.0, 10.0, in.camada >= ARBUSTOS)) {
        sh = sombra_simples(in.world + l * 0.4);
    } else {
        sh = shadow_factor(in.world + l * 0.4, l);
    }
    // a folha recebe luz dos dois lados, e a normal da copa pode fugir do olho: o reflexo sai da face,
    // senão o fundo da copa vira espelho do céu
    let nf = safe_normalize(face + ncopa * 0.4, face);
    let ndv = max(dot(nf, v), 0.4);
    let lr = frame.light_radiance.rgb;
    let direta = max(dot(n, l) * 0.65 + 0.35, 0.0);
    let ambiente = luz_ambiente(n) * 0.8 + luz_ambiente(-n) * 0.4;
    var col = m.albedo * (direta * sh * lr + ambiente);
    // quem olha a copa de baixo vê a luz que passou pelas folhas de cima, verde e sem direção; de lado e
    // de longe a copa guarda o lado de sombra
    let debaixo = smoothstep(0.05, 0.5, -v.y) * (1.0 - smoothstep(18.0, 40.0, longe));
    let filtrada = luz_ambiente(vec3<f32>(0.0, 1.0, 0.0)) * 0.55 + lr * (0.06 * max(l.y, 0.0));
    col = col + m.albedo * vec3<f32>(1.05, 1.2, 0.5) * filtrada * debaixo;
    // o brilho de cada folha se apaga até 30 m
    let brilho = 1.0 - smoothstep(15.0, 30.0, longe);
    if (brilho > 0.0) {
        col = col + ggx_spec(nf, v, l, m.roughness, m.f0) * lr * (sh * 0.5 * brilho);
        col = col + luz_ambiente(reflect(-v, nf)) * brdf_do_ambiente(m.f0, m.roughness, ndv) * (0.3 * brilho);
    }
    col = col + luzes_de_cena(m, n, v, in.world);
    // sol atravessando a folha: mais amarelo, mais forte olhando contra a luz
    let contra = pow(max(dot(-v, l), 0.0), 5.0);
    let atras = max(dot(-n, l), 0.0);
    let vivo = 1.0 - clamp(in.estado.x, 0.0, 1.0);
    col = col + base * vec3<f32>(1.25, 1.1, 0.4) * lr * (sh * vivo * (0.35 * atras + 0.55 * contra + 0.08));
    col = col + base * in.params.y;
    return vec4<f32>(apply_fog(col, in.world), 1.0);
}

// ---------------------------------------------------------------- sombra

struct SOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) camada: u32,
    @location(2) @interpolate(flat) destaque: f32,
};

@vertex
fn vs_tronco_sombra(inp: AIn) -> SOut {
    var out: SOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    out.clip = frame.view_proj * vec4<f32>(ponto_do_tronco(inp, m), 1.0);
    out.uv = vec2<f32>(0.0);
    out.camada = 0u;
    out.destaque = poses[inp.base + inp.juntas.x].params.w;
    return out;
}

// A sombra usa metade dos ramos, maiores: a mancha no chão é a mesma e custa menos. A malha é desenhada
// só até `SOMBRA_DA_COPA` × 1,3 (`FRACAO_NA_SOMBRA` em `gpu/quadro.rs`).
const SOMBRA_DA_COPA: f32 = 0.5;
// Na mata as sombras se juntam, e a do arbusto é pequena: um quarto dos ramos basta.
const SOMBRA_RALA: f32 = 0.25;

@vertex
fn vs_copa_mascara(inp: AIn) -> SOut {
    return copa_simples(inp, 1.0);
}

@vertex
fn vs_copa_sombra(inp: AIn) -> SOut {
    let rala = poses[inp.base + inp.juntas.x].params.w < 0.0 || inp.params.w > f32(ARBUSTOS) - 0.5;
    return copa_simples(inp, select(SOMBRA_DA_COPA, SOMBRA_RALA, rala));
}

fn copa_simples(inp: AIn, parte: f32) -> SOut {
    var out: SOut;
    let m = matriz_do_vertice(inp.base, inp.juntas, inp.pesos);
    out.clip = frame.view_proj * vec4<f32>(ponto_da_copa(inp, m, parte), 1.0);
    out.uv = inp.state2;
    out.camada = u32(inp.params.w + 0.5);
    out.destaque = poses[inp.base + inp.juntas.x].params.w;
    return out;
}

@fragment
fn fs_copa_sombra(in: SOut) {
    if (textureSample(tex_folhas, amostrador, in.uv, in.camada).a < 0.5) {
        discard;
    }
}

// ---------------------------------------------------------------- contorno de seleção

@fragment
fn fs_tronco_mascara(in: SOut) -> @location(0) vec4<f32> {
    if (in.destaque < 0.5) {
        discard;
    }
    return vec4<f32>(in.destaque * 0.5, 0.0, 0.0, 1.0);
}

@fragment
fn fs_copa_mascara(in: SOut) -> @location(0) vec4<f32> {
    let a = textureSample(tex_folhas, amostrador, in.uv, in.camada).a;
    if (in.destaque < 0.5 || a < 0.5) {
        discard;
    }
    return vec4<f32>(in.destaque * 0.5, 0.0, 0.0, 1.0);
}
