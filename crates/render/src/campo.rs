//! Campo de densidade de um bloco de líquido ou material solto, junto dos sólidos.
//!
//! A soma dos núcleos cai perto de uma parede porque não há partículas dentro dela, e a superfície
//! encolheria e arredondaria ali. Aqui o campo é corrigido pela parte do núcleo que está fora do
//! sólido e continua **para dentro** dele com o valor da face: a superfície entra na parede e no chão,
//! e quem corta a linha do encontro é a profundidade do sólido. Depois a superfície livre é nivelada na
//! horizontal, onde ela já é quase plana; jatos e bordas ficam como estão.

use crate::scene::SurfaceVertex;
use crate::surface::{SurfaceParams, mc_field_range};
use glam::Vec3;
use rayon::prelude::*;
use sim_core::{Aabb, Collider, StaticCollider};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

pub(crate) mod colunas;
use colunas::Colunas;

/// Um ponto do material.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Amostra {
    pub p: Vec3,
    pub r: f32,
    /// Metade do comprimento do fio, na direção do movimento (zero = gota redonda).
    pub fio: Vec3,
    /// Material seco em grãos: em monte, a encosta não passa do ângulo de repouso.
    pub seca: bool,
    /// Água e o que corre como ela: rasa num piso, espalha-se em película. A lama guarda o monte dela.
    pub rala: bool,
}

/// Até onde o campo continua para dentro de um sólido, em células.
const DENTRO: f32 = 2.6;

/// Quanto o campo cresce rente ao sólido (alcance do filme na margem).
const FILME: f32 = 1.5;

/// Passadas do nivelamento.
const PASSADAS: usize = 2;

/// Células de folga em volta da caixa: gradiente, nivelamento e continuação.
pub(crate) const FOLGA_CELULAS: usize = 1 + PASSADAS + 3;

/// Folga na horizontal, com o que a beira e as fendas olham em volta.
pub(crate) const FOLGA_BEIRA: usize = FOLGA_CELULAS + RASO + 2;

/// Parte do núcleo poly6 no lado livre de um plano a `u` = distância / raio do núcleo.
fn parte_livre(u: f32) -> f32 {
    if u >= 1.0 {
        return 1.0;
    }
    if u <= -1.0 {
        return 0.0;
    }
    let q = u * u;
    let s = u * (1.0 + q * (-4.0 / 3.0 + q * (6.0 / 5.0 + q * (-4.0 / 7.0 + q / 9.0))));
    (0.5 + s * 315.0 / 256.0).clamp(0.0, 1.0)
}

/// Sólido com a caixa dele pronta: a maioria dos pontos nem o alcança.
#[derive(Clone, Copy)]
pub(crate) struct Perto<'a> {
    forma: &'a Collider,
    min: Vec3,
    max: Vec3,
}

impl<'a> Perto<'a> {
    fn novo(forma: &'a Collider) -> Self {
        let sem_fim = Vec3::splat(f32::MAX);
        let (min, max) = match forma {
            // o chão continua para baixo do ponto mais baixo do mapa, e a caixa dele custaria ler tudo
            Collider::Heightfield(h) => {
                let e = h.cell * Vec3::new(h.nx as f32, 0.0, h.nz as f32);
                let m = Vec3::splat(h.cell);
                let (a, b) = (h.origin - m, h.origin + e + m);
                (a.with_y(f32::MIN), b.with_y(f32::MAX))
            }
            Collider::Plane { .. } => (-sem_fim, sem_fim),
            s => {
                let b = s.aabb();
                (b.min, b.max)
            }
        };
        Self { forma, min, max }
    }

    /// Terreno ou plano: por dentro dele não se chega a outro lado.
    fn e_chao(&self) -> bool {
        matches!(
            self.forma,
            Collider::Heightfield(_) | Collider::Plane { .. }
        )
    }

    /// Com certeza a mais de `margem` do ponto.
    fn longe(&self, p: Vec3, margem: f32) -> bool {
        let m = Vec3::splat(margem);
        p.cmplt(self.min - m).any() || p.cmpgt(self.max + m).any() || self.forma.out_of_reach(p)
    }

    fn signed_distance(&self, p: Vec3) -> (f32, Vec3) {
        self.forma.signed_distance(p)
    }

    /// Onde `p + u·t`, com `t` de 0 a `ate`, entra numa caixa (`ate` se passa ao largo). Só caixas: o resto dá
    /// `None`.
    fn entrada(&self, p: Vec3, u: Vec3, ate: f32) -> Option<f32> {
        let Collider::Box {
            center,
            half,
            rotation,
        } = self.forma
        else {
            return None;
        };
        let volta = rotation.conjugate();
        let (p, u) = (volta * (p - *center), volta * u);
        let (mut a, mut b) = (0f32, ate);
        for e in 0..3 {
            if u[e].abs() < 1e-9 {
                if p[e].abs() > half[e] {
                    return Some(ate);
                }
                continue;
            }
            let (x, y) = ((-half[e] - p[e]) / u[e], (half[e] - p[e]) / u[e]);
            (a, b) = (a.max(x.min(y)), b.min(x.max(y)));
        }
        Some(if a <= b { a } else { ate })
    }
}

/// Sólidos que tocam a caixa.
fn perto(solidos: &[StaticCollider], a: Vec3, b: Vec3) -> Vec<Perto<'_>> {
    solidos
        .iter()
        .map(|s| Perto::novo(&s.shape))
        .filter(|s| s.min.cmple(b).all() && s.max.cmpge(a).all())
        .collect()
}

