//! Alvenaria: tijolos e blocos de pedra em fiadas desencontradas (aparelho em amarração), com
//! juntas de argamassa, cantos amarrados, vãos de porta e janela com verga, fundação presa,
//! chaminé e arco de pedra.
//!
//! Coordenadas em **colunas** de retícula: a coluna `i` tem centro em `(i + ½) × 2r` no eixo
//! dela. Uma unidade (tijolo, bloco) ocupa `n[0]` colunas ao longo da parede, `n[1]` de altura
//! e `n[2]` de espessura; a peça física é a retícula e a visual é ela menos a junta.

use super::montador::Montador;
use super::peca::{FormaPeca, Peca, TipoPeca};
use super::{Quadro, rot_y90};
use glam::{Quat, Vec3};

/// Unidade de alvenaria (tijolo ou bloco).
#[derive(Clone, Debug, PartialEq)]
pub struct Unidade {
    /// Tipo de peça.
    pub tipo: TipoPeca,
    /// Material.
    pub material: String,
    /// Raio das partículas, m.
    pub r: f32,
    /// Colunas ao longo da parede, de altura e de espessura.
    pub n: [u32; 3],
    /// Espessura visual da junta de argamassa, m (a peça visual é a física menos a junta).
    pub junta: f32,
    /// Pedra irregular (só muda a aparência: o `render` lasca a malha pela semente).
    pub irregular: bool,
}

impl Unidade {
    /// Tijolo maciço comum: célula de 22 × 5,5 × 11 cm (r = 2,75 cm), peça visual de
    /// 21 × 4,5 × 10 cm com junta de 1 cm.
    pub fn tijolo(material: &str) -> Self {
        Self {
            tipo: TipoPeca::Tijolo,
            material: material.to_string(),
            r: 0.0275,
            n: [4, 1, 2],
            junta: 0.01,
            irregular: false,
        }
    }

    /// Bloco de pedra aparelhado: célula de 40 × 20 × 20 cm (r = 5 cm), junta de 1,5 cm.
    pub fn bloco(material: &str) -> Self {
        Self {
            tipo: TipoPeca::BlocoPedra,
            material: material.to_string(),
            r: 0.05,
            n: [4, 2, 2],
            junta: 0.015,
            irregular: false,
        }
    }

    /// Lado de uma coluna, m.
    pub fn passo(&self) -> f32 {
        2.0 * self.r
    }

    /// Altura de uma fiada, m.
    pub fn altura(&self) -> f32 {
        self.n[1] as f32 * self.passo()
    }

    /// Mesma unidade com outra espessura (colunas).
    pub fn com_espessura(mut self, cols: u32) -> Self {
        self.n[2] = cols.max(1);
        self
    }
}

/// Faixa reservada numa fiada, em colunas `[c0, c1)` do eixo da parede.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reserva {
    /// Vão (porta, janela, bolsão de viga): nada é assentado.
    Vao(u32, u32),
    /// Verga sobre um vão: uma peça inteira (viga de madeira ou pedra).
    Verga(u32, u32),
}

impl Reserva {
    fn faixa(&self) -> (u32, u32) {
        match *self {
            Reserva::Vao(a, b) | Reserva::Verga(a, b) => (a, b),
        }
    }
}

/// Vão numa parede: colunas `[c0, c1)` ao longo dela e fiadas `[f0, f1)`; com verga na fiada
/// `f1` (que avança meia unidade de cada lado).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VaoParede {
    /// Primeira coluna.
    pub c0: u32,
    /// Coluna depois da última.
    pub c1: u32,
    /// Primeira fiada do vão.
    pub f0: u32,
    /// Fiada depois da última (a verga vai nela).
    pub f1: u32,
    /// Põe verga.
    pub verga: bool,
}

/// Reservas de uma fiada `f` para os vãos de uma parede.
pub fn reservas_da_fiada(vaos: &[VaoParede], f: u32, un: &Unidade, limite: u32) -> Vec<Reserva> {
    let mut v = Vec::new();
    let meia = (un.n[0] / 2).max(1);
    for o in vaos {
        if f >= o.f0 && f < o.f1 {
            v.push(Reserva::Vao(o.c0, o.c1));
        } else if o.verga && f == o.f1 {
            let a = o.c0.saturating_sub(meia);
            let b = (o.c1 + meia).min(limite);
            v.push(Reserva::Verga(a, b));
        }
    }
    v
}

