//! Paisagem só visual em volta e em cima da simulação: horizonte além do fim do mundo e grama perto
//! da câmera. Nada daqui colide nem entra no `Sim`.

use super::malhas::{fnv, oficina::Oficina};
use crate::hibridos::transformar_caixa;
use crate::scene::{
    Finish, MaterialState, RenderScene, VisualMaterial, VisualMesh, VisualMeshKind,
};
use crate::scene::{ObjetoCena, Pose, VisualVertex};
use crate::terrain::{TerrainMesh, TerrainVertex};
use glam::{Vec2, Vec3};
use sim_core::{Aabb, Collider, Heightfield};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use world::ext::rio::Tracado;
use world::quadro::QuadroMundo;
use world::scene::Horizonte;

// ---------------------------------------------------------------- ruído igual ao de common.wgsl

fn pcg(v: u32) -> u32 {
    let e = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let w = ((e >> ((e >> 28) + 4)) ^ e).wrapping_mul(277_803_737);
    (w >> 22) ^ w
}

fn acaso(v: u32) -> f32 {
    pcg(v) as f32 * (1.0 / 4_294_967_295.0)
}

fn hash2(x: i32, y: i32) -> f32 {
    acaso_bruto(pcg(x as u32 ^ pcg((y as u32).wrapping_add(0x9e37_79b9))))
}

fn acaso_bruto(h: u32) -> f32 {
    h as f32 * (1.0 / 4_294_967_295.0)
}

fn ruido(p: Vec2) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let (x, y) = (i.x as i32, i.y as i32);
    let l = |a: f32, b: f32, t: f32| a + (b - a) * t;
    l(
        l(hash2(x, y), hash2(x + 1, y), u.x),
        l(hash2(x, y + 1), hash2(x + 1, y + 1), u.x),
        u.y,
    )
}

fn fbm(p: Vec2, oitavas: u32) -> f32 {
    let (mut soma, mut amp, mut norma, mut q) = (0.0, 0.5, 0.0, p);
    for _ in 0..oitavas {
        soma += ruido(q) * amp;
        norma += amp;
        q = q * 2.03 + Vec2::new(17.1, 9.7);
        amp *= 0.5;
    }
    soma / norma
}

