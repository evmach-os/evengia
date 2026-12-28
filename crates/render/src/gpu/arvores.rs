//! Texturas das árvores, desenhadas por código uma vez por processo: ramos de folhas recortados e casca,
//! por espécie. Nada vem de arquivo; o sorteio é o do `DetRng`, então saem sempre iguais.

use generators::TreeSpecies;
use glam::{Vec2, Vec3};
use sim_core::DetRng;
use std::collections::BTreeSet;
use std::f32::consts::{PI, TAU};
use std::ops::Range;
use std::sync::OnceLock;

pub(crate) mod arbustos;

/// Lado das texturas, px.
const LADO: usize = 512;

/// Desenhos de ramo por espécie. A camada é `espécie · RAMOS + desenho`.
pub(crate) const RAMOS: u32 = 2;

/// Camada dos folíolos do coqueiro. A mesma `FOLIOLOS` de `arvore.wgsl`.
pub(crate) const CAMADA_FOLIOLOS: u32 = 3 * RAMOS;
/// Primeira camada dos arbustos: três por espécie. A mesma `ARBUSTOS` de `arvore.wgsl`.
pub(crate) const CAMADA_ARBUSTOS: u32 = CAMADA_FOLIOLOS + 1;
const CAMADAS_DE_FOLHA: u32 = CAMADA_ARBUSTOS + arbustos::ESPECIES * arbustos::POR_ESPECIE;
/// Folíolos lado a lado na imagem, que se repete.
pub(crate) const FOLIOLOS_NA_IMAGEM: f32 = 8.0;
/// Cascas do coqueiro: estipe com anéis, e a fibra da bainha e dos cocos.
pub(crate) const CAMADA_ESTIPE: u32 = 3;
pub(crate) const CAMADA_FIBRA: u32 = 4;

/// Níveis de uma camada, do maior para o menor (RGBA8).
type Niveis = Vec<Vec<u8>>;

/// Casca lisa dos arbustos de haste verde ou fina: só fios em pé, sem mancha.
pub(crate) const CAMADA_LISA: u32 = CAMADA_FIBRA + 1;
/// Quantas cascas há.
const CASCAS: u32 = CAMADA_LISA + 1;

static FOLHAS: [OnceLock<Niveis>; CAMADAS_DE_FOLHA as usize] =
    [const { OnceLock::new() }; CAMADAS_DE_FOLHA as usize];
static CASCA: [OnceLock<Niveis>; CASCAS as usize] = [const { OnceLock::new() }; CASCAS as usize];

fn folha(k: u32) -> &'static Niveis {
    FOLHAS[k as usize].get_or_init(|| {
        niveis_da_folha(if k >= CAMADA_ARBUSTOS {
            arbustos::desenho(k - CAMADA_ARBUSTOS)
        } else if k == CAMADA_FOLIOLOS {
            foliolos()
        } else {
            ramo(k / RAMOS, k % RAMOS)
        })
    })
}

/// Todas as espécies, na ordem das camadas.
pub(crate) const ESPECIES: [TreeSpecies; 14] = [
    TreeSpecies::Carvalho,
    TreeSpecies::Pinheiro,
    TreeSpecies::Betula,
    TreeSpecies::Coqueiro,
    TreeSpecies::Samambaia,
    TreeSpecies::Azaleia,
    TreeSpecies::Aveleira,
    TreeSpecies::Lavanda,
    TreeSpecies::Cotoneaster,
    TreeSpecies::Buxo,
    TreeSpecies::AlecrimDoCampo,
    TreeSpecies::Hibisco,
    TreeSpecies::Sabugueiro,
    TreeSpecies::Bambu,
];

/// Camadas de folha e de casca de uma espécie.
fn camadas(e: TreeSpecies) -> (Range<u32>, Range<u32>) {
    match e {
        TreeSpecies::Carvalho => (0..2, 0..1),
        TreeSpecies::Pinheiro => (2..4, 1..2),
        TreeSpecies::Betula => (4..6, 2..3),
        TreeSpecies::Coqueiro => (6..7, CAMADA_ESTIPE..CAMADA_LISA),
        e => {
            let k = e as u32 - TreeSpecies::Samambaia as u32;
            let k = CAMADA_ARBUSTOS + k * arbustos::POR_ESPECIE;
            let casca = match e {
                TreeSpecies::Azaleia | TreeSpecies::Aveleira => 2,
                _ => CAMADA_LISA,
            };
            (k..k + arbustos::POR_ESPECIE, casca..casca + 1)
        }
    }
}