/// Distância e normal do sólido mais perto, e a parte do núcleo que está fora de todos.
fn solido_em(solidos: &[Perto<'_>], x: Vec3, h: f32, margem: f32) -> (f32, Vec3, f32) {
    let (mut d, mut n) = (f32::INFINITY, Vec3::Y);
    // paredes em ângulo multiplicam; pedaços do mesmo chão, não
    let mut faces: [(Vec3, f32); 3] = [(Vec3::ZERO, 1.0); 3];
    let mut quantas = 0;
    for s in solidos {
        if s.longe(x, margem) {
            continue;
        }
        let (di, ni) = s.signed_distance(x);
        if di < d {
            (d, n) = (di, ni);
        }
        if di >= h {
            continue;
        }
        let livre = parte_livre(di / h);
        match faces[..quantas].iter_mut().find(|f| f.0.dot(ni) > 0.6) {
            Some(f) => f.1 = f.1.min(livre),
            None if quantas < 3 => {
                faces[quantas] = (ni, livre);
                quantas += 1;
            }
            None => {}
        }
    }
    (d, n, faces.iter().map(|f| f.1).product())
}

struct Grade {
    n: [usize; 3],
    /// Célula global da primeira de dentro (depois da folga).
    c0: [i32; 3],
    /// Célula global da primeira de todas.
    primeira: [i32; 3],
    origem: Vec3,
    cell: f32,
    /// Colunas que a malha pedida usa; `None` = todas.
    usadas: Option<Usadas>,
}

/// Com a água saindo por coluna, o campo só desenha uma faixa dela.
struct Usadas {
    /// Onde o valor final aparece na malha ou na normal.
    fim: Vec<bool>,
    /// E tudo o que essas colunas ainda olham em volta.
    meio: Vec<bool>,
}

/// Colunas em volta das desenhadas de que sai o valor final (canto, normal, filme na parede) e o que ele olha em
/// volta (nivelamento e beira).
const VOLTA_FIM: usize = 3;
const VOLTA_MEIO: usize = 8;

/// Cresce o conjunto `n` colunas para cada lado.
fn crescer(v: &[bool], nx: usize, nz: usize, n: usize) -> Vec<bool> {
    let mut a = vec![false; v.len()];
    for z in 0..nz {
        for x in (0..nx).filter(|x| v[z * nx + x]) {
            a[z * nx + x.saturating_sub(n)..z * nx + (x + n + 1).min(nx)].fill(true);
        }
    }
    let mut b = vec![false; v.len()];
    for z in 0..nz {
        for y in z.saturating_sub(n)..(z + n + 1).min(nz) {
            for x in 0..nx {
                b[y * nx + x] |= a[z * nx + x];
            }
        }
    }
    b
}

impl Grade {
    fn no_fim(&self, i: usize) -> bool {
        self.usadas.as_ref().is_none_or(|u| u.fim[i])
    }

    fn no_meio(&self, i: usize) -> bool {
        self.usadas.as_ref().is_none_or(|u| u.meio[i])
    }

    fn em(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }

    fn ponto(&self, x: usize, y: usize, z: usize) -> Vec3 {
        // pelo índice global: blocos vizinhos leem o mesmo ponto, até o último bit
        let k = |e: usize, i: usize| (self.primeira[e] + i as i32) as f32 * self.cell;
        Vec3::new(k(0, x), k(1, y), k(2, z))
    }

    /// Leitura trilinear.
    fn ler(&self, c: &[f32], p: Vec3) -> f32 {
        let q = (p - self.origem) / self.cell;
        let teto = Vec3::new(
            self.n[0] as f32 - 1.001,
            self.n[1] as f32 - 1.001,
            self.n[2] as f32 - 1.001,
        );
        let q = q.clamp(Vec3::ZERO, teto);
        let b = q.floor();
        let f = q - b;
        let (x, y, z) = (b.x as usize, b.y as usize, b.z as usize);
        let l = |y: usize, z: usize| {
            let i = self.em(x, y, z);
            c[i] + (c[i + 1] - c[i]) * f.x
        };
        let p = |z: usize| l(y, z) + (l(y + 1, z) - l(y, z)) * f.y;
        p(z) + (p(z + 1) - p(z)) * f.z
    }
}

/// Soma dos núcleos em cada ponto.
fn somar(g: &Grade, pontos: &[Amostra], h: f32) -> Vec<f32> {
    let [nx, ny, nz] = g.n;
    let h2 = h * h;
    let wnorm = 315.0 / (64.0 * std::f32::consts::PI * h * h * h);
    let mut dens = vec![0f32; nx * ny * nz];
    let eixo_x: Vec<f32> = (0..nx).map(|x| g.ponto(x, 0, 0).x).collect();
    for a in pontos.iter().filter(|a| a.p.is_finite()) {
        let r = a.r.max(1e-5);
        let vol = 8.0 * r * r * r * wnorm;
        let faixa = |c: f32, o: f32, m: usize| {
            let a = ((c - h - o) / g.cell).ceil().max(0.0);
            let b = ((c + h - o) / g.cell).floor().min(m as f32 - 1.0);
            let b = (b + 1.0).max(0.0) as usize;
            (a as usize).min(b)..b
        };
        let fx = faixa(a.p.x, g.origem.x, nx);
        for iz in faixa(a.p.z, g.origem.z, nz) {
            for iy in faixa(a.p.y, g.origem.y, ny) {
                let d = g.ponto(0, iy, iz) - a.p;
                let (y2, z2) = (d.y * d.y, d.z * d.z);
                if y2 + z2 >= h2 {
                    continue;
                }
                let linha = g.em(0, iy, iz);
                let celulas = &mut dens[linha + fx.start..linha + fx.end];
                for (c, x) in celulas.iter_mut().zip(&eixo_x[fx.clone()]) {
                    let dx = x - a.p.x;
                    let q = dx * dx + y2 + z2;
                    // sem desvio: o laço vai em blocos de oito
                    let s = (1.0 - q / h2).max(0.0);
                    *c += vol * s * s * s;
                }
            }
        }
    }
    dens
}

/// Entre estas densidades em volta a gota de lama no chão deixa de ser uma mancha só dela.
const MANCHA: (f32, f32) = (0.36, 0.48);

/// O mesmo para a gota de água, que troca de uma vez: a película já esconde a troca.
const MANCHA_RALA: f32 = 0.42;

/// Gotas soltas e fios aparecem mesmo sem vizinhas; a gota parada sozinha no chão é uma mancha rasa,
/// não uma esfera. `soma` = o campo só dos núcleos.
fn miolos(g: &Grade, pontos: &[Amostra], soma: &[f32], dens: &mut [f32], solidos: &[Perto<'_>]) {
    let [nx, ny, nz] = g.n;
    let mut miolo = vec![0f32; dens.len()];
    for a in pontos.iter().filter(|a| a.p.is_finite()) {
        let q = ((a.p - g.origem) / g.cell).round().max(Vec3::ZERO);
        if !g.no_meio((q.z as usize).min(nz - 1) * nx + (q.x as usize).min(nx - 1)) {
            continue;
        }
        let r = a.r.max(1e-5);
        // no meio das outras quem dá a forma é a soma: o miolo só deixaria a água com bolinhas
        let vizinhanca = g.ler(soma, a.p);
        let peso = 1.0 - ((vizinhanca - 0.4) / 0.2).clamp(0.0, 1.0);
        if peso <= 0.0 {
            continue;
        }
        // sozinha, a soma no centro dela é só o próprio núcleo (perto de 0,27)
        let limite = if a.rala { MANCHA_RALA } else { MANCHA.1 };
        let chao = (a.fio == Vec3::ZERO && vizinhanca < limite)
            .then(|| solido_em(solidos, a.p, r, 1.7 * r))
            .filter(|(d, _, _)| *d < 1.6 * r);
        // a mancha vira miolo aos poucos enquanto as outras chegam: num limiar seco, a gota da beira que fica em
        // cima dele criaria e apagaria uma língua de material a cada quadro
        let solta = if a.rala {
            0.0
        } else {
            degrau(MANCHA.0, MANCHA.1, vizinhanca)
        };
        let formas = match chao {
            Some(_) => [(chao, peso * (1.0 - solta)), (None, peso * solta)],
            None => [(None, peso), (None, 0.0)],
        };
        for (chao, peso) in formas.into_iter().filter(|(_, peso)| *peso > 0.0) {
            // perto de um sólido só, basta olhar o lado da face; com mais, o caminho até o ponto
            let em_volta: Vec<&Perto<'_>> = match chao {
                Some(_) => (solidos.iter().filter(|s| !s.longe(a.p, 4.5 * r))).collect(),
                None => Vec::new(),
            };
            let so_chao = g.usadas.is_some() && em_volta.iter().all(|s| s.e_chao());
            let largo = 1.9 * r;
            let longo = a.fio.length();
            // o fio afina para guardar o volume
            let grosso = 0.9 * r / (1.0 + longo / r).sqrt();
            let ab2 = (4.0 * longo * longo).max(1e-12);
            let lim = if chao.is_some() {
                1.8 * largo + r
            } else {
                longo + 1.8 * grosso
            };
            let faixa = |c: f32, o: f32, m: usize| {
                let a = ((c - lim - o) / g.cell).ceil().max(0.0);
                let b = ((c + lim - o) / g.cell).floor().min(m as f32 - 1.0);
                (a as usize)..((b + 1.0).max(0.0) as usize)
            };
            for iz in faixa(a.p.z, g.origem.z, nz) {
                for iy in faixa(a.p.y, g.origem.y, ny) {
                    let linha = g.em(0, iy, iz);
                    for ix in faixa(a.p.x, g.origem.x, nx) {
                        let d = g.ponto(ix, iy, iz) - a.p;
                        let t = ((d + a.fio).dot(2.0 * a.fio) / ab2).clamp(0.0, 1.0);
                        let e = if let Some((alto, n, _)) = chao {
                            let q = d + n * alto;
                            let acima = q.dot(n);
                            let lado = (q - n * acima).length() / largo;
                            let sobe = acima.max(0.0) / (0.3 * r).max(0.5 * g.cell);
                            let e = lado.hypot(sobe);
                            // a mancha entra no sólido, mas não sai do outro lado de uma parede fina
                            if e >= 1.8
                                || (!so_chao
                                    && (acima < -0.25 * g.cell || em_volta.len() > 1)
                                    && do_outro_lado(&em_volta, a.p, d, g.cell))
                            {
                                continue;
                            }
                            e
                        } else {
                            (d + a.fio - 2.0 * a.fio * t).length() / grosso
                        };
                        // meio na superfície do fio, zero a 1,8 raio dele
                        let v = (0.5 + (1.0 - e) * 0.625).clamp(0.0, 1.0);
                        let c = &mut miolo[linha + ix];
                        *c = c.max(v * peso);
                    }
                }
            }
        }
    }
    dens.iter_mut().zip(miolo).for_each(|(d, m)| *d = d.max(m));
}

/// Indo de `de` por `ate`, entra num sólido e torna a sair.
fn do_outro_lado(solidos: &[&Perto<'_>], de: Vec3, ate: Vec3, cell: f32) -> bool {
    let fino = solidos
        .iter()
        .map(|s| (s.max - s.min).min_element())
        .fold(f32::MAX, f32::min);
    let passos = (ate.length() / (0.4 * cell).min(0.4 * fino).max(0.002)).ceil() as u32;
    let mut entrou = false;
    for k in 1..=passos {
        let q = de + ate * (k as f32 / passos as f32);
        let dentro = solidos
            .iter()
            .any(|s| !s.longe(q, 0.0) && s.signed_distance(q).0 < 0.0);
        if entrou && !dentro {
            return true;
        }
        entrou |= dentro;
    }
    false
}

/// Corrige a queda junto dos sólidos e continua o campo para dentro deles.
fn encostar(g: &Grade, dens: &mut [f32], solidos: &[Perto<'_>], h: f32) {
    let [nx, ny, _] = g.n;
    let cru = dens.to_vec();
    // a marcha não pode pular por cima do sólido mais fino
    let fino = solidos
        .iter()
        .map(|s| (s.max - s.min).min_element())
        .fold(f32::MAX, f32::min);
    let passo = (0.4 * g.cell).min(0.4 * fino).max(0.002);
    // cada linha só olha os sólidos que ela alcança; cada ponto, na marcha, os que ele alcança
    let dentro: Vec<Vec<(usize, Vec3)>> = (dens.par_chunks_mut(nx * ny).enumerate())
        .map(|(iz, fatia)| {
            let (mut da_linha, mut do_ponto) = (Vec::new(), Vec::new());
            let mut dentro = Vec::new();
            for iy in 0..ny {
                let (a, b) = (g.ponto(0, iy, iz), g.ponto(nx - 1, iy, iz));
                let m = Vec3::splat(h);
                da_linha.clear();
                da_linha.extend(
                    (solidos.iter().copied())
                        .filter(|s| (a - m).cmple(s.max).all() && (b + m).cmpge(s.min).all()),
                );
                if da_linha.is_empty() {
                    continue;
                }
                let solidos = &da_linha[..];
                for ix in 0..nx {
                    let i = g.em(ix, iy, iz);
                    if cru[i] <= 0.0 || !g.no_meio(iz * nx + ix) {
                        continue;
                    }
                    let x = g.ponto(ix, iy, iz);
                    let (d, n, livre) = solido_em(solidos, x, h, h);
                    if d >= h {
                        continue;
                    }
                    // rente ao sólido a camada vai mais longe e em cunha: a margem afina até o chão em vez
                    // de terminar num lábio da altura de uma partícula
                    let rente = (1.0 - d.max(0.0) / (0.6 * h)).clamp(0.0, 1.0);
                    // só em piso: na parede ele faria a água subir por ela
                    let rente = rente * ((n.y - 0.3) / 0.4).clamp(0.0, 1.0);
                    fatia[i - iz * nx * ny] = cru[i] / livre.max(0.2) * (1.0 + FILME * rente);
                    if d < 0.0 {
                        if d > -DENTRO * g.cell {
                            // valor a três quartos de célula para fora da face
                            dentro.push((i, x + n * (0.75 * g.cell - d)));
                        } else {
                            fatia[i - iz * nx * ny] = 0.0;
                        }
                    } else if d < h * 0.6 {
                        do_ponto.clear();
                        do_ponto.extend(
                            (solidos.iter().copied())
                                .filter(|s| !s.longe(x, h * 0.6 + g.cell + 2.0 * passo)),
                        );
                        // com as colunas, o chão sozinho dispensa a marcha
                        let so_chao = g.usadas.is_some() && do_ponto.iter().all(Perto::e_chao);
                        if !so_chao
                            && do_ponto.iter().filter(|s| !s.longe(x, h * 0.6)).any(|s| {
                                // cada um dos que estão perto: junto do pé de uma parede o mais perto é o piso
                                let (d, n) = s.signed_distance(x);
                                d < h * 0.6
                                    && atravessa(g, &cru, [ix, iy, iz], x, (d, n), &do_ponto, passo)
                            })
                        {
                            // o material está do outro lado de uma parede fina
                            fatia[i - iz * nx * ny] = 0.0;
                        }
                    }
                }
            }
            dentro
        })
        .collect();
    let fora = dens.to_vec();
    for (i, p) in dentro.into_iter().flatten() {
        dens[i] = g.ler(&fora, p);
    }
}

/// Andando para onde o material aumenta, bate num sólido antes de chegar nele. Se o material engrossa
/// no caminho e já afinou ao chegar ao sólido, ele está deste lado: é a camada apoiada no piso.
fn atravessa(
    g: &Grade,
    c: &[f32],
    [x, y, z]: [usize; 3],
    p: Vec3,
    (d, n): (f32, Vec3),
    solidos: &[Perto<'_>],
    passo: f32,
) -> bool {
    let v = |x: usize, y: usize, z: usize| c[g.em(x, y, z)];
    let [nx, ny, nz] = g.n;
    let grad = Vec3::new(
        v((x + 1).min(nx - 1), y, z) - v(x.saturating_sub(1), y, z),
        v(x, (y + 1).min(ny - 1), z) - v(x, y.saturating_sub(1), z),
        v(x, y, (z + 1).min(nz - 1)) - v(x, y, z.saturating_sub(1)),
    );
    let dir = grad.normalize_or_zero();
    if dir == Vec3::ZERO || dir.dot(n) > -0.05 {
        return false;
    }
    let (mut maior, mut ultimo) = (0f32, 0f32);
    let ate = d + g.cell;
    let mut t = passo;
    while t <= ate {
        let q = p + dir * t;
        if solidos
            .iter()
            .any(|s| !s.longe(q, 0.0) && s.signed_distance(q).0 < 0.0)
        {
            return ultimo >= 0.98 * maior;
        }
        ultimo = g.ler(c, q);
        maior = maior.max(ultimo);
        t += passo;
    }
    false
}

/// Nivela na horizontal onde a diferença é pequena: some o relevo das partículas, ficam as ondas, os
/// jatos e as bordas.
fn nivelar(g: &Grade, dens: &mut [f32]) {
    let [nx, ny, nz] = g.n;
    let mut a = dens.to_vec();
    let mut b = dens.to_vec();
    for _ in 0..PASSADAS {
        for iz in 0..nz {
            for iy in 0..ny {
                let l = g.em(0, iy, iz);
                for ix in 1..nx - 1 {
                    b[l + ix] = (a[l + ix - 1] + 2.0 * a[l + ix] + a[l + ix + 1]) * 0.25;
                }
            }
        }
        for iz in 1..nz - 1 {
            for iy in 0..ny {
                for ix in 0..nx {
                    let i = g.em(ix, iy, iz);
                    let v = nx * ny;
                    a[i] = (b[i - v] + 2.0 * b[i] + b[i + v]) * 0.25;
                }
            }
        }
    }
    for (d, m) in dens.iter_mut().zip(a) {
        let t = ((m - *d).abs() - 0.14) / 0.16;
        *d = m + (*d - m) * t.clamp(0.0, 1.0);
    }
}

/// Grade global (múltiplos de `cell_size`) da parte da caixa que tem material perto, com `folga`
/// células em volta: blocos vizinhos calculam os mesmos valores na emenda.
fn grade_da_caixa(
    pontos: &[Amostra],
    params: &SurfaceParams,
    min: Vec3,
    max: Vec3,
    alcance: f32,
    folga: [usize; 3],
) -> Option<Grade> {
    let cell = params.cell_size.max(1e-4);
    let mut b = Aabb::EMPTY;
    for a in pontos.iter().filter(|a| a.p.is_finite()) {
        b.grow(a.p - a.fio.abs());
        b.grow(a.p + a.fio.abs());
    }
    if b.min.x > b.max.x {
        return None;
    }
    let sobra = Vec3::splat(alcance + cell);
    let (min, max) = (min.max(b.min - sobra), max.min(b.max + sobra));
    if min.cmpge(max).any() {
        return None;
    }
    let (c0, c1) = ((min / cell).floor(), (max / cell).floor());
    let passo = (c1 - c0).to_array();
    let n: [usize; 3] = std::array::from_fn(|e| passo[e] as usize + 1 + 2 * folga[e]);
    (n.iter().product::<usize>() <= params.max_grid_points.max(1000)).then(|| Grade {
        n,
        c0: c0.as_ivec3().to_array(),
        primeira: std::array::from_fn(|e| c0[e] as i32 - folga[e] as i32),
        origem: (c0 - Vec3::from_array(folga.map(|f| f as f32))) * cell,
        cell,
        usadas: None,
    })
}

fn solidos_da_grade<'a>(g: &Grade, solidos: &'a [StaticCollider], h: f32) -> Vec<Perto<'a>> {
    let fim = g.ponto(g.n[0] - 1, g.n[1] - 1, g.n[2] - 1);
    perto(solidos, g.origem - Vec3::splat(h), fim + Vec3::splat(h))
}

/// Campo de uma caixa de blocos, de onde sai a malha de cada um. Um campo só para blocos vizinhos evita
/// refazer, em cada um, a folga que é o miolo do outro.
pub(crate) struct Campo {
    g: Grade,
    dens: Vec<f32>,
    folga: [usize; 3],
    /// Células do campo quando o resto sai por coluna.
    so: Option<Vec<bool>>,
    /// Quanto cada coluna é a borda que acaba no chão, de 0 a 1 (vazio = não há borda).
    beira: Vec<f32>,
}

impl Campo {
    /// Quanto `p` está na borda que acaba no chão, de 0 a 1.
    pub(crate) fn beira_em(&self, p: Vec3) -> f32 {
        if self.beira.is_empty() {
            return 0.0;
        }
        let [nx, _, nz] = self.g.n;
        let q = ((p - self.g.origem) / self.g.cell).max(Vec3::ZERO);
        let (x, z) = ((q.x as usize).min(nx - 2), (q.z as usize).min(nz - 2));
        let (u, v) = ((q.x - x as f32).min(1.0), (q.z - z as f32).min(1.0));
        let em = |x: usize, z: usize| self.beira[z * nx + x];
        let a = em(x, z) + (em(x + 1, z) - em(x, z)) * u;
        let b = em(x, z + 1) + (em(x + 1, z + 1) - em(x, z + 1)) * u;
        a + (b - a) * v
    }

    /// Malha das células globais em `[de, ate)`.
    pub(crate) fn malha(
        &self,
        de: [i32; 3],
        ate: [i32; 3],
        params: &SurfaceParams,
    ) -> (Vec<SurfaceVertex>, Vec<u32>) {
        let g = &self.g;
        let faixa: [(usize, usize); 3] = std::array::from_fn(|e| {
            let ultima = (g.n[e] - 1 - 2 * self.folga[e]) as i32;
            let em = |x: i32| self.folga[e] + (x - g.c0[e]).clamp(0, ultima) as usize;
            (em(de[e]), em(ate[e]))
        });
        if faixa.iter().any(|(a, b)| a >= b) {
            return (Vec::new(), Vec::new());
        }
        mc_field_range(
            &self.dens,
            g.n,
            g.origem,
            g.cell,
            params.iso,
            faixa,
            self.so.as_deref(),
        )
    }
}

/// Onde a forma dos sólidos mudou de uma lista para a outra; `None` = em toda parte.
pub(crate) fn onde_mudou(velha: &[StaticCollider], nova: &[StaticCollider]) -> Option<Vec<Aabb>> {
    /// Lado do pedaço de mapa de alturas, em células: uma pegada não junta a margem inteira.
    const PEDACO: usize = 8;
    const MAIS: usize = 256;
    let igual = |a: &StaticCollider, b: &StaticCollider| a.shape == b.shape;
    let ini = (velha.iter().zip(nova))
        .take_while(|(a, b)| igual(a, b))
        .count();
    let (velha, nova) = (&velha[ini..], &nova[ini..]);
    let fim = (velha.iter().rev().zip(nova.iter().rev()))
        .take_while(|(a, b)| igual(a, b))
        .count();
    let (velha, nova) = (&velha[..velha.len() - fim], &nova[..nova.len() - fim]);
    let mut caixas = Vec::new();
    let mut por = |c: &Collider| -> Option<()> {
        if matches!(c, Collider::Plane { .. }) {
            return None;
        }
        caixas.push(c.aabb());
        Some(())
    };
    let pares = velha.len() == nova.len();
    let mut pedacos = Vec::new();
    for (i, a) in velha.iter().enumerate() {
        let b = nova.get(i).filter(|_| pares);
        if b.is_some_and(|b| igual(a, b)) {
            continue;
        }
        if let (Collider::Heightfield(p), Some(Collider::Heightfield(q))) =
            (&a.shape, b.map(|b| &b.shape))
            && (p.origin, p.cell, p.nx, p.nz) == (q.origin, q.cell, q.nx, q.nz)
            && p.heights.len() == q.heights.len()
            && p.nx > 0
        {
            let nx = p.nx as usize;
            let mut meus: std::collections::BTreeMap<(usize, usize), Aabb> = Default::default();
            for (k, _) in
                (p.heights.iter().zip(&q.heights).enumerate()).filter(|(_, (a, b))| a != b)
            {
                let (x, z) = (k % nx, k / nx);
                let o = p.origin + Vec3::new(x as f32, 0.0, z as f32) * p.cell;
                // a altura vale até a amostra vizinha, e a normal olha meia célula além
                let m = Vec3::splat(1.6 * p.cell).with_y(f32::MAX);
                let c = meus.entry((z / PEDACO, x / PEDACO)).or_insert(Aabb::EMPTY);
                c.grow(o.with_y(0.0) - m);
                c.grow(o.with_y(0.0) + m);
            }
            pedacos.extend(meus.into_values());
            continue;
        }
        por(&a.shape)?;
        if let Some(b) = b {
            por(&b.shape)?;
        }
    }
    if !pares {
        nova.iter().try_for_each(|b| por(&b.shape))?;
    }
    caixas.append(&mut pedacos);
    (caixas.len() <= MAIS).then_some(caixas)
}

/// Direções em que se olha até a parede: as da volta, e entre elas as das gotas.
const FINOS: usize = 48;

/// Até onde se vai pelo chão em volta de uma coluna.
#[derive(Clone)]
struct Vista {
    /// Altura do piso e raio da água, nos passos em que são arredondados.
    piso: i32,
    raio: i32,
    /// Por direção, m; `NAN` = ainda não olhada.
    ate: [f32; FINOS],
    vez: u32,
}

/// As vistas das colunas, de uma tarefa para a outra: o chão não muda, e marchar nele é o que mais custa na água
/// rasa sobre terreno. O valor depende só da coluna, nunca de quando foi olhada: blocos vizinhos leem o mesmo.
#[derive(Default)]
pub(crate) struct Vistas {
    faixas: [Mutex<HashMap<(i32, i32), Vista>>; 32],
    vez: u32,
    /// Sem memória nem arredondamento, uma marcha por gota: a conta de referência.
    #[cfg(test)]
    exata: bool,
    /// A película como ela é sem as colunas: nada guardado, e a gota atrás de uma lombada sai de uma vez.
    pub(crate) de_sempre: bool,
}

impl Vistas {
    /// Colunas guardadas (uns 25 MB).
    const MAIOR: usize = 120_000;
    /// Tarefas sem uso até uma coluna ser largada: a água saiu dali ou saiu de vista.
    const IDADE: u32 = 256;

    fn guarda(&self) -> bool {
        #[cfg(test)]
        if self.exata {
            return false;
        }
        !self.de_sempre
    }

    fn faixa(&self, k: (i32, i32)) -> std::sync::MutexGuard<'_, HashMap<(i32, i32), Vista>> {
        let i = (k.1 as u32 ^ (k.0 as u32 >> 3)) as usize % self.faixas.len();
        self.faixas[i]
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// O chão ou o tamanho da célula mudou.
    pub(crate) fn esquecer(&mut self) {
        *self = Self::default();
    }

    /// Antes de cada tarefa: larga o que não se usa há [`Vistas::IDADE`] tarefas e, passando do limite, tudo o que
    /// a última não usou.
    pub(crate) fn virar(&mut self) {
        let vez = self.vez;
        self.vez = vez.wrapping_add(1);
        let cheia = self.guardadas() > Self::MAIOR;
        if !cheia && !vez.is_multiple_of(64) {
            return;
        }
        let idade = if cheia { 0 } else { Self::IDADE };
        for m in &mut self.faixas {
            let m = m.get_mut().unwrap_or_else(PoisonError::into_inner);
            m.retain(|_, v| vez.wrapping_sub(v.vez) <= idade);
        }
    }

    /// O chão mudou só dentro destas caixas: saem as colunas de onde se enxerga alguma.
    pub(crate) fn esquecer_em(&mut self, caixas: &[Aabb], cell: f32) {
        for m in &mut self.faixas {
            let m = m.get_mut().unwrap_or_else(PoisonError::into_inner);
            m.retain(|(x, z), v| {
                let (x, z) = (*x as f32 * cell, *z as f32 * cell);
                let l = (ESPALHA * 0.01 * v.raio as f32 + 1.0) * cell;
                !(caixas.iter()).any(|b| {
                    x + l >= b.min.x && x - l <= b.max.x && z + l >= b.min.z && z - l <= b.max.z
                })
            });
        }
    }

    /// Quantas colunas estão guardadas.
    pub(crate) fn guardadas(&mut self) -> usize {
        self.faixas
            .iter_mut()
            .map(|m| m.get_mut().unwrap_or_else(PoisonError::into_inner).len())
            .sum()
    }
}

/// Campo do líquido nas células com o canto mínimo em `[min, max)`. `pontos` traz também os vizinhos
/// da caixa.
pub(crate) fn campo_do_liquido(
    pontos: &[Amostra],
    params: &SurfaceParams,
    min: Vec3,
    max: Vec3,
    solidos: &[StaticCollider],
    vistas: &Vistas,
    colunas: Option<&Colunas>,
) -> Option<Campo> {
    let h = params.kernel_radius.max(1e-4);
    // na vertical, o piso da camada rasa tem de caber na grade
    let mut folga = [FOLGA_BEIRA; 3];
    if colunas.is_some() {
        // o alcance já desce até o piso, e quem olha longe em volta só olha na horizontal
        folga[1] = FOLGA_CELULAS;
    }
    let maior = pontos.iter().map(|a| a.r).fold(0.0, f32::max);
    let alcance = (h + params.cell_size * RASO as f32).max(ESPALHA * maior + params.cell_size);
    let mut g = grade_da_caixa(pontos, params, min, max, alcance, folga)?;
    if let Some(c) = colunas {
        let (nx, nz) = (g.n[0], g.n[2]);
        let campo = c.do_campo(g.primeira[0], g.primeira[2], nx, nz);
        let fim = crescer(&campo, nx, nz, VOLTA_FIM);
        let meio = crescer(&fim, nx, nz, VOLTA_MEIO);
        g.usadas = Some(Usadas { fim, meio });
    }
    let soma = somar(&g, pontos, h);
    let mut dens = soma.clone();
    let vizinhos = solidos_da_grade(&g, solidos, h);
    if !vizinhos.is_empty() {
        encostar(&g, &mut dens, &vizinhos, h);
    }
    miolos(&g, pontos, &soma, &mut dens, &vizinhos);
    nivelar(&g, &mut dens);
    if !vizinhos.is_empty() {
        let lama = colunas_de_lama(&g, pontos, h);
        rasar(&g, &mut dens, &vizinhos, params.iso, &lama);
        espalhar(&g, &mut dens, &soma, pontos, &vizinhos, params.iso, vistas);
    }
    let so = colunas.map(|c| c.deitar_no_campo(&g, &mut dens, params.iso));
    Some(Campo {
        g,
        dens,
        folga,
        so,
        beira: Vec::new(),
    })
}

/// Malha de uma gota longe de todo o resto: a mesma forma que ela teria no campo.
pub(crate) fn malha_da_gota(a: &Amostra, params: &SurfaceParams) -> (Vec<SurfaceVertex>, Vec<u32>) {
    /// Além de qualquer célula do mundo.
    const TUDO: i32 = 1 << 28;
    let folga = [FOLGA_CELULAS; 3];
    let (pontos, longe) = (std::slice::from_ref(a), Vec3::splat(f32::MAX));
    let Some(g) = grade_da_caixa(pontos, params, -longe, longe, 1.8 * a.r, folga) else {
        return Default::default();
    };
    let soma = somar(&g, pontos, params.kernel_radius.max(1e-4));
    let mut dens = soma.clone();
    miolos(&g, pontos, &soma, &mut dens, &[]);
    nivelar(&g, &mut dens);
    let campo = Campo {
        g,
        dens,
        folga,
        so: None,
        beira: Vec::new(),
    };
    campo.malha([-TUDO; 3], [TUDO; 3], params)
}

/// Raio em que a água rasa de uma partícula se espalha no piso, em raios dela.
pub(crate) const ESPALHA: f32 = 6.0;

/// Quanto, em raios da gota, o chão pode tapar do caminho até ela antes de ela deixar de contar.
const SOME: f32 = 0.6;

/// Fundura, em raios, a partir da qual a água dá o nível para a margem, e em que ele vale por inteiro.
const FUNDURA: (f32, f32) = (2.4, 3.2);

/// Distâncias, em raios, em que a margem procura o nível.
const LONGES: [f32; 3] = [5.0, 4.0, 3.0];

/// Quanto o piso de normal `n` é barranco, de 0 (até 3 graus) a 1 (de 11 graus em diante).
fn inclinado(n: Vec3) -> f32 {
    degrau(0.05, 0.2, n.x.hypot(n.z) / n.y.max(1e-3))
}

/// O nível da água funda que se alcança de uma coluna de piso `chao`, e quanto ele vale. `ate` = até onde se vai em
/// cada direção sem cruzar sólido, em partes de [`ESPALHA`] raios. `ler` dá o topo, a fundura, em raios, e a
/// confiança, de 0 a 1, da coluna a tantas colunas de distância.
fn nivel_da_margem(
    ate: &[f32],
    chao: f32,
    raio: f32,
    cell: f32,
    ler: impl Fn(i32, i32) -> Option<(f32, f32, f32)>,
) -> Option<(f32, f32)> {
    let (mut p, mut m, mut m2) = (0.0, 0.0, 0.0);
    let n = ate.len() as f32;
    for (k, ate) in ate.iter().enumerate() {
        let (a, b) = (k as f32 / n * std::f32::consts::TAU).sin_cos();
        for longe in LONGES {
            // o último raio antes de um sólido entra aos poucos
            let livre = (ate * ESPALHA - longe).clamp(0.0, 1.0);
            if livre <= 0.0 {
                continue;
            }
            let l = longe * raio / cell;
            let Some((t, funda, vale)) = ler((b * l).round() as i32, (a * l).round() as i32) else {
                continue;
            };
            if t <= chao {
                continue;
            }
            let y = t - chao;
            let acima = (y / (0.3 * raio)).min(1.0);
            let w = livre * vale * acima * (1.0 - (longe / 7.5).powi(2));
            let w = w * degrau(FUNDURA.0, FUNDURA.1, funda);
            (p, m, m2) = (p + w, m + w * y, m2 + w * y * y);
        }
    }
    if p <= 0.0 {
        return None;
    }
    // água que desce o barranco não tem nível: as alturas em volta discordam
    let (m, m2) = (m / p, m2 / p);
    let desvio = (m2 - m * m).max(0.0).sqrt() / raio;
    Some((
        chao + m,
        degrau(0.0, 0.5, p) * (1.0 - degrau(0.5, 1.0, desvio)),
    ))
}

/// Quanto a película de altura `alvo` e espessura `espessura` sobe até o `nivel`. Contra a margem faltam uns três raios, ou
/// três espessuras; onde a água acaba longe dela falta mais, e a superfície desce ao chão com o que resta.
fn subir(alvo: f32, nivel: f32, espessura: f32, raio: f32) -> f32 {
    (nivel - alvo).min(3.2 * raio).min(3.0 * espessura)
}

/// Partícula de água perto do piso.
struct Pousada {
    p: Vec3,
    r: f32,
    /// Altura e normal do piso embaixo dela.
    chao: f32,
    n: Vec3,
    /// Volume que conta na película, e se é ralo.
    vol: f32,
    rala: bool,
}

impl Pousada {
    /// Altura do piso dela prolongado até `d` na horizontal.
    fn piso_em(&self, d: Vec3) -> f32 {
        self.chao - (self.n.x * d.x + self.n.z * d.z) / self.n.y
    }

    /// Espessura que ela põe a `d2` (quadrado da distância na horizontal), m.
    fn espessura(&self, d2: f32) -> f32 {
        let alcance = ESPALHA * self.r;
        let s = 1.0 - d2 / (alcance * alcance);
        if s <= 0.0 {
            return 0.0;
        }
        self.vol * 4.0 / (std::f32::consts::PI * alcance * alcance) * s * s * s
    }
}

/// A água rasa vira uma película: em cada coluna a altura é o volume que as partículas em volta põem ali.
/// Uma camada cheia fica com a espessura dela, plana; gotas vizinhas se unem numa mancha baixa; e a beira
/// acaba no chão. A água funda, a que cai e a lama ficam como estão.
fn espalhar(
    g: &Grade,
    dens: &mut [f32],
    soma: &[f32],
    pontos: &[Amostra],
    solidos: &[Perto<'_>],
    iso: f32,
    vistas: &Vistas,
) {
    let [nx, ny, nz] = g.n;
    let passo = 0.5 * g.cell;
    // distância ao sólido mais perto, até `lim`
    let dist = |q: Vec3, lim: f32| {
        (solidos.iter())
            .filter(|s| !s.longe(q, lim))
            .map(|s| s.signed_distance(q))
            .fold((lim, Vec3::Y), |a, b| if b.0 < a.0 { b } else { a })
    };
    // piso entre `y` e `y - fundo`: a marcha pula o que a distância garante livre
    let piso = |q: Vec3, fundo: f32| -> Option<(f32, Vec3)> {
        let lim = fundo + g.cell;
        let (mut y, (mut d, _)) = (q.y, dist(q, lim));
        if d < 0.0 {
            return None;
        }
        let fim = q.y - fundo;
        while y > fim {
            let desce = d.max(passo);
            let (e, n) = dist(q.with_y(y - desce), lim);
            if e < 0.0 {
                return (n.y > 0.6).then(|| (y - desce * d / (d - e).max(1e-6), n));
            }
            (y, d) = (y - desce, e);
        }
        None
    };
    // o material de baixo de cada coluna: onde começa e onde acaba
    let trechos: Vec<Option<(f32, f32)>> = (0..nx * nz)
        .map(|i| {
            let v = |y: usize| dens[g.em(i % nx, y, i / nx)];
            let a = (0..ny).find(|y| v(*y) >= iso)?;
            let b = (a..ny).find(|y| v(*y) < iso).unwrap_or(ny);
            let y = |k: f32| g.origem.y + k * g.cell;
            if b == ny {
                return Some((y(a as f32), y(ny as f32 + 100.0)));
            }
            let (c, d) = (v(b - 1), v(b));
            let topo = b as f32 - 1.0 + (c - iso) / (c - d).max(1e-6);
            Some((y(a as f32), y(topo)))
        })
        .collect();
    let fim = g.ponto(nx - 1, ny - 1, nz - 1);
    let mut pousadas: Vec<Pousada> = Vec::new();
    for a in pontos.iter().filter(|a| a.p.is_finite()) {
        if a.p.cmplt(g.origem).any() || a.p.cmpgt(fim).any() {
            continue;
        }
        let r = a.r.max(1e-5);
        let q = ((a.p - g.origem) / g.cell).round();
        // no meio da água funda nada muda
        let coluna = (q.z as usize).min(nz - 1) * nx + (q.x as usize).min(nx - 1);
        if trechos[coluna].is_some_and(|(b, t)| t - b > 7.5 * r && a.p.y < t) {
            continue;
        }
        let Some((chao, n)) = piso(a.p, 7.0 * r) else {
            continue;
        };
        let alto = (a.p.y - chao) / r;
        // acima da primeira camada só conta a que tem água embaixo: a que ainda cai, não
        let cheio = g.ler(soma, a.p.with_y(0.5 * (a.p.y + chao)));
        let apoio = (1.0 - degrau(1.6, 2.6, alto)).max(degrau(0.2, 0.45, cheio));
        let vol = 8.0 * r * r * r * apoio * (1.0 - degrau(5.5, 7.0, alto));
        if vol > 0.0 {
            pousadas.push(Pousada {
                p: a.p,
                r,
                chao,
                n,
                vol,
                rala: a.rala,
            });
        }
    }
    if !pousadas.iter().any(|q| q.rala) {
        return;
    }
    #[derive(Clone, Copy)]
    struct Soma {
        esp: f32,
        rala: f32,
        raio: f32,
        min: f32,
        max: f32,
    }
    const NADA: Soma = Soma {
        esp: 0.0,
        rala: 0.0,
        raio: 0.0,
        min: f32::MAX,
        max: f32::MIN,
    };
    let juntar = |s: &mut Soma, q: &Pousada, d: Vec3, peso: f32| {
        let e = q.espessura(d.x * d.x + d.z * d.z) * peso;
        if e > 0.0 {
            let y = q.piso_em(d);
            s.esp += e;
            s.rala += if q.rala { e } else { 0.0 };
            s.raio += e * q.r;
            (s.min, s.max) = (s.min.min(y), s.max.max(y));
        }
    };
    let mut somas = vec![NADA; nx * nz];
    for q in &pousadas {
        let alcance = ESPALHA * q.r;
        let faixa = |c: f32, o: f32, m: usize| {
            let a = ((c - alcance - o) / g.cell).ceil().max(0.0);
            let b = ((c + alcance - o) / g.cell).floor().min(m as f32 - 1.0);
            (a as usize)..((b + 1.0).max(0.0) as usize)
        };
        for z in faixa(q.p.z, g.origem.z, nz) {
            for x in faixa(q.p.x, g.origem.x, nx) {
                juntar(&mut somas[z * nx + x], q, g.ponto(x, 0, z) - q.p, 1.0);
            }
        }
    }
    // quais alcançam cada pedaço de 8 x 8 colunas, na ordem de sempre: a soma não muda
    const PEDACO: usize = 8;
    let pedacos_x = nx.div_ceil(PEDACO);
    let mut por_pedaco: Vec<Vec<u32>> = vec![Vec::new(); pedacos_x * nz.div_ceil(PEDACO)];
    for (k, q) in pousadas.iter().enumerate() {
        let alcance = ESPALHA * q.r + g.cell;
        let faixa = |c: f32, o: f32, m: usize| {
            let v = |d: f32| ((c + d - o) / g.cell).clamp(0.0, m as f32 - 1.0) as usize / PEDACO;
            v(-alcance)..=v(alcance)
        };
        for z in faixa(q.p.z, g.origem.z, nz) {
            for x in faixa(q.p.x, g.origem.x, nx) {
                por_pedaco[z * pedacos_x + x].push(k as u32);
            }
        }
    }
    const RAIOS: usize = 16;
    let maior = pousadas.iter().map(|q| q.r).fold(0.0, f32::max);
    // a soma das gotas passa por parede fina: a altura perto dela é também a da água do outro lado
    let finas: Vec<&Perto<'_>> = (solidos.iter())
        .filter(|s| (s.max - s.min).with_y(f32::MAX).min_element() < 2.5 * g.cell)
        .collect();
    // topo, fundura em raios e confiança de cada coluna de água, para a margem inclinada tirar dela o nível
    // só onde uma película em barranco pode olhar
    let mut perguntam = vec![false; nx * nz];
    for q in pousadas.iter().filter(|q| q.rala && inclinado(q.n) > 0.0) {
        let p = ((q.p - g.origem) / g.cell).round();
        perguntam[(p.z as usize).min(nz - 1) * nx + (p.x as usize).min(nx - 1)] = true;
    }
    let longe = ((ESPALHA + LONGES[0]) * maior / g.cell).ceil() as usize + 1;
    let perguntam = if perguntam.contains(&true) {
        crescer(&perguntam, nx, nz, longe)
    } else {
        perguntam
    };
    let fundas: Vec<Option<(f32, f32, f32)>> = (trechos.par_iter().enumerate())
        .with_min_len(nx)
        .map(|(i, trecho)| {
            let (b, t) = trecho.filter(|(_, t)| perguntam[i] && g.no_meio(i) && *t <= fim.y)?;
            let c = g.ponto(i % nx, 0, i / nx).with_y(t);
            if dist(c, g.cell).0 < 0.0 {
                return None;
            }
            // com tanta água embaixo o piso não importa: o material do campo só passa dele por um núcleo
            let funda = if t - b > (FUNDURA.1 + 4.0) * maior {
                FUNDURA.1
            } else {
                piso(c, FUNDURA.1 * maior).map_or(FUNDURA.1, |(y, _)| (t - y) / maior)
            };
            let c = c - Vec3::Y * maior;
            let longe = (finas.iter())
                .filter(|s| !s.longe(c, 3.0 * maior))
                .map(|s| s.signed_distance(c).0)
                .fold(f32::MAX, f32::min);
            Some((t, funda, degrau(2.0, 3.0, longe / maior)))
        })
        .collect();
    // o filme de uma coluna, [topo, fundo, quanto vale], e até onde ele manda
    let coluna = |i: usize, mut s: Soma| -> Option<([f32; 3], f32)> {
        let (x, z) = (i % nx, i / nx);
        let c = g.ponto(x, 0, z);
        let raio = s.raio / s.esp;
        let folga = 1.2 * raio;
        let (chao, n) = piso(c.with_y(s.max + folga), s.max - s.min + 2.0 * folga)?;
        let trecho = trechos[i];
        let pousado = trecho.filter(|(b, _)| *b - chao < 1.5 * g.cell);
        let funda = pousado.map_or(0.0, |(_, t)| t - chao) / raio;
        let rasa = 1.0 - degrau(4.0, 6.5, funda);
        if rasa <= 0.0 {
            return None;
        }
        // parede, degrau ou outro piso por perto: conta só o que se alcança pelo chão, e a parte da volta
        // que a parede tapa não rouba altura
        let alcance = ESPALHA * raio;
        let em_pe = c.with_y(chao + 0.5 * raio);
        let mut livres = [1.0; RAIOS];
        // o próprio piso não tapa nada, e marchar rente a ele daria passos miúdos
        let paredes: Vec<&Perto<'_>> = (solidos.iter())
            .filter(|s| !s.longe(em_pe, alcance))
            .filter(|s| {
                let (d, n) = s.signed_distance(em_pe);
                d < alcance && n.y < 0.95
            })
            .collect();
        if !paredes.is_empty() || s.max - s.min > folga {
            // contra caixa a conta é direta; contra o resto, marcha
            let caixa = |s: &Perto<'_>| matches!(s.forma, Collider::Box { .. });
            let redondas = !paredes.iter().all(|s| caixa(s));
            // na marcha, a altura e o raio são arredondados: a mesma coluna dá sempre a mesma vista
            let (alto, largo) = (0.02 * g.cell, 0.01 * g.cell);
            let (k_piso, k_raio) = ((chao / alto).round(), (raio / largo).round().max(1.0));
            let guarda = redondas && vistas.guarda();
            let (em_pe, raio, alcance) = if guarda {
                let r = k_raio * largo;
                (c.with_y(k_piso * alto + 0.5 * r), r, ESPALHA * r)
            } else {
                (em_pe, raio, alcance)
            };
            let chave = (g.primeira[0] + x as i32, g.primeira[2] + z as i32);
            let mut vista = Vista {
                piso: k_piso as i32,
                raio: k_raio as i32,
                ate: [f32::NAN; FINOS],
                vez: vistas.vez,
            };
            let mut nova = false;
            if guarda
                && let Some(v) = vistas.faixa(chave).get_mut(&chave)
                && (v.piso, v.raio) == (vista.piso, vista.raio)
            {
                v.vez = vistas.vez;
                vista.ate = v.ate;
            }
            let ate_parede = |q: Vec3| {
                (paredes.iter())
                    .filter(|s| !caixa(s))
                    .map(|s| s.signed_distance(q).0)
                    .fold(alcance, f32::min)
            };
            // até onde se vai rente ao piso, na direção `u`
            let livre = |u: Vec3, ate: f32| {
                let u = Vec3::new(u.x, -(n.x * u.x + n.z * u.z) / n.y, u.z);
                let ate = (paredes.iter())
                    .filter_map(|s| s.entrada(em_pe, u, ate))
                    .fold(ate, f32::min);
                if !redondas {
                    return ate;
                }
                let (mut t, mut antes) = (0.0, (0.0, 1.0));
                loop {
                    let d = ate_parede(em_pe + u * t);
                    if d < 0.0 {
                        let (t0, d0) = antes;
                        return (t0 + (t - t0) * d0 / (d0 - d)).min(ate);
                    }
                    if t >= ate {
                        return ate;
                    }
                    antes = (t, d);
                    t = (t + (0.7 * d).max(0.1 * raio)).min(ate);
                }
            };
            let rumo = |k: usize, n: usize| {
                let (a, b) = (k as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
                livre(Vec3::new(b, 0.0, a), alcance)
            };
            let mut fino = |k: usize| {
                if vista.ate[k].is_nan() {
                    vista.ate[k] = rumo(k, FINOS);
                    nova = true;
                }
                vista.ate[k]
            };
            let ate: [f32; RAIOS] = std::array::from_fn(|k| {
                if guarda {
                    fino(k * (FINOS / RAIOS))
                } else {
                    rumo(k, RAIOS)
                }
            });
            livres = ate.map(|t| t / alcance);
            let menor = ate.iter().copied().fold(f32::MAX, f32::min);
            let volta = ate
                .iter()
                .map(|t| 1.0 - (1.0 - (t / alcance).powi(2)).max(0.0).powi(4))
                .sum::<f32>()
                / RAIOS as f32;
            let mut perto = NADA;
            for k in &por_pedaco[z / PEDACO * pedacos_x + x / PEDACO] {
                let q = &pousadas[*k as usize];
                let d = c - q.p;
                let l = d.x * d.x + d.z * d.z;
                if l >= (ESPALHA * q.r).powi(2) || (q.piso_em(d) - chao).abs() > folga {
                    continue;
                }
                let l = l.sqrt();
                let mut peso = 1.0;
                if l > menor {
                    let k = (-d.z).atan2(-d.x) / std::f32::consts::TAU * RAIOS as f32;
                    let k = k.rem_euclid(RAIOS as f32);
                    let (a, b) = (k as usize % RAIOS, (k as usize + 1) % RAIOS);
                    if l > ate[a].min(ate[b]) {
                        let chega = if guarda {
                            let k = k * (FINOS / RAIOS) as f32;
                            let (a, b) = (k as usize % FINOS, (k as usize + 1) % FINOS);
                            let (a, b) = (fino(a), fino(b));
                            let meio = a + (b - a) * k.fract();
                            // junto de uma quina, ou por pouco: a conta certa
                            if g.usadas.is_none()
                                && ((a - b).abs() > g.cell || (meio - l).abs() < 0.3 * g.cell)
                            {
                                livre(-d.with_y(0.0) / l, l)
                            } else {
                                meio
                            }
                        } else {
                            livre(-d.with_y(0.0) / l, l)
                        };
                        if vistas.de_sempre {
                            if chega < l {
                                continue;
                            }
                            juntar(&mut perto, q, d, 1.0);
                            continue;
                        }
                        // a que some atrás de uma lombada sai aos poucos: contar ou não contar faria a beira pular.
                        // O meio dela nunca está tão perto do outro lado de uma parede
                        peso = 1.0 - ((l - chega) / (SOME * q.r)).clamp(0.0, 1.0);
                        if peso <= 0.0 {
                            continue;
                        }
                    }
                }
                juntar(&mut perto, q, d, peso);
            }
            if nova {
                vistas.faixa(chave).insert(chave, vista);
            }
            s = perto;
            let volta = volta.max(0.2);
            s.esp /= volta;
            s.rala /= volta;
            if s.esp <= 0.0 {
                return None;
            }
        }
        let quanto = rasa * degrau(0.3, 0.7, s.rala / s.esp);
        if quanto <= 0.0 {
            return None;
        }
        // onde quase não há água o chão aparece, com recorte irregular
        let n_piso = n;
        let n = |lado: f32| manchas(c.x / (lado * raio), c.z / (lado * raio));
        let fina = 1.0 - degrau(0.5, 1.4, s.esp / raio);
        let falha = 0.9 * fina * (0.6 * n(4.0) + 0.4 * n(1.9));
        let mut alvo = chao + s.esp * (1.0 - falha) - 0.03 * raio;
        // no barranco a espessura não dá o nível: ela é menor de um lado e maior do outro
        let ladeira = inclinado(n_piso);
        if ladeira > 0.0 {
            let ler = |dx: i32, dz: i32| {
                let (x, z) = (x as i32 + dx, z as i32 + dz);
                let dentro = x >= 0 && z >= 0 && x < nx as i32 && z < nz as i32;
                dentro.then(|| fundas[z as usize * nx + x as usize])?
            };
            if let Some((y, vale)) = nivel_da_margem(&livres, chao, raio, g.cell, ler) {
                alvo += ladeira * vale * subir(alvo, y, s.esp, raio);
            }
        }
        let teto = match (pousado, trecho) {
            (Some((_, t)), _) => t.max(alvo) + 2.0 * g.cell,
            // o que passa por cima fica
            (None, Some((b, _))) => b - 0.5 * g.cell,
            _ => alvo + 2.0 * g.cell,
        };
        let base = (1..=5)
            .map(|k| chao - passo * k as f32)
            .take_while(|y| dist(c.with_y(*y), g.cell).0 < 0.0)
            .last()
            .unwrap_or(chao);
        Some(([alvo, base, quanto], teto))
    };
    let filme: Vec<Option<([f32; 3], f32)>> = (somas.par_iter().enumerate())
        .with_min_len(nx)
        .map(|(i, s)| {
            (s.rala > 0.0 && g.no_fim(i))
                .then(|| coluna(i, *s))
                .flatten()
        })
        .collect();
    for (i, f) in filme.iter().enumerate() {
        if let Some((f, teto)) = *f {
            deitar(g, dens, (i % nx, i / nx), f, teto, iso);
        }
    }
    // o filme encosta na parede: entra uma coluna nela, senão a malha acaba até uma célula antes
    for i in (0..nx * nz).filter(|i| filme[*i].is_none()) {
        let (x, z) = (i % nx, i / nx);
        let (mut s, mut n) = ([0.0f32; 3], 0.0);
        for vz in z.saturating_sub(1)..(z + 2).min(nz) {
            for vx in x.saturating_sub(1)..(x + 2).min(nx) {
                if let Some(([a, b, q], _)) = filme[vz * nx + vx] {
                    s = [s[0] + a, s[1] + b, s[2] + q];
                    n += 1.0;
                }
            }
        }
        let s = s.map(|v| v / n);
        if n > 0.0 && dist(g.ponto(x, 0, z).with_y(s[0]), g.cell).0 < 0.0 {
            deitar(g, dens, (x, z), s, s[0] + 2.0 * g.cell, iso);
        }
    }
}

/// Põe numa coluna o filme `[topo, fundo, quanto vale]`, até a altura `teto`.
fn deitar(
    g: &Grade,
    dens: &mut [f32],
    (x, z): (usize, usize),
    [topo, base, quanto]: [f32; 3],
    teto: f32,
    iso: f32,
) {
    for iy in 0..g.n[1] {
        let y = g.origem.y + iy as f32 * g.cell;
        if y > teto {
            break;
        }
        let i = g.em(x, iy, z);
        let rampa = (iso + 0.5 * (topo - y).min(y - base) / g.cell).clamp(0.0, 1.2);
        dens[i] += (rampa - dens[i]) * quanto;
    }
}

/// Até onde a beira afina, em células, para cada lado da margem.
const RASO: usize = 3;

/// Vão, em células, até o qual duas camadas de lama são uma só, e a partir do qual são duas.
const VAO: (f32, f32) = (2.0, 4.0);

/// Camada mais funda que isto, em células, guarda a frente dela.
const FUNDO_RASO: f32 = 8.0;

/// Ruído suave de 0 a 1, fixo no mundo: blocos vizinhos leem o mesmo valor.
fn manchas(x: f32, z: f32) -> f32 {
    let (bx, bz) = (x.floor(), z.floor());
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v) = (s(x - bx), s(z - bz));
    let canto = |dx: i32, dz: i32| {
        let mut h = (bx as i32 + dx).wrapping_mul(0x27d4_eb2d) as u32
            ^ ((bz as i32 + dz).wrapping_mul(0x1656_67b1) as u32).rotate_left(15);
        h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca77);
        h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae3d);
        (h >> 16) as f32 / 65535.0
    };
    let a = canto(0, 0) + (canto(1, 0) - canto(0, 0)) * u;
    let b = canto(0, 1) + (canto(1, 1) - canto(0, 1)) * u;
    a + (b - a) * v
}

fn degrau(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// O que há numa coluna da grade, rente ao piso.
#[derive(Clone, Copy, PartialEq)]
enum Coluna {
    /// Material, com a altura do topo da camada de baixo.
    Molhada(f32),
    Seca,
    /// Dentro de uma parede: não conta como margem.
    Parede,
}

/// Quantas colunas molhadas e secas há até cada canto: diz de uma vez se há alguma em volta.
struct Contagem {
    soma: Vec<[u32; 2]>,
    nx: usize,
    nz: usize,
}

impl Contagem {
    fn nova(cols: &[Coluna], nx: usize, nz: usize) -> Self {
        let mut soma = vec![[0u32; 2]; (nx + 1) * (nz + 1)];
        for z in 0..nz {
            let mut linha = [0u32; 2];
            for x in 0..nx {
                match cols[z * nx + x] {
                    Coluna::Molhada(_) => linha[0] += 1,
                    Coluna::Seca => linha[1] += 1,
                    Coluna::Parede => {}
                }
                let acima = soma[z * (nx + 1) + x + 1];
                soma[(z + 1) * (nx + 1) + x + 1] = [acima[0] + linha[0], acima[1] + linha[1]];
            }
        }
        Self { soma, nx, nz }
    }

    /// Há coluna molhada (`qual` 0) ou seca (1) a até `RASO` colunas.
    fn ha(&self, x: usize, z: usize, qual: usize) -> bool {
        let (a, b) = (x.saturating_sub(RASO), (x + RASO + 1).min(self.nx));
        let (c, d) = (z.saturating_sub(RASO), (z + RASO + 1).min(self.nz));
        let s = |x: usize, z: usize| self.soma[z * (self.nx + 1) + x][qual];
        s(b, d) + s(a, c) > s(a, d) + s(b, c)
    }
}

/// Colunas ao alcance de alguma partícula que não é água.
fn colunas_de_lama(g: &Grade, pontos: &[Amostra], h: f32) -> Vec<bool> {
    let [nx, _, nz] = g.n;
    let mut lama = vec![false; nx * nz];
    for a in pontos.iter().filter(|a| !a.rala && a.p.is_finite()) {
        let faixa = |c: f32, o: f32, m: usize| {
            let a = ((c - h - o) / g.cell).ceil().max(0.0);
            let b = ((c + h - o) / g.cell).floor().min(m as f32 - 1.0);
            (a as usize)..((b + 1.0).max(0.0) as usize)
        };
        let xs = faixa(a.p.x, g.origem.x, nx);
        for z in faixa(a.p.z, g.origem.z, nz) {
            if xs.start < xs.end {
                lama[z * nx + xs.start..z * nx + xs.end].fill(true);
            }
        }
    }
    lama
}

/// A camada apoiada num piso termina em cunha, não num lábio da altura de uma partícula: perto da
/// margem a espessura cai até zero, metade para dentro e metade para fora, com recorte irregular.
/// Fenda de até duas células fecha. Camada funda, jato e o que está no ar ficam como estão.
fn rasar(g: &Grade, dens: &mut [f32], solidos: &[Perto<'_>], iso: f32, lama: &[bool]) {
    let [nx, ny, nz] = g.n;
    let coluna = |x: usize, z: usize| z * nx + x;
    let y_de = |iy: f32| g.origem.y + iy * g.cell;
    let topo = |dens: &[f32], x: usize, z: usize| -> Option<f32> {
        let v = |y: usize| dens[g.em(x, y, z)];
        let a = (0..ny).find(|y| v(*y) >= iso)?;
        // funda até o teto da grade: seca, ela seria margem só neste bloco, e a emenda com o de cima abriria
        let Some(b) = (a..ny).find(|y| v(*y) < iso) else {
            return Some(y_de(ny as f32 - 1.0));
        };
        let em = |b: usize| {
            let (c, d) = (v(b - 1), v(b));
            b as f32 - 1.0 + (c - iso) / (c - d).max(1e-6)
        };
        let baixo = em(b);
        if !lama[coluna(x, z)] {
            return Some(y_de(baixo));
        }
        // a frente que avança em balanço: um respingo fino no chão não pode virar, de um quadro para o outro, o topo
        // da camada. Vão pequeno é a mesma camada, e quanto maior, menos ele conta
        let teto = (b + VAO.1 as usize + 1).min(ny);
        let Some(e) = (b..teto).find(|y| v(*y) >= iso) else {
            return Some(y_de(baixo));
        };
        let (c, d) = (v(e), v(e - 1));
        let vao = e as f32 - (c - iso) / (c - d).max(1e-6) - baixo;
        let junta = 1.0 - degrau(VAO.0, VAO.1, vao);
        let Some(f) = (e..ny).find(|y| v(*y) < iso) else {
            return Some(y_de(baixo + (ny as f32 - 1.0 - baixo) * junta));
        };
        Some(y_de(baixo + (em(f) - baixo) * junta))
    };
    let mut cols: Vec<Coluna> = (0..nz * nx)
        .map(|i| topo(dens, i % nx, i / nx).map_or(Coluna::Seca, Coluna::Molhada))
        .collect();
    let r = RASO as isize;
    let em_volta = |x: usize, z: usize| {
        (-r..=r).flat_map(move |dz| {
            (-r..=r).filter_map(move |dx| {
                let (a, b) = (x as isize + dx, z as isize + dz);
                let dentro = a >= 0 && b >= 0 && (a as usize) < nx && (b as usize) < nz;
                let q = (dx * dx + dz * dz) as f32 / ((r + 1) * (r + 1)) as f32;
                (dentro && q < 1.0).then_some((a as usize, b as usize, (1.0 - q) * (1.0 - q)))
            })
        })
    };
    // piso abaixo de `alto`: altura dele; None = não há em `fundo` metros. Erro = começa num sólido
    let piso = |x: usize, z: usize, alto: f32, fundo: f32| -> Result<Option<f32>, ()> {
        let base = g.ponto(x, 0, z);
        let dist = |y: f32| {
            solidos
                .iter()
                .map(|s| (s, Vec3::new(base.x, y, base.z)))
                .filter(|(s, p)| !s.longe(*p, g.cell))
                .map(|(s, p)| s.signed_distance(p))
                .fold(
                    (f32::INFINITY, Vec3::Y),
                    |a, b| if b.0 < a.0 { b } else { a },
                )
        };
        let passo = 0.5 * g.cell;
        let (mut y, (mut d, _)) = (alto, dist(alto));
        if d < 0.0 {
            return Err(());
        }
        while y > alto - fundo {
            let (e, n) = dist(y - passo);
            if e < 0.0 {
                // a face de lado de uma parede não é piso
                return Ok((n.y > 0.5).then(|| y - passo * d / (d - e).max(1e-6)));
            }
            (y, d) = (y - passo, e);
        }
        Ok(None)
    };
    // altura e espessura perto de cada coluna seca vêm das molhadas em volta
    let molhadas = cols.clone();
    let cruas = Contagem::nova(&molhadas, nx, nz);
    let altura = |x: usize, z: usize| -> Option<f32> {
        let (s, p) = em_volta(x, z).fold((0.0, 0.0), |(s, p), (a, b, w)| {
            match molhadas[coluna(a, b)] {
                Coluna::Molhada(y) => (s + y * w, p + w),
                _ => (s, p),
            }
        });
        (p > 0.0).then(|| s / p)
    };
    for z in 0..nz {
        for x in 0..nx {
            if cols[coluna(x, z)] == Coluna::Seca
                && cruas.ha(x, z, 0)
                && let Some(alto) = altura(x, z)
                && piso(x, z, alto, 0.0).is_err()
            {
                cols[coluna(x, z)] = Coluna::Parede;
            }
        }
    }
    // fenda estreita entre dois lados de material fecha: dilata uma célula e encolhe uma
    let mut perto_dela = vec![false; cols.len()];
    let vizinhas = |x: usize, z: usize| {
        (z.saturating_sub(1)..(z + 2).min(nz))
            .flat_map(move |b| (x.saturating_sub(1)..(x + 2).min(nx)).map(move |a| (a, b)))
    };
    for z in 0..nz {
        for x in 0..nx {
            perto_dela[coluna(x, z)] =
                vizinhas(x, z).any(|(a, b)| cols[coluna(a, b)] != Coluna::Seca);
        }
    }
    // quanto do que há em volta é material: filetes que se separam continuam separados
    let cercada = |x: usize, z: usize| {
        let (cheia, total) = em_volta(x, z).fold((0.0, 0.0), |(c, t), (a, b, w)| {
            match molhadas[coluna(a, b)] {
                Coluna::Molhada(_) => (c + w, t + w),
                _ => (c, t + w),
            }
        });
        cheia / total
    };
    // tábua ou comporta mais fina que a célula entre a coluna e as vizinhas
    let divide = |x: usize, z: usize, y: f32| {
        let c = g.ponto(x, 0, z);
        vizinhas(x, z).any(|(a, b)| {
            let v = g.ponto(a, 0, b) - c;
            (1..=8).any(|k| {
                let q = Vec3::new(c.x, y, c.z) + v * (k as f32 / 8.0);
                solidos
                    .iter()
                    .any(|s| !s.longe(q, 0.0) && s.signed_distance(q).0 < 0.0)
            })
        })
    };
    let mut fendas = vec![false; cols.len()];
    for z in 0..nz {
        for x in 0..nx {
            let i = coluna(x, z);
            if cols[i] == Coluna::Seca
                && cruas.ha(x, z, 0)
                && vizinhas(x, z).all(|(a, b)| perto_dela[coluna(a, b)])
                && let Some(y) = altura(x, z)
                && cercada(x, z) > 0.5
                && !divide(x, z, y - 0.5 * g.cell)
            {
                fendas[i] = true;
                cols[i] = Coluna::Molhada(y);
            }
        }
    }
    // tábua ou vidro mais fino que duas células: o que está do outro lado não conta na margem
    let finas: Vec<&Perto<'_>> = solidos
        .iter()
        .filter(|s| (s.max - s.min).with_y(f32::MAX).min_element() < 2.0 * g.cell)
        .collect();
    let separa = |(x, z): (usize, usize), (a, b): (usize, usize), y: f32| {
        let c = g.ponto(x, 0, z).with_y(y);
        let v = g.ponto(a, 0, b).with_y(y) - c;
        let passos = (v.length() / g.cell * 8.0).ceil() as u32;
        (1..=passos).any(|k| {
            let q = c + v * (k as f32 / passos as f32);
            finas
                .iter()
                .any(|s| !s.longe(q, 0.0) && s.signed_distance(q).0 < 0.0)
        })
    };
    // quanto da volta de cada coluna é material: 0 longe dele, 1 no meio
    let contagem = Contagem::nova(&cols, nx, nz);
    let mut volta = vec![0f32; cols.len()];
    for z in 0..nz {
        for x in 0..nx {
            let i = coluna(x, z);
            if cols[i] == Coluna::Parede || !contagem.ha(x, z, 0) {
                continue;
            }
            if finas.is_empty() && !contagem.ha(x, z, 1) {
                volta[i] = 1.0;
                continue;
            }
            let y = if finas.is_empty() {
                None
            } else {
                altura(x, z).map(|y| y - 0.5 * g.cell)
            };
            let (mut cheia, mut total) = (0.0, 0.0);
            for (a, b, w) in em_volta(x, z) {
                let molhada = match cols[coluna(a, b)] {
                    Coluna::Parede => continue,
                    c => c != Coluna::Seca,
                };
                if y.is_some_and(|y| separa((x, z), (a, b), y)) {
                    continue;
                }
                total += w;
                if molhada {
                    cheia += w;
                }
            }
            volta[i] = cheia / f32::max(total, 1e-6);
        }
    }
    let fundo_max = FUNDO_RASO * g.cell;
    let mut novo: Vec<(usize, usize, f32, f32, f32, f32)> = Vec::new();
    for z in 0..nz {
        for x in 0..nx {
            let i = coluna(x, z);
            let fenda = fendas[i];
            let w = volta[i];
            if !g.no_fim(i) || w <= 0.0 || (w > 0.995 && !fenda) {
                continue;
            }
            // gota ou filete não tem miolo cheio: o meio dele guarda a altura, só a beira afina
            let miolo = em_volta(x, z)
                .map(|(a, b, _)| volta[coluna(a, b)])
                .fold(w, f32::max);
            let sozinha = 1.0 - degrau(0.35, 0.6, miolo);
            let w = w / miolo;
            let Some(media) = altura(x, z) else { continue };
            let alto = match cols[coluna(x, z)] {
                Coluna::Molhada(y) => y,
                _ => media,
            };
            // sem piso perto é jato, queda ou a beira de uma mesa
            let Ok(Some(chao)) = piso(x, z, alto + 0.25 * g.cell, fundo_max) else {
                continue;
            };
            let p = g.ponto(x, 0, z);
            // línguas de vários tamanhos: um só daria gomos do tamanho da partícula
            let n = |cels: f32| manchas(p.x / (cels * g.cell), p.z / (cels * g.cell)) - 0.5;
            let m = 0.5 * n(9.0) + 0.35 * n(3.7) + 0.15 * n(1.7);
            let w = (w + 1.1 * m * (1.0 - (2.0 * w - 1.0).abs())).clamp(0.0, 1.0);
            let esp = (alto - chao).max(0.0);
            // a camada funda guarda a frente dela
            let quanto = 1.0 - degrau(FUNDO_RASO - 3.0, FUNDO_RASO, esp / g.cell);
            // a fenda fechada fica como sulco raso: a marca continua visível, sem mostrar o chão
            let cunha = degrau(0.12, 0.9, w) * if fenda { 0.6 } else { 1.0 };
            let alvo = chao + esp * cunha - 0.4 * g.cell * (1.0 - degrau(0.12, 0.35, w));
            let quanto = if fenda {
                1.0
            } else {
                // a gota sozinha já é uma mancha rasa: afinar a beira dela daria um cone
                quanto * (1.0 - degrau(0.9, 0.995, w)) * (1.0 - sozinha)
            };
            // para dentro do piso o campo vai só até onde ele continua: sem isto a coluna desceria até o fim da
            // grade e sairia por baixo de um piso fino
            let c = Vec3::new(p.x, 0.0, p.z);
            let base = (1..=5)
                .map(|k| chao - 0.5 * k as f32 * g.cell)
                .take_while(|y| {
                    solidos.iter().any(|s| {
                        let q = c.with_y(*y);
                        !s.longe(q, 0.0) && s.signed_distance(q).0 < 0.0
                    })
                })
                .last()
                .unwrap_or(chao);
            novo.push((x, z, alto, alvo, quanto, base));
        }
    }
    for (x, z, alto, alvo, quanto, base) in novo {
        for iy in 0..ny {
            let y = y_de(iy as f32);
            // o que está solto acima da camada fica
            if y > alto + 2.0 * g.cell {
                break;
            }
            let i = g.em(x, iy, z);
            let rampa = (iso + 0.5 * (alvo - y).min(y - base) / g.cell).clamp(0.0, 1.2);
            dens[i] += (rampa - dens[i]) * quanto;
        }
    }
}

// ---------------------------------------------------------------- a borda do que tem grão

/// Ângulo da borda sobre o piso (tangente): 37 graus.
const BORDA: f32 = 0.75;

/// Até quantos raios de grão a camada desce inteira em ângulo, e a partir de quantos é um barranco, que só ganha um pé.
const BARRANCO: (f32, f32) = (4.5, 6.5);

/// Altura do pé do barranco, em raios.
const PE: f32 = 2.0;

/// Até quantas células da margem a terra úmida chega arredondada.
const FIRME: (f32, f32) = (3.0, 5.0);

/// Até quantas células em volta se olha para dizer que um buraco é uma marca no material, e não o fim dele.
const MARCA: usize = 8;

/// Células que a borda anda para fora da margem.
const FORA: usize = 5;

/// Terra e areia encostam no piso em ângulo: em volta da margem a espessura sobre o piso de fora desce em linha reta
/// até zero, metade para dentro e metade para fora. `vale` = quanto disso vale em cada coluna, de 0 a 1; `raio`, o do
/// maior grão; `redonda`, até quantas células da margem a camada chega arredondada. Devolve quanto cada coluna é a
/// borda sobre o terreno.
fn assentar(
    g: &Grade,
    dens: &mut [f32],
    solidos: &[Perto<'_>],
    iso: f32,
    vale: &[f32],
    raio: f32,
    redonda: (f32, f32),
) -> Vec<f32> {
    let [nx, ny, nz] = g.n;
    let cell = g.cell;
    let onde: Vec<bool> = vale.iter().map(|v| *v > 0.0).collect();
    if !onde.contains(&true) || raio <= 0.0 {
        return Vec::new();
    }
    // só em volta do material: de resto a grade é água ou ar
    let olha = crescer(&onde, nx, nz, FORA + 1 + MARCA);
    if !(0..nx * nz).any(|i| olha[i] && g.no_fim(i)) {
        return Vec::new();
    }
    let perto = |i: usize, r: usize| {
        let (x, z) = (i % nx, i / nx);
        (z.saturating_sub(r)..(z + r + 1).min(nz))
            .flat_map(move |b| (x.saturating_sub(r)..(x + r + 1).min(nx)).map(move |a| b * nx + a))
    };
    let em = |i: usize, y: f32| g.ponto(i % nx, 0, i / nx).with_y(y);
    let dist = |p: Vec3| {
        (solidos.iter())
            .filter(|s| !s.longe(p, cell))
            .map(|s| (s.signed_distance(p), s.e_chao()))
            .fold(((f32::INFINITY, Vec3::Y), false), |a, b| {
                if b.0.0 < a.0.0 { b } else { a }
            })
    };
    // piso da coluna de `alto` para baixo, com a normal; dentro de um sólido não há
    let piso = |i: usize, alto: f32, fundo: f32| -> Option<Piso> {
        let passo = 0.5 * cell;
        let (mut y, ((mut d, _), _)) = (alto, dist(em(i, alto)));
        if d < 0.0 {
            return None;
        }
        while y > alto - fundo {
            let ((e, n), terreno) = dist(em(i, y - passo));
            if e < 0.0 {
                let y = y - passo * d / (d - e).max(1e-6);
                return (n.y > 0.5).then_some(Piso { y, n, terreno });
            }
            (y, d) = (y - passo, e);
        }
        None
    };
    let fundo = (BARRANCO.1 + 2.0) * raio + 4.0 * cell;
    // parede entre dois pontos do piso, um palmo de célula acima dele: o outro lado não conta
    let so_chao = solidos.iter().all(Perto::e_chao);
    let separa = |i: usize, a: &Piso, k: usize, b: &Piso| -> bool {
        if so_chao {
            return false;
        }
        let (p, q) = (em(i, a.y) + a.n * 0.6 * cell, em(k, b.y) + b.n * 0.6 * cell);
        let n = ((q - p).length() / cell * 8.0).ceil() as u32;
        (1..n).any(|t| {
            let p = p.lerp(q, t as f32 / n as f32);
            (solidos.iter())
                .any(|s| !s.e_chao() && !s.longe(p, 0.0) && s.signed_distance(p).0 < 0.0)
        })
    };
    // espessura da camada sobre o piso, na normal dele
    let espessura = |i: usize, c: &Piso| -> f32 {
        let p = em(i, c.y);
        let v = |t: f32| g.ler(dens, p + c.n * t);
        let mut t = 0.3 * cell;
        let mut a = v(t);
        if a < iso {
            return 0.0;
        }
        while t < fundo {
            let b = v(t + 0.5 * cell);
            if b < iso {
                return t + 0.5 * cell * (a - iso) / (a - b).max(1e-6);
            }
            (t, a) = (t + 0.5 * cell, b);
        }
        t
    };
    // ---- o piso debaixo da camada e, anel por anel, o de fora
    let largo = FORA + 1;
    let com: Vec<Option<f32>> = (0..nx * nz)
        .into_par_iter()
        .map(|i| {
            if !olha[i] {
                return None;
            }
            let v = |y: usize| dens[i / nx * nx * ny + y * nx + i % nx];
            let a = (0..ny).find(|y| v(*y) >= iso)?;
            let b = (a..ny).find(|y| v(*y) < iso)?;
            let (c, d) = (v(b - 1), v(b));
            let y = g.origem.y + (b as f32 - 1.0 + (c - iso) / (c - d).max(1e-6)) * cell;
            // o campo continua para dentro do sólido: o que não passa dele não é camada
            (dist(em(i, y - 0.15 * cell)).0.0 > 0.0).then_some(y)
        })
        .collect();
    // só interessa perto de onde há e não há
    let mut anel: Vec<usize> = (0..nx * nz)
        .into_par_iter()
        .filter(|&i| {
            com[i].is_some() && onde[i] && perto(i, largo).any(|k| com[k].is_none() || !onde[k])
        })
        .collect();
    let mut na_beira = vec![false; nx * nz];
    anel.iter().for_each(|i| na_beira[*i] = true);
    let mut pisos: Vec<Option<Piso>> = vec![None; nx * nz];
    let mut visto = vec![false; nx * nz];
    for volta in 0..=largo + 1 {
        let achados: Vec<(usize, Option<Piso>)> = anel
            .par_iter()
            .map(|&i| {
                if let Some(alto) = com[i] {
                    return (i, piso(i, alto + 0.5 * cell, fundo));
                }
                let c = perto(i, 1).find_map(|k| {
                    // do topo da vizinha; ladeira acima, o piso passa dele
                    let do_topo = com[k].map(|y| (y, fundo));
                    let do_piso = pisos[k].map(|c| (c.em(em(i, 0.0) - em(k, 0.0)), 4.0 * cell));
                    let (y, ate) = do_topo.or(do_piso)?;
                    let c = [0.75, 2.5]
                        .iter()
                        .find_map(|a| piso(i, y + a * cell, ate + a * cell))?;
                    // numa cova cheia, a vizinha é vista do nível de fora, e não do fundo
                    let nivel = y.min(c.y);
                    let da_vizinha = Piso {
                        y: pisos[k].map_or(nivel, |p| p.y.max(nivel)),
                        ..c
                    };
                    (!separa(i, &c, k, &da_vizinha)).then_some(c)
                });
                (i, c)
            })
            .collect();
        for (i, c) in &achados {
            visto[*i] = true;
            pisos[*i] = *c;
        }
        if volta == largo + 1 {
            break;
        }
        let mut novo: Vec<usize> = (achados.iter())
            .filter(|(i, c)| com[*i].is_some() || c.is_some())
            .flat_map(|(i, _)| perto(*i, 1))
            .filter(|&i| com[i].is_none() && !visto[i])
            .collect();
        novo.sort_unstable();
        novo.dedup();
        anel = novo;
    }
    let mut seca: Vec<bool> = (0..nx * nz)
        .into_par_iter()
        .map(|i| pisos[i].is_some_and(|c| espessura(i, &c) < 0.2 * cell))
        .collect();
    // só o piso em que a camada se apoia: o que está embaixo de um monte em cima da mesa, não. E a marca cercada de
    // material (pegada, sulco) guarda a forma dela
    let marca = |i: usize| {
        // em ladeira a camada pende por cima do piso de fora: vale o que se apoia nele
        let ha = |x: usize, z: usize| com[z * nx + x].is_some() && !seca[z * nx + x];
        let cheias = perto(i, MARCA).filter(|k| ha(k % nx, k / nx)).count();
        let parte = cheias as f32 / perto(i, MARCA).count() as f32;
        parte > 0.7 || parte > 0.5 && cercada(i % nx, i / nx, nx, nz, ha)
    };
    let apoia = |i: usize| {
        pisos[i].is_some_and(|c| {
            perto(i, 2).filter(|k| com[*k].is_some()).any(|k| {
                let aqui = Piso {
                    y: c.em(em(k, 0.0) - em(i, 0.0)),
                    ..c
                };
                espessura(k, &aqui) >= 0.2 * cell
            })
        }) && !marca(i)
    };
    let mut frente: Vec<usize> = (0..nx * nz)
        .into_par_iter()
        .filter(|&i| seca[i] && apoia(i))
        .collect();
    let mut apoiadas = vec![false; nx * nz];
    for _ in 0..=largo + 1 {
        frente.iter().for_each(|i| apoiadas[*i] = true);
        let mut novo: Vec<usize> = (frente.iter())
            .flat_map(|&i| perto(i, 1).map(move |k| (i, k)))
            .filter(|&(_, k)| seca[k] && !apoiadas[k])
            .filter(|&(i, k)| {
                let (Some(a), Some(b)) = (&pisos[i], &pisos[k]) else {
                    return false;
                };
                (a.em(em(k, 0.0) - em(i, 0.0)) - b.y).abs() < 1.5 * cell
            })
            .map(|(_, k)| k)
            .collect();
        novo.sort_unstable();
        novo.dedup();
        frente = novo;
    }
    seca = apoiadas;
    if !seca.contains(&true) {
        return Vec::new();
    }
    // ---- a camada vista do piso de fora: a espessura sobre ele e a distância até a margem
    let ate = |i: usize, k: usize, c: &Piso| {
        let d = em(k, 0.0) - em(i, 0.0);
        d.with_y(c.em(d) - c.y).length()
    };
    // quanto o piso da coluna está abaixo do de fora
    let fundura = |i: usize, fora: &Piso| pisos[i].map_or(f32::MAX, |c| fora.y - c.y);
    let dentro: Vec<Option<Dentro>> = {
        let mut v: Vec<Option<Dentro>> = Vec::new();
        v.resize_with(nx * nz, || None);
        // ladeira acima, a camada pode estar na normal de um piso sem nada na vertical dele
        let achadas: Vec<(usize, Option<Dentro>)> = (0..nx * nz)
            .into_par_iter()
            .filter(|&i| !seca[i] && (na_beira[i] || com[i].is_none() && pisos[i].is_some()))
            .map(|i| {
                let q = perto(i, largo)
                    .filter(|k| seca[*k])
                    .filter_map(|k| {
                        let c = pisos[k]?;
                        let piso = Piso {
                            y: c.em(em(i, 0.0) - em(k, 0.0)),
                            ..c
                        };
                        (!separa(i, &piso, k, &c)).then(|| (ate(k, i, &c), piso))
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(longe, piso)| Dentro {
                        piso,
                        longe: longe - 0.5 * cell,
                        espessura: espessura(i, &piso),
                    })
                    // a marca que passa do nível de fora fica como está
                    .filter(|q| q.espessura > 0.0 || fundura(i, &q.piso) <= cell);
                (i, q)
            })
            .collect();
        achadas.into_iter().for_each(|(i, q)| v[i] = q);
        v
    };
    // a espessura da camada longe do arredondado da beira
    let cheia = |i: usize| -> f32 {
        let (mut s, mut p) = (0.0, 0.0);
        for k in perto(i, largo) {
            let Some(q) = &dentro[k] else {
                continue;
            };
            let d = em(i, 0.0).distance_squared(em(k, 0.0)) / (cell * cell);
            let w = (1.0 - d / ((largo + 1) * (largo + 1)) as f32).max(0.0)
                * (0.02 + degrau(1.0, 3.0, q.longe / cell));
            s += q.espessura * w;
            p += w;
        }
        if p > 0.0 { s / p } else { 0.0 }
    };
    let cheias: Vec<f32> = (0..nx * nz)
        .into_par_iter()
        .map(|i| if dentro[i].is_some() { cheia(i) } else { 0.0 })
        .collect();
    // ---- a espessura nova
    let novas: Vec<Option<Nova>> = (0..nx * nz)
        .into_par_iter()
        .map(|i| {
            if let Some(q) = &dentro[i] {
                let e = cheias[i];
                let barranco = degrau(BARRANCO.0, BARRANCO.1, e / raio);
                let ate = 0.5 * e / BORDA + 1.5 * cell;
                let linha = 0.5 * e + BORDA * q.longe;
                let pe = PE * raio + BORDA * q.longe;
                let linha = linha + (pe - linha) * barranco;
                // só junto da margem ela sobe até a linha: mais para dentro, o que é fundo é marca no material
                let sobe = 1.0 - degrau(redonda.0, redonda.1, q.longe / cell);
                let fina = linha.min(q.espessura + (e - q.espessura).max(0.0) * sobe);
                let quanto = 1.0 - degrau(ate, ate + 2.0 * cell, q.longe);
                // no barranco, só o que falta para o pé
                let falta = degrau(0.0, 0.3 * raio, fina - q.espessura);
                return Some(Nova {
                    piso: q.piso,
                    antes: q.espessura,
                    fina,
                    quanto: (quanto + (falta - quanto) * barranco) * vale[i],
                });
            }
            let c = pisos[i].filter(|_| seca[i])?;
            let (longe, k) = perto(i, largo)
                .filter(|k| {
                    dentro[*k]
                        .as_ref()
                        .is_some_and(|q| !separa(i, &c, *k, &q.piso))
                })
                .map(|k| (ate(i, k, &c) - 0.5 * cell, k))
                .min_by(|a, b| a.0.total_cmp(&b.0))?;
            let e = cheias[k];
            let barranco = degrau(BARRANCO.0, BARRANCO.1, e / raio);
            let pe = 0.5 * e + (PE * raio - 0.5 * e) * barranco;
            Some(Nova {
                piso: c,
                // em ladeira forte a camada pende por cima do piso de fora
                antes: e * degrau(0.15, 0.3, 1.0 - c.n.y),
                fina: pe - BORDA * longe,
                quanto: vale[k],
            })
        })
        .collect();
    // a margem anda de coluna em coluna: a média tira os degraus dela
    let mut finas: Vec<f32> = (novas.iter())
        .map(|n| n.as_ref().map_or(f32::NAN, |n| n.fina))
        .collect();
    for _ in 0..2 {
        let antes = finas.clone();
        for (i, v) in finas.iter_mut().enumerate().filter(|(_, v)| !v.is_nan()) {
            let (mut s, mut p) = (0.0, 0.0);
            for k in perto(i, 1).filter(|k| !antes[*k].is_nan()) {
                let lado = |a: usize, b: usize| if a == b { 2.0 } else { 1.0 };
                let w = lado(k % nx, i % nx) * lado(k / nx, i / nx);
                s += antes[k] * w;
                p += w;
            }
            *v = s / p;
        }
    }
    // ---- no campo, na normal do piso: em ladeira a borda tomba para fora da coluna dela
    let mut beira = vec![0.0; nx * nz];
    let velho = dens.to_vec();
    for i in 0..nx * nz {
        let Some(n) = &novas[i] else {
            continue;
        };
        if n.piso.terreno {
            beira[i] = (1.0 - degrau(0.3, 1.5, finas[i] / raio)) * n.quanto;
        }
        if !g.no_fim(i) {
            continue;
        }
        let (x, z) = (i % nx, i / nx);
        for iy in 0..ny {
            let y = g.origem.y + iy as f32 * cell;
            let alto = (y - n.piso.y) * n.piso.n.y;
            if alto < -DENTRO * cell || alto > fundo {
                continue;
            }
            // o ponto do piso embaixo deste, na normal
            let pe = (em(i, 0.0) - n.piso.n * alto - g.origem) / cell;
            let (a, b) = (pe.x.max(0.0), pe.z.max(0.0));
            let (x0, z0) = ((a as usize).min(nx - 2), (b as usize).min(nz - 2));
            let (u, v) = ((a - x0 as f32).min(1.0), (b - z0 as f32).min(1.0));
            let (mut s, mut p, mut quanto, mut antes) = (0.0, 0.0, 0.0, 0.0f32);
            for (k, w) in [
                (z0 * nx + x0, (1.0 - u) * (1.0 - v)),
                (z0 * nx + x0 + 1, u * (1.0 - v)),
                (z0 * nx + nx + x0, (1.0 - u) * v),
                (z0 * nx + nx + x0 + 1, u * v),
            ] {
                if let Some(q) = &novas[k] {
                    s += finas[k] * w;
                    quanto += q.quanto * w;
                    antes = antes.max(q.antes);
                    p += w;
                }
            }
            // o que está solto acima da camada fica
            if p < 1e-3 || alto > antes.max(s / p) + 2.0 * cell {
                continue;
            }
            let k = g.em(x, iy, z);
            let rampa = (iso + 0.5 * (s / p - alto) / cell).clamp(0.0, 1.2);
            // debaixo do piso de fora, numa cova cheia, o que já havia continua: cheio ou furado
            let novo = if alto < -0.5 * cell && !seca[i] {
                if fundura(i, &n.piso) > cell {
                    velho[k]
                } else {
                    velho[k].max(rampa)
                }
            } else {
                rampa
            };
            dens[k] = velho[k] + (novo - velho[k]) * quanto;
        }
    }
    beira
}

/// Há material em quase toda direção em volta da coluna, a até [`MARCA`] colunas: é uma marca nele, e não o fim dele.
fn cercada(x: usize, z: usize, nx: usize, nz: usize, ha: impl Fn(usize, usize) -> bool) -> bool {
    let n = (0..16)
        .filter(|&k| {
            let (a, b) = (k as f32 / 16.0 * std::f32::consts::TAU).sin_cos();
            (1..=MARCA).any(|l| {
                let (x, z) = (x as f32 + b * l as f32, z as f32 + a * l as f32);
                let dentro = x >= 0.0 && z >= 0.0;
                let (x, z) = (x.round() as usize, z.round() as usize);
                dentro && x < nx && z < nz && ha(x, z)
            })
        })
        .count();
    n >= 15
}

/// O piso numa coluna: altura e normal.
#[derive(Clone, Copy)]
struct Piso {
    y: f32,
    n: Vec3,
    /// É do terreno, e não de uma mesa ou pedra.
    terreno: bool,
}

impl Piso {
    /// Altura dele prolongado `d` na horizontal.
    fn em(&self, d: Vec3) -> f32 {
        self.y - (self.n.x * d.x + self.n.z * d.z) / self.n.y
    }
}

/// Coluna com material perto da margem: o piso de fora prolongado até ela, a distância até a margem e a espessura.
struct Dentro {
    piso: Piso,
    longe: f32,
    espessura: f32,
}

/// Coluna refeita: a espessura que ela tinha, a nova e quanto a nova vale.
struct Nova {
    piso: Piso,
    antes: f32,
    fina: f32,
    quanto: f32,
}

// ---------------------------------------------------------------- montes de grãos

/// Meia largura da média do monte, em células, e quantas vezes ela passa.
const ALISA: usize = 2;
const VEZES_ALISA: usize = 3;

/// Células que a encosta avança além do material.
const TALUDE: usize = 8;

/// Tangente do ângulo de repouso (34 graus).
const REPOUSO: f32 = 0.6745;

/// Folga da grade de um monte.
pub(crate) const FOLGA_MONTE: usize = 1 + ALISA * VEZES_ALISA + TALUDE + 3;

/// Pontos dentro de uma parede (face de lado), só onde `onde` chega.
fn paredes(g: &Grade, onde: &[f32], solidos: &[Perto<'_>]) -> Vec<bool> {
    let [nx, ny, _] = g.n;
    onde.iter()
        .enumerate()
        .map(|(i, v)| {
            *v > 0.02 && {
                let p = g.ponto(i % nx, i / nx % ny, i / nx / ny);
                solidos.iter().any(|s| {
                    !s.longe(p, 0.0) && {
                        let (d, n) = s.signed_distance(p);
                        d < 0.0 && n.y.abs() < 0.5
                    }
                })
            }
        })
        .collect()
}

/// Média na horizontal: some o relevo de cada partícula e a borda afina. Para em `parede`: o que está do
/// outro lado não conta.
fn alisar(g: &Grade, a: &mut [f32], parede: Option<&[bool]>) {
    let [nx, ny, nz] = g.n;
    let k = 1.0 / (2 * ALISA + 1) as f32;
    let fechado = |i: usize| parede.is_some_and(|p| p[i]);
    // soma para os dois lados; na parede ou no fim da grade, repete o último valor
    let media = |f: &[f32], i: usize, passo: usize, antes: usize, depois: usize| -> f32 {
        let mut s = f[i];
        for (sinal, cabem) in [(-1isize, antes), (1, depois)] {
            let mut v = f[i];
            for d in 1..=ALISA {
                if d <= cabem {
                    let j = (i as isize + sinal * (d * passo) as isize) as usize;
                    if fechado(j) {
                        s += v * (ALISA + 1 - d) as f32;
                        break;
                    }
                    v = f[j];
                }
                s += v;
            }
        }
        s * k
    };
    let mut b = a.to_vec();
    for _ in 0..VEZES_ALISA {
        for iz in 0..nz {
            for iy in 0..ny {
                for ix in 0..nx {
                    let i = g.em(ix, iy, iz);
                    b[i] = if fechado(i) {
                        a[i]
                    } else {
                        media(a, i, 1, ix, nx - 1 - ix)
                    };
                }
            }
        }
        for iz in 0..nz {
            for iy in 0..ny {
                for ix in 0..nx {
                    let i = g.em(ix, iy, iz);
                    a[i] = if fechado(i) {
                        b[i]
                    } else {
                        media(&b, i, nx * ny, iz, nz - 1 - iz)
                    };
                }
            }
        }
    }
}

/// A areia escorre até o ângulo de repouso: cada ponto recebe o campo das vizinhas de cima, a uma
/// encosta de 34 graus. Não atravessa sólido.
fn escorrer(g: &Grade, seco: &mut Vec<f32>, solidos: &[Perto<'_>]) {
    let [nx, ny, nz] = g.n;
    let passo = |f: &[f32], fechado: Option<&[bool]>| -> Vec<f32> {
        let mut o = f.to_vec();
        for iz in 1..nz - 1 {
            for iy in 0..ny - 2 {
                for ix in 1..nx - 1 {
                    let i = g.em(ix, iy, iz);
                    if fechado.is_some_and(|b| b[i]) {
                        continue;
                    }
                    let mut v = o[i];
                    for (dx, dz) in [
                        (-1, 0),
                        (1, 0),
                        (0, -1),
                        (0, 1),
                        (-1, -1),
                        (1, 1),
                        (-1, 1),
                        (1, -1),
                    ] {
                        let sobe = REPOUSO
                            * if dx != 0 && dz != 0 {
                                std::f32::consts::SQRT_2
                            } else {
                                1.0
                            };
                        let j = g.em((ix as isize + dx) as usize, iy, (iz as isize + dz) as usize);
                        if fechado.is_some_and(|b| b[j]) {
                            continue;
                        }
                        let t = sobe.min(1.0);
                        v = v.max(f[j] + (f[j + nx] - f[j]) * t);
                    }
                    o[i] = v;
                }
            }
        }
        o
    };
    let antes = seco.clone();
    let mut livre = antes.clone();
    for _ in 0..TALUDE {
        livre = passo(&livre, None);
    }
    // só onde a encosta chegou é preciso saber se há parede
    let fechado: Vec<bool> = livre
        .iter()
        .enumerate()
        .map(|(i, v)| {
            *v > 0.2 && {
                let (x, y, z) = (i % nx, i / nx % ny, i / nx / ny);
                let p = g.ponto(x, y, z);
                solidos
                    .iter()
                    .any(|s| !s.longe(p, 0.0) && s.signed_distance(p).0 < 0.0)
            }
        })
        .collect();
    if !fechado.contains(&true) {
        // no ar não há onde escorrer
        return;
    }
    let mut f = antes;
    for _ in 0..TALUDE {
        f = passo(&f, Some(&fechado));
    }
    *seco = f;
}

/// Média de `valor`, um por ponto, em volta de cada coluna; 1 longe de todos.
fn por_coluna(g: &Grade, pontos: &[Amostra], valor: &[f32], h: f32) -> Vec<f32> {
    let [nx, _, nz] = g.n;
    if valor.iter().all(|v| *v >= 1.0) {
        return vec![1.0; nx * nz];
    }
    let mut soma = vec![(0.0f32, 0.0f32); nx * nz];
    for (a, v) in pontos.iter().zip(valor).filter(|(a, _)| a.p.is_finite()) {
        let q = (a.p - g.origem) / g.cell;
        let l = h / g.cell;
        let faixa = |c: f32, m: usize| {
            let de = (c - l).ceil().max(0.0) as usize;
            de..((c + l).floor().min(m as f32 - 1.0) + 1.0).max(0.0) as usize
        };
        for z in faixa(q.z, nz) {
            for x in faixa(q.x, nx) {
                let d = (x as f32 - q.x).powi(2) + (z as f32 - q.z).powi(2);
                let w = (1.0 - d / (l * l)).max(0.0);
                let s = &mut soma[z * nx + x];
                *s = (s.0 + v * w, s.1 + w);
            }
        }
    }
    (soma.iter())
        .map(|(s, p)| if *p > 0.0 { s / p } else { 1.0 })
        .collect()
}

/// Superfície de um monte de material solto: alisada, com a encosta no ângulo de repouso e a borda que
/// termina no chão. `firmeza`, um por ponto: 0 = quase lama, que guarda a beira que tem.
pub(crate) fn campo_do_monte(
    pontos: &[Amostra],
    firmeza: &[f32],
    params: &SurfaceParams,
    min: Vec3,
    max: Vec3,
    solidos: &[StaticCollider],
) -> Option<Campo> {
    let h = params.kernel_radius.max(1e-4);
    let f = [FOLGA_MONTE; 3];
    let alcance = h + params.cell_size * (TALUDE + ALISA * VEZES_ALISA) as f32;
    let g = grade_da_caixa(pontos, params, min, max, alcance, f)?;
    let vizinhos = solidos_da_grade(&g, solidos, h);
    let campo = |seca: bool| -> Option<Vec<f32>> {
        let p: Vec<Amostra> = pontos.iter().filter(|a| a.seca == seca).copied().collect();
        (!p.is_empty()).then(|| {
            let mut d = somar(&g, &p, h);
            if !vizinhos.is_empty() {
                encostar(&g, &mut d, &vizinhos, h);
            }
            // a soma passa de 1 no meio; sem o teto, a média levaria a borda para fora
            d.iter_mut().for_each(|x| *x = x.min(1.0));
            d
        })
    };
    let mut dens = match campo(false) {
        Some(mut d) => {
            nivelar(&g, &mut d);
            d
        }
        None => vec![0.0; g.n.iter().product()],
    };
    if let Some(mut d) = campo(true) {
        let parede = (!vizinhos.is_empty()).then(|| {
            let mut livre = d.clone();
            alisar(&g, &mut livre, None);
            paredes(&g, &livre, &vizinhos)
        });
        alisar(&g, &mut d, parede.as_deref());
        if !vizinhos.is_empty() {
            escorrer(&g, &mut d, &vizinhos);
            // a encosta entra no chão, como o resto
            prolongar(&g, &mut d, &vizinhos);
        }
        dens.iter_mut().zip(d).for_each(|(a, b)| *a = a.max(b));
    }
    let beira = if vizinhos.is_empty() {
        Vec::new()
    } else {
        let maior = pontos.iter().map(|a| a.r).fold(0.0, f32::max);
        let vale = por_coluna(&g, pontos, firmeza, h);
        // o monte seco já vem alisado: nele a volta da borda é larga, e não há marca a guardar
        let redonda = if pontos.iter().any(|a| a.seca) {
            (1e3, 1e4)
        } else {
            FIRME
        };
        assentar(&g, &mut dens, &vizinhos, params.iso, &vale, maior, redonda)
    };
    Some(Campo {
        g,
        dens,
        folga: f,
        so: None,
        beira,
    })
}

/// Pontos logo abaixo da face de um sólido repetem o valor de fora.
fn prolongar(g: &Grade, dens: &mut [f32], solidos: &[Perto<'_>]) {
    let [nx, ny, nz] = g.n;
    let cru = dens.to_vec();
    for iz in 0..nz {
        for iy in 0..ny.saturating_sub(4) {
            for ix in 0..nx {
                let i = g.em(ix, iy, iz);
                // só faz falta onde logo acima há material
                if !(1..=3).any(|k| cru[i + k * nx] > 0.2) {
                    continue;
                }
                let x = g.ponto(ix, iy, iz);
                let (d, n) = solidos
                    .iter()
                    .filter(|s| !s.longe(x, 0.0))
                    .map(|s| s.signed_distance(x))
                    .fold(
                        (f32::INFINITY, Vec3::Y),
                        |a, b| if b.0 < a.0 { b } else { a },
                    );
                if d < 0.0 && d > -DENTRO * g.cell && n.y > 0.5 {
                    dens[i] = g.ler(&cru, x + n * (0.75 * g.cell - d));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;
    use sim_core::MaterialId;

    const R: f32 = 0.05;

    const TUDO: ([i32; 3], [i32; 3]) = ([i32::MIN / 4; 3], [i32::MAX / 4; 3]);

    fn malha_da_caixa(
        p: &[Amostra],
        q: &SurfaceParams,
        min: Vec3,
        max: Vec3,
        s: &[StaticCollider],
    ) -> (Vec<SurfaceVertex>, Vec<u32>) {
        campo_do_liquido(p, q, min, max, s, &Vistas::default(), None)
            .map_or_else(Default::default, |c| c.malha(TUDO.0, TUDO.1, q))
    }

    fn monte_da_caixa(
        p: &[Amostra],
        q: &SurfaceParams,
        min: Vec3,
        max: Vec3,
        s: &[StaticCollider],
    ) -> (Vec<SurfaceVertex>, Vec<u32>) {
        campo_do_monte(p, &vec![1.0; p.len()], q, min, max, s)
            .map_or_else(Default::default, |c| c.malha(TUDO.0, TUDO.1, q))
    }

    fn params() -> SurfaceParams {
        SurfaceParams {
            cell_size: R * 0.9,
            kernel_radius: R * 3.6,
            iso: 0.5,
            max_grid_points: 24_000_000,
        }
    }

    fn caixa(c: Vec3, m: Vec3) -> StaticCollider {
        StaticCollider {
            shape: Collider::Box {
                center: c,
                half: m,
                rotation: Quat::IDENTITY,
            },
            material: MaterialId::default(),
        }
    }

    /// Tanque de 1 m com água até 0,5 m; paredes de `e` de espessura.
    fn tanque(e: f32) -> (Vec<Amostra>, Vec<StaticCollider>) {
        let mut v = Vec::new();
        for z in 0..10 {
            for y in 0..5 {
                for x in 0..10 {
                    v.push(Amostra {
                        p: Vec3::new(x as f32, y as f32, z as f32) * 2.0 * R + Vec3::splat(R),
                        r: R,
                        fio: Vec3::ZERO,
                        seca: false,
                        rala: true,
                    });
                }
            }
        }
        let m = e * 0.5;
        let s = vec![
            caixa(Vec3::new(0.5, -m, 0.5), Vec3::new(0.5 + e, m, 0.5 + e)),
            caixa(Vec3::new(-m, 0.5, 0.5), Vec3::new(m, 0.5, 0.5 + e)),
            caixa(Vec3::new(1.0 + m, 0.5, 0.5), Vec3::new(m, 0.5, 0.5 + e)),
            caixa(Vec3::new(0.5, 0.5, -m), Vec3::new(0.5 + e, 0.5, m)),
            caixa(Vec3::new(0.5, 0.5, 1.0 + m), Vec3::new(0.5 + e, 0.5, m)),
        ];
        (v, s)
    }

    /// Água rasa num vale de terreno: com as vistas guardadas o campo é o mesmo, e a emenda entre duas caixas também.
    #[test]
    fn vista_guardada_nao_muda_a_pelicula_no_terreno() {
        let (nx, nz) = (13, 13);
        let s = [StaticCollider {
            shape: Collider::Heightfield(sim_core::Heightfield {
                origin: Vec3::new(-1.5, 0.0, -1.5),
                cell: 0.25,
                nx,
                nz,
                heights: (0..nx * nz)
                    .map(|i| 0.45 * ((i % nx) as f32 * 0.25 - 1.5).abs())
                    .collect(),
            }),
            material: MaterialId::default(),
        }];
        let mut p = Vec::new();
        for i in 0..14 {
            for k in 0..20 {
                let (x, z) = (i as f32 * 0.1 - 0.65, k as f32 * 0.1 - 0.95);
                p.push(Amostra {
                    p: Vec3::new(x, 0.45 * x.abs() + R, z),
                    r: R,
                    fio: Vec3::ZERO,
                    seca: false,
                    rala: true,
                });
            }
        }
        let q = params();
        let lado = Vec3::splat(1.6);
        let guardadas = Vistas::default();
        let campo = |v: &Vistas| campo_do_liquido(&p, &q, -lado, lado, &s, v, None).expect("campo");
        let (a, b, c) = (
            campo(&Vistas::default()),
            campo(&guardadas),
            campo(&guardadas),
        );
        assert!(
            guardadas
                .faixas
                .iter()
                .any(|m| !m.lock().expect("faixa").is_empty()),
            "nada foi guardado"
        );
        assert_eq!(a.dens, b.dens);
        assert_eq!(b.dens, c.dens);
        // metade da caixa, com vistas de outra ordem
        let cell = q.cell_size;
        let meio = campo_do_liquido(&p, &q, -lado, lado.with_x(cell * 0.5), &s, &guardadas, None)
            .expect("campo");
        let (mut n, mut pior) = (0, 0f32);
        for z in FOLGA_BEIRA..meio.g.n[2] - FOLGA_BEIRA {
            for y in FOLGA_BEIRA..meio.g.n[1] - FOLGA_BEIRA {
                for x in FOLGA_BEIRA..meio.g.n[0] - FOLGA_BEIRA {
                    let o = |e: usize, i: usize| {
                        (meio.g.primeira[e] + i as i32 - a.g.primeira[e]) as usize
                    };
                    let d =
                        meio.dens[meio.g.em(x, y, z)] - a.dens[a.g.em(o(0, x), o(1, y), o(2, z))];
                    pior = pior.max(d.abs());
                    n += 1;
                }
            }
        }
        assert!(n > 1000 && pior < 1e-4, "emenda: {pior} em {n} pontos");
    }

    /// Quanto a superfície à vista (fora dos sólidos) anda de um campo para o outro, mm.
    #[derive(Debug)]
    struct Reguas {
        /// Ao longo da normal, o pior ponto e a média.
        normal: f32,
        media: f32,
        pontos: usize,
        /// Quantos andam mais de 1 e de 5 mm, e o pior lugar.
        acima: [usize; 2],
        onde: Vec3,
        /// Até onde a água passa do chão em cada linha, e quantas linhas têm outro número de beiras.
        beira: f32,
        outras: usize,
        linhas: usize,
    }

    impl Reguas {
        fn medir(
            (a, sa): &(Campo, Vec<StaticCollider>),
            (b, sb): &(Campo, Vec<StaticCollider>),
            iso: f32,
        ) -> Self {
            let g = &a.g;
            let [nx, ny, nz] = g.n;
            // pela célula global: as grades podem começar em lugares diferentes
            let ler = |c: &Campo, x: usize, y: usize, z: usize| {
                let i = [x, y, z].map(|v| v as i32);
                let k: [i32; 3] = std::array::from_fn(|e| i[e] + g.primeira[e] - c.g.primeira[e]);
                let dentro = (0..3).all(|e| (0..c.g.n[e] as i32).contains(&k[e]));
                if dentro {
                    c.dens[c.g.em(k[0] as usize, k[1] as usize, k[2] as usize)]
                } else {
                    0.0
                }
            };
            let dist = |s: &[StaticCollider], q: Vec3| {
                (s.iter())
                    .map(|s| s.shape.signed_distance(q).0)
                    .fold(f32::MAX, f32::min)
            };
            // quanto a água passa do chão na coluna: o topo dela até o sólido; seca = -1 célula
            let passa = |c: &Campo, s: &[StaticCollider], x: usize, z: usize| {
                (0..ny - 1)
                    .filter_map(|y| {
                        let (v, w) = (ler(c, x, y, z), ler(c, x, y + 1, z));
                        (v >= iso && w < iso).then(|| {
                            let t = (v - iso) / (v - w);
                            dist(s, g.ponto(x, y, z) + Vec3::Y * t * g.cell)
                        })
                    })
                    .fold(-g.cell, f32::max)
            };
            let beiras = |c: &Campo, s: &[StaticCollider], z: usize| -> Vec<f32> {
                let v: Vec<f32> = (FOLGA_BEIRA..nx - FOLGA_BEIRA)
                    .map(|x| passa(c, s, x, z))
                    .collect();
                // mais fina que um décimo de milímetro não é água à vista
                let v: Vec<f32> = v.iter().map(|v| v - 1e-4).collect();
                (1..v.len())
                    .filter(|x| (v[*x] > 0.0) != (v[x - 1] > 0.0))
                    .map(|x| g.cell * (x as f32 + v[x - 1] / (v[x - 1] - v[x])))
                    .collect()
            };
            let mut r = Self {
                normal: 0.0,
                media: 0.0,
                pontos: 0,
                acima: [0; 2],
                onde: Vec3::ZERO,
                beira: 0.0,
                outras: 0,
                linhas: 0,
            };
            for z in FOLGA_BEIRA..nz - FOLGA_BEIRA {
                for y in FOLGA_BEIRA..ny - FOLGA_BEIRA {
                    for x in FOLGA_BEIRA..nx - FOLGA_BEIRA {
                        let v = ler(a, x, y, z);
                        let viz = [
                            ler(a, x + 1, y, z),
                            ler(a, x, y + 1, z),
                            ler(a, x, y, z + 1),
                        ];
                        let Some(e) = (0..3).find(|e| (viz[*e] >= iso) != (v >= iso)) else {
                            continue;
                        };
                        let t = (iso - v) / (viz[e] - v);
                        let q = g.ponto(x, y, z) + Vec3::AXES[e] * t * g.cell;
                        if dist(sa, q) < 0.0 {
                            continue;
                        }
                        let grad = (Vec3::from_array(viz) - Vec3::splat(v)).length() / g.cell;
                        let mm = (ler(b, x, y, z) - v).abs() / grad.max(1e-6) * 1e3;
                        if mm > r.normal {
                            (r.normal, r.onde) = (mm, q);
                        }
                        r.acima[0] += usize::from(mm > 1.0);
                        r.acima[1] += usize::from(mm > 5.0);
                        r.media += mm;
                        r.pontos += 1;
                    }
                }
                let (p, q) = (beiras(a, sa, z), beiras(b, sb, z));
                r.linhas += usize::from(!p.is_empty());
                if p.len() == q.len() {
                    r.beira =
                        (p.iter().zip(&q)).fold(r.beira, |m, (p, q)| m.max((p - q).abs() * 1e3));
                } else {
                    r.outras += 1;
                }
            }
            r.media /= r.pontos.max(1) as f32;
            r
        }
    }

    /// Contra a conta de referência, linha por linha: a margem não anda, em terreno, com parede e em caixas.
    #[test]
    fn vista_guardada_deixa_a_margem_no_lugar() {
        let terreno = |f: &dyn Fn(f32, f32) -> f32| StaticCollider {
            shape: Collider::Heightfield(sim_core::Heightfield {
                origin: Vec3::new(-1.6, 0.0, -1.6),
                cell: 0.2,
                nx: 17,
                nz: 17,
                heights: (0..17 * 17)
                    .map(|i| f((i % 17) as f32 * 0.2 - 1.6, (i / 17) as f32 * 0.2 - 1.6))
                    .collect(),
            }),
            material: MaterialId::default(),
        };
        let parede = caixa(Vec3::new(0.22, 0.5, 0.0), Vec3::new(0.02, 0.5, 0.6));
        let chao = caixa(Vec3::new(0.0, -0.2, 0.0), Vec3::new(3.0, 0.2, 3.0));
        let casos = [
            ("margem de 10 graus", vec![terreno(&|x, _| 0.176 * x.abs())]),
            ("margem de 25 graus", vec![terreno(&|x, _| 0.466 * x.abs())]),
            ("margem de 40 graus", vec![terreno(&|x, _| 0.839 * x.abs())]),
            (
                "margem ondulada",
                vec![terreno(&|x, z| 0.4 * x.abs() + 0.08 * (4.0 * z).sin())],
            ),
            (
                "terreno com parede",
                vec![terreno(&|x, _| 0.4 * x.abs()), parede.clone()],
            ),
            ("caixas", vec![chao, parede]),
        ];
        let q = params();
        let lado = Vec3::splat(1.6);
        let (mut ruins, mut saltos) = (Vec::new(), Vec::new());
        for (nome, s) in casos {
            let mut p = Vec::new();
            for i in 0..13 {
                for k in 0..18 {
                    let t = |m: f32| {
                        (((i * 31 + k * 7) as f32 * m).sin() * 43758.547).fract() * 0.5 * R
                    };
                    let (x, z) = (
                        i as f32 * 0.1 - 0.62 + t(12.99),
                        k as f32 * 0.1 - 0.85 + t(78.23),
                    );
                    let y = (-20..60)
                        .map(|k| k as f32 * 0.02)
                        .find(|y| s[0].shape.signed_distance(Vec3::new(x, *y, z)).0 >= R)
                        .expect("acima do chão");
                    let a = Vec3::new(x, y, z);
                    if s.iter().all(|s| s.shape.signed_distance(a).0 >= 0.8 * R) {
                        p.push(Amostra {
                            p: a,
                            r: R,
                            fio: Vec3::ZERO,
                            seca: false,
                            rala: true,
                        });
                    }
                }
            }
            // o campo e os sólidos dele, andados juntos
            let campo = |anda: Vec3, agua: Vec3, exata: bool| {
                let p: Vec<Amostra> = (p.iter())
                    .map(|a| Amostra {
                        p: a.p + anda + agua,
                        ..*a
                    })
                    .collect();
                let mut s = s.clone();
                for s in &mut s {
                    match &mut s.shape {
                        Collider::Heightfield(h) => h.origin += anda,
                        Collider::Box { center, .. } => *center += anda,
                        _ => unreachable!(),
                    }
                }
                let v = Vistas {
                    exata,
                    ..Vistas::default()
                };
                let c = campo_do_liquido(&p, &q, -lado, lado, &s, &v, None).expect("campo");
                (c, s)
            };
            let certo = campo(Vec3::ZERO, Vec3::ZERO, true);
            let m = Reguas::medir(&certo, &campo(Vec3::ZERO, Vec3::ZERO, false), q.iso);
            println!("{nome}, com a memória: {m:.2?}");
            assert!(m.pontos > 100, "{nome}: sem água");
            ruins.extend((m.normal > 5.0 || m.beira > 5.0 || m.outras > 0).then_some(nome));
            // nem a conta certa pode saltar quando a água anda dois décimos de milímetro
            for d in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] {
                let m = Reguas::medir(&certo, &campo(Vec3::ZERO, d * 2e-4, true), q.iso);
                println!("{nome}, água andando 0,2 mm para {d}: {m:.2?}");
                // junto de parede e em rampa forte ainda há outra conta que liga e desliga
                saltos.extend((nome == "margem ondulada" && m.acima[1] > 0).then_some(nome));
            }
            // as réguas enxergam 6 mm: a da normal para cima, a da beira para o lado
            let cima = Reguas::medir(&certo, &campo(Vec3::Y * 0.006, Vec3::ZERO, true), q.iso);
            let lado = Reguas::medir(&certo, &campo(Vec3::X * 0.006, Vec3::ZERO, true), q.iso);
            println!("{nome}, 6 mm para cima: {cima:.2?}\n{nome}, 6 mm para o lado: {lado:.2?}");
            assert!(cima.normal > 5.0, "{nome}: a régua da normal não vê 6 mm");
            assert!(lado.beira > 5.0, "{nome}: a régua da beira não vê 6 mm");
        }
        assert!(ruins.is_empty(), "a margem andou: {ruins:?}");
        assert!(saltos.is_empty(), "a conta salta: {saltos:?}");
    }

    /// O que a água não usa mais sai da memória, e ela tem teto.
    #[test]
    fn vistas_velhas_saem() {
        let vista = |vez| Vista {
            piso: 0,
            raio: 1,
            ate: [0.0; FINOS],
            vez,
        };
        let mut v = Vistas::default();
        v.faixa((1, 1)).insert((1, 1), vista(0));
        for k in 1..=Vistas::IDADE + 128 {
            v.virar();
            v.faixa((2, 2)).insert((2, 2), vista(k));
        }
        assert_eq!(v.guardadas(), 1, "a que ninguém olhou ficou");
        for x in 0..Vistas::MAIOR as i32 + 10 {
            v.faixa((x, 9)).insert((x, 9), vista(0));
        }
        v.virar();
        assert!(v.guardadas() <= Vistas::MAIOR);
    }

    #[test]
    fn metade_do_nucleo_na_face() {
        assert!((parte_livre(0.0) - 0.5).abs() < 1e-6);
        assert!((parte_livre(0.9999) - 1.0).abs() < 1e-3 && parte_livre(-0.9999) < 1e-3);
    }

    #[test]
    fn agua_em_repouso_e_plana_ate_dentro_da_parede() {
        let (p, s) = tanque(0.4);
        let (v, t) = malha_da_caixa(&p, &params(), Vec3::splat(-1.0), Vec3::splat(2.0), &s);
        assert!(!t.is_empty());
        // o topo: vértices que olham para cima, dentro do tanque e até a face das paredes
        let topo: Vec<Vec3> = v
            .iter()
            .filter(|v| v.normal[1] > 0.7)
            .map(|v| Vec3::from_array(v.position))
            .filter(|p| p.cmpge(Vec3::splat(0.0)).all() && p.x <= 1.0 && p.z <= 1.0)
            .collect();
        let (a, b) = topo
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.y), b.max(p.y)));
        assert!(b - a < 0.012, "desnível {} m", b - a);
        assert!((a - 0.5).abs() < 0.04, "nível {a}");
        // e entra na parede
        let xs = v.iter().map(|v| v.position[0]);
        assert!(xs.clone().fold(f32::MAX, f32::min) < -0.03);
        assert!(xs.fold(f32::MIN, f32::max) > 1.03);
    }

    #[test]
    fn agua_mexida_nao_tem_bolinhas() {
        let (mut p, s) = tanque(0.4);
        // tremor fixo de um terço do raio
        for (k, a) in p.iter_mut().enumerate() {
            let t = |m: f32| ((k as f32 * m).sin() * 43758.547).fract() * 0.35 * R;
            a.p += Vec3::new(t(12.9898), t(78.233), t(37.719));
        }
        let (v, t) = malha_da_caixa(&p, &params(), Vec3::splat(-1.0), Vec3::splat(2.0), &s);
        let n = |i: u32| Vec3::from_array(v[i as usize].normal);
        let topo = |i: u32| {
            let p = v[i as usize].position;
            n(i).y > 0.7 && p[0] > 0.2 && p[0] < 0.8 && p[2] > 0.2 && p[2] < 0.8
        };
        let (mut soma, mut quantas) = (0.0, 0);
        for f in t
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|f| f.iter().all(|i| topo(*i)))
        {
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                soma += n(f[a]).angle_between(n(f[b])).to_degrees();
                quantas += 1;
            }
        }
        assert!(quantas > 200);
        let media = soma / quantas as f32;
        assert!(
            media < 3.5,
            "a normal vira {media} graus de um vértice ao vizinho"
        );
    }

    #[test]
    fn nao_vaza_por_vidro_fino() {
        let (p, s) = tanque(0.02);
        let (v, _) = malha_da_caixa(&p, &params(), Vec3::splat(-1.0), Vec3::splat(2.0), &s);
        let menor = v.iter().map(|v| v.position[0]).fold(f32::MAX, f32::min);
        assert!(menor > -0.02 - R, "vazou até {menor}");
        // nem pelo pé do vidro, junto do piso
        let (p, mut s) = tanque(0.01);
        s[0] = caixa(Vec3::new(0.5, -0.5, 0.5), Vec3::new(3.0, 0.5, 3.0));
        let (v, _) = malha_da_caixa(&p, &params(), Vec3::splat(-1.0), Vec3::splat(2.0), &s);
        let fora = (v.iter().map(|v| v.position))
            .filter(|p| {
                p[1] > 0.005 && (p[0] < -0.03 || p[2] < -0.03 || p[0] > 1.03 || p[2] > 1.03)
            })
            .count();
        assert_eq!(fora, 0, "água do lado de fora, no pé do vidro");
    }

    #[test]
    fn margem_afina_e_gota_no_chao_vira_mancha() {
        let chao = [caixa(Vec3::new(0.0, -0.2, 0.0), Vec3::new(3.0, 0.2, 3.0))];
        // camada de uma partícula com borda em x = 0
        let mut p = Vec::new();
        for z in -12..12 {
            for x in -14..0 {
                p.push(Amostra {
                    p: Vec3::new(x as f32 * 2.0 * R + R, R, z as f32 * 2.0 * R + R),
                    r: R,
                    fio: Vec3::ZERO,
                    seca: false,
                    rala: true,
                });
            }
        }
        let (v, _) = malha_da_caixa(&p, &params(), Vec3::splat(-1.4), Vec3::splat(0.8), &chao);
        let ate = |a: f32, b: f32| {
            v.iter()
                .map(|v| v.position)
                .filter(|p| p[2].abs() < 0.3 && p[1] >= a && p[1] < b)
                .map(|p| p[0])
                .fold(f32::MIN, f32::max)
        };
        // a parte rente ao chão chega mais longe que a de cima
        assert!(ate(0.0, 0.02) > ate(0.05, 0.2) + 0.5 * R);
        let gota = [Amostra {
            p: Vec3::new(0.0, R, 0.0),
            r: R,
            fio: Vec3::ZERO,
            seca: false,
            rala: true,
        }];
        let (v, _) = malha_da_caixa(&gota, &params(), Vec3::splat(-1.0), Vec3::splat(1.0), &chao);
        let mut b = Aabb::EMPTY;
        v.iter()
            .map(|v| Vec3::from_array(v.position))
            .filter(|p| p.y >= 0.0)
            .for_each(|p| b.grow(p));
        assert!(b.size().x > 2.0 * b.size().y, "{}", b.size());
    }

    #[test]
    fn gota_solta_aparece_e_fio_alonga() {
        let gota = |fio| {
            let a = Amostra {
                p: Vec3::splat(0.5),
                r: R,
                fio,
                seca: false,
                rala: true,
            };
            let (v, _) = malha_da_caixa(&[a], &params(), Vec3::ZERO, Vec3::ONE, &[]);
            let mut b = Aabb::EMPTY;
            v.iter().for_each(|v| b.grow(Vec3::from_array(v.position)));
            b.size()
        };
        let redonda = gota(Vec3::ZERO);
        assert!((redonda.y - 2.0 * R).abs() < R, "{redonda}");
        let fio = gota(Vec3::Y * 2.5 * R);
        assert!(fio.y > 2.0 * fio.x, "{fio}");
    }

    /// A borda de uma camada de terra ou areia, por material: maior degrau até três raios de altura (trecho mais
    /// íngreme que 55 graus sobre o piso), o mesmo só no primeiro raio, e maior vão até o piso, em raios de grão. `cova`
    /// = as partículas enchem um buraco do terreno e passam um raio dele, como o solo de uma região ativa.
    fn borda(graus: f32, camadas: i32, cova: bool, tipo: &str) -> (f32, f32, f32) {
        let gira = Quat::from_rotation_z(graus.to_radians());
        let bloco = |c: Vec3, m: Vec3| StaticCollider {
            shape: Collider::Box {
                center: gira * c,
                half: m,
                rotation: gira,
            },
            material: MaterialId::default(),
        };
        let fundo = if cova { 6.0 * R } else { 0.0 };
        let meio = 8.0 * R;
        let mut s = vec![bloco(
            Vec3::new(0.0, -0.5 - fundo, 0.0),
            Vec3::new(3.0, 0.5, 3.0),
        )];
        if cova {
            for k in 0..4 {
                let v = Quat::from_rotation_y(k as f32 * std::f32::consts::FRAC_PI_2) * Vec3::X;
                let l = Vec3::Z.cross(v).abs().max_element();
                let ao_longo = if l > 0.5 {
                    Vec3::new(1.0, 0.0, 3.0)
                } else {
                    Vec3::new(3.0, 0.0, 1.0)
                };
                s.push(bloco(
                    v * (meio + 1.0) - Vec3::Y * 0.5,
                    ao_longo.with_y(0.5),
                ));
            }
        }
        let n = if cova { camadas + 3 } else { camadas };
        let mut p = Vec::new();
        for z in -4..4 {
            for y in 0..n {
                for x in -4..4 {
                    let k = p.len() as f32;
                    let t = |m: f32| ((k * m).sin() * 43758.547).fract() * 0.2 * R;
                    let q = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5) * 2.0 * R
                        - Vec3::Y * fundo
                        + Vec3::new(t(12.9898), t(78.233).abs(), t(37.719));
                    p.push(Amostra {
                        p: gira * q,
                        r: R,
                        fio: Vec3::ZERO,
                        seca: tipo == "seca",
                        rala: false,
                    });
                }
            }
        }
        let mut q = params();
        let (a, b) = (Vec3::splat(-1.3), Vec3::splat(1.3));
        q.cell_size = R * 0.7;
        q.kernel_radius = R * 3.5;
        q.iso = 0.42;
        let (v, t) = monte_da_caixa(&p, &q, a, b, &s);
        assert!(!t.is_empty());
        // por fatia em volta: as alturas em que há face íngreme à vista
        let local = |i: u32| gira.inverse() * Vec3::from(v[i as usize].position);
        let mut ingreme = [[false; 200]; 24];
        let mut baixo = [f32::MAX; 24];
        for f in t.chunks(3) {
            let [a, b, c] = [local(f[0]), local(f[1]), local(f[2])];
            let m = (a + b + c) / 3.0;
            let k = ((m.z.atan2(m.x) / std::f32::consts::TAU + 0.5) * 23.99) as usize;
            let (de, ate) = (a.y.min(b.y).min(c.y), a.y.max(b.y).max(c.y));
            baixo[k] = baixo[k].min(de);
            let n = (b - a).cross(c - a).normalize_or_zero();
            // debaixo do piso ninguém vê
            if ate > 0.0 && n.y < 0.57 {
                let em = |y: f32| ((y / (0.05 * R)).max(0.0) as usize).min(200);
                ingreme[k][em(de)..em(ate)].fill(true);
            }
        }
        let conta = |ate: usize| {
            (ingreme.iter())
                .map(|f| f[..ate].iter().filter(|x| **x).count() as f32 * 0.05)
                .fold(0.0, f32::max)
        };
        (
            conta(60),
            conta(20),
            baixo.iter().copied().fold(f32::MIN, f32::max).max(0.0) / R,
        )
    }

    #[test]
    fn borda_da_terra_e_da_areia_acaba_no_chao_em_angulo() {
        let mut ruins = Vec::new();
        for tipo in ["terra", "seca"] {
            for (cova, camadas) in [(true, 1), (false, 1), (false, 2), (false, 4)] {
                for graus in [0.0, 15.0, 30.0, 50.0] {
                    // tanto material solto não para numa ladeira dessas
                    if graus > 45.0 && camadas > 1 {
                        continue;
                    }
                    let (degrau, pe, vao) = borda(graus, camadas, cova, tipo);
                    println!(
                        "{tipo} cova {cova} {camadas} camadas {graus} graus: degrau {degrau:.2} r, no pé {pe:.2} r, \
                         vão {vao:.2} r"
                    );
                    // o barranco continua barranco: só o pé dele deita no piso
                    let labio = if camadas > 2 { pe } else { degrau };
                    if labio.max(vao) > 0.2 {
                        ruins.push(format!(
                            "{tipo} {cova} {camadas} {graus}: {labio:.2} {vao:.2}"
                        ));
                    }
                }
            }
        }
        assert!(ruins.is_empty(), "{ruins:#?}");
    }

    /// Da terra firme à quase lama, a borda volta aos poucos à forma de antes: sem salto quando ela vira lama.
    #[test]
    fn terra_que_encharca_perde_a_borda_em_angulo_aos_poucos() {
        let chao = [caixa(Vec3::new(0.0, -0.5, 0.0), Vec3::new(3.0, 0.5, 3.0))];
        let p: Vec<Amostra> = (0..64)
            .map(|k| Amostra {
                p: Vec3::new((k % 8) as f32 - 3.5, 0.5, (k / 8) as f32 - 3.5) * 2.0 * R,
                r: R,
                fio: Vec3::ZERO,
                seca: false,
                rala: false,
            })
            .collect();
        let q = SurfaceParams {
            cell_size: R * 0.7,
            kernel_radius: R * 3.5,
            iso: 0.42,
            ..params()
        };
        let campo = |firme: f32| {
            let f = vec![firme; p.len()];
            let c = campo_do_monte(&p, &f, &q, Vec3::splat(-0.8), Vec3::splat(0.8), &chao);
            c.expect("campo")
        };
        // altura da superfície em cada coluna
        let topos = |c: &Campo| -> Vec<f32> {
            let [nx, ny, nz] = c.g.n;
            (0..nx * nz)
                .map(|i| {
                    let v = |y: usize| c.dens[c.g.em(i % nx, y, i / nx)];
                    let em = |y: usize| {
                        y as f32 - 1.0 + (v(y - 1) - q.iso) / (v(y - 1) - v(y)).max(1e-6)
                    };
                    let alto = (1..ny).rev().find(|y| v(y - 1) >= q.iso && v(*y) < q.iso);
                    alto.map_or(0.0, |y| (c.g.origem.y + em(y) * c.g.cell).max(0.0))
                })
                .collect()
        };
        let mut antes = topos(&campo(1.0));
        let mut maior = 0.0f32;
        for k in (0..25).rev() {
            let agora = topos(&campo(k as f32 / 25.0));
            let salto = antes
                .iter()
                .zip(&agora)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            maior = maior.max(salto / R);
            antes = agora;
        }
        println!("maior salto de um passo de umidade: {maior:.2} r");
        assert!(maior < 0.35, "salto de {maior} r");
        assert!(
            campo(0.0).beira.iter().all(|b| *b == 0.0),
            "sobrou borda na quase lama"
        );
    }

    /// Encostada numa parede fina, a camada chega a ela com a altura que tem, e nada aparece do outro lado.
    #[test]
    fn terra_encostada_na_parede_nao_afina_nem_a_atravessa() {
        for (tipo, graus) in [("terra", 0.0f32), ("terra", 30.0)] {
            let gira = Quat::from_rotation_z(graus.to_radians());
            let caixa = |c: Vec3, m: Vec3| StaticCollider {
                shape: Collider::Box {
                    center: gira * c,
                    half: m,
                    rotation: gira,
                },
                material: MaterialId::default(),
            };
            let s = [
                caixa(Vec3::new(0.0, -0.5, 0.0), Vec3::new(3.0, 0.5, 3.0)),
                // parede de 2 cm em pé no lado de cima
                caixa(Vec3::new(8.2 * R, 0.5, 0.0), Vec3::new(0.2 * R, 0.5, 3.0)),
            ];
            let mut p = Vec::new();
            for k in 0..8 * 8 * 2 {
                let q = Vec3::new(
                    (k % 8) as f32 - 3.5,
                    (k / 64) as f32 + 0.5,
                    (k / 8 % 8) as f32 - 3.5,
                ) * 2.0
                    * R;
                p.push(Amostra {
                    p: gira * q,
                    r: R,
                    fio: Vec3::ZERO,
                    seca: false,
                    rala: false,
                });
            }
            let (a, b) = (Vec3::splat(-1.3), Vec3::splat(1.3));
            let q = SurfaceParams {
                cell_size: R * 0.7,
                kernel_radius: R * 3.5,
                iso: 0.42,
                ..params()
            };
            let (v, _) = monte_da_caixa(&p, &q, a, b, &s);
            let v: Vec<Vec3> = (v
                .iter()
                .map(|v| gira.inverse() * Vec3::from(v.position) / R))
            .filter(|p| p.y > 0.1)
            .collect();
            let fora = v.iter().map(|p| p.x).fold(f32::MIN, f32::max);
            let alto = |de: f32, ate: f32| {
                (v.iter()
                    .filter(|p| p.z.abs() < 3.0 && (de..ate).contains(&p.x))
                    .map(|p| p.y))
                .fold(0.0, f32::max)
            };
            let (meio, junto) = (alto(3.0, 5.0), alto(7.3, 8.1));
            println!("{tipo} {graus}: até {fora:.2} r, meio {meio:.2}, junto da parede {junto:.2}");
            assert!(fora < 8.4 + 0.2, "{tipo}: passou da parede, até {fora} r");
            assert!(
                junto > meio - 0.6,
                "{tipo}: afinou na parede, {junto} de {meio} r"
            );
        }
    }

    #[test]
    fn areia_em_repouso_tem_encosta_de_34_graus_e_borda_fina() {
        let chao = [caixa(Vec3::new(0.0, -0.3, 0.0), Vec3::new(4.0, 0.3, 4.0))];
        // bloco de 1 m de lado e 30 cm de altura, com tremor
        let mut p = Vec::new();
        for z in -5..5 {
            for y in 0..3 {
                for x in -5..5 {
                    let k = p.len() as f32;
                    let t = |m: f32| ((k * m).sin() * 43758.547).fract() * 0.3 * R;
                    p.push(Amostra {
                        p: Vec3::new(x as f32, y as f32, z as f32) * 2.0 * R
                            + Vec3::splat(R)
                            + Vec3::new(t(12.9898), t(78.233).abs(), t(37.719)),
                        r: R,
                        fio: Vec3::ZERO,
                        seca: true,
                        rala: false,
                    });
                }
            }
        }
        let q = SurfaceParams {
            cell_size: R * 0.7,
            kernel_radius: R * 3.5,
            iso: 0.42,
            max_grid_points: 3_000_000,
        };
        let (v, t) = monte_da_caixa(&p, &q, Vec3::splat(-1.6), Vec3::splat(1.6), &chao);
        assert!(!t.is_empty());
        let fora: Vec<&SurfaceVertex> = v.iter().filter(|v| v.position[1] > 0.01).collect();
        // quase toda a encosta fica abaixo de 45 graus (a malha tem passo de 3,5 cm)
        let ingreme = fora.iter().filter(|v| v.normal[1] < 0.70).count();
        assert!(
            (ingreme as f32) < 0.12 * fora.len() as f32,
            "{ingreme} de {} vértices íngremes",
            fora.len()
        );
        // a borda chega ao chão além do bloco, e o topo não cresce
        let longe = fora.iter().map(|v| v.position[0]).fold(f32::MIN, f32::max);
        let topo = fora.iter().map(|v| v.position[1]).fold(f32::MIN, f32::max);
        assert!(longe > 0.6, "borda em {longe}");
        assert!((0.24..0.36).contains(&topo), "topo em {topo}");
    }

    #[test]
    fn areia_nao_escorre_por_dentro_da_parede() {
        let (mut p, s) = tanque(0.1);
        p.iter_mut().for_each(|a| a.seca = true);
        let q = SurfaceParams {
            cell_size: R * 0.7,
            kernel_radius: R * 3.5,
            iso: 0.42,
            max_grid_points: 3_000_000,
        };
        let (v, _) = monte_da_caixa(&p, &q, Vec3::splat(-1.0), Vec3::splat(2.0), &s);
        let menor = v.iter().map(|v| v.position[0]).fold(f32::MAX, f32::min);
        assert!(menor > -0.1 - R, "vazou até {menor}");
    }

    /// Camada sintética de 6 cm sobre o piso, aberta onde `falta(x, z)`.
    fn camada(falta: impl Fn(f32, f32) -> bool) -> (Grade, Vec<f32>) {
        let cell = R * 0.9;
        let g = Grade {
            n: [31, 14, 31],
            c0: [0; 3],
            primeira: [-15, -5, -15],
            origem: Vec3::new(-15.0, -5.0, -15.0) * cell,
            cell,
            usadas: None,
        };
        let mut d = vec![0.0; g.n.iter().product()];
        for z in 0..31 {
            for y in 0..14 {
                for x in 0..31 {
                    let p = g.ponto(x, y, z);
                    if !falta(p.x / cell, p.z / cell) && p.y < 0.06 {
                        d[g.em(x, y, z)] = 1.0;
                    }
                }
            }
        }
        (g, d)
    }

    /// Altura da superfície na coluna `(x, z)`, em células a partir do meio da grade.
    fn altura_em(g: &Grade, d: &[f32], x: i32, z: i32) -> f32 {
        (0..g.n[1])
            .rev()
            .map(|y| g.ponto((x + 15) as usize, y, (z + 15) as usize).y)
            .zip((0..g.n[1]).rev())
            .find(|(_, y)| d[g.em((x + 15) as usize, *y, (z + 15) as usize)] >= 0.5)
            .map_or(f32::MIN, |(y, _)| y)
    }

    #[test]
    fn fenda_estreita_fecha_em_sulco_e_nao_atravessa_tabua() {
        let chao = caixa(Vec3::new(0.0, -0.2, 0.0), Vec3::new(3.0, 0.2, 3.0)).shape;
        let fenda = |x: f32, _: f32| x.abs() < 0.6;
        let (g, mut d) = camada(fenda);
        let cheia = altura_em(&g, &d, 6, 0);
        assert!(altura_em(&g, &d, 0, 0) < 0.0);
        rasar(
            &g,
            &mut d,
            &[Perto::novo(&chao)],
            0.5,
            &vec![false; g.n[0] * g.n[2]],
        );
        let sulco = altura_em(&g, &d, 0, 0);
        assert!(
            sulco >= 0.0 && sulco < cheia,
            "sulco {sulco}, em volta {cheia}"
        );
        assert_eq!(altura_em(&g, &d, 6, 0), cheia);
        // tábua de 1 cm entre as colunas: nem fecha a fenda, nem passa para o lado seco
        let tabua = caixa(
            Vec3::new(0.5 * g.cell, 0.1, 0.0),
            Vec3::new(0.005, 0.1, 3.0),
        )
        .shape;
        let (g, mut d) = camada(|x, _| x < 0.6);
        rasar(
            &g,
            &mut d,
            &[Perto::novo(&chao), Perto::novo(&tabua)],
            0.5,
            &vec![false; g.n[0] * g.n[2]],
        );
        for x in -4..=0 {
            assert!(altura_em(&g, &d, x, 0) < 0.0, "atravessou a tábua em {x}");
        }
        assert!(altura_em(&g, &d, 1, 0) >= 0.0, "sumiu junto da tábua");
    }

    #[test]
    fn sulco_largo_e_filetes_separados_continuam_abertos() {
        let chao = caixa(Vec3::new(0.0, -0.2, 0.0), Vec3::new(3.0, 0.2, 3.0)).shape;
        let (g, mut d) = camada(|x, _| x.abs() < 2.6);
        rasar(
            &g,
            &mut d,
            &[Perto::novo(&chao)],
            0.5,
            &vec![false; g.n[0] * g.n[2]],
        );
        assert!(altura_em(&g, &d, 0, 0) < 0.0, "o sulco de roda sumiu");
        let (g, mut d) = camada(|x, _| x.abs() < 0.6 || x.abs() > 1.6);
        rasar(
            &g,
            &mut d,
            &[Perto::novo(&chao)],
            0.5,
            &vec![false; g.n[0] * g.n[2]],
        );
        assert!(altura_em(&g, &d, 0, 0) < 0.0, "dois filetes viraram um");
    }

    #[test]
    fn gota_encostada_em_parede_ou_canto_nao_aparece_do_outro_lado() {
        for grossa in [0.005, 0.02, 0.1] {
            let lado = |c: Vec3, m: Vec3| caixa(c, m);
            let paredes = [
                lado(Vec3::new(-grossa, 0.5, 0.0), Vec3::new(grossa, 0.5, 1.0)),
                lado(Vec3::new(0.0, 0.5, -grossa), Vec3::new(1.0, 0.5, grossa)),
            ];
            for (quais, p) in [
                (&paredes[..1], Vec3::new(R, 0.4, 0.3)),
                (&paredes[..], Vec3::new(R, 0.4, R)),
            ] {
                let gota = [Amostra {
                    p,
                    r: R,
                    fio: Vec3::ZERO,
                    seca: false,
                    rala: true,
                }];
                let (v, t) =
                    malha_da_caixa(&gota, &params(), Vec3::splat(-1.0), Vec3::splat(1.0), quais);
                assert!(!t.is_empty());
                let menor = |e: usize| v.iter().map(|v| v.position[e]).fold(f32::MAX, f32::min);
                let fora = -2.0 * grossa - 0.02;
                assert!(menor(0) > fora, "parede de {grossa}: x {}", menor(0));
                assert!(
                    quais.len() == 1 || menor(2) > fora,
                    "canto de {grossa}: z {}",
                    menor(2)
                );
            }
        }
    }

    #[test]
    fn camada_no_piso_guarda_a_espessura() {
        let chao = [caixa(Vec3::new(0.0, -0.2, 0.0), Vec3::new(3.0, 0.2, 3.0))];
        let mut p = Vec::new();
        for z in -14..14 {
            for x in -14..14 {
                p.push(Amostra {
                    p: Vec3::new(x as f32 * 2.0 * R + R, R, z as f32 * 2.0 * R + R),
                    r: R,
                    fio: Vec3::ZERO,
                    seca: false,
                    rala: true,
                });
            }
        }
        let (v, _) = malha_da_caixa(&p, &params(), Vec3::splat(-0.6), Vec3::splat(0.6), &chao);
        let topo: Vec<f32> = v
            .iter()
            .filter(|v| v.normal[1] > 0.7)
            .map(|v| v.position[1])
            .collect();
        let (a, b) = topo
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(*y), b.max(*y)));
        assert!(
            !topo.is_empty() && a > 1.2 * R && b < 3.2 * R,
            "topo de {a} a {b}"
        );
    }

    /// Película rente a uma parede chega até ela, onde quer que a face caia entre duas linhas da grade.
    #[test]
    fn pelicula_encosta_na_parede() {
        let cell = params().cell_size;
        for k in 0..8 {
            let face = 0.3 + k as f32 / 8.0 * cell;
            let solidos = [
                caixa(Vec3::new(0.0, -0.2, 0.0), Vec3::new(3.0, 0.2, 3.0)),
                caixa(Vec3::new(face + 0.05, 0.4, 0.0), Vec3::new(0.05, 0.4, 3.0)),
            ];
            let p: Vec<Amostra> = (-6..6)
                .map(|z| Amostra {
                    p: Vec3::new(face - 1.2 * R, R, z as f32 * 3.0 * R),
                    r: R,
                    fio: Vec3::ZERO,
                    seca: false,
                    rala: true,
                })
                .collect();
            let (v, _) =
                malha_da_caixa(&p, &params(), Vec3::splat(-1.1), Vec3::splat(0.8), &solidos);
            for j in -10..=10 {
                let z = j as f32 * cell;
                let longe = v
                    .iter()
                    .filter(|v| (v.position[2] - z).abs() < 1e-3 && v.normal[1] > 0.6)
                    .map(|v| v.position[0])
                    .fold(f32::MIN, f32::max);
                assert!(
                    longe >= face,
                    "face {face:.3}, z {z:.2}: a água acaba {:.1} mm antes",
                    (face - longe) * 1000.0
                );
            }
        }
    }

    fn gota(p: Vec3) -> Amostra {
        Amostra {
            p,
            r: R,
            fio: Vec3::ZERO,
            seca: false,
            rala: true,
        }
    }

    /// Barranco que sobe para +x com água parada em y = 0, de x = -34 r até a beira; `ve` escolhe as gotas.
    fn barranco(graus: f32, ve: impl Fn(Vec3) -> bool) -> (Vec<Amostra>, StaticCollider) {
        let giro = Quat::from_rotation_z(graus.to_radians());
        let mut rampa = caixa(giro * Vec3::Y * -0.4, Vec3::new(6.0, 0.4, 4.0));
        if let Collider::Box { rotation, .. } = &mut rampa.shape {
            *rotation = giro;
        }
        let mut p = Vec::new();
        for (z, x) in (-7..=7).flat_map(|z| (-17..=0).map(move |x| (z, x))) {
            for y in 0..22 {
                let q = Vec3::new(2.0 * x as f32, -1.0 - 2.0 * y as f32, 2.0 * z as f32) * R;
                // só o que está em cima do barranco
                let acima = (giro * Vec3::Y).dot(q) > 0.0;
                if acima && rampa.shape.signed_distance(q).0 >= 0.95 * R && ve(q) {
                    p.push(gota(q));
                }
            }
        }
        (p, rampa)
    }

    /// Água parada contra um barranco: a superfície segue no nível das gotas até a última, sem vala.
    #[test]
    fn margem_inclinada_segue_o_nivel_ate_a_beira() {
        let mut ruins = Vec::new();
        for graus in [15.0f32, 30.0, 50.0] {
            let (p, rampa) = barranco(graus, |_| true);
            let (a, b) = (Vec3::new(-1.9, -2.4, -0.9), Vec3::new(0.7, 0.4, 0.9));
            let (v, _) = malha_da_caixa(&p, &params(), a, b, &[rampa]);
            // a última coluna de gotas com o topo no nível
            let beira = (p.iter())
                .filter(|a| a.p.y > -1.5 * R)
                .map(|a| a.p.x / R)
                .fold(f32::MIN, f32::max);
            let perfil: Vec<f32> = (-20..=beira as i32)
                .map(|x| {
                    v.iter()
                        .map(|v| Vec3::from_array(v.position) / R)
                        .filter(|p| p.z.abs() < 4.0 && (p.x - x as f32).abs() <= 0.6)
                        .map(|p| p.y)
                        .fold(f32::MIN, f32::max)
                })
                .collect();
            println!("{graus} graus, de -20 r a {beira:.0} r: {perfil:.2?}");
            let pior = perfil.iter().map(|y| y.abs()).fold(0.0, f32::max);
            if pior > 0.5 {
                ruins.push(format!("{graus} graus: {pior:.2} r fora do nível"));
            }
        }
        assert!(ruins.is_empty(), "{ruins:?}");
    }

    /// Uma parede que corta o barranco, fina ou grossa, segura a água: do outro lado a superfície é a mesma que a
    /// água de lá teria sozinha, e nenhuma se lá é seco.
    #[test]
    fn margem_inclinada_nao_atravessa_parede() {
        let mut ruins = Vec::new();
        for (graus, grossa) in [15.0f32, 30.0, 50.0]
            .into_iter()
            .flat_map(|g| [(g, 0.004), (g, 0.5 * R)])
        {
            for outra in [false, true] {
                // do lado de lá, seco ou com a água 6 r mais baixa
                let ve = |q: Vec3| q.z < -0.5 * R || (outra && q.z > 1.5 * R && q.y < -6.5 * R);
                let (p, rampa) = barranco(graus, ve);
                let parede = caixa(Vec3::new(0.0, 0.0, 0.1 * R), Vec3::new(6.0, 3.0, grossa));
                let (a, b) = (Vec3::new(-1.9, -2.4, -0.9), Vec3::new(0.7, 0.4, 0.9));
                let s = [rampa, parede];
                // só a face de cima da margem, a que se vê: o casco do fundo do lago fica debaixo d'água ou do chão, e na
                // água funda a soma das gotas já passa pela parede fina. Quem compara olha um pouco além do corte, para
                // o corte não contar como diferença
                let de_la = |p: &[Amostra], corte: f32| -> Vec<Vec3> {
                    let (v, _) = malha_da_caixa(p, &params(), a, b, &s);
                    v.iter()
                        .map(|v| Vec3::from_array(v.position) / R)
                        .filter(|p| p.y > corte - 10.0)
                        .filter(|p| {
                            let alto = p.y - p.x * graus.to_radians().tan();
                            alto > corte - 1.8 && alto < 6.5 - corte
                        })
                        .filter(|p| p.z > corte && p.x.abs() < 34.0 && p.x < 9.5 - corte)
                        .collect()
                };
                let sozinha: Vec<Amostra> =
                    (p.iter().filter(|a| a.p.z > 0.0).map(|a| gota(a.p))).collect();
                let (com, sem) = (de_la(&p, 1.5), de_la(&sozinha, 0.5));
                let pior = (com.iter())
                    .map(|p| sem.iter().map(|q| p.distance(*q)).fold(f32::MAX, f32::min))
                    .fold(0.0, f32::max);
                println!(
                    "{graus} graus, meia {grossa} m, água lá {outra}: {} e {} pontos, {pior:.3} r",
                    com.len(),
                    sem.len()
                );
                assert_eq!(outra, !com.is_empty(), "{graus} graus, meia {grossa} m");
                if pior >= 0.1 {
                    ruins.push(format!("{graus} graus, meia {grossa} m: {pior:.2} r"));
                }
            }
        }
        assert!(ruins.is_empty(), "{ruins:?}");
    }

    /// O mesmo barranco nas colunas, a superfície que a placa também faz: no nível até a beira, e nada do outro lado
    /// de uma parede.
    #[test]
    fn margem_inclinada_nas_colunas() {
        use colunas::{Colunas, GotaDeColuna};
        let mut ruins = Vec::new();
        for (graus, com_parede) in [15.0f32, 30.0, 50.0]
            .into_iter()
            .flat_map(|g| [(g, false), (g, true)])
        {
            let ve = |q: Vec3| !com_parede || q.z < -2.5 * R || (q.z > 2.5 * R && q.y < -6.5 * R);
            let (p, rampa) = barranco(graus, ve);
            // a fina, nas colunas, é do campo 3D
            let parede = caixa(Vec3::ZERO, Vec3::new(6.0, 3.0, 1.5 * R));
            let mut solidos = vec![rampa];
            solidos.extend(com_parede.then_some(parede));
            let sozinha: Vec<Amostra> =
                (p.iter().filter(|a| a.p.z > 0.0).map(|a| gota(a.p))).collect();
            let alturas = |p: &[Amostra]| -> Vec<(i32, i32, f32)> {
                let gotas: Vec<GotaDeColuna> = (p.iter())
                    .map(|a| GotaDeColuna {
                        p: a.p,
                        r: a.r,
                        rala: true,
                        tinta: [0.0; 4],
                        densidade: 0.0,
                        espuma: 0.0,
                    })
                    .collect();
                let mut c = Colunas::default();
                c.montar(&gotas, &params(), &solidos, Vec3::ZERO);
                let n = (34.0 * R / params().cell_size) as i32;
                (-n..n)
                    .flat_map(|x| (-9..=9).map(move |z| (x, z)))
                    .filter_map(|(x, z)| Some((x, z, c.altura(x, z)?)))
                    .collect()
            };
            let cell = params().cell_size / R;
            let v = alturas(&p);
            if com_parede {
                let sem = alturas(&sozinha);
                let la = |v: &[(i32, i32, f32)]| -> Vec<(i32, i32, f32)> {
                    let (de, ate) = ((1.6 / cell).ceil() as i32, (8.0 / cell) as i32);
                    (v.iter().copied())
                        .filter(|(_, z, _)| (de..=ate).contains(z))
                        .collect()
                };
                let (com, sem) = (la(&v), la(&sem));
                assert!(!sem.is_empty());
                if com.len() != sem.len() {
                    ruins.push(format!(
                        "{graus} graus: {} e {} colunas",
                        com.len(),
                        sem.len()
                    ));
                }
                let pior = (com.iter().zip(&sem))
                    .map(|(a, b)| (a.2 - b.2).abs() / R)
                    .fold(0.0, f32::max);
                println!("{graus} graus, com parede: {pior:.3} r do outro lado");
                if pior > 0.1 {
                    ruins.push(format!(
                        "{graus} graus: {pior:.2} r do outro lado da parede"
                    ));
                }
                continue;
            }
            let beira = (p.iter())
                .filter(|a| a.p.y > -1.5 * R)
                .map(|a| a.p.x / R)
                .fold(f32::MIN, f32::max);
            let perfil: Vec<f32> = (v.iter())
                .filter(|(x, z, _)| {
                    let x = *x as f32 * cell;
                    *z == 0 && x > -20.0 && x <= beira
                })
                .map(|(.., y)| y / R)
                .collect();
            println!("{graus} graus, colunas até {beira:.0} r: {perfil:.2?}");
            let pior = perfil.iter().map(|y| y.abs()).fold(0.0, f32::max);
            if pior > 0.5 || perfil.len() < 10 {
                ruins.push(format!("{graus} graus: {pior:.2} r fora do nível"));
            }
        }
        assert!(ruins.is_empty(), "{ruins:?}");
    }

    /// Água que acaba antes da margem, no meio do barranco: a superfície desce ao chão aos poucos, sem parede.
    #[test]
    fn agua_que_acaba_longe_da_margem_desce_aos_poucos() {
        use colunas::{Colunas, GotaDeColuna};
        for (graus, fim) in [(15.0f32, -15.0f32), (15.0, -20.0), (30.0, -12.0)] {
            let (p, rampa) = barranco(graus, |q| q.x < fim * R);
            let gotas: Vec<GotaDeColuna> = (p.iter())
                .map(|a| GotaDeColuna {
                    p: a.p,
                    r: a.r,
                    rala: true,
                    tinta: [0.0; 4],
                    densidade: 0.0,
                    espuma: 0.0,
                })
                .collect();
            let mut c = Colunas::default();
            c.montar(&gotas, &params(), &[rampa], Vec3::ZERO);
            let cell = params().cell_size / R;
            let perfil: Vec<f32> = ((-26.0 / cell) as i32..0)
                .map(|x| {
                    let chao = x as f32 * cell * graus.to_radians().tan();
                    c.altura(x, 0).map_or(chao, |y| (y / R).max(chao))
                })
                .collect();
            let queda = (perfil.windows(2)).fold(0.0f32, |q, w| q.max(w[0] - w[1]));
            println!("{graus} graus, água até {fim} r: maior queda {queda:.2} r em {perfil:.2?}");
            // pela espessura sozinha, sem o nível, a maior destas é de 1,9: com ele a frente fica pouco mais alta
            assert!(
                queda < 2.5,
                "{graus} graus, até {fim} r: queda de {queda:.2} r"
            );
        }
    }

    #[test]
    fn camada_de_uma_particula_termina_em_cunha() {
        let chao = [caixa(Vec3::new(0.0, -0.2, 0.0), Vec3::new(3.0, 0.2, 3.0))];
        let mut p = Vec::new();
        for z in -14..14 {
            for x in -14..0 {
                p.push(Amostra {
                    p: Vec3::new(x as f32 * 2.0 * R + R, R, z as f32 * 2.0 * R + R),
                    r: R,
                    fio: Vec3::ZERO,
                    seca: false,
                    rala: true,
                });
            }
        }
        let (v, _) = malha_da_caixa(&p, &params(), Vec3::splat(-1.4), Vec3::splat(0.8), &chao);
        let beira: Vec<&SurfaceVertex> = v
            .iter()
            .filter(|v| v.position[0] > -0.3 && v.position[2].abs() < 0.6 && v.position[1] > 0.002)
            .collect();
        assert!(beira.len() > 50);
        let ingreme = beira.iter().filter(|v| v.normal[1] < 0.6).count();
        assert!(
            ingreme * 10 < beira.len(),
            "{ingreme} de {} vértices íngremes",
            beira.len()
        );
        // recorte irregular: o fim da camada não é uma reta. O filme é mais baixo que uma célula, e os
        // vértices dele caem nas linhas da grade: o fim é onde a altura, entre dois deles, passa de 1 cm
        let cell = params().cell_size;
        let fim = |z: f32| {
            let mut linha: Vec<[f32; 2]> = v
                .iter()
                .filter(|v| (v.position[2] - z).abs() < 1e-3 && v.position[0] > -0.3)
                .filter(|v| v.normal[1] > 0.3)
                .map(|v| [v.position[0], v.position[1]])
                .collect();
            linha.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let par = linha
                .windows(2)
                .rfind(|w| w[0][1] >= 0.01 && w[1][1] < 0.01);
            let [[x0, y0], [x1, y1]] = par.map(|w| [w[0], w[1]]).expect("a camada acaba");
            x0 + (x1 - x0) * (y0 - 0.01) / (y0 - y1)
        };
        let f: Vec<f32> = (-12..=12).map(|k| fim(k as f32 * cell)).collect();
        println!("fim da camada: {f:.3?}");
        let (a, b) = f
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(*x), b.max(*x)));
        assert!(b - a > 0.02, "beira reta: varia {} m: {f:.3?}", b - a);
    }

    /// Quanto custa cada etapa numa fonte de 200 partículas, na qualidade média:
    /// `cargo test --release -p render --lib custo_da_fonte -- --ignored --nocapture`
    #[test]
    #[ignore = "medida, não prova"]
    fn custo_da_fonte() {
        use std::time::Instant;
        let r = 0.09;
        let q = SurfaceParams {
            cell_size: r * 1.3,
            kernel_radius: r * 3.0,
            iso: 0.5,
            max_grid_points: 24_000_000,
        };
        let mut p = Vec::new();
        for k in 0..200 {
            let t = |m: f32| ((k as f32 * m).sin() * 43758.547).fract() * 0.3 * r;
            p.push(Amostra {
                p: Vec3::new((k % 10) as f32, (k / 100) as f32, (k / 10 % 10) as f32) * 2.0 * r
                    + Vec3::splat(r)
                    + Vec3::new(t(12.9898), t(78.233).abs(), t(37.719)),
                r,
                fio: Vec3::ZERO,
                seca: false,
                rala: true,
            });
        }
        let s = [
            caixa(Vec3::new(0.0, -0.5, 0.0), Vec3::new(30.0, 0.5, 30.0)),
            caixa(Vec3::new(0.9, 0.3, -0.15), Vec3::new(1.3, 0.3, 0.15)),
            caixa(Vec3::new(0.9, 0.3, 1.95), Vec3::new(1.3, 0.3, 0.15)),
            caixa(Vec3::new(-0.15, 0.3, 0.9), Vec3::new(0.15, 0.3, 1.0)),
            caixa(Vec3::new(1.95, 0.3, 0.9), Vec3::new(0.15, 0.3, 1.0)),
        ];
        let h = q.kernel_radius;
        let lado = 24.0 * q.cell_size;
        let vistas = Vistas::default();
        let mut ms = [0f64; 8];
        let voltas = 20;
        for _ in 0..voltas {
            let min = Vec3::new(-0.5, -1.0, -0.5) * lado;
            let mut t = Instant::now();
            let mut marca = |ms: &mut [f64; 8], k: usize| {
                ms[k] += t.elapsed().as_secs_f64() * 1000.0;
                t = Instant::now();
            };
            let alcance = (h + q.cell_size * RASO as f32).max(ESPALHA * r + q.cell_size);
            let folga = [FOLGA_BEIRA; 3];
            let g = grade_da_caixa(&p, &q, min, min + Vec3::splat(2.0 * lado), alcance, folga)
                .expect("cabe");
            let soma = somar(&g, &p, h);
            let mut d = soma.clone();
            marca(&mut ms, 0);
            let v = solidos_da_grade(&g, &s, h);
            encostar(&g, &mut d, &v, h);
            marca(&mut ms, 1);
            miolos(&g, &p, &soma, &mut d, &v);
            marca(&mut ms, 2);
            nivelar(&g, &mut d);
            marca(&mut ms, 3);
            rasar(&g, &mut d, &v, q.iso, &vec![false; g.n[0] * g.n[2]]);
            marca(&mut ms, 4);
            espalhar(&g, &mut d, &soma, &p, &v, q.iso, &vistas);
            marca(&mut ms, 7);
            ms[6] += g.n.iter().product::<usize>() as f64 * 1e-6;
            let c = Campo {
                g,
                dens: d,
                folga,
                so: None,
                beira: Vec::new(),
            };
            std::hint::black_box(c.malha(TUDO.0, TUDO.1, &q));
            marca(&mut ms, 5);
        }
        for (n, v) in [
            "somar",
            "encostar",
            "miolos",
            "nivelar",
            "rasar",
            "extrair",
            "pontos (mil)",
            "espalhar",
        ]
        .iter()
        .zip(ms)
        {
            println!(
                "{n:<14} {:8.3}",
                v / voltas as f64 * if n.starts_with("pontos") { 1000.0 } else { 1.0 }
            );
        }
    }
}
