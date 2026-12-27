//! Ligações entre duas peças que se tocam, a partir dos pares de partículas em contato e das
//! propriedades do ligante ([`LiganteDef`]).
//!
//! Cada ligação é uma restrição de distância (papel `Ligante`) com comprimento de repouso igual
//! à distância no spawn. A **resistência** vira rigidez + deformação de ruptura:
//! `F_ruptura = k × deformação × comprimento`, logo `k = F_ruptura / (deformação × comprimento)`
//! (convertido para a rigidez 0..1 do asset por [`rigidez_de_k`]).
//!
//! - **Junta** (argamassa, cimento, cola, barro): uma ligação normal por par em contato, com a
//!   força de tração da área do par (`tração × (r_a + r_b)²`), e diagonais cruzando a junta entre
//!   pares vizinhos (uma por par de pares adjacentes), que levam o cisalhamento
//!   (`cisalhamento × área / diagonais / cos 45°`). Comprimida, a junta não quebra no solver
//!   (o contato leva a carga); o esmagamento é conferido pelo `materials`.
//! - **Pontos** (prego, parafuso, cavilha, amarração): `n` pontos espalhados pela área de
//!   contato (amostragem do mais distante); em cada um uma ligação normal com a força de
//!   arrancamento e duas cruzadas com a de corte.

use crate::asset::AssetParticle;
use glam::Vec3;
use materials::LiganteDef;

/// Ligação a criar (índices do asset).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LigacaoCriada {
    /// Partícula A.
    pub a: u32,
    /// Partícula B.
    pub b: u32,
    /// Rigidez 0..1 do asset.
    pub rigidez: f32,
    /// Deformação de ruptura por tração.
    pub deformacao: f32,
}

/// Rigidez 0..1 do asset para uma constante elástica `k` (N/m), inversa de
/// [`crate::stiffness_to_compliance`] (`k = 10^(1 + 7 s)`), limitada abaixo de 1 (1 = rígida).
pub fn rigidez_de_k(k: f32) -> f32 {
    if k.is_nan() || k <= 0.0 {
        return 0.0;
    }
    ((k.log10() - 1.0) / 7.0).clamp(0.0, 0.999)
}

/// Uma ligação com força de ruptura `f` (N) e comprimento `l` (m).
fn criar(a: u32, b: u32, f: f32, l: f32, def: &LiganteDef) -> LigacaoCriada {
    // a amarração é uma volta de corda em torno das duas peças: quem estica é a volta, pi vezes a distância entre
    // os centros, e não a distância
    let volta = if def.tipo == materials::TipoLigante::Amarracao {
        std::f32::consts::PI
    } else {
        1.0
    };
    let eps = (def.deformacao_ruptura * volta).clamp(1e-3, 1.0);
    let k = f.max(1e-3) / (eps * l.max(1e-4));
    LigacaoCriada {
        a,
        b,
        rigidez: rigidez_de_k(k),
        deformacao: eps,
    }
}

const COS45: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Junta contínua pela área de contato.
pub fn junta(
    parts: &[AssetParticle],
    pares: &[(u32, u32, f32)],
    def: &LiganteDef,
) -> Vec<LigacaoCriada> {
    let mut out = Vec::with_capacity(pares.len() * 2);
    if pares.is_empty() {
        return out;
    }
    let pos = |i: u32| parts[i as usize].pos;
    let rad = |i: u32| parts[i as usize].radius;
    let mut area_total = 0.0f32;
    for &(a, b, d) in pares {
        let s = rad(a) + rad(b);
        let area = s * s;
        area_total += area;
        out.push(criar(a, b, def.tracao * area, d, def));
    }
    // diagonais entre pares vizinhos (uma por par de pares)
    let mut diag: Vec<(u32, u32, f32)> = Vec::new();
    for (k1, &(a1, b1, _)) in pares.iter().enumerate() {
        for &(a2, b2, _) in &pares[k1 + 1..] {
            if a1 == a2 || b1 == b2 {
                continue;
            }
            let viz_a = (pos(a1) - pos(a2)).length() <= 2.0 * rad(a1) * 1.05;
            let viz_b = (pos(b1) - pos(b2)).length() <= 2.0 * rad(b1) * 1.05;
            if viz_a && viz_b {
                let l = (pos(a1) - pos(b2)).length();
                diag.push((a1, b2, l));
            }
        }
    }
    if !diag.is_empty() {
        let f = def.cisalhamento * area_total / (diag.len() as f32 * COS45);
        for (a, b, l) in diag {
            out.push(criar(a, b, f, l, def));
        }
    }
    out
}

