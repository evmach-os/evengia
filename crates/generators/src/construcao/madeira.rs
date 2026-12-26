//! Madeira: estrutura pregada (soleira, pilares, travessas, frechal), vedação de tábuas,
//! parede de toras encaixadas, piso (barrotes + tábuas), telhado de duas águas (tesouras,
//! cumeeira, ripas e telhas, ou tábuas), cerca, lenha, barraca de feira e tenda.
//!
//! Coordenadas em colunas de `2r` (r da madeira, padrão 2,5 cm): seções de 2 × 2 colunas são
//! peças de 10 × 10 cm; tábuas têm 1 coluna de espessura (a malha visual é a tábua real de
//! 2,5 cm, assentada na face de baixo/de fora da retícula).

use super::montador::Montador;
use super::peca::{FormaPeca, Peca, TipoPeca, n_para};
use super::{Quadro, rot_y90};
use glam::{Quat, Vec3};
use std::f32::consts::FRAC_PI_2;

/// Eixo de uma peça linear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eixo {
    /// Ao longo de X.
    X,
    /// Vertical.
    Y,
    /// Ao longo de Z.
    Z,
}

/// Peça linear (viga, pilar, tábua...): `len` colunas ao longo do eixo, seção `sec` colunas —
/// para X e Z, `sec[0]` na vertical e `sec[1]` no horizontal restante; para Y, `sec[0]` em X e
/// `sec[1]` em Z. `vis` é a seção visual real (m) na mesma ordem. `c` é o centro (quadro).
#[allow(clippy::too_many_arguments)]
pub fn linear(
    m: &mut Montador,
    q: &Quadro,
    tipo: TipoPeca,
    material: &str,
    r: f32,
    c: Vec3,
    eixo: Eixo,
    len: u32,
    sec: [u32; 2],
    vis: [f32; 2],
    conjunto: u32,
) -> usize {
    let rot = match eixo {
        Eixo::X => Quat::IDENTITY,
        Eixo::Z => rot_y90(),
        Eixo::Y => Quat::from_rotation_z(FRAC_PI_2),
    };
    let len = len.max(1);
    let visual = Vec3::new(len as f32 * 2.0 * r - 0.004, vis[0], vis[1]);
    let p = Peca::caixa(
        tipo,
        material,
        q.p(c),
        q.r(rot),
        visual,
        r,
        [len, sec[0].max(1), sec[1].max(1)],
        conjunto,
    );
    m.add(p)
}

/// Centro (m) de uma faixa de colunas `[a, a + n)`.
pub fn meio(a: i64, n: u32, s: f32) -> f32 {
    (a as f32 + n as f32 * 0.5) * s
}

/// Madeira de uma montagem.
#[derive(Clone, Debug, PartialEq)]
pub struct Madeira {
    /// Material (pinho, carvalho, madeira).
    pub material: String,
    /// Raio das partículas, m.
    pub r: f32,
}

impl Madeira {
    /// Lado de uma coluna, m.
    pub fn s(&self) -> f32 {
        2.0 * self.r
    }

    /// Raio das partículas das tábuas e barrotes (peças de área grande): o dobro do da
    /// estrutura, até 5 cm — a tábua de 2,5 cm vira uma camada de partículas de 10 cm (a malha
    /// visual continua a tábua real, encostada na estrutura), o que corta pela metade ou mais as
    /// partículas das paredes, pisos e tabuados.
    pub fn r_tabua(&self) -> f32 {
        (2.0 * self.r).min(0.05).max(self.r)
    }
}

/// Vão numa parede de madeira, em colunas ao longo dela e alturas (m acima da base da parede).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VaoMadeira {
    /// Primeira coluna.
    pub c0: u32,
    /// Coluna depois da última.
    pub c1: u32,
    /// Peitoril (m acima da base; 0 = porta).
    pub y0: f32,
    /// Verga (m acima da base).
    pub y1: f32,
}

/// Conjuntos de uma parede de madeira.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConjuntosMadeira {
    /// Estrutura (soleira, pilares, travessas, frechal).
    pub estrutura: u32,
    /// Vedação (tábuas).
    pub tabuas: u32,
}

/// Um lado de um anel de madeira: trecho ao longo de X (`ao_longo_z = false`) ou Z, colunas
/// `[c0, c1)` do eixo dele, faixa de espessura `[p0, p0 + 2)`, lado de fora em `fora` (+1/-1).
#[derive(Clone, Debug)]
struct Lado {
    ao_longo_z: bool,
    c0: u32,
    c1: u32,
    p0: i64,
    fora: f32,
    /// Pilares nos extremos pertencem a este lado (frente/fundo); laterais usam os dos cantos.
    pilares_nas_pontas: bool,
    /// Tábuas cobrem `[t0, t1)`.
    t0: u32,
    t1: u32,
    vaos: Vec<VaoMadeira>,
}