/// As espécies que o texto de uma cena usa. Sem nenhuma citada, a padrão; na mata, também as três dela.
pub fn especies_citadas(texto: &str) -> Vec<TreeSpecies> {
    let mata = texto.contains("\"mata\"");
    let mut v: Vec<TreeSpecies> = (ESPECIES.into_iter().enumerate())
        .filter(|(k, e)| (mata && *k < 3) || texto.contains(&format!("{e:?}")))
        .map(|(_, e)| e)
        .collect();
    if v.is_empty() {
        v.push(TreeSpecies::default());
    }
    v
}

/// Desenha as texturas das espécies que ainda não as têm. Quem monta a primeira planta de cada uma chama, fora da
/// thread do quadro; chamada antes, na abertura do jogo, evita que a planta espere por elas.
///
/// Uma thread comum por textura, sem rayon: as montagens esperam por estas travas, e uma thread do rayon que
/// esperasse os pedaços com a trava na mão pegaria outra montagem da fila, que pediria a mesma trava, e o jogo
/// pararia para sempre.
pub fn preparar_especies(especies: &[TreeSpecies]) {
    let mut folhas = BTreeSet::new();
    let mut cascas = BTreeSet::new();
    for &e in especies {
        let (f, c) = camadas(e);
        folhas.extend(f.filter(|&k| FOLHAS[k as usize].get().is_none()));
        cascas.extend(c.filter(|&k| CASCA[k as usize].get().is_none()));
    }
    if folhas.is_empty() && cascas.is_empty() {
        return;
    }
    let inicio = std::time::Instant::now();
    std::thread::scope(|s| {
        for k in folhas {
            s.spawn(move || {
                folha(k);
            });
        }
        for k in cascas {
            s.spawn(move || {
                CASCA[k as usize].get_or_init(|| casca(k));
            });
        }
    });
    tracing::debug!(
        ms = inicio.elapsed().as_secs_f32() * 1000.0,
        "texturas das plantas"
    );
}

// ---------------------------------------------------------------- ramos

/// Imagem em ponto flutuante: cor (0,5 = média) e cobertura.
struct Tela {
    px: Vec<[f32; 4]>,
}

impl Tela {
    fn nova() -> Self {
        Self {
            px: vec![[0.0; 4]; LADO * LADO],
        }
    }

    /// Pinta por cima, na caixa dada (0..1, y para cima), o que `f` devolver: cor e distância à borda,
    /// em unidades da textura (positiva = dentro).
    fn pintar(&mut self, lo: Vec2, hi: Vec2, f: impl Fn(Vec2) -> Option<(Vec3, f32)>) {
        let n = LADO as f32;
        let faixa = |a: f32, b: f32| {
            let a = (a * n).floor().clamp(0.0, n) as usize;
            a..(b * n).ceil().clamp(0.0, n) as usize
        };
        for y in faixa(lo.y, hi.y) {
            for x in faixa(lo.x, hi.x) {
                let p = Vec2::new((x as f32 + 0.5) / n, (y as f32 + 0.5) / n);
                let Some((cor, d)) = f(p) else {
                    continue;
                };
                let a = (d * n + 0.5).clamp(0.0, 1.0);
                if a <= 0.0 {
                    continue;
                }
                let q = &mut self.px[(LADO - 1 - y) * LADO + x];
                for (q, c) in q.iter_mut().zip(cor.to_array()) {
                    *q += (c - *q) * a;
                }
                q[3] += (1.0 - q[3]) * a;
            }
        }
    }

    /// Risco que afina de `ra` a `rb`.
    fn risco(&mut self, a: Vec2, b: Vec2, ra: f32, rb: f32, cor: Vec3) {
        let folga = Vec2::splat(ra.max(rb) + 2.0 / LADO as f32);
        let ab = b - a;
        let l2 = ab.length_squared().max(1e-9);
        self.pintar(a.min(b) - folga, a.max(b) + folga, |p| {
            let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
            let d = (p - (a + ab * t)).length();
            let r = ra + (rb - ra) * t;
            // mais claro no meio: parece roliço
            Some((cor * (1.12 - 0.4 * (d / r.max(1e-5)).min(1.0)), r - d))
        });
    }

