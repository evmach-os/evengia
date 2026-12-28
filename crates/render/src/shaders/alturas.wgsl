// Altura da superfície da água por coluna, das posições das gotas e do mapa que a CPU monta (chão, paredes, altura
// que ela achou). A mesma conta de `campo/colunas.rs`, com o chão lido por coluna.
struct U {
    n: vec2<u32>, caixas: vec2<u32>,
    origem: vec2<f32>, celula: f32, h: f32,
    iso: f32, wnorm: f32, ymin: f32, nivel: f32,
    gotas: u32, ladrilhos: u32, linha: u32, folga: u32,
}
const T: u32 = 24u;
const CABE: u32 = 32u;
const NADA: f32 = -1e9;
// abaixo disto não há altura
const SEM: f32 = -1e8;
@group(0) @binding(0) var<uniform> u: U;
// x, y, z, (espuma, raio)
@group(0) @binding(1) var<storage, read> gotas: array<vec4<f32>>;
// chão; parte livre do núcleo, parte livre da volta e quanto é barranco; o que se alcança em volta; altura que a CPU achou
@group(0) @binding(2) var<storage, read> fixo: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> ladrilhos: array<vec2<u32>>;
// por caixa: 4 palavras de níveis ocupados, topo, quantas; quanto as colunas subiram desde a malha, e quantas são
@group(0) @binding(4) var<storage, read_write> marca: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> lista: array<u32>;
// volume e piso da película; inclinação do piso
@group(0) @binding(6) var<storage, read_write> extra: array<vec2<u32>>;
// altura, alvo da película, quanto dela, raio e espuma. No fim: altura, espuma, 1 = achada agora
@group(0) @binding(7) var<storage, read_write> a: array<vec4<f32>>;
@group(0) @binding(8) var<storage, read_write> b: array<vec4<f32>>;

const M: u32 = 8u;
const SOLTA: u32 = 0xffffffffu;
fn caixa_de(p: vec3<f32>) -> vec2<i32> { return vec2<i32>(floor((p.xz - u.origem) / u.h)); }
fn em_caixa(c: vec2<i32>) -> u32 { return u32(c.y) * u.caixas.x + u32(c.x); }
fn vale(c: vec2<i32>) -> bool { return all(c >= vec2(0)) && all(c < vec2<i32>(u.caixas)); }
// chão, parte livre do núcleo, parte livre da volta, altura que a CPU achou
fn fixo_em(i: u32) -> vec4<f32> {
    let f = fixo[i];
    return vec4(bitcast<f32>(f.x), f32(f.y & 2047u) / 2047.0, f32((f.y >> 11u) & 2047u) / 2047.0, bitcast<f32>(f.w));
}
fn chao_em(p: vec2<f32>) -> f32 {
    let c = clamp(vec2<i32>(round((p - u.origem) / u.celula)), vec2(0), vec2<i32>(u.n) - 1);
    return bitcast<f32>(fixo[u32(c.y) * u.n.x + u32(c.x)].x);
}
// (espuma, raio) em meia precisão. O raio fica nos bits altos: assim o número nunca é pequeno demais para a placa
fn dupla(w: f32) -> vec2<f32> { return unpack2x16float(bitcast<u32>(w)); }
fn raio_de(g: vec4<f32>) -> f32 { return dupla(g.w).y; }
// dão a volta: só interessa o vizinho de baixo
fn nivel_de(y: f32) -> u32 { return u32(max((y - u.ymin) / u.nivel, 0.0)) % 128u; }
fn tem(c: u32, nivel: u32) -> bool {
    let l = nivel % 128u;
    return (atomicLoad(&marca[c * M + l / 32u]) & (1u << (l % 32u))) != 0u;
}
fn degrau(p: f32, q: f32, x: f32) -> f32 { return smoothstep(p, q, x); }

