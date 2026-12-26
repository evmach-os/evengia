//! Formas de colisor: do modelo para o `rigid` e do modelo para as primitivas que o `Sim` entende.

use crate::scene::{FormaColisor, ModeloDef, TipoCorpo};
use glam::{Quat, Vec3};
use rigid::Forma;
use sim_core::{Collider, Transform};
use std::collections::BTreeSet;

/// Caixas por corpo no `Sim`: um corpo que se move custa por partícula próxima, o cenário parado
/// só entra na grade.
const CAIXAS_MOVEL: usize = 12;
const CAIXAS_PARADO: usize = 192;
/// Meia espessura do colisor de `forma:plano`, m.
const MEIO_PLANO: f32 = 0.05;

/// Triângulos do modelo na pose de repouso, já na escala da entidade. Se houver nós de colisor
/// (`_col`), só eles.
pub(super) fn malha(m: &visual::Modelo, escala: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let (mut p, mut t) = (Vec::new(), Vec::new());
    for (q, u) in pecas(m, escala) {
        let base = p.len() as u32;
        p.extend(q);
        t.extend(u.into_iter().map(|c| c.map(|i| i + base)));
    }
    (p, t)
}

/// Como [`malha`], uma peça por nó.
fn pecas(m: &visual::Modelo, escala: Vec3) -> Vec<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let prontos = tem_colisor(m);
    pecas_de(m, escala, |k| !prontos || m.nos[k].e_colisor())
}

fn pecas_de(
    m: &visual::Modelo,
    escala: Vec3,
    entra: impl Fn(usize) -> bool,
) -> Vec<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let globais = super::animacao::globais(m, &visual::PoseLocal::repouso(m));
    let mut saida = Vec::new();
    for (k, (no, g)) in m.nos.iter().zip(&globais).enumerate() {
        if !entra(k) {
            continue;
        }
        // com pele valem só as juntas: a transformação do nó é ignorada, como no glTF
        let g = if no.esqueleto.is_some() {
            &glam::Mat4::IDENTITY
        } else {
            g
        };
        let Some(nivel) = no
            .malha
            .and_then(|k| m.malhas.get(k as usize))
            .and_then(|k| k.niveis.first())
        else {
            continue;
        };
        let (mut p, mut t) = (Vec::new(), Vec::new());
        for parte in &nivel.partes {
            let base = p.len() as u32;
            p.extend(
                parte
                    .posicoes
                    .iter()
                    .map(|v| g.transform_point3(*v) * escala),
            );
            t.extend(
                parte
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| c.map(|i| i + base)),
            );
        }
        if !t.is_empty() {
            saida.push((p, t));
        }
    }
    saida
}

fn tem_colisor(m: &visual::Modelo) -> bool {
    m.nos.iter().any(|n| n.e_colisor() && n.malha.is_some())
}

/// Nós `_col` são a decomposição feita por quem modelou: um casco por nó, com os vãos entre eles. `None` =
/// o modelo não tem nós assim, ou um deles não forma casco.
fn cascos_prontos(m: &visual::Modelo, escala: Vec3) -> Option<Forma> {
    if !tem_colisor(m) {
        return None;
    }
    let v: Vec<(Vec3, Quat, Forma)> = pecas(m, escala)
        .into_iter()
        .map(|(p, _)| (Vec3::ZERO, Quat::IDENTITY, Forma::Casco(p)))
        .collect();
    let f = Forma::Composta(v);
    rigid::MundoRigido::forma_valida(rigid::Dimensao::D3, &f).then_some(f)
}

/// Forma de uma malha pronta (`forma:<nome>`, 1 m), sem precisar da malha.
fn pronta(nome: &str, e: Vec3) -> Option<Forma> {
    let e = e.abs();
    let raio = e.x.max(e.z) * 0.5;
    Some(match nome {
        "caixa" => Forma::Caixa(e * 0.5),
        "esfera" => Forma::Esfera(e.max_element() * 0.5),
        "cilindro" => Forma::Cilindro {
            meia_altura: e.y * 0.5,
            raio,
        },
        "cone" => Forma::Cone {
            meia_altura: e.y * 0.5,
            raio,
        },
        // 1 m de altura total e 0,25 m de raio
        "capsula" => {
            let r = raio * 0.5;
            Forma::Capsula {
                meia_altura: (e.y * 0.5 - r).max(0.0),
                raio: r,
            }
        }
        "plano" => Forma::Caixa(Vec3::new(e.x * 0.5, MEIO_PLANO, e.z * 0.5)),
        _ => return None,
    })
}