/// Paredes de madeira em anel (casa): retângulo externo de `nx × nz` colunas da estrutura, base
/// em `y0` (topo do piso/fundação), `h` colunas de altura (soleira + pilares + frechal). Tábuas
/// verticais pregadas por fora. Devolve os índices dos frechais (frente, fundo).
#[allow(clippy::too_many_arguments)]
pub fn anel_tabuas(
    m: &mut Montador,
    q: &Quadro,
    nx: u32,
    nz: u32,
    y0: f32,
    h: u32,
    mad: &Madeira,
    vaos: &[Vec<VaoMadeira>; 4],
    cj: ConjuntosMadeira,
) -> (usize, usize) {
    let lados = [
        Lado {
            ao_longo_z: false,
            c0: 0,
            c1: nx,
            p0: 0,
            fora: -1.0,
            pilares_nas_pontas: true,
            t0: 0,
            t1: nx,
            vaos: vaos[0].clone(),
        },
        Lado {
            ao_longo_z: false,
            c0: 0,
            c1: nx,
            p0: nz as i64 - 2,
            fora: 1.0,
            pilares_nas_pontas: true,
            t0: 0,
            t1: nx,
            vaos: vaos[1].clone(),
        },
        Lado {
            ao_longo_z: true,
            c0: 2,
            c1: nz - 2,
            p0: 0,
            fora: -1.0,
            pilares_nas_pontas: false,
            t0: 0,
            t1: nz,
            vaos: vaos[2].clone(),
        },
        Lado {
            ao_longo_z: true,
            c0: 2,
            c1: nz - 2,
            p0: nx as i64 - 2,
            fora: 1.0,
            pilares_nas_pontas: false,
            t0: 0,
            t1: nz,
            vaos: vaos[3].clone(),
        },
    ];
    let mut frechais = (0, 0);
    for (k, l) in lados.iter().enumerate() {
        let f = lado_madeira(m, q, l, y0, h, mad, cj);
        if k == 0 {
            frechais.0 = f;
        } else if k == 1 {
            frechais.1 = f;
        }
    }
    frechais
}

/// Parede reta de madeira ao longo de X (colunas `[0, nx)`, faixa de espessura `[0, 2)`), base
/// em `y0`, `h` colunas de altura, tábuas na face +Z. Devolve o frechal.
#[allow(clippy::too_many_arguments)]
pub fn parede_reta(
    m: &mut Montador,
    q: &Quadro,
    nx: u32,
    y0: f32,
    h: u32,
    mad: &Madeira,
    vaos: &[VaoMadeira],
    cj: ConjuntosMadeira,
) -> usize {
    let l = Lado {
        ao_longo_z: false,
        c0: 0,
        c1: nx,
        p0: 0,
        fora: 1.0,
        pilares_nas_pontas: true,
        t0: 0,
        t1: nx,
        vaos: vaos.to_vec(),
    };
    lado_madeira(m, q, &l, y0, h, mad, cj)
}