@compute @workgroup_size(64) fn limpar(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.y * u.linha + g.x;
    if i < arrayLength(&marca) { atomicStore(&marca[i], 0u); }
}
@compute @workgroup_size(64) fn niveis(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.y * u.linha + g.x;
    if i >= u.gotas { return; }
    let p = gotas[i];
    let c = caixa_de(p.xyz);
    if !vale(c) { return; }
    let l = nivel_de(p.y);
    atomicOr(&marca[em_caixa(c) * M + l / 32u], 1u << (l % 32u));
}
// solta: nada logo abaixo e longe do chão
@compute @workgroup_size(64) fn topos(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.y * u.linha + g.x;
    if i >= u.gotas { return; }
    let p = gotas[i];
    let c = caixa_de(p.xyz);
    if !vale(c) { return; }
    let k = em_caixa(c);
    let l = nivel_de(p.y);
    let embaixo = tem(k, l + 127u) || tem(k, l + 126u);
    let alto = (p.y - chao_em(p.xz)) / raio_de(p);
    if !embaixo && alto > 2.6 { extra[i].x = SOLTA; return; }
    extra[i].x = 0u;
    atomicMax(&marca[k * M + 4u], u32((p.y - u.ymin) * 4096.0) + 1u);
}
@compute @workgroup_size(64) fn guardar(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.y * u.linha + g.x;
    if i >= u.gotas { return; }
    let p = gotas[i];
    let c = caixa_de(p.xyz);
    if !vale(c) || extra[i].x == SOLTA { return; }
    // só interessa quem chega à superfície de alguma coluna em volta
    var menor = 0xffffffffu;
    for (var j = 0; j < 9; j++) {
        let v = c + vec2(j % 3 - 1, j / 3 - 1);
        if vale(v) { let t = atomicLoad(&marca[em_caixa(v) * M + 4u]); if t > 0u { menor = min(menor, t); } }
    }
    if p.y < u.ymin + f32(menor) / 4096.0 - 2.0 * u.h { return; }
    let k = em_caixa(c);
    let n = atomicAdd(&marca[k * M + 5u], 1u);
    if n < CABE { lista[k * CABE + n] = i; }
}

fn soma_em(q: vec3<f32>) -> f32 {
    let c = caixa_de(q);
    var s = 0.0;
    for (var j = 0; j < 9; j++) {
        let v = c + vec2(j % 3 - 1, j / 3 - 1);
        if !vale(v) { continue; }
        let e = em_caixa(v);
        let m = min(atomicLoad(&marca[e * M + 5u]), CABE);
        for (var k = 0u; k < m; k++) {
            let g = gotas[lista[e * CABE + k]];
            let d = g.xyz - q;
            let z = max(1.0 - dot(d, d) / (u.h * u.h), 0.0);
            let r = raio_de(g);
            s += 8.0 * r * r * r * u.wnorm * z * z * z;
        }
    }
    return s;
}
// o volume que a gota põe na película, o piso dela e para onde ele desce
@compute @workgroup_size(64) fn apoiar(@builtin(global_invocation_id) g: vec3<u32>) {
    let i = g.y * u.linha + g.x;
    if i >= u.gotas || extra[i].x == SOLTA { return; }
    let p = gotas[i];
    let ch = chao_em(p.xz);
    let c = u.celula;
    let gr = vec2(chao_em(p.xz + vec2(c, 0.0)) - chao_em(p.xz - vec2(c, 0.0)), chao_em(p.xz + vec2(0.0, c)) - chao_em(p.xz - vec2(0.0, c))) / (2.0 * c);
    let k = round((p.xz - u.origem) / c) * c + u.origem;
    let piso = ch + dot(clamp(gr, vec2(-2.0), vec2(2.0)), p.xz - k);
    let r = raio_de(p);
    let alto = (p.y - piso) / r;
    let cheio = soma_em(vec3(p.x, 0.5 * (p.y + piso), p.z));
    let apoio = max(1.0 - degrau(1.6, 2.6, alto), degrau(0.2, 0.45, cheio));
    let vol = 8.0 * r * r * r * apoio * (1.0 - degrau(5.5, 7.0, alto));
    extra[i].x = pack2x16float(vec2(vol * 1000.0, piso - p.y));
    extra[i].y = pack2x16snorm(clamp(gr, vec2(-2.0), vec2(2.0)) / 2.0);
}
fn canto(b: vec2<f32>, dx: i32, dz: i32) -> f32 {
    var h = u32(i32(b.x) + dx) * 0x27d4eb2du;
    let g = u32(i32(b.y) + dz) * 0x165667b1u;
    h ^= (g << 15u) | (g >> 17u);
    h = (h ^ (h >> 15u)) * 0x85ebca77u;
    h = (h ^ (h >> 13u)) * 0xc2b2ae3du;
    return f32(h >> 16u) / 65535.0;
}
fn manchas(q: vec2<f32>) -> f32 {
    let b = floor(q);
    let t = q - b;
    let s = t * t * (3.0 - 2.0 * t);
    return mix(mix(canto(b, 0, 0), canto(b, 1, 0), s.x), mix(canto(b, 0, 1), canto(b, 1, 1), s.x), s.y);
}