/// Escala uniforme equivalente para medidas de raio.
fn escalar(e: Vec3) -> f32 {
    e.abs().max_element()
}

/// Forma do corpo de um modelo e o centro dela no espaço da entidade (já na escala).
pub(super) fn forma_do_modelo(
    pedido: &FormaColisor,
    caminho: &str,
    modelo: Option<&visual::Modelo>,
    escala: Vec3,
    movimento: TipoCorpo,
) -> Result<(Forma, Vec3), String> {
    let casco = |m: &visual::Modelo| -> Result<Forma, String> {
        let (p, _) = malha(m, escala);
        if p.is_empty() {
            return Err("o modelo não tem malha para o colisor".into());
        }
        Ok(Forma::Casco(p))
    };
    let modelo = || modelo.ok_or_else(|| format!("o modelo '{caminho}' não carregou"));
    let nome = caminho.strip_prefix("forma:");
    let forma = match pedido {
        FormaColisor::Caixa(m) => Forma::Caixa(*m * escala.abs()),
        FormaColisor::Esfera(r) => Forma::Esfera(r * escalar(escala)),
        FormaColisor::Capsula(h, r) => Forma::Capsula {
            meia_altura: h * escala.y.abs(),
            raio: r * escala.x.abs().max(escala.z.abs()),
        },
        FormaColisor::Cilindro(h, r) => Forma::Cilindro {
            meia_altura: h * escala.y.abs(),
            raio: r * escala.x.abs().max(escala.z.abs()),
        },
        FormaColisor::Auto if nome.is_some() => {
            let n = nome.unwrap_or_default();
            pronta(n, escala).ok_or_else(|| format!("forma pronta '{n}' desconhecida"))?
        }
        FormaColisor::Convexo => casco(modelo()?)?,
        FormaColisor::Auto if movimento != TipoCorpo::Estatico => {
            let m = modelo()?;
            match cascos_prontos(m, escala) {
                Some(f) => f,
                None => casco(m)?,
            }
        }
        FormaColisor::Decomposto => {
            let m = modelo()?;
            cascos_prontos(m, escala).unwrap_or_else(|| {
                let (pontos, triangulos) = malha(m, escala);
                Forma::Decomposta { pontos, triangulos }
            })
        }
        FormaColisor::Malha if movimento == TipoCorpo::Dinamico => {
            return Err("a forma `Malha` só serve para corpos parados; use `Decomposto`".into());
        }
        FormaColisor::Auto | FormaColisor::Malha => {
            let (pontos, triangulos) = malha(modelo()?, escala);
            Forma::Malha { pontos, triangulos }
        }
    };
    // o plano tem a face de cima na origem
    let plano = nome == Some("plano") && *pedido == FormaColisor::Auto;
    let centro = if plano {
        Vec3::NEG_Y * MEIO_PLANO
    } else {
        Vec3::ZERO
    };
    Ok((forma, centro))
}