/// Ligação em `n` pontos da área de contato (prego, parafuso, cavilha, amarração). `faixa_a` e
/// `faixa_b` são as partículas das duas peças (para as ligações cruzadas).
pub fn pontos(
    parts: &[AssetParticle],
    pares: &[(u32, u32, f32)],
    faixa_a: &std::ops::Range<u32>,
    faixa_b: &std::ops::Range<u32>,
    n: u32,
    def: &LiganteDef,
) -> Vec<LigacaoCriada> {
    let mut out = Vec::new();
    if pares.is_empty() {
        return out;
    }
    let pos = |i: u32| parts[i as usize].pos;
    let meio = |k: usize| (pos(pares[k].0) + pos(pares[k].1)) * 0.5;
    let centro: Vec3 = (0..pares.len()).map(meio).sum::<Vec3>() / pares.len() as f32;
    // amostragem do mais distante: 1 ponto = o mais central; senão começa no mais afastado
    let mut escolhidos: Vec<usize> = Vec::new();
    let primeiro = if n == 1 {
        (0..pares.len())
            .min_by(|&x, &y| {
                (meio(x) - centro)
                    .length_squared()
                    .total_cmp(&(meio(y) - centro).length_squared())
                    .then(x.cmp(&y))
            })
            .unwrap_or(0)
    } else {
        (0..pares.len())
            .max_by(|&x, &y| {
                (meio(x) - centro)
                    .length_squared()
                    .total_cmp(&(meio(y) - centro).length_squared())
                    .then(y.cmp(&x))
            })
            .unwrap_or(0)
    };
    escolhidos.push(primeiro);
    while (escolhidos.len() as u32) < n.min(pares.len() as u32) {
        let mut melhor = None;
        let mut melhor_d = -1.0f32;
        for k in 0..pares.len() {
            if escolhidos.contains(&k) {
                continue;
            }
            let d = escolhidos
                .iter()
                .map(|&e| (meio(k) - meio(e)).length_squared())
                .fold(f32::INFINITY, f32::min);
            if d > melhor_d {
                melhor_d = d;
                melhor = Some(k);
            }
        }
        match melhor {
            Some(k) => escolhidos.push(k),
            None => break,
        }
    }
    escolhidos.sort_unstable();
    let mais_perto = |faixa: &std::ops::Range<u32>, exceto: u32, alvo: Vec3| -> Option<u32> {
        faixa.clone().filter(|&i| i != exceto).min_by(|&x, &y| {
            (pos(x) - alvo)
                .length_squared()
                .total_cmp(&(pos(y) - alvo).length_squared())
                .then(x.cmp(&y))
        })
    };
    let f_corte = def.cisalhamento / (2.0 * COS45);
    for k in escolhidos {
        let (a, b, d) = pares[k];
        out.push(criar(a, b, def.tracao, d, def));
        if let Some(a2) = mais_perto(faixa_a, a, pos(b)) {
            out.push(criar(a2, b, f_corte, (pos(a2) - pos(b)).length(), def));
        }
        if let Some(b2) = mais_perto(faixa_b, b, pos(a)) {
            out.push(criar(a, b2, f_corte, (pos(a) - pos(b2)).length(), def));
        }
    }
    out
}