// quanto do caminho rente ao chão, da coluna até a gota, está livre
fn chega(q: vec2<f32>, chao: f32, g: vec4<f32>) -> f32 {
    let r = raio_de(g);
    let l = distance(q, g.xz);
    let base = chao + 0.5 * r;
    let c = u.celula;
    let gr = vec2(chao_em(q + vec2(c, 0.0)) - chao_em(q - vec2(c, 0.0)), chao_em(q + vec2(0.0, c)) - chao_em(q - vec2(0.0, c))) / (2.0 * c);
    for (var j = 1; j <= 4; j++) {
        let t = f32(j) / 4.0;
        let p = mix(q, g.xz, t);
        // o chão pode subir meia gota acima do plano da coluna
        if chao_em(p) > base + dot(gr, p - q) + 0.1 * r { return 1.0 - clamp(l * (1.0 - (t - 0.25)) / (0.6 * r), 0.0, 1.0); }
    }
    return 1.0;
}

fn celula(w: vec3<u32>, l: vec3<u32>) -> vec2<u32> {
    // nove grupos de 8 x 8 por ladrilho
    let g = w.y * u.linha + w.x;
    let t = g / 9u;
    if t >= u.ladrilhos { return vec2(0xffffffffu); }
    let q = g % 9u;
    return ladrilhos[t] + vec2(q % 3u, q / 3u) * 8u + l.xy;
}

var<private> pd: array<vec4<f32>, 96>;