/// Forma no espaço da entidade em primitivas do `Sim`, com pose local e sem sobreposição.
pub(super) fn partes_do_sim(f: &Forma, centro: Vec3, parado: bool) -> Vec<Collider> {
    let caixa = |c: Vec3, m: Vec3, q: Quat| Collider::Box {
        center: c,
        half: m,
        rotation: q,
    };
    match f {
        Forma::Caixa(m) => vec![caixa(centro, *m, Quat::IDENTITY)],
        Forma::Esfera(r) => vec![Collider::Sphere {
            center: centro,
            radius: *r,
        }],
        Forma::Capsula { meia_altura, raio } => vec![Collider::Capsule {
            a: centro - Vec3::Y * *meia_altura,
            b: centro + Vec3::Y * *meia_altura,
            radius: *raio,
        }],
        // três faixas lado a lado com a área do círculo: o `Sim` soma o volume de cada peça no
        // empuxo, então elas não podem se sobrepor
        Forma::Cilindro { meia_altura, raio } => {
            [(-0.7, 0.3, 0.66), (0.0, 0.4, 0.973), (0.7, 0.3, 0.66)]
                .into_iter()
                .map(|(z, mz, mx)| {
                    caixa(
                        centro + Vec3::Z * (z * raio),
                        Vec3::new(mx * raio, *meia_altura, mz * raio),
                        Quat::IDENTITY,
                    )
                })
                .collect()
        }
        Forma::Cone { meia_altura, raio } => (0..4)
            .map(|k| {
                let h = meia_altura / 4.0;
                let r = raio * (1.0 - (k as f32 + 0.5) / 4.0) * 0.886;
                let y = -meia_altura + h * (2.0 * k as f32 + 1.0);
                caixa(centro + Vec3::Y * y, Vec3::new(r, h, r), Quat::IDENTITY)
            })
            .collect(),
        // só sem campo de distância: a caixa que contém o casco
        Forma::Casco(p) => {
            let (lo, hi) = p
                .iter()
                .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(a, b), p| {
                    (a.min(*p), b.max(*p))
                });
            vec![caixa(
                centro + (lo + hi) * 0.5,
                (hi - lo) * 0.5,
                Quat::IDENTITY,
            )]
        }
        Forma::Decomposta { pontos, triangulos } | Forma::Malha { pontos, triangulos } => {
            caixas_da_malha(pontos, triangulos, limite(parado))
                .into_iter()
                .map(|(c, m)| caixa(centro + c, m, Quat::IDENTITY))
                .collect()
        }
        Forma::Composta(v) => v
            .iter()
            .flat_map(|(p, q, f)| {
                let t = Transform {
                    translation: centro + *p,
                    rotation: *q,
                    scale: Vec3::ONE,
                };
                partes_do_sim(f, Vec3::ZERO, parado)
                    .into_iter()
                    .map(move |c| no_mundo(&c, &t))
            })
            .collect(),
        Forma::Semiespaco { normal } => vec![Collider::Plane {
            normal: *normal,
            offset: normal.dot(centro),
        }],
        Forma::Alturas {
            celula,
            nx,
            nz,
            alturas,
        } => vec![Collider::Heightfield(sim_core::Heightfield {
            origin: centro,
            cell: *celula,
            nx: *nx,
            nz: *nz,
            heights: alturas.clone(),
        })],
    }
}

fn limite(parado: bool) -> usize {
    if parado { CAIXAS_PARADO } else { CAIXAS_MOVEL }
}

/// Separa as caixas que cabem no material das que tapam vãos. Todas cabendo, a forma dispensa o campo.
pub(super) fn dentro_do_campo(
    partes: Vec<Collider>,
    c: &rigid::campo::Campo,
) -> (Vec<Collider>, bool) {
    let total = partes.len();
    let folga = c.celula * 0.75;
    let cabem: Vec<Collider> = partes
        .into_iter()
        .filter(|p| match p {
            Collider::Box {
                center,
                half,
                rotation,
            } => (0..27).all(|k| {
                let e = Vec3::new((k % 3) as f32, (k / 3 % 3) as f32, (k / 9) as f32) - 1.0;
                c.distancia(*center + *rotation * (e * *half)).0 <= folga
            }),
            _ => true,
        })
        .collect();
    let fiel = cabem.len() == total;
    (cabem, fiel)
}

/// Volume da primitiva, m³.
pub(super) fn volume(c: &Collider) -> f32 {
    use std::f32::consts::PI;
    match c {
        Collider::Box { half, .. } => 8.0 * half.x * half.y * half.z,
        Collider::Sphere { radius, .. } => 4.0 / 3.0 * PI * radius.powi(3),
        Collider::Capsule { a, b, radius } => {
            PI * radius * radius * ((*b - *a).length() + 4.0 / 3.0 * radius)
        }
        _ => 0.0,
    }
}