/// Monta um lado; devolve o frechal.
fn lado_madeira(
    m: &mut Montador,
    q: &Quadro,
    l: &Lado,
    y0: f32,
    h: u32,
    mad: &Madeira,
    cj: ConjuntosMadeira,
) -> usize {
    let s = mad.s();
    let mat = mad.material.as_str();
    let eixo = if l.ao_longo_z { Eixo::Z } else { Eixo::X };
    // ponto local a partir de (coluna ao longo, y, coluna de espessura em m)
    let pt = |ao_longo: f32, y: f32, prof: f32| {
        if l.ao_longo_z {
            Vec3::new(prof, y, ao_longo)
        } else {
            Vec3::new(ao_longo, y, prof)
        }
    };
    let prof = meio(l.p0, 2, s);
    let len = l.c1 - l.c0;
    let vis = [0.10, 0.10];
    // soleira e frechal
    linear(
        m,
        q,
        TipoPeca::Viga,
        mat,
        mad.r,
        pt(meio(l.c0 as i64, len, s), y0 + s, prof),
        eixo,
        len,
        [2, 2],
        vis,
        cj.estrutura,
    );
    let y_frechal = y0 + (h as f32 - 1.0) * s;
    let frechal = linear(
        m,
        q,
        TipoPeca::Viga,
        mat,
        mad.r,
        pt(meio(l.c0 as i64, len, s), y_frechal, prof),
        eixo,
        len,
        [2, 2],
        vis,
        cj.estrutura,
    );
    // pilares: pontas (frente/fundo), batentes dos vãos e no máximo a cada ~1,2 m
    let max_vao = n_para(1.2, mad.r).max(6);
    let mut cols: Vec<u32> = Vec::new();
    let (a0, a1) = if l.pilares_nas_pontas {
        (l.c0, l.c1 - 2)
    } else {
        // laterais: os pilares dos cantos são das paredes de frente/fundo
        (l.c0 - 2, l.c1)
    };
    cols.push(a0);
    cols.push(a1);
    for v in &l.vaos {
        cols.push(v.c0.saturating_sub(2).max(a0));
        cols.push(v.c1.min(a1));
    }
    cols.sort_unstable();
    cols.dedup();
    let mut todos = Vec::new();
    for w in cols.windows(2) {
        todos.push(w[0]);
        let (a, b) = (w[0] + 2, w[1]);
        if b > a + max_vao {
            let n_int = (b - a) / max_vao;
            let passo = (b - a) / (n_int + 1);
            for k in 1..=n_int {
                todos.push(a + k * passo - 1);
            }
        }
    }
    todos.push(*cols.last().unwrap_or(&a1));
    todos.sort_unstable();
    todos.dedup();
    // pilares a menos de 2 colunas um do outro se fundem
    let mut pilares: Vec<u32> = Vec::new();
    for c in todos {
        if pilares.last().is_none_or(|&p| c >= p + 2) {
            pilares.push(c);
        }
    }
    let h_pilar = h - 4;
    let y_pilar = y0 + 2.0 * s + h_pilar as f32 * s * 0.5;
    for &c in &pilares {
        let externo = !l.pilares_nas_pontas && (c < l.c0 || c + 2 > l.c1);
        if externo {
            continue;
        }
        linear(
            m,
            q,
            TipoPeca::Pilar,
            mat,
            mad.r,
            pt(meio(c as i64, 2, s), y_pilar, prof),
            Eixo::Y,
            h_pilar,
            [2, 2],
            vis,
            cj.estrutura,
        );
    }
    // travessas entre pilares vizinhos: meia altura, ou peitoril + verga nos vãos
    let altura_util = h_pilar as f32 * s;
    for w in pilares.windows(2) {
        let (a, b) = (w[0] + 2, w[1]);
        if b <= a {
            continue;
        }
        let n = b - a;
        let x = meio(a as i64, n, s);
        let vao = l.vaos.iter().find(|v| v.c0 < b && v.c1 > a);
        let alturas: Vec<f32> = match vao {
            Some(v) if v.y0 <= 0.0 => vec![v.y1],
            Some(v) => vec![v.y0 - s, v.y1],
            None => vec![altura_util * 0.5 - s],
        };
        for yy in alturas {
            let yy = yy.clamp(0.0, altura_util - 2.0 * s);
            linear(
                m,
                q,
                TipoPeca::Viga,
                mat,
                mad.r,
                pt(x, y0 + 2.0 * s + yy + s, prof),
                eixo,
                n,
                [2, 2],
                [0.10, 0.10],
                cj.estrutura,
            );
        }
    }
    // tábuas verticais por fora, cortadas nos vãos (partículas de `r_tabua`)
    let rb = mad.r_tabua();
    let prof_tabua = prof + l.fora * (s + rb);
    let larg = 4u32;
    let mut c = l.t0;
    let altura_total = h as f32 * s;
    while c < l.t1 {
        let n = larg.min(l.t1 - c);
        let n = if l.t1 - (c + n) < 2 { l.t1 - c } else { n };
        let x = meio(c as i64, n, s);
        let vao = l.vaos.iter().find(|v| v.c0 < c + n && v.c1 > c);
        // trechos verticais (início, fim) em m acima de y0
        let trechos: Vec<(f32, f32)> = match vao {
            Some(v) if v.y0 <= 0.0 => vec![(2.0 * s + v.y1, altura_total)],
            Some(v) => vec![(0.0, 2.0 * s + v.y0), (2.0 * s + v.y1, altura_total)],
            None => vec![(0.0, altura_total)],
        };
        for (t0, t1) in trechos {
            let nh = ((t1 - t0) / (2.0 * rb)).round() as u32;
            if nh < 2 {
                continue;
            }
            let nw = ((n as f32 * s / (2.0 * rb)).round() as u32).max(1);
            let yc = y0 + t0 + nh as f32 * rb;
            let rot = if l.ao_longo_z {
                rot_y90() * Quat::from_rotation_z(FRAC_PI_2)
            } else {
                Quat::from_rotation_z(FRAC_PI_2)
            };
            // tábua: eixo local x vertical, y ao longo da parede, z na espessura
            let visual = Vec3::new(nh as f32 * 2.0 * rb - 0.004, n as f32 * s - 0.004, 0.025);
            let mut p = Peca::caixa(
                TipoPeca::Tabua,
                mat,
                q.p(pt(x, yc, prof_tabua)),
                q.r(rot),
                visual,
                rb,
                [nh, nw, 1],
                cj.tabuas,
            );
            // malha encostada na estrutura (face de dentro da retícula)
            let dz = rb - 0.0125;
            p.desloc_visual = Vec3::new(
                0.0,
                0.0,
                -l.fora * dz * if l.ao_longo_z { -1.0 } else { 1.0 },
            );
            m.add(p);
        }
        c += n;
    }
    frechal
}