/// Material e tipo da verga.
#[derive(Clone, Debug, PartialEq)]
pub struct Verga {
    /// Material (madeira ou pedra).
    pub material: String,
    /// Tipo (viga de madeira, bloco de pedra).
    pub tipo: TipoPeca,
}

/// Divide `[u0, u1)` em unidades de `nl` colunas com juntas nas colunas `k ≡ fase (mod nl)`,
/// sem pedaço menor que 2 colunas (o resto entra na vizinha).
fn dividir(u0: u32, u1: u32, nl: u32, fase: i64) -> Vec<(u32, u32)> {
    if u1 <= u0 {
        return Vec::new();
    }
    let nl = nl.max(1);
    let mut cortes = vec![u0];
    for k in (u0 + 1)..u1 {
        if (k as i64 - fase).rem_euclid(nl as i64) == 0 {
            cortes.push(k);
        }
    }
    cortes.push(u1);
    let mut pedacos: Vec<(u32, u32)> = cortes.windows(2).map(|w| (w[0], w[1])).collect();
    let minimo = 2.min(nl);
    let mut i = 0;
    while i < pedacos.len() {
        let (a, b) = pedacos[i];
        if b - a < minimo && pedacos.len() > 1 {
            if i + 1 < pedacos.len() {
                pedacos[i + 1].0 = a;
            } else {
                pedacos[i - 1].1 = b;
            }
            pedacos.remove(i);
            continue;
        }
        i += 1;
    }
    pedacos
}

/// Assenta uma fiada de um trecho reto. O trecho corre ao longo do eixo X do `quadro`
/// (`ao_longo_z = false`) ou Z (`true`), nas colunas `[c0, c1)` desse eixo e nas colunas de
/// espessura `[p0, p0 + n[2])` do outro; `y` é o centro da fiada. Juntas verticais nas colunas
/// `≡ fase (mod n[0])`. Devolve as peças criadas.
#[allow(clippy::too_many_arguments)]
pub fn fiada(
    m: &mut Montador,
    q: &Quadro,
    ao_longo_z: bool,
    c0: u32,
    c1: u32,
    p0: u32,
    y: f32,
    fase: i64,
    un: &Unidade,
    reservas: &[Reserva],
    verga: &Verga,
    conjunto: u32,
) -> Vec<usize> {
    let mut criadas = Vec::new();
    let mut res: Vec<(u32, u32, bool)> = reservas
        .iter()
        .map(|r| {
            let (a, b) = r.faixa();
            (a.max(c0), b.min(c1), matches!(r, Reserva::Verga(..)))
        })
        .filter(|(a, b, _)| b > a)
        .collect();
    res.sort_by_key(|x| x.0);
    let mut livres: Vec<(u32, u32)> = Vec::new();
    let mut cur = c0;
    for &(a, b, eh_verga) in &res {
        if a > cur {
            livres.push((cur, a));
        }
        if eh_verga {
            criadas.push(peca_trecho(
                m,
                q,
                ao_longo_z,
                a,
                b,
                p0,
                y,
                un,
                Some(verga),
                conjunto,
            ));
        }
        cur = cur.max(b);
    }
    if cur < c1 {
        livres.push((cur, c1));
    }
    for (u0, u1) in livres {
        for (a, b) in dividir(u0, u1, un.n[0], fase) {
            criadas.push(peca_trecho(
                m, q, ao_longo_z, a, b, p0, y, un, None, conjunto,
            ));
        }
    }
    criadas
}