/// Primitiva local levada ao mundo (rotação e translação; a escala já está na forma).
pub(super) fn no_mundo(c: &Collider, t: &Transform) -> Collider {
    let p = |v: Vec3| t.translation + t.rotation * v;
    match c {
        Collider::Plane { normal, offset } => {
            let n = t.rotation * *normal;
            Collider::Plane {
                normal: n,
                offset: offset + n.dot(t.translation),
            }
        }
        Collider::Box {
            center,
            half,
            rotation,
        } => Collider::Box {
            center: p(*center),
            half: *half,
            rotation: t.rotation * *rotation,
        },
        Collider::Sphere { center, radius } => Collider::Sphere {
            center: p(*center),
            radius: *radius,
        },
        Collider::Capsule { a, b, radius } => Collider::Capsule {
            a: p(*a),
            b: p(*b),
            radius: *radius,
        },
        Collider::Heightfield(h) => {
            let mut h = h.clone();
            h.origin += t.translation;
            Collider::Heightfield(h)
        }
    }
}

/// Polígono de uma forma redonda ou convexa no plano XY, em triângulos (cenas 2D).
fn no_plano(f: &Forma) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    const LADOS: usize = 48;
    let roda = |r: f32, h: f32| -> Vec<Vec3> {
        (0..LADOS)
            .map(|k| {
                let a = std::f32::consts::TAU * (k as f32 + 0.5) / LADOS as f32;
                Vec3::new(a.cos() * r, a.sin() * r + h.copysign(a.sin()), 0.0)
            })
            .collect()
    };
    let p = match f {
        Forma::Esfera(r) => roda(*r, 0.0),
        Forma::Capsula { meia_altura, raio } => roda(*raio, *meia_altura),
        Forma::Cone { meia_altura, raio } => vec![
            Vec3::new(-raio, -meia_altura, 0.0),
            Vec3::new(*raio, -meia_altura, 0.0),
            Vec3::new(0.0, *meia_altura, 0.0),
        ],
        _ => return None,
    };
    let t = (1..p.len() as u32 - 1).map(|k| [0, k, k + 1]).collect();
    Some((p, t))
}

/// Malha que o `Sim` deve ver no lugar das primitivas: a do modelo quando o colisor sai dele (mesmo que o
/// corpo rígido use o casco, a água entra na caneca) e, em 2D, a de formas que não são retângulos.
pub(super) fn malha_do_campo(
    pedido: &FormaColisor,
    forma: &Forma,
    caminho: &str,
    modelo: Option<&visual::Modelo>,
    escala: Vec3,
    d2: bool,
) -> Option<(Vec<Vec3>, Vec<[u32; 3]>)> {
    let da_malha = match pedido {
        FormaColisor::Auto => !caminho.starts_with("forma:"),
        FormaColisor::Convexo | FormaColisor::Decomposto | FormaColisor::Malha => true,
        _ => false,
    };
    if da_malha {
        return modelo.map(|m| malha(m, escala));
    }
    if d2 { no_plano(forma) } else { None }
}

type Celula = [i32; 3];