/// Telhado de duas águas: tesouras a cada ~1 m sobre os apoios — linha (tirante) apoiada nos
/// dois apoios, pendural no meio, cumeeira em cima dos pendurais e duas pernas (caibros) que
/// descansam na ponta da linha e na quina da cumeeira e se encontram no topo —, e por cima ripas
/// com telhas (`telhas = Some((material, r))`) ou tábuas. Tudo posicionado pela geometria das
/// partículas (cada peça encosta exatamente nas de baixo). A cumeeira corre em X de 0 a `lx`;
/// os apoios são linhas em X nas profundidades `z_apoio` com topo em `y_apoio`; `xs_tesouras`
/// (opcional) fixa a posição das tesouras (alinhadas à retícula do apoio). `beiral` = quanto o
/// telhado passa dos apoios (m), `inclinacao` em radianos. Devolve a altura do topo.
#[allow(clippy::too_many_arguments)]
pub fn telhado(
    m: &mut Montador,
    q: &Quadro,
    lx: f32,
    z_apoio: [f32; 2],
    y_apoio: f32,
    beiral: f32,
    inclinacao: f32,
    mad: &Madeira,
    telhas: Option<(&str, f32)>,
    xs_tesouras: Option<Vec<f32>>,
    cj: ConjuntosTelhado,
) -> f32 {
    let s = mad.s();
    let r = mad.r;
    let mat = mad.material.as_str();
    let th = inclinacao.clamp(0.15, 1.0);
    let z_meio = 0.5 * (z_apoio[0] + z_apoio[1]);
    let meio_vao = 0.5 * (z_apoio[1] - z_apoio[0]).abs();
    // linha: 2 × 2 colunas, do apoio ao apoio passando 1 coluna de cada lado
    let n_linha = n_para(2.0 * meio_vao + 2.0 * s, r).max(4);
    let y_linha = y_apoio + s;
    let y_topo_linha = y_apoio + 2.0 * s;
    // partícula de cima da ponta da linha e da quina da cumeeira (por lado)
    let dz_linha = (n_linha as f32 - 1.0) * r;
    let dy_desejado = (dz_linha - r) * th.tan();
    let n_pend = ((dy_desejado / s - 2.0).round() as i64).max(1) as u32;
    let y_cum = y_topo_linha + n_pend as f32 * s + s;
    let xs: Vec<f32> = match xs_tesouras {
        Some(v) if !v.is_empty() => v,
        _ => {
            let n = ((lx / 1.0).ceil() as u32).max(1) + 1;
            let margem = 2.0 * s;
            (0..n)
                .map(|k| margem + (lx - 2.0 * margem) * k as f32 / (n - 1) as f32)
                .collect()
        }
    };
    for &x in &xs {
        linear(
            m,
            q,
            TipoPeca::Viga,
            mat,
            r,
            Vec3::new(x, y_linha, z_meio),
            Eixo::Z,
            n_linha,
            [2, 2],
            [0.10, 0.08],
            cj.estrutura,
        );
        linear(
            m,
            q,
            TipoPeca::Viga,
            mat,
            r,
            Vec3::new(x, y_topo_linha + n_pend as f32 * s * 0.5, z_meio),
            Eixo::Y,
            n_pend,
            [2, 2],
            [0.08, 0.10],
            cj.estrutura,
        );
    }
    let n_cum = n_para(lx, r);
    linear(
        m,
        q,
        TipoPeca::Viga,
        mat,
        r,
        Vec3::new(lx * 0.5, y_cum, z_meio),
        Eixo::X,
        n_cum,
        [2, 2],
        [0.10, 0.08],
        cj.estrutura,
    );
    let mut topo = y_cum + s;
    for lado in [-1.0f32, 1.0] {
        // reta dos centros de apoio: ponta da linha → quina da cumeeira
        let pe = Vec3::new(0.0, y_topo_linha - r, z_meio + lado * dz_linha);
        let pc = Vec3::new(0.0, y_cum + r, z_meio + lado * r);
        let u = (pc - pe).normalize(); // morro acima
        let mut n = Vec3::X.cross(u); // normal para fora/cima
        if n.y < 0.0 {
            n = -n;
        }
        let zl = n.cross(Vec3::X).normalize_or_zero();
        let z_eixo = if zl.dot(u) >= 0.0 { zl } else { -zl };
        let x_eixo = n.cross(z_eixo);
        let rot = Quat::from_mat3(&glam::Mat3::from_cols(x_eixo, n, z_eixo)).normalize();
        let sin_t = u.y;
        // ponta de cima: a fileira de cima das duas pernas para a 1 coluna do eixo
        let z_ponta = z_meio + lado * (r + 2.0 * r * sin_t.abs() + 0.2 * r);
        let t1 = (z_ponta - 2.0 * r * n.z - pe.z) / u.z;
        let cos_t = u.z.abs().max(1e-3);
        let t0 = -(beiral / cos_t);
        let np = (((t1 - t0) / s).round() as u32).max(2);
        let t_meio = t1 - (np as f32 - 1.0) * r;
        let linha_em = |t: f32, off: f32| pe + u * t + n * off;
        let p = Peca::caixa(
            TipoPeca::Caibro,
            mat,
            q.p(Vec3::new(0.0, 0.0, 0.0)),
            q.r(rot),
            Vec3::new(0.08, 0.10, np as f32 * s - 0.004),
            r,
            [2, 2, np],
            cj.estrutura,
        );
        for &x in &xs {
            let mut pp = p.clone();
            pp.centro = q.p(linha_em(t_meio, 3.0 * r) + Vec3::new(x, 0.0, 0.0));
            m.add(pp);
        }
        let t_ini = t1 - (np as f32 - 0.5) * s;
        let t_fim = t1 - 2.0 * s;
        match telhas {
            Some((mat_telha, r_t)) => {
                // telhas de ponta a ponta, cada uma apoiada em duas ripas (uma em cada ponta):
                // a ripa k fica na emenda das fileiras k-1 e k
                let st = 2.0 * r_t;
                let (comp_t, larg_t) = (5u32, 3u32);
                let passo = comp_t as f32 * st;
                let fileiras = (((t_fim - t_ini - 2.0 * r) / passo).floor() as u32).max(1);
                let n_rip = n_para(lx, r);
                let por_fileira = ((lx / (larg_t as f32 * st)).floor() as u32).max(1);
                let sobra_x = 0.5 * (lx - por_fileira as f32 * larg_t as f32 * st);
                let t_base = t_ini + r;
                for k in 0..=fileiras {
                    let t = t_base + passo * k as f32;
                    let rip = Peca::caixa(
                        TipoPeca::Ripa,
                        mat,
                        q.p(linha_em(t, 6.0 * r) + Vec3::new(lx * 0.5, 0.0, 0.0)),
                        q.r(rot),
                        Vec3::new(n_rip as f32 * s - 0.004, 0.025, 0.05),
                        r,
                        [n_rip, 1, 2],
                        cj.ripas,
                    )
                    .assentar_visual_embaixo();
                    m.add(rip);
                }
                for k in 0..fileiras {
                    let t = t_base + passo * (k as f32 + 0.5);
                    for j in 0..por_fileira {
                        let x = sobra_x + (j as f32 + 0.5) * larg_t as f32 * st;
                        let c = linha_em(t, 7.0 * r + r_t) + Vec3::new(x, 0.0, 0.0);
                        topo = topo.max(c.y + r_t);
                        let tl = Peca::caixa(
                            TipoPeca::Telha,
                            mat_telha,
                            q.p(c),
                            q.r(rot),
                            Vec3::new(larg_t as f32 * st - 0.01, 0.015, passo + 0.03),
                            r_t,
                            [larg_t, 1, comp_t],
                            cj.cobertura,
                        )
                        .assentar_visual_embaixo();
                        m.add(tl);
                    }
                }
            }
            None => {
                // tabuado: tábuas de 20 cm em X pregadas nas pernas (partículas `r_tabua`)
                let rb = mad.r_tabua();
                let larg = ((0.2 / (2.0 * rb)).round() as u32).max(1);
                let passo = larg as f32 * 2.0 * rb;
                let fileiras = (((t1 - t_ini) / passo).floor() as u32).max(1);
                let n_tab = n_para(lx, rb);
                for k in 0..fileiras {
                    let t = t_ini + passo * (k as f32 + 0.5);
                    let c = linha_em(t, 5.0 * r + rb) + Vec3::new(lx * 0.5, 0.0, 0.0);
                    topo = topo.max(c.y + rb);
                    let tb = Peca::caixa(
                        TipoPeca::Tabua,
                        mat,
                        q.p(c),
                        q.r(rot),
                        Vec3::new(n_tab as f32 * 2.0 * rb - 0.004, 0.025, passo - 0.004),
                        rb,
                        [n_tab, 1, larg],
                        cj.cobertura,
                    )
                    .assentar_visual_embaixo();
                    m.add(tb);
                }
            }
        }
    }
    topo
}