    /// Folha do pé `pe` na direção `dir`; `meia(t)` = meia largura (fração do comprimento) ao longo dela.
    fn folha(&mut self, f: &Folha, meia: impl Fn(f32, f32) -> f32) {
        let lado = Vec2::new(-f.dir.y, f.dir.x);
        let ponta = f.pe + f.dir * f.comp;
        let folga = Vec2::splat(f.comp * 0.55);
        self.pintar(f.pe.min(ponta) - folga, f.pe.max(ponta) + folga, |p| {
            let r = p - f.pe;
            let t = r.dot(f.dir) / f.comp;
            // a folha arqueia um pouco
            let s = r.dot(lado) / f.comp - f.arco * t * (1.0 - t);
            if !(-0.02..=1.02).contains(&t) {
                return None;
            }
            let m = meia(t.clamp(0.0, 1.0), s.signum());
            let d = (m - s.abs()) * f.comp * 0.8;
            // nervura do meio e as que saem dela
            let meio = 1.0 - smooth(0.006, 0.022, s.abs());
            let x = (t - s.abs() * 0.75) * f.nervuras;
            let lateral = (1.0 - smooth(0.0, 0.16, (x - x.round()).abs())) * 0.35;
            let dobra = if s > 0.0 { 1.08 } else { 0.9 };
            let tom = f.tom * (dobra + 0.35 * meio + 0.18 * lateral - 0.18 * (1.0 - t));
            Some((f.cor * tom, d))
        });
    }
}