/// Uma peça de alvenaria (ou verga) nas colunas `[a, b)` do trecho.
#[allow(clippy::too_many_arguments)]
fn peca_trecho(
    m: &mut Montador,
    q: &Quadro,
    ao_longo_z: bool,
    a: u32,
    b: u32,
    p0: u32,
    y: f32,
    un: &Unidade,
    verga: Option<&Verga>,
    conjunto: u32,
) -> usize {
    let s = un.passo();
    let len = b - a;
    let meio_l = (a as f32 + len as f32 * 0.5) * s;
    let meio_p = (p0 as f32 + un.n[2] as f32 * 0.5) * s;
    let (local, rot) = if ao_longo_z {
        (Vec3::new(meio_p, y, meio_l), rot_y90())
    } else {
        (Vec3::new(meio_l, y, meio_p), Quat::IDENTITY)
    };
    let fis = Vec3::new(len as f32 * s, un.altura(), un.n[2] as f32 * s);
    let j = un.junta;
    let (tipo, material, visual) = match verga {
        Some(v) => (v.tipo, v.material.as_str(), fis - Vec3::new(0.0, j, j)),
        None => (un.tipo, un.material.as_str(), fis - Vec3::splat(j)),
    };
    let mut p = Peca::caixa(
        tipo,
        material,
        q.p(local),
        q.r(rot),
        visual.max(Vec3::splat(0.005)),
        un.r,
        [len, un.n[1], un.n[2]],
        conjunto,
    );
    p.irregular = un.irregular && verga.is_none();
    m.add(p)
}

/// Fundação presa: uma fiada de blocos com só a camada de cima de partículas (fixas); a peça
/// visual desce até o chão. `[c0, c1)` ao longo do eixo, topo em `y_topo`.
#[allow(clippy::too_many_arguments)]
pub fn fundacao_trecho(
    m: &mut Montador,
    q: &Quadro,
    ao_longo_z: bool,
    c0: u32,
    c1: u32,
    p0: u32,
    y_topo: f32,
    un: &Unidade,
    material: &str,
    conjunto: u32,
) -> Vec<usize> {
    let s = un.passo();
    let mut v = Vec::new();
    let altura_visual = y_topo.max(s);
    for (a, b) in dividir(c0, c1, un.n[0] * 2, 0) {
        let len = b - a;
        let meio_l = (a as f32 + len as f32 * 0.5) * s;
        let meio_p = (p0 as f32 + un.n[2] as f32 * 0.5) * s;
        let y = y_topo - un.r;
        let (local, rot) = if ao_longo_z {
            (Vec3::new(meio_p, y, meio_l), rot_y90())
        } else {
            (Vec3::new(meio_l, y, meio_p), Quat::IDENTITY)
        };
        let visual = Vec3::new(
            len as f32 * s - un.junta,
            altura_visual,
            un.n[2] as f32 * s + 0.04,
        );
        let mut p = Peca::caixa(
            TipoPeca::BlocoPedra,
            material,
            q.p(local),
            q.r(rot),
            visual,
            un.r,
            [len, 1, un.n[2]],
            conjunto,
        );
        p.fixa = true;
        // centro visual: a pedra vai do chão (y_topo - altura) ao topo
        p.desloc_visual = Vec3::new(0.0, un.r - altura_visual * 0.5, 0.0);
        v.push(m.add(p));
    }
    v
}

/// Meio-fio da fundação: faixa presa de uma coluna, da altura de uma partícula, encostada na
/// face de fora ou de dentro da primeira fiada (a parede fica "embutida" na fundação e não
/// escorrega para fora dela num golpe). Trecho ao longo de X (`ao_longo_z = false`) ou Z,
/// colunas `[c0, c1)` do eixo, na coluna de espessura `p` (pode ser negativa: fora do quadro),
/// pulando os vãos `pular` (colunas). Topo da fundação em `y_fundacao`.
#[allow(clippy::too_many_arguments)]
pub fn meio_fio(
    m: &mut Montador,
    q: &Quadro,
    ao_longo_z: bool,
    c0: i64,
    c1: i64,
    p: i64,
    y_fundacao: f32,
    un: &Unidade,
    material: &str,
    pular: &[(u32, u32)],
    conjunto: u32,
) -> Vec<usize> {
    let s = un.passo();
    let mut v = Vec::new();
    let mut a = c0;
    while a < c1 {
        // trechos de até 2 unidades, cortados nos vãos
        let mut b = (a + 2 * un.n[0] as i64).min(c1);
        if let Some(&(v0, v1)) = pular
            .iter()
            .find(|&&(v0, v1)| (v0 as i64) < b && (v1 as i64) > a)
        {
            if (v0 as i64) <= a {
                a = v1 as i64;
                continue;
            }
            b = v0 as i64;
        }
        let len = (b - a) as u32;
        if len == 0 {
            a = b;
            continue;
        }
        let meio_l = (a as f32 + len as f32 * 0.5) * s;
        let meio_p = (p as f32 + 0.5) * s;
        let y = y_fundacao + un.r;
        let (local, rot) = if ao_longo_z {
            (Vec3::new(meio_p, y, meio_l), rot_y90())
        } else {
            (Vec3::new(meio_l, y, meio_p), Quat::IDENTITY)
        };
        let mut pc = Peca::caixa(
            TipoPeca::BlocoPedra,
            material,
            q.p(local),
            q.r(rot),
            Vec3::new(len as f32 * s - un.junta, s, s - un.junta),
            un.r,
            [len, 1, 1],
            conjunto,
        );
        pc.fixa = true;
        v.push(m.add(pc));
        a = b;
    }
    v
}