/// Conjuntos de um telhado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConjuntosTelhado {
    /// Tesouras e cumeeira.
    pub estrutura: u32,
    /// Ripas.
    pub ripas: u32,
    /// Telhas ou tábuas.
    pub cobertura: u32,
}

/// Piso: barrotes em Z apoiados nos apoios (z de 0 a `lz`) a cada ~0,5 m entre `x0` e `x1`,
/// e tábuas de 20 cm em X por cima, de `x0` a `x1`, cobrindo `[z0, z1]`. Base dos barrotes em
/// `y0`. Devolve a altura do topo do piso.
#[allow(clippy::too_many_arguments)]
pub fn piso(
    m: &mut Montador,
    q: &Quadro,
    x0: f32,
    x1: f32,
    lz: f32,
    tabuas_z: [f32; 2],
    y0: f32,
    mad: &Madeira,
    conj_barrotes: u32,
    conj_tabuas: u32,
) -> f32 {
    // barrotes de 20 × 10 cm e tábuas de 20 cm com as partículas grandes (`r_tabua`)
    let rb = mad.r_tabua();
    let sb = 2.0 * rb;
    let nb = n_para(lz, rb);
    let largura = x1 - x0;
    let qtd = ((largura / 0.5).round() as u32).max(1) + 1;
    let alt_b = ((0.2 / sb).round() as u32).max(1);
    let larg_b = ((0.1 / sb).round() as u32).max(1);
    let h_b = alt_b as f32 * sb;
    for k in 0..qtd {
        let w = larg_b as f32 * sb;
        let x = x0 + 0.5 * w + (largura - w) * k as f32 / (qtd - 1).max(1) as f32;
        linear(
            m,
            q,
            TipoPeca::Viga,
            &mad.material,
            rb,
            Vec3::new(x, y0 + 0.5 * h_b, lz * 0.5),
            Eixo::Z,
            nb,
            [alt_b, larg_b],
            [0.20, 0.10],
            conj_barrotes,
        );
    }
    let y_tab = y0 + h_b + rb;
    let nx = n_para(largura, rb);
    let w_t = ((0.2 / sb).round() as u32).max(1);
    let passo = w_t as f32 * sb;
    let (z0, z1) = (tabuas_z[0], tabuas_z[1]);
    let fileiras = (((z1 - z0) / passo).floor() as u32).max(1);
    let resto = (z1 - z0) - fileiras as f32 * passo;
    for k in 0..fileiras {
        let z = z0 + resto * 0.5 + (k as f32 + 0.5) * passo;
        let t = Peca::caixa(
            TipoPeca::Tabua,
            &mad.material,
            q.p(Vec3::new(x0 + largura * 0.5, y_tab, z)),
            q.r(Quat::IDENTITY),
            Vec3::new(nx as f32 * sb - 0.004, 0.025, passo - 0.004),
            rb,
            [nx, 1, w_t],
            conj_tabuas,
        )
        .assentar_visual_embaixo();
        m.add(t);
    }
    y0 + h_b + sb
}