/// Cobre uma malha com no máximo `max` caixas alinhadas aos eixos (centro, meias medidas). O
/// interior de malhas fechadas entra; as faces externas seguem a malha, não a grade.
pub(super) fn caixas_da_malha(
    pontos: &[Vec3],
    triangulos: &[[u32; 3]],
    max: usize,
) -> Vec<(Vec3, Vec3)> {
    let (mut min, mut maxi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for t in triangulos {
        for i in t {
            if let Some(p) = pontos.get(*i as usize) {
                min = min.min(*p);
                maxi = maxi.max(*p);
            }
        }
    }
    let tam = maxi - min;
    if !tam.is_finite() {
        return Vec::new();
    }
    let lado = tam.max_element().max(1e-3);
    let mut n = if max > CAIXAS_MOVEL { 48.0 } else { 10.0 };
    loop {
        let v = tentar(pontos, triangulos, min, tam, lado / n);
        if v.len() <= max || n <= 1.0 {
            return if v.len() <= max {
                v
            } else {
                vec![((min + maxi) * 0.5, (tam * 0.5).max(Vec3::splat(5e-3)))]
            };
        }
        n = (n * 0.75f32).floor().max(1.0);
    }
}

fn tentar(
    pontos: &[Vec3],
    triangulos: &[[u32; 3]],
    min: Vec3,
    tam: Vec3,
    cel: f32,
) -> Vec<(Vec3, Vec3)> {
    let dim = (tam / cel).ceil().max(Vec3::ONE).as_ivec3();
    let em = |p: Vec3| -> Celula {
        let q = ((p - min) / cel)
            .floor()
            .as_ivec3()
            .clamp(glam::IVec3::ZERO, dim - 1);
        [q.y, q.z, q.x]
    };
    // casca: o que a malha ocupa em cada célula
    let mut casca: std::collections::BTreeMap<Celula, (Vec3, Vec3)> = Default::default();
    for t in triangulos {
        let [Some(a), Some(b), Some(c)] = t.map(|i| pontos.get(i as usize).copied()) else {
            continue;
        };
        let maior = (b - a).length().max((c - a).length()).max((c - b).length());
        let k = (maior / (cel * 0.45)).ceil().clamp(1.0, 256.0) as i32;
        for i in 0..=k {
            for j in 0..=(k - i) {
                let (u, v) = (i as f32 / k as f32, j as f32 / k as f32);
                let p = a + (b - a) * u + (c - a) * v;
                let e = casca.entry(em(p)).or_insert((p, p));
                e.0 = e.0.min(p);
                e.1 = e.1.max(p);
            }
        }
    }
    // interior: o que a inundação por fora não alcança
    let mut fora: BTreeSet<Celula> = BTreeSet::new();
    let mut pilha = vec![[-1, -1, -1]];
    while let Some(c) = pilha.pop() {
        if c[0] < -1
            || c[1] < -1
            || c[2] < -1
            || c[0] > dim.y
            || c[1] > dim.z
            || c[2] > dim.x
            || casca.contains_key(&c)
            || !fora.insert(c)
        {
            continue;
        }
        for e in 0..3 {
            for s in [-1, 1] {
                let mut d = c;
                d[e] += s;
                pilha.push(d);
            }
        }
    }
    let limites = |c: &Celula| -> (Vec3, Vec3) {
        casca.get(c).copied().unwrap_or_else(|| {
            let a = min + Vec3::new(c[2] as f32, c[0] as f32, c[1] as f32) * cel;
            (a, a + Vec3::splat(cel))
        })
    };
    let mut restam: BTreeSet<Celula> = BTreeSet::new();
    for y in 0..dim.y {
        for z in 0..dim.z {
            for x in 0..dim.x {
                if !fora.contains(&[y, z, x]) {
                    restam.insert([y, z, x]);
                }
            }
        }
    }
    // junta células vizinhas em caixas: primeiro em X, depois em Z, depois em Y
    let mut saida = Vec::new();
    while let Some(c) = restam.first().copied() {
        let livre = |a: Celula, b: Celula, r: &BTreeSet<Celula>| {
            (a[0]..=b[0])
                .all(|y| (a[1]..=b[1]).all(|z| (a[2]..=b[2]).all(|x| r.contains(&[y, z, x]))))
        };
        let mut f = c;
        for e in [2, 1, 0] {
            loop {
                let (mut a, mut b) = (c, f);
                b[e] += 1;
                a[e] = b[e];
                if !livre(a, b, &restam) {
                    break;
                }
                f = b;
            }
        }
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for y in c[0]..=f[0] {
            for z in c[1]..=f[1] {
                for x in c[2]..=f[2] {
                    let (a, b) = limites(&[y, z, x]);
                    lo = lo.min(a);
                    hi = hi.max(b);
                    restam.remove(&[y, z, x]);
                }
            }
        }
        // chapas sem espessura ganham 1 cm, para as partículas terem o que tocar
        saida.push(((lo + hi) * 0.5, ((hi - lo) * 0.5).max(Vec3::splat(5e-3))));
    }
    saida
}

fn caixa_de(pecas: &[(Vec<Vec3>, Vec<[u32; 3]>)]) -> Option<(Vec3, Vec3)> {
    let mut l = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for (p, t) in pecas {
        for i in t.iter().flatten() {
            l = (l.0.min(p[*i as usize]), l.1.max(p[*i as usize]));
        }
    }
    l.0.cmple(l.1).all().then_some(l)
}

/// Diferenças entre o que o jogador vê e o que colide, para o validador: colisor de corpo dinâmico com mais
/// de 10% de diferença da caixa do modelo (sem as rodas de um veículo) e roda física com raio diferente da
/// desenhada.
pub(super) fn conferir(d: &ModeloDef, m: &visual::Modelo, escala: Vec3) -> Vec<String> {
    let mut avisos = Vec::new();
    let vezes = |v: Vec3| {
        let f = |x: f32| format!("{x:.2}").replace('.', ",");
        format!("{} × {} × {} m", f(v.x), f(v.y), f(v.z))
    };
    let rodas: Vec<usize> = d
        .veiculo
        .iter()
        .flat_map(|v| &v.rodas)
        .filter_map(|r| m.no(r.no.as_deref()?))
        .collect();
    // o nó é a roda ou está pendurado nela
    let na_roda = |k: usize, roda: Option<usize>| {
        let mut k = Some(k);
        while let Some(x) = k {
            if roda.map_or(rodas.contains(&x), |r| r == x) {
                return true;
            }
            k = m.nos[x].pai.map(|p| p as usize);
        }
        false
    };
    for r in d.veiculo.iter().flat_map(|v| &v.rodas) {
        let Some(k) = r.no.as_deref().and_then(|n| m.no(n)) else {
            continue;
        };
        let p = pecas_de(m, escala, |i| !m.nos[i].e_colisor() && na_roda(i, Some(k)));
        if let Some((a, b)) = caixa_de(&p) {
            let (visto, fisico) = ((b.y - a.y) * 0.5, r.raio * escala.y.abs());
            if (visto - fisico).abs() > (0.03 * fisico).max(0.003) {
                avisos.push(format!(
                    "a roda '{}' tem raio de {:.3} m no modelo e {:.3} m em `raio`: ela vai {} no chão",
                    m.nos[k].nome,
                    visto,
                    fisico,
                    if visto > fisico { "afundar" } else { "flutuar" }
                ));
            }
        }
    }
    let padrao = crate::scene::FisicaDef {
        tipo: TipoCorpo::Dinamico,
        ..Default::default()
    };
    let f = match (&d.fisica, &d.veiculo) {
        (Some(f), _) => f,
        (None, Some(_)) => &padrao,
        (None, None) => return avisos,
    };
    if d.personagem.is_some()
        || f.sensor
        || (f.tipo != TipoCorpo::Dinamico && d.veiculo.is_none())
        || (d.caminho.starts_with("forma:") && f.forma == FormaColisor::Auto)
    {
        return avisos;
    }
    let visivel = pecas_de(m, escala, |k| !m.nos[k].e_colisor() && !na_roda(k, None));
    let Some((va, vb)) = caixa_de(&visivel) else {
        return avisos;
    };
    let colisor = forma_do_modelo(&f.forma, &d.caminho, Some(m), escala, TipoCorpo::Dinamico)
        .ok()
        .and_then(|(forma, centro)| {
            let mut w = rigid::MundoRigido::novo(rigid::Dimensao::D3, Vec3::ZERO, 0.0);
            let c = w
                .criar(&rigid::CorpoDesc {
                    forma,
                    centro: centro + f.centro * escala,
                    ..Default::default()
                })
                .ok()?;
            w.limites(c)
        });
    let Some(c) = colisor else {
        return avisos;
    };
    let (visto, tem) = (vb - va, c.max - c.min);
    let faces = (c.min - va).abs().max((c.max - vb).abs());
    let mut diferencas = Vec::new();
    for (k, nome) in ["largura", "altura", "comprimento"].into_iter().enumerate() {
        // chapas finas: a porcentagem sozinha acusaria milímetros
        if faces[k] <= (0.1 * visto[k]).max(0.02) {
            continue;
        }
        let razao = tem[k] / visto[k].max(1e-4) - 1.0;
        diferencas.push(if razao.abs() > 0.1 {
            format!(
                "{nome} {:.0}% {}",
                razao.abs() * 100.0,
                if razao < 0.0 { "menor" } else { "maior" }
            )
        } else {
            format!("{nome} deslocada até {:.0} cm", faces[k] * 100.0)
        });
    }
    if !diferencas.is_empty() {
        avisos.push(format!(
            "o colisor não segue o modelo: {}. Colisor {}, modelo visível {}{}. Numa batida, um objeto entra no \
             outro ou para antes de encostar",
            diferencas.join(", "),
            vezes(tem),
            vezes(visto),
            if rodas.is_empty() { "" } else { " (sem as rodas)" }
        ));
    }
    avisos
}