fn degrau(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Quanto do chão é grama no ponto, 0..1. A mesma conta de `grama_no_chao` em `mesh.wgsl`.
fn grama_no_chao(p: Vec2, inclinacao: f32, cobertura: f32) -> f32 {
    let mancha = fbm(p * 0.035 + Vec2::splat(7.3), 3) * 0.6 + fbm(p * 0.31, 3) * 0.4;
    let limiar = 0.68 - 0.3 * cobertura;
    degrau(limiar - 0.07, limiar + 0.07, mancha)
        * (1.0 - degrau(0.12, 0.3, inclinacao))
        * degrau(0.02, 0.2, cobertura)
}

/// Cobertura natural de grama do material: terra solta cria grama; areia, pedra e piso, não.
pub(super) fn cobertura_do_material(nome: &str) -> f32 {
    let n = nome.to_lowercase();
    if ["terra", "solo", "humus", "grama", "campo"]
        .iter()
        .any(|x| n.contains(x))
    {
        1.0
    } else {
        0.0
    }
}

/// O ponto `p` do terreno está coberto de capim.
pub(super) fn capim_em(q: &QuadroMundo, p: Vec3) -> bool {
    q.terreno.iter().any(|c| match &c.shape {
        Collider::Heightfield(h) if h.nz > 1 && h.covers(p.x, p.z) => {
            let nome = q.materiais.name(c.material);
            let cobertura = cobertura_do_material(nome) * fator_do_clima(q);
            (h.height_at(p.x, p.z) - p.y).abs() < 0.15
                && grama_no_chao(
                    Vec2::new(p.x, p.z),
                    1.0 - h.normal_at(p.x, p.z).y,
                    cobertura,
                ) > 0.5
        }
        _ => false,
    })
}

/// Umidade do clima da cena como fator da cobertura (deserto = 0).
pub(super) fn fator_do_clima(q: &QuadroMundo) -> f32 {
    let c = &q.clima.base;
    if c.temperatura < 2.0 {
        return 0.0;
    }
    degrau(0.2, 0.6, c.umidade_relativa)
}

// ---------------------------------------------------------------- horizonte

/// Distâncias dos anéis além da borda, m.
const ANEIS: [f32; 11] = [
    0.0, 3.0, 9.0, 24.0, 60.0, 140.0, 300.0, 620.0, 1200.0, 2200.0, 4000.0,
];

/// Relevo distante: morros suaves que crescem com a distância.
fn morros(p: Vec2, d: f32) -> f32 {
    let alto = (d * 0.05).min(70.0);
    (fbm(p * 0.0021 + Vec2::splat(3.7), 4) - 0.42) * alto * degrau(20.0, 500.0, d)
}

/// A cena tem mapa de alturas: o horizonte continua a borda dele.
pub(super) fn tem_mapa(q: &QuadroMundo) -> bool {
    maior_mapa(q).is_some()
}

fn mapas(q: &QuadroMundo) -> impl Iterator<Item = &Heightfield> {
    q.terreno.iter().filter_map(|c| match &c.shape {
        Collider::Heightfield(h) if h.nx > 1 && h.nz > 1 => Some(h),
        _ => None,
    })
}

fn maior_mapa(q: &QuadroMundo) -> Option<&Heightfield> {
    let area = |h: &Heightfield| h.cell * h.cell * (h.nx * h.nz) as f32;
    mapas(q).max_by(|a, b| area(a).total_cmp(&area(b)))
}

/// Retângulo (mínimo, máximo) de um mapa no plano.
fn retangulo(h: &Heightfield) -> (Vec2, Vec2) {
    let a = Vec2::new(h.origin.x, h.origin.z);
    let lado = Vec2::new((h.nx - 1) as f32, (h.nz - 1) as f32) * h.cell;
    (a, a + lado)
}

/// Contorno (posição e altura) do chão feito de um mapa por região: anda pela borda de todos juntos. Pela
/// borda de um só, os anéis passariam por cima ou por baixo dos vizinhos.
fn contorno_de_todos(ms: &[&Heightfield]) -> Vec<(Vec2, f32)> {
    let (lo, hi) = ms.iter().fold(
        (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
        |(lo, hi), h| {
            let (a, b) = retangulo(h);
            (lo.min(a), hi.max(b))
        },
    );
    let altura = |p: Vec2| -> f32 {
        let longe = |h: &Heightfield| {
            let (a, b) = retangulo(h);
            p.distance_squared(p.clamp(a, b))
        };
        ms.iter()
            .min_by(|a, b| longe(a).total_cmp(&longe(b)))
            .map_or(0.0, |h| {
                let i = (p - Vec2::new(h.origin.x, h.origin.z)) / h.cell;
                h.sample(i.x.round() as i64, i.y.round() as i64)
            })
    };
    let lado = hi - lo;
    let n = |x: f32| ((x / (lado.x + lado.y) * 200.0).ceil() as usize).max(1);
    let (nx, nz) = (n(lado.x), n(lado.y));
    let em = |k: usize, n: usize| k as f32 / n as f32;
    // anti-horário visto de cima, como o contorno de um mapa só
    (0..nz)
        .map(|k| Vec2::new(lo.x, lo.y + lado.y * em(k, nz)))
        .chain((0..nx).map(|k| Vec2::new(lo.x + lado.x * em(k, nx), hi.y)))
        .chain((0..nz).map(|k| Vec2::new(hi.x, hi.y - lado.y * em(k, nz))))
        .chain((0..nx).map(|k| Vec2::new(hi.x - lado.x * em(k, nx), lo.y)))
        .map(|p| (p, altura(p)))
        .collect()
}

/// Contorno de um mapa só, nos pontos dele: no máximo ~400.
fn contorno_de_um(h: &Heightfield) -> Vec<(Vec2, f32)> {
    let (nx, nz) = (h.nx as usize, h.nz as usize);
    // anti-horário visto de cima (y para o leitor)
    let passo = ((nx + nz) * 2 / 400).max(1);
    let mut borda: Vec<(usize, usize)> = Vec::new();
    borda.extend((0..nz - 1).step_by(passo).map(|k| (0, k)));
    borda.extend((0..nx - 1).step_by(passo).map(|k| (k, nz - 1)));
    borda.extend((1..nz).rev().step_by(passo).map(|k| (nx - 1, k)));
    borda.extend((1..nx).rev().step_by(passo).map(|k| (k, 0)));
    borda
        .iter()
        .map(|&(i, k)| {
            let p = Vec2::new(
                h.origin.x + i as f32 * h.cell,
                h.origin.z + k as f32 * h.cell,
            );
            (p, h.sample(i as i64, k as i64))
        })
        .collect()
}

/// Chão além do fim do mapa de alturas. Continua a borda (altura, cor e cobertura do ponto mais
/// perto) e se afasta em anéis até sumir na névoa. `None` sem mapa: ver [`planicie`].
pub(super) fn horizonte(terreno: &TerrainMesh, q: &QuadroMundo) -> Option<TerrainMesh> {
    let ms: Vec<&Heightfield> = mapas(q).collect();
    if ms.is_empty() || terreno.indices.is_empty() {
        return None;
    }
    let contorno = match ms[..] {
        [h] => contorno_de_um(h),
        _ => contorno_de_todos(&ms),
    };
    // de longe, a altura média da borda. Num mundo de muitas regiões, com serra numa beira e vale na outra, a média
    // daria um paredão em volta do vale: a beira baixa segue baixa, e a serra desce até a altura das baixas
    let mut ys: Vec<f32> = contorno.iter().map(|b| b.1).collect();
    ys.sort_by(f32::total_cmp);
    let media = ys.iter().sum::<f32>() / ys.len() as f32;
    let baixa = ys[ys.len() / 4];
    let varios = ms.len() > 1;
    match q.horizonte {
        Horizonte::Desligado => None,
        Horizonte::Automatico if varios => Some(em_volta(&contorno, terreno, |y| baixa.min(y))),
        Horizonte::Automatico => Some(em_volta(&contorno, terreno, |_| media)),
        Horizonte::Altura(y) => Some(em_volta(&contorno, terreno, |_| y)),
    }
}

/// Anéis em volta do contorno (posição e altura) do chão. `longe` diz a altura distante de um ponto da borda.
fn em_volta(borda: &[(Vec2, f32)], t: &TerrainMesh, longe: impl Fn(f32) -> f32) -> TerrainMesh {
    let (lo, hi) = borda.iter().fold(
        (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
        |(lo, hi), (p, _)| (lo.min(*p), hi.max(*p)),
    );
    // vértice do terreno em cada ponto do contorno (a malha começa pelo mapa, linha a linha, quando
    // ele é o primeiro colisor; senão, o mais perto)
    let perto = |x: f32, z: f32| -> TerrainVertex {
        t.vertices
            .iter()
            .min_by(|a, b| {
                let d =
                    |v: &TerrainVertex| (v.position[0] - x).powi(2) + (v.position[2] - z).powi(2);
                d(a).total_cmp(&d(b))
            })
            .copied()
            .unwrap_or_default()
    };
    let centro = (lo + hi) * 0.5;
    let base: Vec<(Vec2, Vec2, f32, TerrainVertex)> = borda
        .iter()
        .map(|&(p, y)| {
            // para fora: perpendicular ao lado, abrindo nos cantos
            let r = (p - centro) / ((hi - lo) * 0.5);
            let fora = (Vec2::new(r.x.powi(5), r.y.powi(5))).normalize_or(Vec2::X);
            (p, fora, y, perto(p.x, p.y))
        })
        .collect();
    aneis(&base, longe)
}

/// Folga da planície abaixo do ponto mais baixo da cena, m.
const FOLGA: f32 = 0.12;

/// Chão da cena com este meio lado, m, já vai até a névoa: a planície só atrapalharia.
const CHAO_PROPRIO: f32 = 700.0;

/// Parte do que se vê de cima que está apoiada no nível mais baixo, 0..1. Pouco apoio = ilhas no ar.
fn apoiado(itens: &[Aabb], b: &Aabb) -> f32 {
    const N: usize = 32;
    let (mut tudo, mut baixo) = (0u32, 0u32);
    let passo = b.size() / N as f32;
    for k in 0..N * N {
        let x = b.min.x + ((k % N) as f32 + 0.5) * passo.x;
        let z = b.min.z + ((k / N) as f32 + 0.5) * passo.z;
        let mut aqui = itens
            .iter()
            .filter(|i| x >= i.min.x && x <= i.max.x && z >= i.min.z && z <= i.max.z)
            .peekable();
        tudo += u32::from(aqui.peek().is_some());
        baixo += u32::from(aqui.any(|i| i.min.y < b.min.y + 1.0));
    }
    baixo as f32 / tudo.max(1) as f32
}

/// Planície em volta e embaixo de uma cena sem mapa de alturas, abaixo de tudo o que é parado.
/// `parados` = caixas dos modelos parados; corpos que se mexem não contam. `None` = a cena é
/// suspensa, tem chão próprio até longe ou não quer horizonte.
#[cfg(test)]
pub(super) fn planicie(q: &QuadroMundo, cor: Vec3, parados: &[Aabb]) -> Option<TerrainMesh> {
    medidas_da_planicie(q, parados).map(|m| malha_da_planicie(q, cor, m))
}

/// Centro, meia extensão e altura da planície, em centímetros: a malha só é refeita quando mudam.
pub(super) type MedidasPlanicie = [i32; 7];

pub(super) fn medidas_da_planicie(q: &QuadroMundo, parados: &[Aabb]) -> Option<MedidasPlanicie> {
    if q.horizonte == Horizonte::Desligado {
        return None;
    }
    let mut itens: Vec<Aabb> = parados.to_vec();
    let mut plano = None;
    for c in q.terreno.iter() {
        match &c.shape {
            Collider::Plane { normal, offset } => {
                if normal.y > 0.99 {
                    plano = Some(plano.map_or(*offset, |p: f32| p.max(*offset)));
                }
            }
            s => itens.push(s.aabb()),
        }
    }
    // caixa vazia (modelo sem malha) viraria NaN na conta
    itens.retain(|i| i.min.is_finite() && i.max.is_finite() && i.min.cmple(i.max).all());
    let mut b = itens.iter().fold(Aabb::EMPTY, |mut b, i| {
        b.grow(i.min);
        b.grow(i.max);
        b
    });
    let vazia = itens.is_empty();
    if vazia {
        b = q
            .limites
            .unwrap_or(Aabb::new(Vec3::splat(-20.0), Vec3::splat(20.0)));
    }
    let y = match (q.horizonte, plano) {
        (Horizonte::Altura(y), _) => y,
        (_, Some(p)) => p - 0.04,
        _ => {
            let s = b.size() * 0.5;
            if (vazia && q.limites.is_none())
                || s.x.min(s.z) > CHAO_PROPRIO
                || (!vazia && apoiado(&itens, &b) < 0.5)
            {
                return None;
            }
            // material solto que escorre pouco abaixo do chão também fica por cima
            let solto = q
                .particulas
                .pos
                .iter()
                .map(|p| p.y)
                .filter(|y| *y > b.min.y - 3.0)
                .fold(b.min.y, f32::min);
            solto - FOLGA
        }
    };
    let (c, m) = (b.center(), (b.size() * 0.5).max(Vec3::splat(5.0)));
    Some([c.x, c.y, c.z, m.x, m.y, m.z, y].map(|x| (x * 100.0).round() as i32))
}

pub(super) fn malha_da_planicie(q: &QuadroMundo, cor: Vec3, m: MedidasPlanicie) -> TerrainMesh {
    let [cx, cy, cz, mx, my, mz, y] = m.map(|x| x as f32 / 100.0);
    let (centro, meia) = (Vec3::new(cx, cy, cz), Vec3::new(mx, my, mz));
    let v = TerrainVertex {
        color: [cor.x, cor.y, cor.z, 1.0],
        roughness: 0.95,
        cobertura: 1.0,
        fertil: fator_do_clima(q),
        ..TerrainVertex::default()
    };
    const LADO: usize = 24;
    let mut base = Vec::new();
    for lado in 0..4 {
        for k in 0..LADO {
            let t = k as f32 / LADO as f32 * 2.0 - 1.0;
            let r = match lado {
                0 => Vec2::new(-1.0, t),
                1 => Vec2::new(t, 1.0),
                2 => Vec2::new(1.0, -t),
                _ => Vec2::new(-t, -1.0),
            };
            let p = Vec2::new(centro.x + r.x * meia.x, centro.z + r.y * meia.z);
            base.push((
                p,
                Vec2::new(r.x.powi(5), r.y.powi(5)).normalize_or(Vec2::X),
                y,
                v,
            ));
        }
    }
    let mut m = aneis(&base, |_| y);
    // o miolo
    let c = m.vertices.len() as u32;
    m.vertices.push(TerrainVertex {
        position: [centro.x, y, centro.z],
        normal: [0.0, 1.0, 0.0],
        ..v
    });
    let n = base.len() as u32;
    for k in 0..n {
        m.indices.extend([c, k, (k + 1) % n]);
    }
    m
}

fn aneis(base: &[(Vec2, Vec2, f32, TerrainVertex)], longe: impl Fn(f32) -> f32) -> TerrainMesh {
    let n = base.len();
    let mut v = Vec::with_capacity(n * ANEIS.len());
    for d in ANEIS {
        for (p, fora, y0, b) in base {
            let q = *p + *fora * d;
            // da altura da borda para a de longe, mais os morros
            let y = y0 + (longe(*y0) - y0) * degrau(5.0, 400.0, d) + morros(q, d);
            v.push(TerrainVertex {
                position: [q.x, y, q.y],
                normal: b.normal,
                ..*b
            });
        }
    }
    let mut t = Vec::with_capacity(n * (ANEIS.len() - 1) * 6);
    for a in 0..ANEIS.len() - 1 {
        for k in 0..n {
            let (i, j) = ((a * n + k) as u32, (a * n + (k + 1) % n) as u32);
            let (fi, fj) = (i + n as u32, j + n as u32);
            t.extend([i, fi, j, j, fi, fj]);
        }
    }
    // normais dos anéis (a borda fica com a do terreno, para a luz não marcar a emenda)
    let mut soma = vec![Vec3::ZERO; v.len()];
    for f in t.as_chunks::<3>().0 {
        let [a, b, c] = f.map(|i| Vec3::from_array(v[i as usize].position));
        let nf = (b - a).cross(c - a);
        let nf = if nf.y < 0.0 { -nf } else { nf };
        f.iter().for_each(|&i| soma[i as usize] += nf);
    }
    for (k, x) in v.iter_mut().enumerate().skip(n) {
        x.normal = soma[k].normalize_or(Vec3::Y).to_array();
    }
    TerrainMesh::new(v, t)
}

// ---------------------------------------------------------------- grama

/// Lado de um canteiro, m.
const CANTEIRO: f32 = 4.0;

/// Altura das folhas, m.
const ALTURA: f32 = 0.22;

/// Canteiros montados ao mesmo tempo.
const EM_ANDAMENTO: usize = 3;

type Celula = (i32, i32);

/// Grama perto da câmera, em canteiros montados fora da thread do quadro.
#[derive(Default)]
pub(super) struct Grama {
    chave: u64,
    canteiros: BTreeMap<Celula, Option<Arc<VisualMesh>>>,
    oficina: Oficina<(Celula, u64, Option<VisualMesh>)>,
    /// As construções e modelos que os canteiros conhecem.
    obstaculos: u64,
    /// Montados antes de os obstáculos mudarem: a conferir, sem sair da tela enquanto isso.
    velhos: BTreeSet<Celula>,
    /// Canteiros que nem couberam na fila.
    na_fila: usize,
}

/// O que não pode ter grama por cima: modelos com corpo, construções, material solto.
fn ocupado(cena: &RenderScene, q: &QuadroMundo) -> Vec<Aabb> {
    let mut v: Vec<Aabb> = cena
        .objetos
        .iter()
        .filter(|o| {
            use VisualMeshKind as K;
            // da árvore, a caixa é a da copa inteira: há grama debaixo dela
            !matches!(o.malha.kind(), K::Corpo | K::Folhagem | K::Tronco | K::Copa)
        })
        .map(|o| o.limites)
        .collect();
    v.extend(
        q.modelos
            .iter()
            .filter(|m| m.def.fisica.is_some())
            .filter_map(|m| {
                Some(transformar_caixa(
                    &m.modelo.as_ref()?.limites,
                    &m.pose.matrix(),
                ))
            }),
    );
    v
}

fn somar_caixa(h: &mut u64, b: &Aabb) {
    for x in b.min.to_array().into_iter().chain(b.max.to_array()) {
        fnv(h, (x * 4.0).round() as i64 as u64);
    }
}

/// O que está parado no chão e pode chegar depois da grama: construções e modelos com corpo.
fn assinatura_dos_obstaculos(cena: &RenderScene, q: &QuadroMundo) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    for o in &cena.objetos {
        if o.malha.kind() == VisualMeshKind::Peca {
            somar_caixa(&mut h, &o.limites);
        }
    }
    let modelos = (q.modelos.iter())
        .filter(|m| m.def.fisica.is_some() && m.modelo.is_some())
        .count();
    fnv(&mut h, modelos as u64);
    h
}

/// Cor do chão em dois números: vermelho em degraus na parte inteira, verde na fração, azul.
fn chao_na_folha(c: [f32; 4]) -> [f32; 2] {
    let [r, g, b, _] = c.map(|x| x.clamp(0.0, 1.0));
    [(r * 255.0).round() + g * 0.99, b]
}

fn montar(
    c: Celula,
    h: &Heightfield,
    cobertura: f32,
    chao: [f32; 4],
    por_m2: f32,
    ocupado: &[Aabb],
    rios: &[Tracado],
) -> Option<VisualMesh> {
    let canto = Vec2::new(c.0 as f32, c.1 as f32) * CANTEIRO;
    let semente = pcg(c.0 as u32 ^ pcg(c.1 as u32));
    let n = (por_m2 * CANTEIRO * CANTEIRO) as u32;
    let (mut v, mut t) = (Vec::new(), Vec::new());
    for k in 0..n {
        let s = semente.wrapping_add(k * 16);
        let r = |j: u32| acaso(s.wrapping_add(j));
        let p = canto + Vec2::new(r(0), r(1)) * CANTEIRO;
        if !h.covers(p.x, p.y) {
            continue;
        }
        let normal = h.normal_at(p.x, p.y);
        let forca = grama_no_chao(p, 1.0 - normal.y, cobertura);
        if forca < 0.35 + 0.5 * r(2) {
            continue;
        }
        let pe = Vec3::new(p.x, h.height_at(p.x, p.y), p.y);
        if rios.iter().any(|r| r.cobre(pe)) {
            continue;
        }
        if ocupado.iter().any(|b| {
            pe.x > b.min.x - 0.1
                && pe.x < b.max.x + 0.1
                && pe.z > b.min.z - 0.1
                && pe.z < b.max.z + 0.1
                && b.min.y < pe.y + ALTURA
                && b.max.y > pe.y + 0.01
        }) {
            continue;
        }
        let tom = 0.75 + 0.5 * r(3);
        let seco = r(4) * r(4);
        let cor = Vec3::new(0.11, 0.17, 0.04).lerp(Vec3::new(0.27, 0.25, 0.09), seco * 0.7) * tom;
        // tufo de folhas, cada uma um triângulo comprido e curvo (dois segmentos)
        for f in 0..4u32 {
            let q = |j: u32| acaso(s.wrapping_add(1000 + f * 8 + j));
            let a = q(0) * std::f32::consts::TAU;
            let rumo = Vec3::new(a.cos(), 0.0, a.sin());
            let lado = Vec3::new(-rumo.z, 0.0, rumo.x) * (0.006 + 0.006 * q(1));
            let alto = ALTURA * (0.45 + 0.75 * q(2)) * (0.6 + 0.5 * forca);
            let pe = pe + rumo * 0.03 * q(3) - Vec3::Y * 0.01;
            let meio = pe + rumo * alto * 0.12 + Vec3::Y * alto * 0.6;
            let ponta = pe + rumo * alto * (0.3 + 0.35 * q(4)) + Vec3::Y * alto;
            // a luz da grama é a do chão, com um pouco do rumo da folha
            let luz = (normal * 1.6 + rumo * 0.25).normalize();
            let base = v.len() as u32;
            for (p, h, k) in [
                (pe - lado, 0.0, 0.6),
                (pe + lado, 0.0, 0.6),
                (meio - lado * 0.8, 0.6, 0.85),
                (meio + lado * 0.8, 0.6, 0.85),
                (ponta, 1.0, 1.2),
            ] {
                let cor = cor * k;
                v.push(VisualVertex::new(
                    p,
                    luz,
                    // y = quanto balança; x e z = o pé, para a folha inteira encolher junto
                    Vec3::new(pe.x, h * alto, pe.z),
                    [cor.x, cor.y, cor.z, 1.0],
                    Finish::Grama,
                    &VisualMaterial {
                        roughness: 0.75,
                        ..VisualMaterial::default()
                    },
                    &MaterialState::default(),
                ));
                // cor do chão do pé, para onde a folha tende ao longe
                if let Some(x) = v.last_mut() {
                    x.state = chao_na_folha(chao);
                }
            }
            t.extend([0, 1, 2, 2, 1, 3, 2, 3, 4].map(|i| base + i));
        }
    }
    (!t.is_empty()).then(|| VisualMesh::nova(VisualMeshKind::Folhagem, v, Vec::new(), t))
}

impl Grama {
    /// (faltam, prontos) em volta da câmera.
    pub(super) fn pendentes(&self) -> (usize, usize) {
        (
            self.na_fila.max(self.oficina.em_andamento()),
            self.canteiros.len(),
        )
    }

    fn guardar(&mut self, chave: u64, esperar: bool) {
        for (_, sig, (c, obstaculos, m)) in self.oficina.colher(esperar) {
            if sig != chave {
                continue;
            }
            self.canteiros.insert(c, m.map(Arc::new));
            if obstaculos == self.obstaculos {
                self.velhos.remove(&c);
            } else {
                self.velhos.insert(c);
            }
        }
    }

    /// Acrescenta os canteiros em volta da câmera. `densidade` = tufos por m²; `alcance` em m; `toda` pede
    /// todos de uma vez.
    pub(super) fn extrair(
        &mut self,
        q: &QuadroMundo,
        chave: u64,
        chao_de: impl Fn(usize) -> (f32, [f32; 4]),
        camera: Vec3,
        densidade: f32,
        alcance: f32,
        esperar: bool,
        toda: bool,
        cena: &mut RenderScene,
    ) {
        // não nasce grama dentro de um rio
        let defs = || (q.entidades.lista.iter()).filter_map(|e| e.def.as_deref());
        let rios: Vec<Tracado> = defs().filter_map(Tracado::com_corrente).collect();
        let mut chave = chave;
        rios.iter()
            .for_each(|r| r.marcar(|x| fnv(&mut chave, x.to_bits().into())));
        if self.chave != chave {
            self.chave = chave;
            self.canteiros.clear();
            self.velhos.clear();
        }
        let agora = assinatura_dos_obstaculos(cena, q);
        if self.obstaculos != agora {
            self.obstaculos = agora;
            self.velhos = self.canteiros.keys().copied().collect();
        }
        self.guardar(chave, false);
        let clima = fator_do_clima(q);
        let mapas: Vec<(usize, &Heightfield, f32, [f32; 4])> = q
            .terreno
            .iter()
            .enumerate()
            .filter_map(|(i, c)| match &c.shape {
                Collider::Heightfield(h) if h.nz > 1 => {
                    let (cob, cor) = chao_de(i);
                    Some((i, h, cob * clima, cor))
                }
                _ => None,
            })
            .filter(|m| m.2 > 0.05)
            .collect();
        if mapas.is_empty() || densidade <= 0.0 {
            return;
        }
        let raio = (alcance / CANTEIRO).ceil() as i32;
        let aqui = (
            (camera.x / CANTEIRO).floor() as i32,
            (camera.z / CANTEIRO).floor() as i32,
        );
        let mut perto: Vec<(i32, Celula)> = (-raio..=raio)
            .flat_map(|z| (-raio..=raio).map(move |x| (x * x + z * z, (aqui.0 + x, aqui.1 + z))))
            .filter(|(d, _)| *d <= raio * raio)
            .collect();
        perto.sort_unstable();
        self.canteiros
            .retain(|c, _| (c.0 - aqui.0).abs() <= raio + 2 && (c.1 - aqui.1).abs() <= raio + 2);
        self.velhos.retain(|c| self.canteiros.contains_key(c));
        let teto = if esperar || toda {
            usize::MAX
        } else {
            EM_ANDAMENTO
        };
        let mut obstaculos = None;
        self.na_fila = 0;
        for (k, (_, c)) in perto.iter().enumerate() {
            if self.oficina.em_andamento() >= teto {
                let resto = perto[k..].iter();
                self.na_fila = resto
                    .filter(|(_, c)| !self.canteiros.contains_key(c) || self.velhos.contains(c))
                    .count();
                break;
            }
            if self.canteiros.contains_key(c) && !self.velhos.contains(c) {
                continue;
            }
            let meio = (Vec2::new(c.0 as f32, c.1 as f32) + Vec2::splat(0.5)) * CANTEIRO;
            let Some((i, h, cob, chao)) = mapas.iter().find(|m| m.1.covers(meio.x, meio.y)) else {
                self.canteiros.insert(*c, None);
                self.velhos.remove(c);
                continue;
            };
            // longe na vertical (câmera alta): a grama nem apareceria
            if camera.y - h.height_at(meio.x, meio.y) > alcance {
                continue;
            }
            let todos = obstaculos.get_or_insert_with(|| ocupado(cena, q));
            let (a, b) = (meio - Vec2::splat(CANTEIRO), meio + Vec2::splat(CANTEIRO));
            let perto: Vec<Aabb> = todos
                .iter()
                .filter(|o| o.max.x > a.x && o.min.x < b.x && o.max.z > a.y && o.min.z < b.y)
                .copied()
                .collect();
            let no_meio = Vec3::new(meio.x, 0.0, meio.y);
            let rios: Vec<Tracado> = (rios.iter())
                .filter(|r| r.a_margem(no_meio) < 2.0 * CANTEIRO)
                .cloned()
                .collect();
            let (terreno, i, c, cob) = (q.terreno.dado.clone(), *i, *c, *cob);
            let chao = *chao;
            let obstaculos = self.obstaculos;
            let id = (u64::from(c.0 as u32) << 32) | u64::from(c.1 as u32);
            self.oficina.pedir(id, chave, move || {
                let m = match terreno.get(i).map(|x| &x.shape) {
                    Some(Collider::Heightfield(h)) => {
                        montar(c, h, cob, chao, densidade, &perto, &rios)
                    }
                    _ => None,
                };
                (c, obstaculos, m)
            });
        }
        if esperar {
            self.guardar(chave, true);
        }
        let ini = cena.poses.len() as u32;
        cena.poses.push(Pose::default());
        for (_, c) in &perto {
            let Some(Some(m)) = self.canteiros.get(c) else {
                continue;
            };
            let Some(b) = m.limites() else {
                continue;
            };
            cena.objetos.push(ObjetoCena {
                malha: m.clone(),
                poses: ini..ini + 1,
                instancias: 1,
                indices: 0,
                limites: b,
                destaque: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapa() -> Heightfield {
        Heightfield {
            origin: Vec3::new(-20.0, 0.0, -20.0),
            cell: 2.0,
            nx: 21,
            nz: 21,
            heights: (0..441).map(|k| (k % 21) as f32 * 0.1).collect(),
        }
    }

    /// Um mapa por região: o horizonte sai da borda do conjunto, e não passa por cima de vizinho nenhum.
    #[test]
    fn horizonte_de_um_mapa_por_regiao_fica_fora_de_todos() {
        let mut alto = mapa();
        alto.heights.iter_mut().for_each(|y| *y += 200.0);
        let mut baixo = mapa();
        baixo.origin.x = 20.0;
        let cor = crate::terrain::TerrainLayer {
            color: [0.3, 0.2, 0.1, 1.0],
            roughness: 0.9,
        };
        let t =
            TerrainMesh::from_heightfield(&alto, &crate::terrain::TerrainColoring::Uniforme(cor));
        let mut q = QuadroMundo {
            horizonte: Horizonte::Automatico,
            ..QuadroMundo::default()
        };
        let chao = |h: &Heightfield| sim_core::StaticCollider {
            shape: Collider::Heightfield(h.clone()),
            material: Default::default(),
        };
        q.terreno = world::quadro::Versao {
            revisao: 1,
            dado: Arc::new(vec![chao(&alto), chao(&baixo)]),
        };
        let m = horizonte(&t, &q).expect("horizonte");
        // nenhum triângulo cobre um ponto de dentro dos dois mapas
        let mut em_cima = 0;
        for f in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = f.map(|i| Vec3::from_array(m.vertices[i as usize].position));
            let lado = |a: Vec3, b: Vec3, x: f32, z: f32| {
                (b.x - a.x) * (z - a.z) - (b.z - a.z) * (x - a.x)
            };
            for x in [-15.0, 0.0, 15.0, 25.0, 40.0, 55.0] {
                for z in [-15.0, 0.5, 15.0] {
                    let l = [lado(a, b, x, z), lado(b, c, x, z), lado(c, a, x, z)];
                    em_cima +=
                        usize::from(l.iter().all(|v| *v > 0.0) || l.iter().all(|v| *v < 0.0));
                }
            }
            assert!((b - a).cross(c - a).y > -1e-2);
        }
        assert_eq!(em_cima, 0, "o horizonte passa por cima do chão");
        // e emenda na altura do mapa que está ali
        for v in m.vertices.iter().take(m.vertices.len() / ANEIS.len()) {
            let [x, y, z] = v.position;
            let h = if x < 20.0 { &alto } else { &baixo };
            assert!(
                (x - 20.0).abs() <= 2.0 || (y - h.height_at(x, z)).abs() < 0.11,
                "{x} {y} {z}"
            );
        }
        // e o lado baixo não vira paredão por causa do alto: só os morros sobem, 5 cm por metro
        let n = m.vertices.len() / ANEIS.len();
        for (a, d) in ANEIS.iter().enumerate() {
            for k in 0..n {
                let sobe = m.vertices[a * n + k].position[1] - m.vertices[k].position[1];
                assert!(sobe <= d * 0.05 + 0.01, "sobe {sobe} m a {d} m da borda");
            }
        }
    }

    #[test]
    fn horizonte_emenda_com_a_borda_e_olha_para_cima() {
        let h = mapa();
        let cor = crate::terrain::TerrainLayer {
            color: [0.3, 0.2, 0.1, 1.0],
            roughness: 0.9,
        };
        let t = TerrainMesh::from_heightfield(&h, &crate::terrain::TerrainColoring::Uniforme(cor));
        let m = em_volta(&contorno_de_um(&h), &t, |y| y);
        // o primeiro anel está na borda, na altura dela
        for v in m.vertices.iter().take(m.vertices.len() / ANEIS.len()) {
            assert!((v.position[1] - h.height_at(v.position[0], v.position[2])).abs() < 1e-4);
        }
        for f in m.indices.as_chunks::<3>().0 {
            let [a, b, c] = f.map(|i| Vec3::from_array(m.vertices[i as usize].position));
            assert!((b - a).cross(c - a).y > -1e-3);
        }
        let b = m.bounds();
        assert!(b.max.x > 3000.0 && b.min.z < -3000.0);
    }

    #[test]
    fn planicie_so_abaixo_de_tudo_e_nunca_em_cena_suspensa() {
        let caixa = |c: [f32; 3], m: [f32; 3]| {
            let (c, m) = (Vec3::from_array(c), Vec3::from_array(m));
            Aabb::new(c - m, c + m)
        };
        let q = QuadroMundo::default();
        let cor = Vec3::splat(0.2);
        let alto = |m: &TerrainMesh| {
            m.vertices
                .iter()
                .filter(|v| v.position[0].abs() < 60.0 && v.position[2].abs() < 60.0)
                .map(|v| v.position[1])
                .fold(f32::MIN, f32::max)
        };
        // chão no nível: a planície fica embaixo dele, mesmo com uma caixa vazia no meio
        let pista = caixa([0.0, -0.1, 0.0], [60.0, 0.1, 60.0]);
        let casa = caixa([5.0, 2.0, 5.0], [3.0, 2.0, 3.0]);
        let m = planicie(&q, cor, &[pista, Aabb::EMPTY, casa]).expect("planície");
        assert!((alto(&m) - (-0.2 - FOLGA)).abs() < 1e-4, "{}", alto(&m));
        // ilhas em alturas diferentes: nada
        let ilhas = [
            caixa([0.0, 0.0, 0.0], [5.0, 1.0, 5.0]),
            caixa([30.0, 8.0, 0.0], [8.0, 1.0, 8.0]),
            caixa([0.0, 15.0, 30.0], [8.0, 1.0, 8.0]),
        ];
        assert!(planicie(&q, cor, &ilhas).is_none());
        // chão próprio até longe: nada
        assert!(planicie(&q, cor, &[caixa([0.0; 3], [900.0, 1.0, 900.0])]).is_none());
        // a cena manda
        let mut q = q;
        q.horizonte = Horizonte::Desligado;
        assert!(planicie(&q, cor, &[pista]).is_none());
        q.horizonte = Horizonte::Altura(-45.0);
        let m = planicie(&q, cor, &[pista]).expect("altura fixa");
        assert!(planicie(&q, cor, &ilhas).is_some());
        assert!((alto(&m) + 45.0).abs() < 1e-4);
    }

    #[test]
    fn grama_respeita_material_encosta_e_obstaculo() {
        assert_eq!(cobertura_do_material("terra_batida"), 1.0);
        assert_eq!(cobertura_do_material("areia"), 0.0);
        let tem =
            |inc, cob| (0..400).any(|k| grama_no_chao(Vec2::splat(k as f32 * 3.7), inc, cob) > 0.5);
        assert!(tem(0.0, 1.0));
        assert!(!tem(0.5, 1.0) && !tem(0.0, 0.0));
        let h = mapa();
        let livre =
            (-4..4).find_map(|x| montar((x, 0), &h, 1.0, [0.3; 4], 12.0, &[], &[]).map(|m| (x, m)));
        let (x, m) = livre.expect("algum canteiro com grama");
        assert!(m.limites().is_some_and(|b| b.size().y < 2.0));
        let tudo = Aabb::new(Vec3::splat(-90.0), Vec3::splat(90.0));
        assert!(montar((x, 0), &h, 1.0, [0.3; 4], 12.0, &[tudo], &[]).is_none());
    }
}