/// Vigamento entre dois andares de paredes em anel de `nx × nz` colunas da estrutura: barrotes em Z
/// de face a face, os das pontas na prumada das paredes laterais, e calços entre eles sob as paredes de
/// frente e fundo, para a parede de cima descarregar em madeira contínua sobre a de baixo. As tábuas do
/// piso ficam entre as paredes. Base dos barrotes em `y0`; devolve o topo deles, a base das paredes de
/// cima.
#[allow(clippy::too_many_arguments)]
pub fn vigamento(
    m: &mut Montador,
    q: &Quadro,
    nx: u32,
    nz: u32,
    y0: f32,
    mad: &Madeira,
    conj_barrotes: u32,
    conj_tabuas: u32,
) -> f32 {
    let (lx, lz) = (nx as f32 * mad.s(), nz as f32 * mad.s());
    let parede = 2.0 * mad.s();
    let rb = mad.r_tabua();
    let sb = 2.0 * rb;
    let alt = ((0.2 / sb).round() as u32).max(1);
    let larg = ((parede / sb).round() as u32).max(1);
    let (h, w) = (alt as f32 * sb, larg as f32 * sb);
    let cabe = |l: f32| (l / sb + 1e-3).floor() as u32;
    let mut viga = |c: Vec3, eixo: Eixo, n: u32| {
        linear(
            m,
            q,
            TipoPeca::Viga,
            &mad.material,
            rb,
            c,
            eixo,
            n,
            [alt, larg],
            [0.20, 0.10],
            conj_barrotes,
        );
    };
    let qtd = ((lx / 0.5).round() as u32).max(1) + 1;
    let passo = (lx - w) / (qtd - 1) as f32;
    let yc = y0 + 0.5 * h;
    for k in 0..qtd {
        let x = 0.5 * w + passo * k as f32;
        viga(Vec3::new(x, yc, lz * 0.5), Eixo::Z, cabe(lz).max(1));
        let vao = cabe(passo - w);
        if k + 1 < qtd && vao > 0 {
            for z in [0.5 * parede, lz - 0.5 * parede] {
                viga(Vec3::new(x + 0.5 * passo, yc, z), Eixo::X, vao);
            }
        }
    }
    // tábuas de 20 cm entre as paredes
    let n = cabe(lx - 2.0 * parede).max(1);
    let n_t = ((0.2 / sb).round() as u32).max(1);
    let largura = n_t as f32 * sb;
    let fileiras = ((lz - 2.0 * parede) / largura + 1e-3).floor() as u32;
    for k in 0..fileiras {
        let z = 0.5 * lz + (k as f32 - 0.5 * (fileiras - 1) as f32) * largura;
        let t = Peca::caixa(
            TipoPeca::Tabua,
            &mad.material,
            q.p(Vec3::new(0.5 * lx, y0 + h + rb, z)),
            q.r(Quat::IDENTITY),
            Vec3::new(n as f32 * sb - 0.004, 0.025, largura - 0.004),
            rb,
            [n, 1, n_t],
            conj_tabuas,
        )
        .assentar_visual_embaixo();
        m.add(t);
    }
    y0 + h
}