struct Folha {
    pe: Vec2,
    dir: Vec2,
    comp: f32,
    arco: f32,
    nervuras: f32,
    cor: Vec3,
    tom: f32,
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

const GALHO: Vec3 = Vec3::new(0.62, 0.36, 0.42);

/// Ramo que nasce no meio da borda de baixo e sobe.
fn ramo(especie: u32, desenho: u32) -> Tela {
    let mut t = Tela::nova();
    let mut g = DetRng::new(0xF01A_0000 + u64::from(especie * RAMOS + desenho));
    // haste principal, com um leve S
    let curva = g.range_f32(-0.07, 0.07);
    let haste = |s: f32| Vec2::new(0.5 + curva * (s * PI).sin(), 0.01 + s * 0.8);
    let hastes: Vec<(Vec2, Vec2)> = match especie {
        // pinheiro: haste com brotos dos dois lados
        1 => vec![
            (haste(0.0), haste(1.0)),
            // muitos brotos fechados: de longe vira pluma, não dedos separados
            (haste(0.12), haste(0.12) + Vec2::new(0.23, 0.29)),
            (haste(0.2), haste(0.2) + Vec2::new(-0.25, 0.28)),
            (haste(0.34), haste(0.34) + Vec2::new(0.23, 0.26)),
            (haste(0.44), haste(0.44) + Vec2::new(-0.21, 0.25)),
            (haste(0.58), haste(0.58) + Vec2::new(0.17, 0.22)),
            (haste(0.68), haste(0.68) + Vec2::new(-0.14, 0.18)),
        ],
        _ => vec![
            (haste(0.0), haste(1.0)),
            (haste(0.22), haste(0.22) + Vec2::new(0.22, 0.17)),
            (haste(0.36), haste(0.36) + Vec2::new(-0.23, 0.18)),
        ],
    };
    if especie == 1 {
        for &(a, b) in &hastes {
            t.risco(a, b, 0.008, 0.004, GALHO);
        }
        for &(a, b) in &hastes {
            let eixo = (b - a).normalize_or(Vec2::Y);
            let n = ((b - a).length() * 210.0) as u32;
            for k in 0..n {
                let s = k as f32 / n as f32;
                let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
                let abre = lado * g.range_f32(0.35, 0.95) * (1.0 - 0.55 * s);
                let dir = Vec2::from_angle(abre).rotate(eixo);
                let pe = a + (b - a) * s;
                let comp = g.range_f32(0.075, 0.13);
                let tom = g.range_f32(0.32, 0.72);
                let cor = Vec3::new(0.95, 1.0, g.range_f32(0.8, 1.15)) * tom;
                t.risco(pe, pe + dir * comp, 0.0034, 0.0014, cor);
            }
        }
        return t;
    }
    for &(a, b) in &hastes {
        t.risco(a, b, 0.007, 0.003, GALHO);
    }
    let (passo, comp) = if especie == 0 {
        (0.088, 0.25)
    } else {
        (0.062, 0.17)
    };
    let mut folhas = Vec::new();
    for &(a, b) in &hastes {
        let eixo = (b - a).normalize_or(Vec2::Y);
        let n = ((b - a).length() / passo) as u32;
        for k in 0..=n {
            let s = (k as f32 + 0.6) / (n as f32 + 0.6);
            let lado = if k % 2 == 0 { 1.0 } else { -1.0 };
            let abre = if k == n {
                g.range_f32(-0.2, 0.2)
            } else {
                lado * g.range_f32(0.65, 1.25)
            };
            folhas.push(Folha {
                pe: a + (b - a) * s,
                dir: Vec2::from_angle(abre).rotate(eixo),
                comp: comp * g.range_f32(0.75, 1.1),
                arco: g.range_f32(-0.25, 0.25),
                nervuras: if especie == 0 { 7.0 } else { 9.0 },
                cor: Vec3::new(g.range_f32(0.85, 1.25), 1.0, g.range_f32(0.7, 1.1)),
                tom: g.range_f32(0.34, 0.62),
            });
        }
    }
    for f in &folhas {
        if especie == 0 {
            // carvalho: mais larga perto da ponta, lobos redondos
            t.folha(f, |t, lado| {
                let corpo = 0.3 * (t.powf(0.85) * PI).sin().max(0.0).powf(0.7) * (0.55 + 0.6 * t);
                let lobos = 0.74 + 0.3 * ((t * 4.2 + lado * 0.12) * TAU).cos();
                (corpo * lobos).max(if t < 0.12 { 0.012 } else { 0.0 })
            });
        } else {
            // bétula: ovada, ponta aguda, borda serrilhada
            t.folha(f, |t, _| {
                if t < 0.16 {
                    return 0.014;
                }
                let u = (t - 0.16) / 0.84;
                let corpo = 0.36 * (u * 7.0).min(1.0).sqrt() * (1.0 - u).max(0.0).powf(0.85);
                corpo * (0.93 + 0.1 * ((u * 13.0).fract()))
            });
        }
    }
    t
}

/// Folíolos do coqueiro, lado a lado, do pé (embaixo) à ponta: lâminas estreitas com a nervura clara.
fn foliolos() -> Tela {
    let mut t = Tela::nova();
    let mut g = DetRng::new(0xF01A_C0C0);
    let n = FOLIOLOS_NA_IMAGEM as u32;
    for k in 0..n {
        let meio = (k as f32 + 0.5) / FOLIOLOS_NA_IMAGEM;
        let cel = 0.5 / FOLIOLOS_NA_IMAGEM;
        let comp = g.range_f32(0.88, 0.99);
        let curva = g.range_f32(-0.12, 0.12);
        let tom = g.range_f32(0.4, 0.56);
        let seca = g.range_f32(0.8, 1.0);
        t.pintar(
            Vec2::new(meio - cel, 0.0),
            Vec2::new(meio + cel, 1.0),
            |p| {
                let y = p.y / comp;
                if y > 1.0 {
                    return None;
                }
                let x = (p.x - meio) / cel - curva * (y * PI).sin();
                let meia =
                    0.84 * (0.5 + 3.5 * y).min(1.0) * (1.0 - y.powf(2.4)).max(0.0).powf(0.75);
                // dobrado na nervura: um lado pega mais luz
                let dobra = if x > 0.0 { 1.08 } else { 0.9 };
                let nervura = 1.0 - smooth(0.04, 0.16, x.abs());
                let fios = 0.05 * (x * 38.0).sin() * (1.0 - nervura);
                let cor = Vec3::new(1.0, 1.0, 0.95).lerp(Vec3::new(1.5, 1.1, 0.8), nervura * 0.6);
                // a ponta e a beira queimam de sol
                let queima = smooth(seca, seca + 0.12, y + 0.12 * x.abs());
                let cor = (cor * (tom * dobra * (1.0 + fios + 0.35 * nervura)))
                    .lerp(Vec3::new(0.85, 0.42, 0.5), queima * 0.7);
                Some((cor, (meia - x.abs()) * cel))
            },
        );
    }
    t
}

fn srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// Metade do lado: média da cor pesada pela cobertura.
fn reduzir(px: &[[f32; 4]], n: usize) -> Vec<[f32; 4]> {
    let m = n / 2;
    let mut out = vec![[0.0f32; 4]; m * m];
    for (k, o) in out.iter_mut().enumerate() {
        let (x, y) = (k % m * 2, k / m * 2);
        for q in [
            px[y * n + x],
            px[y * n + x + 1],
            px[(y + 1) * n + x],
            px[(y + 1) * n + x + 1],
        ] {
            for c in 0..3 {
                o[c] += q[c] * q[3];
            }
            o[3] += q[3];
        }
        if o[3] > 1e-5 {
            for c in 0..3 {
                o[c] /= o[3];
            }
        }
        o[3] *= 0.25;
    }
    out
}

/// Fração da imagem acima do recorte quando a cobertura é multiplicada por `g`.
fn cobertura(px: &[[f32; 4]], g: f32) -> f32 {
    px.iter().filter(|p| p[3] * g >= 0.5).count() as f32 / px.len() as f32
}

/// Espalha a cor para onde não há folha: o filtro não puxa preto na borda.
fn sangrar(px: &mut [[f32; 4]]) {
    let (mut s, mut w) = (Vec3::ZERO, 0.0);
    for p in px.iter() {
        s += Vec3::new(p[0], p[1], p[2]) * p[3];
        w += p[3];
    }
    let media = s / w.max(1e-5);
    for p in px.iter_mut().filter(|p| p[3] < 0.02) {
        p[..3].copy_from_slice(&media.to_array());
    }
}

/// Níveis com a mesma área recortada em todos: sem isto a copa ralearia e sumiria ao longe.
fn niveis_da_folha(t: Tela) -> Niveis {
    let alvo = cobertura(&t.px, 1.0);
    let (mut px, mut n) = (t.px, LADO);
    let mut out = Vec::new();
    loop {
        let (mut a, mut b) = (0.5f32, 16.0f32);
        if n < LADO {
            for _ in 0..14 {
                let g = (a * b).sqrt();
                if cobertura(&px, g) < alvo {
                    a = g;
                } else {
                    b = g;
                }
            }
        }
        let ganho = if n < LADO { b } else { 1.0 };
        let mut final_ = px.clone();
        sangrar(&mut final_);
        out.push(
            final_
                .iter()
                .flat_map(|p| {
                    let a = (p[3] * ganho).min(1.0);
                    [srgb(p[0]), srgb(p[1]), srgb(p[2]), (a * 255.0 + 0.5) as u8]
                })
                .collect(),
        );
        if n == 1 {
            return out;
        }
        px = reduzir(&px, n);
        n /= 2;
    }
}

// ---------------------------------------------------------------- casca

fn acaso(x: i32, y: i32, semente: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ semente.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// Ruído suave que se repete a cada `fx` × `fy` células (a imagem inteira).
fn ruido(p: Vec2, fx: i32, fy: i32, semente: u32) -> f32 {
    let q = p * Vec2::new(fx as f32, fy as f32);
    let i = q.floor();
    let f = q - i;
    let u = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let h = |dx: i32, dy: i32| {
        acaso(
            (i.x as i32 + dx).rem_euclid(fx),
            (i.y as i32 + dy).rem_euclid(fy),
            semente,
        )
    };
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(l(h(0, 0), h(1, 0), u.x), l(h(0, 1), h(1, 1), u.x), u.y)
}

fn fbm(p: Vec2, fx: i32, fy: i32, oitavas: u32, semente: u32) -> f32 {
    let (mut s, mut a, mut w) = (0.0, 0.5, 0.0);
    for o in 0..oitavas {
        s += a * ruido(p, fx << o, fy << o, semente + o);
        w += a;
        a *= 0.5;
    }
    s / w
}

/// Placas: distância até a fenda mais perto (0 na fenda) e o sorteio da placa. Repete na imagem.
fn placas(p: Vec2, fx: i32, fy: i32, semente: u32) -> (f32, f32) {
    let q = p * Vec2::new(fx as f32, fy as f32);
    let i = q.floor();
    let (mut d1, mut d2, mut id) = (9.0f32, 9.0f32, 0.0);
    for dy in -1..=1 {
        for dx in -1..=1 {
            let c = i + Vec2::new(dx as f32, dy as f32);
            let (cx, cy) = ((c.x as i32).rem_euclid(fx), (c.y as i32).rem_euclid(fy));
            let o = Vec2::new(acaso(cx, cy, semente), acaso(cx, cy, semente + 1));
            let d = (c + o * 0.8 + Vec2::splat(0.1) - q).length();
            if d < d1 {
                (d2, d1) = (d1, d);
                id = acaso(cx, cy, semente + 2);
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d2 - d1, id)
}

/// Altura (0..1) e mancha escura (0..1) da casca no ponto.
fn relevo_da_casca(especie: u32, p: Vec2) -> (f32, f32) {
    // deforma antes: nada fica alinhado
    let torce = |fx, fy, s| fbm(p, fx, fy, 3, s) - 0.5;
    match especie {
        // carvalho: cristas verticais que se juntam, sulcos fundos
        0 => {
            let q = p + Vec2::new(torce(4, 3, 11) * 0.22, torce(5, 5, 17) * 0.1);
            // sulcos onde o ruído esticado cruza o meio: serpenteiam e se juntam, sem fechar ladrilho
            let sulco = |fx, fy, s| (ruido(q, fx, fy, s) - 0.5).abs() * 2.0;
            let grosso = smooth(0.0, 0.42, sulco(13, 3, 21));
            let medio = smooth(0.0, 0.3, sulco(22, 6, 27));
            let id = ruido(q, 11, 7, 23);
            let crista = grosso * (0.72 + 0.28 * medio);
            let fino = fbm(p, 24, 10, 3, 31);
            ((crista * (0.62 + 0.2 * id) + fino * 0.3).min(1.0), 0.0)
        }
        // pinheiro: placas em escamas
        1 => {
            // alongadas para cima; a beirada treme em duas escalas e a fenda ora abre, ora quase some
            let q = p + Vec2::new(
                torce(5, 4, 41) * 0.16 + torce(19, 13, 44) * 0.05,
                torce(6, 3, 43) * 0.2 + torce(17, 15, 45) * 0.05,
            );
            let (d, id) = placas(q, 8, 3, 47);
            let (d2, id2) = placas(q + Vec2::new(0.31, 0.17), 15, 5, 57);
            let abre = 0.1 + 0.3 * fbm(p, 6, 5, 2, 59);
            // umas placas se partem em lascas menores, outras ficam inteiras
            let parte = smooth(0.45, 0.6, id);
            let placa = smooth(0.0, abre, d) * (1.0 - 0.45 * parte * (1.0 - smooth(0.0, 0.16, d2)));
            let lasca = fbm(p, 16, 9, 4, 53);
            let alto = 0.42 + 0.22 * id + 0.12 * id2;
            ((placa * alto + lasca * 0.34).min(1.0), 0.0)
        }
        // coqueiro: cicatriz de folha em volta do estipe, quatro por imagem, e rachas finas em pé
        CAMADA_ESTIPE => {
            let torto = 0.16 * torce(3, 4, 91) + 0.05 * torce(12, 4, 93);
            let y = (p.y * 4.0 + torto).rem_euclid(1.0);
            // sobe de uma vez na cicatriz e vai baixando até a seguinte
            let degrau = smooth(0.0, 0.1, y) * (1.0 - 0.38 * y);
            let racha = (ruido(p, 34, 5, 97) - 0.5).abs() * 2.0;
            let racha =
                1.0 - (1.0 - smooth(0.0, 0.16, racha)) * smooth(0.35, 0.7, ruido(p, 9, 6, 98));
            let fino = fbm(p, 28, 16, 3, 99);
            let vinco = (1.0 - smooth(0.0, 0.07, y)) + smooth(0.95, 1.0, y);
            let alto = degrau * (0.58 + 0.2 * racha) + 0.28 * fino;
            (alto.min(1.0), (vinco * 0.45 + (1.0 - racha) * 0.3).min(1.0))
        }
        // fibra trançada, também a pele fosca do coco
        CAMADA_FIBRA => {
            let q = p + Vec2::new(torce(4, 5, 101) * 0.08, 0.0);
            let fio = fbm(q, 40, 4, 3, 103);
            let mancha = smooth(0.62, 0.85, fbm(p, 5, 5, 3, 107));
            (0.42 + 0.45 * fio, mancha * 0.35)
        }
        CAMADA_LISA => {
            let fio = fbm(p, 22, 2, 3, 113);
            let leve = fbm(p, 4, 3, 3, 127);
            (0.5 + 0.22 * fio + 0.12 * leve, 0.0)
        }
        // bétula: lisa e clara, riscos deitados e fendas escuras
        _ => {
            let mut mancha = 0.0f32;
            for (fx, fy, s, corte) in [(5, 26, 61, 0.74), (3, 11, 67, 0.86)] {
                let q = Vec2::new(p.x + torce(4, 4, 71) * 0.05, p.y + torce(6, 6, 73) * 0.02);
                let (c, l) = (q.x * fx as f32, q.y * fy as f32);
                let (i, j) = (c.floor() as i32, l.floor() as i32);
                let h = |k: u32| acaso(i.rem_euclid(fx), j.rem_euclid(fy), s + k);
                if h(0) > corte {
                    let meia = 0.18 + 0.3 * h(1);
                    let dx = ((c - c.floor() - 0.5).abs() / meia).min(1.0);
                    let dy = (l - l.floor() - 0.5).abs() / (0.12 + 0.22 * h(2));
                    mancha = mancha.max(1.0 - smooth(0.6, 1.0, dx * dx + dy));
                }
            }
            let fenda = smooth(0.66, 0.8, fbm(p, 3, 4, 4, 79));
            let pele = 0.72 + 0.22 * fbm(p, 6, 40, 3, 83);
            let m = mancha.max(fenda * 0.9);
            (pele - 0.45 * m, m)
        }
    }
}

/// Altura, normal no plano (x, y) e mancha, com os níveis.
fn casca(especie: u32) -> Niveis {
    let n = LADO;
    let pontos: Vec<(f32, f32)> = (0..n * n)
        .map(|k| {
            let p = Vec2::new((k % n) as f32 + 0.5, (k / n) as f32 + 0.5) / n as f32;
            relevo_da_casca(especie, p)
        })
        .collect();
    let forca = [7.0, 5.0, 2.0, 4.5, 3.0, 1.6][especie as usize];
    let em = |x: usize, y: usize| pontos[(y % n) * n + x % n].0;
    let mut px: Vec<[f32; 4]> = (0..n * n)
        .map(|k| {
            let (x, y) = (k % n, k / n);
            let dx = em(x + 1, y) - em(x + n - 1, y);
            let dy = em(x, y + 1) - em(x, y + n - 1);
            let v = Vec3::new(-dx * forca, -dy * forca, 1.0).normalize();
            [pontos[k].0, v.x * 0.5 + 0.5, v.y * 0.5 + 0.5, pontos[k].1]
        })
        .collect();
    let (mut n, mut out) = (n, Vec::new());
    loop {
        out.push(
            px.iter()
                .flatten()
                .map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
                .collect(),
        );
        if n == 1 {
            return out;
        }
        let m = n / 2;
        px = (0..m * m)
            .map(|k| {
                let (x, y) = (k % m * 2, k / m * 2);
                std::array::from_fn(|c| {
                    (px[y * n + x][c]
                        + px[y * n + x + 1][c]
                        + px[(y + 1) * n + x][c]
                        + px[(y + 1) * n + x + 1][c])
                        * 0.25
                })
            })
            .collect();
        n = m;
    }
}

// ---------------------------------------------------------------- GPU

/// Entradas do grupo: ramos, casca e amostrador.
pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let imagem = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("render: árvores"),
        entries: &[
            imagem(0),
            imagem(1),
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

/// Textura de camadas na placa. As camadas chegam aos poucos: cada espécie só é desenhada quando aparece.
struct Imagem {
    tex: wgpu::Texture,
    vista: wgpu::TextureView,
    postas: Vec<bool>,
}

impl Imagem {
    fn nova(device: &wgpu::Device, camadas: u32, format: wgpu::TextureFormat) -> Self {
        let lado = LADO as u32;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("render: árvores"),
            size: wgpu::Extent3d {
                width: lado,
                height: lado,
                depth_or_array_layers: camadas,
            },
            mip_level_count: lado.ilog2() + 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let vista = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Self {
            tex,
            vista,
            postas: vec![false; camadas as usize],
        }
    }

    /// Sobe as camadas que já têm desenho e ainda não foram.
    fn completar(&mut self, queue: &wgpu::Queue, desenhos: &[OnceLock<Niveis>]) {
        for (z, posta) in self.postas.iter_mut().enumerate() {
            let Some(niveis) = desenhos[z].get().filter(|_| !*posta) else {
                continue;
            };
            *posta = true;
            for (k, dados) in niveis.iter().enumerate() {
                let l = LADO as u32 >> k;
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.tex,
                        mip_level: k as u32,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: z as u32,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    dados,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(l * 4),
                        rows_per_image: Some(l),
                    },
                    wgpu::Extent3d {
                        width: l,
                        height: l,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
    }
}

/// Grupo das árvores na placa. Nasce no primeiro quadro que tem árvore.
#[derive(Default)]
pub(crate) struct ArvoresGpu {
    grupo: Option<(u16, wgpu::BindGroup)>,
    imagens: Option<[Imagem; 2]>,
}

impl ArvoresGpu {
    pub(crate) fn garantir(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        anisotropia: u16,
    ) {
        // sem arbusto na cena, as camadas deles nem ocupam memória da placa
        let precisa = if FOLHAS[CAMADA_ARBUSTOS as usize..]
            .iter()
            .any(|f| f.get().is_some())
        {
            CAMADAS_DE_FOLHA
        } else {
            CAMADA_ARBUSTOS
        };
        if (self.imagens.as_ref()).is_none_or(|i| i[0].postas.len() < precisa as usize) {
            self.imagens = Some([
                Imagem::nova(device, precisa, wgpu::TextureFormat::Rgba8UnormSrgb),
                Imagem::nova(device, CASCAS, wgpu::TextureFormat::Rgba8Unorm),
            ]);
            self.grupo = None;
        }
        let Some([folhas, casca]) = &mut self.imagens else {
            return;
        };
        folhas.completar(queue, &FOLHAS);
        casca.completar(queue, &CASCA);
        if self.grupo.as_ref().is_some_and(|g| g.0 == anisotropia) {
            return;
        }
        let amostrador = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("render: árvores"),
            // a casca dá a volta no tronco; os ramos têm a borda vazia
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: anisotropia.clamp(1, 16),
            ..Default::default()
        });
        let entries = [
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&folhas.vista),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&casca.vista),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(&amostrador),
            },
        ];
        let grupo = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("render: árvores"),
            layout,
            entries: &entries,
        });
        self.grupo = Some((anisotropia, grupo));
    }