/// Anel de paredes (casa): retângulo externo de `nx × nz` colunas, `fiadas` fiadas a partir de
/// `y0`, com cantos amarrados (as paredes de frente/fundo e as laterais se alternam por fiada) e
/// juntas desencontradas meia unidade. `vaos[k]` são os vãos da parede `k` (0 frente z = 0,
/// 1 fundo, 2 lateral x = 0, 3 lateral x = máx), em colunas do eixo dela; `conjuntos[k]` é o
/// conjunto das peças assentadas em cada parede (nos cantos, a fiada alterna de dono). Devolve
/// as peças.
#[allow(clippy::too_many_arguments)]
pub fn anel(
    m: &mut Montador,
    q: &Quadro,
    nx: u32,
    nz: u32,
    fiadas: std::ops::Range<u32>,
    y0: f32,
    un: &Unidade,
    vaos: &[Vec<VaoParede>; 4],
    bolsoes: &[Vec<Reserva>; 4],
    verga: &Verga,
    conjuntos: [u32; 4],
) -> Vec<usize> {
    let nd = un.n[2];
    let meia = (un.n[0] / 2).max(1) as i64;
    let mut v = Vec::new();
    for f in fiadas.clone() {
        let y = y0 + (f - fiadas.start) as f32 * un.altura() + un.altura() * 0.5;
        let par = f % 2 == 0;
        let fase = if par { 0 } else { meia };
        let (fx0, fx1) = if par { (0, nx) } else { (nd, nx - nd) };
        let (sz0, sz1) = if par { (nd, nz - nd) } else { (0, nz) };
        let reserva = |k: usize, lim: u32| {
            let mut r = reservas_da_fiada(&vaos[k], f, un, lim);
            r.extend(bolsoes[k].iter().copied());
            r
        };
        v.extend(fiada(
            m,
            q,
            false,
            fx0,
            fx1,
            0,
            y,
            fase,
            un,
            &reserva(0, nx),
            verga,
            conjuntos[0],
        ));
        v.extend(fiada(
            m,
            q,
            false,
            fx0,
            fx1,
            nz - nd,
            y,
            fase,
            un,
            &reserva(1, nx),
            verga,
            conjuntos[1],
        ));
        v.extend(fiada(
            m,
            q,
            true,
            sz0,
            sz1,
            0,
            y,
            fase,
            un,
            &reserva(2, nz),
            verga,
            conjuntos[2],
        ));
        v.extend(fiada(
            m,
            q,
            true,
            sz0,
            sz1,
            nx - nd,
            y,
            fase,
            un,
            &reserva(3, nz),
            verga,
            conjuntos[3],
        ));
    }
    v
}