/// Parede de toras empilhadas (casa de toras): anel `lx × lz` m, toras de diâmetro `d` com
/// encaixe nos cantos (as do eixo Z meio diâmetro acima das do eixo X; o cruzamento é
/// recortado), `fiadas` fiadas a partir de `y0`. Devolve as toras.
#[allow(clippy::too_many_arguments)]
pub fn anel_toras(
    m: &mut Montador,
    q: &Quadro,
    lx: f32,
    lz: f32,
    d: f32,
    fiadas: u32,
    y0: f32,
    mad: &Madeira,
    porta: Option<(f32, f32)>,
    conjunto: u32,
) -> Vec<usize> {
    let raio = d * 0.5;
    let sobra = raio * 1.5; // ponta da tora passa do canto
    let mut v = Vec::new();
    let mut ultimas_x: Vec<usize> = Vec::new();
    for f in 0..fiadas {
        let yx = y0 + raio + f as f32 * d;
        let yz = yx + raio;
        let mut desta = Vec::new();
        for z in [0.0, lz] {
            let comp = lx + 2.0 * sobra;
            let trechos: Vec<(f32, f32)> = match porta {
                Some((a, b)) if z == 0.0 && yx < y0 + 2.0 => vec![(-sobra, a), (b, lx + sobra)],
                _ => vec![(-sobra, -sobra + comp)],
            };
            for (a, b) in trechos {
                let n = n_para(b - a, mad.r);
                if n < 2 {
                    continue;
                }
                let mut p = Peca::caixa(
                    TipoPeca::Tora,
                    &mad.material,
                    q.p(Vec3::new((a + b) * 0.5, yx, z)),
                    q.r(Quat::from_rotation_z(FRAC_PI_2)),
                    Vec3::ZERO,
                    mad.r,
                    [1, n, 1],
                    conjunto,
                );
                p.forma = FormaPeca::Cilindro {
                    raio,
                    meia_altura: (b - a) * 0.5,
                };
                let i = m.add(p);
                desta.push(i);
                v.push(i);
            }
        }
        for x in [0.0, lx] {
            let comp = lz + 2.0 * sobra;
            let n = n_para(comp, mad.r);
            let mut p = Peca::caixa(
                TipoPeca::Tora,
                &mad.material,
                q.p(Vec3::new(x, yz, lz * 0.5)),
                q.r(Quat::from_rotation_x(FRAC_PI_2)),
                Vec3::ZERO,
                mad.r,
                [1, n, 1],
                conjunto,
            );
            p.forma = FormaPeca::Cilindro {
                raio,
                meia_altura: comp * 0.5,
            };
            // encaixe: recortada pelas toras em X desta fiada e da de cima (feitas depois)
            p.recortada_por = desta.clone();
            let i = m.add(p);
            v.push(i);
            ultimas_x.push(i);
        }
        // as toras em X desta fiada recortam as em Z da fiada de baixo
        if f > 0 {
            let zs: Vec<usize> = ultimas_x
                .iter()
                .copied()
                .filter(|&i| i < *desta.first().unwrap_or(&usize::MAX))
                .collect();
            for i in zs.iter().rev().take(2) {
                if let Some(p) = m.peca_mut(*i) {
                    p.recortada_por.extend(desta.iter().copied());
                }
            }
        }
    }
    v
}