    pub(crate) fn grupo(&self) -> Option<&wgpu::BindGroup> {
        self.grupo.as_ref().map(|g| &g.1)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// A copa não pode ralear nem sumir ao longe: cada nível recorta a mesma área.
    #[test]
    fn niveis_guardam_a_area_da_folha() {
        for (camada, n) in (0..CAMADAS_DE_FOLHA).map(|k| (k, folha(k))) {
            let area = |v: &Vec<u8>| {
                v.chunks(4).filter(|p| p[3] >= 128).count() as f32 / (v.len() / 4) as f32
            };
            let cheia = area(&n[0]);
            // a folha do arbusto pode ser uma agulha
            let menor = if camada < CAMADA_ARBUSTOS { 0.15 } else { 0.08 };
            assert!(
                (menor..0.75).contains(&cheia),
                "camada {camada}: área {cheia}"
            );
            for k in &n[1..6] {
                assert!(
                    (area(k) - cheia).abs() < 0.06,
                    "camada {camada}: {} de {cheia}",
                    area(k)
                );
            }
        }
    }

    /// Quanto demora criar as texturas de cada espécie; nada disto roda na thread do quadro.
    #[test]
    #[ignore = "medida"]
    fn tempo_de_criar() {
        for e in ESPECIES {
            let t = std::time::Instant::now();
            preparar_especies(&[e]);
            println!("{e:?}: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Cada camada é de uma espécie só, e a cena pede apenas as das espécies que cita.
    #[test]
    fn cada_especie_tem_as_suas_camadas() {
        let mut todas: Vec<u32> = ESPECIES.iter().flat_map(|&e| camadas(e).0).collect();
        todas.sort_unstable();
        assert!(todas.into_iter().eq(0..CAMADAS_DE_FOLHA));
        let c = |t: &str| especies_citadas(t);
        assert_eq!(c(r#"tipo: "arvore", params: {}"#), [TreeSpecies::Carvalho]);
        assert_eq!(c(r#""especie": "Azaleia""#), [TreeSpecies::Azaleia]);
        assert_eq!(c(r#"tipo: "mata""#), ESPECIES[..3]);
    }

    /// Grava as texturas para olhar: `EVENGIA_TEXTURAS=<pasta>`.
    #[test]
    fn grava_texturas() {
        let Ok(pasta) = std::env::var("EVENGIA_TEXTURAS") else {
            return;
        };
        preparar_especies(&ESPECIES);
        for (nome, camadas) in [("folha", &FOLHAS[..]), ("casca", &CASCA[..])] {
            for (k, c) in camadas.iter().filter_map(OnceLock::get).enumerate() {
                let img = crate::RgbaImage::from_raw(LADO as u32, LADO as u32, c[0].clone());
                let png = crate::gpu::encode_png(&img.expect("tamanho")).expect("png");
                std::fs::write(format!("{pasta}/{nome}-{k}.png"), png).expect("gravar");
            }
        }
    }
}