/// Chaminé: coluna oca em catavento (4 unidades por fiada, alternando o sentido), base em
/// `(x0, z0)` colunas do quadro, `fiadas` fiadas a partir de `y0`. O lado externo tem
/// `n[0] + n[2]` colunas e o duto `n[0] - n[2]`.
#[allow(clippy::too_many_arguments)]
pub fn chamine(
    m: &mut Montador,
    q: &Quadro,
    x0: u32,
    z0: u32,
    fiadas: u32,
    y0: f32,
    un: &Unidade,
    conjunto: u32,
) -> Vec<usize> {
    let (nl, nd) = (un.n[0], un.n[2]);
    let lado = nl + nd;
    let mut v = Vec::new();
    let un_d = un.clone();
    for f in 0..fiadas {
        let y = y0 + f as f32 * un.altura() + un.altura() * 0.5;
        // catavento: (ao_longo_z, c0, c1, p0) relativo a (x0, z0)
        let pecas: [(bool, u32, u32, u32); 4] = if f % 2 == 0 {
            [
                (false, 0, nl, 0),
                (true, 0, nl, lado - nd),
                (false, nd, lado, lado - nd),
                (true, nd, lado, 0),
            ]
        } else {
            [
                (false, nd, lado, 0),
                (true, nd, lado, lado - nd),
                (false, 0, nl, lado - nd),
                (true, 0, nl, 0),
            ]
        };
        for (z_eixo, a, b, p) in pecas {
            let (c0, c1, pp) = if z_eixo {
                (z0 + a, z0 + b, x0 + p)
            } else {
                (x0 + a, x0 + b, z0 + p)
            };
            v.push(peca_trecho(
                m, q, z_eixo, c0, c1, pp, y, &un_d, None, conjunto,
            ));
        }
    }
    v
}

/// Arco de pedra (ponte): aduelas de `un` ao longo de um arco de círculo de vão `vao` e flecha
/// `flecha` (m), com largura `largura` (m, eixo Z), nascendo em `y0` nas pontas `x = ±vao/2`.
/// Devolve as aduelas (do lado esquerdo para o direito).
#[allow(clippy::too_many_arguments)]
pub fn arco(
    m: &mut Montador,
    q: &Quadro,
    vao: f32,
    flecha: f32,
    largura: f32,
    y0: f32,
    un: &Unidade,
    conjunto: u32,
) -> Vec<usize> {
    let s = un.passo();
    let meio = vao * 0.5;
    let f = flecha.clamp(0.05 * vao, meio);
    // raio do círculo pela corda e flecha; centro abaixo do topo
    let raio = (meio * meio + f * f) / (2.0 * f);
    let yc = y0 + f - raio;
    let ang0 = (meio / raio).asin();
    let espessura = un.n[1] as f32 * s; // radial
    let r_med = raio + espessura * 0.5;
    // passo angular para as aduelas de `n[0]` colunas encostarem na fileira de dentro
    let nl = un.n[0].max(2);
    let r_dentro = r_med - 0.5 * (un.n[1] as f32 - 1.0) * s;
    let dang = nl as f32 * s / r_dentro;
    let n = ((2.0 * ang0 / dang).round() as u32).max(3);
    let ang = 0.5 * n as f32 * dang;
    let nz = super::peca::n_para(largura, un.r).max(2);
    let mut v = Vec::new();
    for k in 0..n {
        let a = -ang + (k as f32 + 0.5) * dang;
        let c = Vec3::new(r_med * a.sin(), yc + r_med * a.cos(), 0.0);
        // eixo local x tangente ao arco, y radial
        let rot = Quat::from_rotation_z(-a);
        let visual = Vec3::new(nl as f32 * s, espessura, nz as f32 * s) - Vec3::splat(un.junta);
        let mut p = Peca::caixa(
            TipoPeca::BlocoPedra,
            &un.material,
            q.p(c),
            q.r(rot),
            visual,
            un.r,
            [nl, un.n[1], nz],
            conjunto,
        );
        p.irregular = un.irregular;
        v.push(m.add(p));
    }
    v
}

/// Bloco de forma livre (caixa) de alvenaria: parapeito, pilar de pedra, laje.
#[allow(clippy::too_many_arguments)]
pub fn bloco(
    m: &mut Montador,
    tipo: TipoPeca,
    material: &str,
    centro: Vec3,
    rot: Quat,
    n: [u32; 3],
    r: f32,
    junta: f32,
    conjunto: u32,
) -> usize {
    let fis = Vec3::new(n[0] as f32, n[1] as f32, n[2] as f32) * 2.0 * r;
    let mut p = Peca::caixa(
        tipo,
        material,
        centro,
        rot,
        (fis - Vec3::splat(junta)).max(Vec3::splat(0.005)),
        r,
        n,
        conjunto,
    );
    p.forma = FormaPeca::caixa((fis - Vec3::splat(junta)).max(Vec3::splat(0.005)));
    m.add(p)
}