@compute @workgroup_size(8, 8) fn colunas(@builtin(workgroup_id) w: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let c = celula(w, l);
    if any(c >= u.n) { return; }
    let i = c.y * u.n.x + c.x;
    let q = u.origem + vec2<f32>(c) * u.celula;
    let f = fixo_em(i);
    let k = vec2<i32>(floor((q - u.origem) / u.h));
    let h2 = u.h * u.h;
    var n = 0u; var maior = NADA; var r = 0.0;
    for (var j = 0; j < 9; j++) {
        let v = k + vec2(j % 3 - 1, j / 3 - 1);
        if !vale(v) { continue; }
        let e = em_caixa(v);
        let m = min(atomicLoad(&marca[e * M + 5u]), CABE);
        for (var s = 0u; s < m; s++) {
            let g = gotas[lista[e * CABE + s]];
            let d = g.xz - q;
            let d2 = dot(d, d);
            if d2 < h2 && n < 96u {
                let er = dupla(g.w);
                pd[n] = vec4(1.0 - d2 / h2, g.y, 8.0 * er.y * er.y * er.y * u.wnorm, er.x);
                n++;
                maior = max(maior, g.y); r = max(r, er.y);
            }
        }
    }
    var t = NADA;
    if n > 0u && f.y > 0.0 {
        var y = floor((maior + u.h) / u.celula) * u.celula;
        var antes = 0.0;
        let livre = 1.0 / max(f.y, 0.2);
        // o primeiro meio alcance acima da gota mais alta quase nunca chega ao limiar
        while y > maior - u.h {
            var s = 0.0;
            for (var j = 0u; j < n; j++) {
                let e = y - pd[j].y;
                let z = max(pd[j].x - e * e / h2, 0.0);
                s += pd[j].z * z * z * z;
            }
            s *= livre;
            if s >= u.iso { t = y + u.celula * (s - u.iso) / max(s - antes, 1e-6); break; }
            antes = s;
            y -= u.celula;
        }
    }
    // a película: volume de quem pousou em volta
    var alvo = NADA; var quanto = 0.0;
    let raso = t == NADA || (t - f.x) < 6.5 * max(r, 1e-5);
    if raso && f.x > NADA {
        var esp = 0.0; var raio = 0.0;
        for (var j = 0; j < 25; j++) {
            let v = k + vec2(j % 5 - 2, j / 5 - 2);
            if !vale(v) { continue; }
            let e = em_caixa(v);
            let m = min(atomicLoad(&marca[e * M + 5u]), CABE);
            for (var s = 0u; s < m; s++) {
                let id = lista[e * CABE + s];
                let g = gotas[id];
                let d = g.xz - q;
                let gr = raio_de(g);
                let al = 6.0 * gr;
                let z = 1.0 - dot(d, d) / (al * al);
                if z <= 0.0 { continue; }
                let vp = unpack2x16float(extra[id].x);
                // quem está noutro degrau não conta
                let piso = g.y + vp.y - dot(unpack2x16snorm(extra[id].y) * 2.0, d);
                if vp.x <= 0.0 || abs(piso - f.x) > 1.2 * gr { continue; }
                var p = vp.x * 0.001 * 4.0 / (3.14159265 * al * al) * z * z * z;
                if f.z < 0.999 { p *= chega(q, f.x, g); }
                if p <= 0.0 { continue; }
                esp += p; raio += p * gr;
            }
        }
        if esp > 0.0 {
            raio /= esp;
            esp /= max(f.z, 0.2);
            var funda = 0.0;
            if t > NADA { funda = (t - f.x) / raio; }
            quanto = 1.0 - degrau(4.0, 6.5, funda);
            let fina = 1.0 - degrau(0.5, 1.4, esp / raio);
            let falha = 0.9 * fina * (0.6 * manchas(q / (4.0 * raio)) + 0.4 * manchas(q / (1.9 * raio)));
            alvo = f.x + esp * (1.0 - falha) - 0.03 * raio;
            r = max(r, raio);
        }
    }
    // água batida no ponto achado; uma gota sozinha não é
    let y = select(t, alvo, quanto > 0.5 || t == NADA);
    var espuma = 0.0; var peso = 0.0;
    for (var j = 0u; j < n; j++) {
        let e = y - pd[j].y;
        let z = max(pd[j].x - e * e / h2, 0.0);
        let p = z * z * z;
        espuma += pd[j].w * p; peso += p;
    }
    espuma = espuma / max(peso, 1e-6) * clamp((peso - 1.0) * 0.5, 0.0, 1.0);
    a[i] = vec4(t, alvo, quanto, bitcast<f32>(pack2x16float(vec2(espuma, r))));
}