/// Cerca: mourões a cada `vao` m (pé preso em sapata de concreto enterrada) e `travessas`
/// réguas pregadas, ao longo de X de 0 a `comp`.
#[allow(clippy::too_many_arguments)]
pub fn cerca(
    m: &mut Montador,
    q: &Quadro,
    comp: f32,
    altura: f32,
    vao: f32,
    travessas: u32,
    mad: &Madeira,
    conj_mourao: u32,
    conj_regua: u32,
    conj_sapata: u32,
) {
    let s = mad.s();
    let n_vaos = ((comp / vao.max(0.5)).round() as u32).max(1);
    let passo = comp / n_vaos as f32;
    let nh = n_para(altura, mad.r);
    for k in 0..=n_vaos {
        let x = k as f32 * passo;
        // sapata enterrada (fixa), topo no chão
        let mut sap = Peca::caixa(
            TipoPeca::BlocoPedra,
            "pedra",
            q.p(Vec3::new(x, -mad.r, 0.0)),
            q.r(Quat::IDENTITY),
            Vec3::new(0.25, 0.3, 0.25),
            mad.r,
            [2, 1, 2],
            conj_sapata,
        );
        sap.fixa = true;
        sap.desloc_visual = Vec3::new(0.0, mad.r - 0.15, 0.0);
        m.add(sap);
        linear(
            m,
            q,
            TipoPeca::Pilar,
            &mad.material,
            mad.r,
            Vec3::new(x, nh as f32 * s * 0.5, 0.0),
            Eixo::Y,
            nh,
            [2, 2],
            [0.10, 0.10],
            conj_mourao,
        );
    }
    // réguas na face +z dos mourões
    let n = n_para(comp + 2.0 * s, mad.r);
    for t in 0..travessas.max(1) {
        let y = altura * (t as f32 + 1.0) / (travessas.max(1) as f32 + 1.0) + 0.1 * altura;
        let mut p = Peca::caixa(
            TipoPeca::Tabua,
            &mad.material,
            q.p(Vec3::new(comp * 0.5, y.min(altura - s), s + mad.r)),
            q.r(Quat::IDENTITY),
            Vec3::new(n as f32 * s - 0.004, 0.10, 0.025),
            mad.r,
            [n, 2, 1],
            conj_regua,
        );
        p.desloc_visual = Vec3::new(0.0, 0.0, -(mad.r - 0.0125));
        m.add(p);
    }
}

/// Lenha empilhada: duas camadas cruzadas de toras de `comp` m e diâmetro `d`, no chão.
pub fn lenha(m: &mut Montador, q: &Quadro, comp: f32, d: f32, mad: &Madeira, conjunto: u32) {
    let raio = d * 0.5;
    let n = n_para(comp, mad.r).max(2);
    for camada in 0..2u32 {
        for k in 0..3i32 {
            let off = (k - 1) as f32 * d * 1.3;
            let y = raio + camada as f32 * d;
            let (c, rot) = if camada == 0 {
                (Vec3::new(0.0, y, off), Quat::from_rotation_z(FRAC_PI_2))
            } else {
                (Vec3::new(off, y, 0.0), Quat::from_rotation_x(FRAC_PI_2))
            };
            let mut p = Peca::caixa(
                TipoPeca::Tora,
                &mad.material,
                q.p(c),
                q.r(rot),
                Vec3::ZERO,
                mad.r,
                [1, n, 1],
                conjunto,
            );
            p.forma = FormaPeca::Cilindro {
                raio,
                meia_altura: n as f32 * mad.r,
            };
            let i = m.add(p);
            if camada == 1 {
                m.assentar(i, q.q * Vec3::Y, 0.25 * mad.r, 0.5);
            }
        }
    }
}

/// Pano de lona `lx × lz` m (grade de ~`passo` m) centrado em `c`, rotacionado por `rot`.
#[allow(clippy::too_many_arguments)]
pub fn lona(
    m: &mut Montador,
    q: &Quadro,
    c: Vec3,
    rot: Quat,
    lx: f32,
    lz: f32,
    passo: f32,
    material: &str,
    r: f32,
    conjunto: u32,
) -> usize {
    let nx = ((lx / passo).round() as u32).max(1) + 1;
    let nz = ((lz / passo).round() as u32).max(1) + 1;
    let mut p = Peca::caixa(
        TipoPeca::Lona,
        material,
        q.p(c),
        q.r(rot),
        Vec3::ONE,
        r,
        [1, 1, 1],
        conjunto,
    );
    p.forma = FormaPeca::Pano {
        meia_x: lx * 0.5,
        meia_z: lz * 0.5,
        nx,
        nz,
    };
    m.add(p)
}