fn alisa(c: vec2<u32>, impar: bool) -> vec4<f32> {
    let i = c.y * u.n.x + c.x;
    var m: vec4<f32>;
    if impar { m = b[i]; } else { m = a[i]; }
    if m.x == NADA || any(c == vec2(0u)) || any(c + 1u >= u.n) { return m; }
    var s = 4.0 * m.x;
    for (var j = 0; j < 9; j++) {
        if j == 4 { continue; }
        let d = vec2(j % 3 - 1, j / 3 - 1);
        let v = vec2<u32>(vec2<i32>(c) + d);
        var t: f32;
        if impar { t = b[v.y * u.n.x + v.x].x; } else { t = a[v.y * u.n.x + v.x].x; }
        let p = select(1.0, 2.0, d.x == 0 || d.y == 0);
        s += p * select(t, m.x, t == NADA);
    }
    let media = s / 16.0;
    let r = max(raio_de(m), 1e-5);
    let k = clamp((abs(media - m.x) - 0.35 * r) / (0.4 * r), 0.0, 1.0);
    m.x = media + (m.x - media) * k;
    return m;
}
// no barranco a película segue o nível da água funda que se alcança dali: a conta de `nivel_da_margem`, em `campo.rs`
fn na_margem(c: vec2<u32>, m: vec4<f32>) -> f32 {
    let f = fixo[c.y * u.n.x + c.x];
    let ladeira = f32(f.y >> 22u) / 1023.0;
    if ladeira <= 0.0 || m.z <= 0.0 || f.z == 0u { return m.y; }
    let chao = bitcast<f32>(f.x);
    let r = max(raio_de(m), 1e-5);
    var s = vec3(0.0);
    for (var k = 0u; k < 8u; k++) {
        let ate = f32((f.z >> (4u * k)) & 15u) / 15.0 * 6.0;
        let a = f32(k) / 8.0 * 6.2831853;
        for (var longe = 3.0; longe <= 5.0; longe += 1.0) {
            let livre = clamp(ate - longe, 0.0, 1.0);
            if livre <= 0.0 { break; }
            let d = vec2(cos(a), sin(a)) * (longe * r / u.celula);
            // meia coluna arredonda para longe do zero, como na CPU
            let v = vec2<i32>(c) + vec2<i32>(sign(d) * floor(abs(d) + 0.5));
            if any(v < vec2(0)) || any(v >= vec2<i32>(u.n)) { continue; }
            let i = u32(v.y) * u.n.x + u32(v.x);
            let t = b[i].x;
            if t == NADA || t <= chao { continue; }
            // sem chão achado é funda
            let y = t - chao;
            let w = livre * min(y / (0.3 * r), 1.0) * degrau(2.4, 3.2, (t - bitcast<f32>(fixo[i].x)) / r) * (1.0 - (longe / 7.5) * (longe / 7.5));
            s += w * vec3(1.0, y, y * y);
        }
    }
    if s.x <= 0.0 { return m.y; }
    let media = s.y / s.x;
    let desvio = sqrt(max(s.z / s.x - media * media, 0.0)) / r;
    let quanto = ladeira * degrau(0.0, 0.5, s.x) * (1.0 - degrau(0.5, 1.0, desvio));
    return m.y + min(chao + media - m.y, min(3.2 * r, 3.0 * (m.y - chao + 0.03 * r))) * quanto;
}
@compute @workgroup_size(8, 8) fn alisar1(@builtin(workgroup_id) w: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let c = celula(w, l);
    if any(c >= u.n) { return; }
    b[c.y * u.n.x + c.x] = alisa(c, false);
}
@compute @workgroup_size(8, 8) fn alisar2(@builtin(workgroup_id) w: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let c = celula(w, l);
    if any(c >= u.n) { return; }
    var m = alisa(c, true);
    m.y = na_margem(c, m);
    // junta a altura funda com a película
    if m.x == NADA { m.x = select(NADA, m.y, m.z > 0.3); }
    else if m.z > 0.0 { m.x = mix(m.x, m.y, m.z); }
    a[c.y * u.n.x + c.x] = m;
}

// quanto uma coluna sobe ou desce além das de volta, desde a malha, em células: até aqui vale por inteiro, e a
// partir daqui não vale nada
const ONDA: f32 = 3.0;
const LENCOL: f32 = 6.0;

// quanto a água em volta subiu desde a malha. Cada coluna conta só até uma onda: um respingo alto não puxa a média
@compute @workgroup_size(8, 8) fn subida(@builtin(workgroup_id) w: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let c = celula(w, l);
    if any(c >= u.n) { return; }
    let i = c.y * u.n.x + c.x;
    let t = a[i].x;
    let f = fixo_em(i).w;
    if t <= SEM || f <= SEM { return; }
    let k = em_caixa(caixa_de(vec3((u.origem + vec2<f32>(c) * u.celula), 0.0).xzy));
    let s = clamp((t - f) / u.celula, -ONDA, ONDA);
    atomicAdd(&marca[k * M + 6u], bitcast<u32>(i32(s * 256.0)));
    atomicAdd(&marca[k * M + 7u], 1u);
}
// água jogada para cima, ainda ligada à de baixo, não é superfície, nem o buraco que ela deixa: a coluna que muda
// muito mais do que as de volta fica na altura da malha, e a malha seguinte a desenha em três dimensões
fn sem_lencol(c: vec2<u32>, t: f32, f: f32) -> f32 {
    if f <= SEM || abs(t - f) <= ONDA * u.celula { return t; }
    let k = caixa_de(vec3((u.origem + vec2<f32>(c) * u.celula), 0.0).xzy);
    var s = 0.0; var n = 0.0;
    for (var j = 0; j < 25; j++) {
        let v = k + vec2(j % 5 - 2, j / 5 - 2);
        if !vale(v) { continue; }
        let e = em_caixa(v) * M;
        s += f32(bitcast<i32>(atomicLoad(&marca[e + 6u]))) / 256.0;
        n += f32(atomicLoad(&marca[e + 7u]));
    }
    let media = s / max(n, 1.0);
    let sobra = (t - f) / u.celula - media;
    return f + (media + sobra * (1.0 - degrau(ONDA, LENCOL, abs(sobra)))) * u.celula;
}

// a água encosta: uma coluna para dentro do sólido, na altura das vizinhas. Sem chão nem gota, vale a altura da CPU
@compute @workgroup_size(8, 8) fn beira(@builtin(workgroup_id) w: vec3<u32>, @builtin(local_invocation_id) l: vec3<u32>) {
    let c = celula(w, l);
    if any(c >= u.n) { return; }
    let i = c.y * u.n.x + c.x;
    let m = a[i];
    var fim = vec4(sem_lencol(c, m.x, fixo_em(i).w), dupla(m.w).x, 1.0, 0.0);
    if m.x == NADA {
        var s = vec3(0.0);
        if all(c > vec2(0u)) && all(c + 1u < u.n) {
            for (var j = 0; j < 9; j++) {
                let v = vec2<u32>(vec2<i32>(c) + vec2(j % 3 - 1, j / 3 - 1));
                let t = a[v.y * u.n.x + v.x];
                if t.x != NADA { s += vec3(t.x, dupla(t.w).x, 1.0); }
            }
        }
        if s.z > 0.0 && s.x / s.z < fixo_em(i).x {
            fim = vec4(s.xy / s.z, 1.0, 0.0);
        } else {
            // a água saiu daqui depois da malha: a borda rasa desce para dentro do chão, senão faria uma dobra ao lado
            // das vizinhas, que já baixaram. A funda não seca de repente: foi jogada, e fica até a malha seguinte
            let f = fixo_em(i);
            if f.x > NADA && f.w > SEM {
                let seca = min(f.w, f.x - 0.25 * u.celula);
                fim = vec4(mix(seca, f.w, degrau(ONDA, LENCOL, (f.w - f.x) / u.celula)), 0.0, 0.0, 0.0);
            } else {
                fim = vec4(f.w, 0.0, 0.0, 0.0);
            }
        }
    }
    b[i] = fim;
}
