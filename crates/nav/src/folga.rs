//! Folga de verdade: a distância horizontal do eixo do corpo ao obstáculo mais próximo.
//!
//! A célula tem meio metro, e uma porta pode ter 0,8 m: contar a coluna inteira como parede, ou só passar
//! pelo centro das células, fecha portas em que o corpo cabe. Aqui a distância sai das formas (caixas,
//! esferas, cápsulas) e das partículas; o raio do corpo só entra na pergunta, então o mesmo campo serve a
//! corpos de qualquer largura. Terreno e planos, que não têm lado, continuam contados por coluna.
//!
//! Quando o centro da célula fica perto demais da parede, a célula usa o ponto dela com mais folga
//! ([`NavWorld::encaixe`]). Uma faixa livre de qualquer largura corta alguma célula, e o melhor ponto dela
//! cai na faixa: por isso a porta passa em qualquer ângulo e alinhamento, com o mesmo número de células.

use crate::cell::NavCell;
use crate::column::Ponto;
use crate::profile::AgentProfile;
use crate::update::collider_bounds;
use crate::world::NavWorld;
use sim_core::{Aabb, Collider, StaticCollider, Vec3};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Lado dos baldes que acham os colisores perto de um ponto, m.
const BALDE: f32 = 4.0;
/// Até onde um colisor é achado a partir do balde, m (maior raio de corpo mais a sobra).
const ALCANCE: f32 = 2.5;
/// Colisor que ocuparia mais baldes que isto entra na lista dos conferidos sempre.
const BALDES_MAX: i64 = 4096;
/// Folga além do raio até onde ela é medida: com esta sobra nas duas pontas, a reta entre duas células
/// vizinhas está livre sem conferir.
pub(crate) const SOBRA: f32 = 0.5;
/// Sobra que o encaixe procura: com menos que isto, a célula tenta um ponto melhor.
const CONFORTO: f32 = 0.15;

/// Colisores com lado (caixa, esfera, cápsula), por balde horizontal.
#[derive(Clone, Debug, Default)]
pub(crate) struct Obstaculos {
    /// Caixa de cada colisor (vazia para os sem lado).
    caixas: Vec<Aabb>,
    baldes: BTreeMap<(i32, i32), Vec<u32>>,
    grandes: Vec<u32>,
}

impl Obstaculos {
    pub(crate) fn novo(colisores: &[StaticCollider]) -> Self {
        let mut out = Self::default();
        for (i, c) in colisores.iter().enumerate() {
            out.caixas
                .push(collider_bounds(&c.shape).unwrap_or(Aabb::EMPTY));
            if matches!(c.shape, Collider::Heightfield(_) | Collider::Plane { .. }) {
                continue;
            }
            let Some(b) = collider_bounds(&c.shape) else {
                continue;
            };
            let f = |v: f32| (v / BALDE).floor().clamp(-1e8, 1e8) as i32;
            let (x0, x1) = (f(b.min.x - ALCANCE), f(b.max.x + ALCANCE));
            let (z0, z1) = (f(b.min.z - ALCANCE), f(b.max.z + ALCANCE));
            if (x1 - x0 + 1) as i64 * (z1 - z0 + 1) as i64 > BALDES_MAX {
                out.grandes.push(i as u32);
                continue;
            }
            for z in z0..=z1 {
                for x in x0..=x1 {
                    out.baldes.entry((x, z)).or_default().push(i as u32);
                }
            }
        }
        out
    }

    fn perto(&self, x: f32, z: f32) -> impl Iterator<Item = u32> + '_ {
        let k = ((x / BALDE).floor() as i32, (z / BALDE).floor() as i32);
        self.baldes
            .get(&k)
            .into_iter()
            .flatten()
            .chain(&self.grandes)
            .copied()
    }
}

/// Distância horizontal do eixo vertical em (x, z), entre as alturas `lo` e `hi`, à forma (negativa
/// dentro). `None` = a forma não alcança essas alturas.
fn distancia(s: &Collider, x: f32, z: f32, lo: f32, hi: f32, raio: f32) -> Option<f32> {
    match s {
        Collider::Box {
            center,
            half,
            rotation,
        } if (*rotation * Vec3::Y).y.abs() > 0.9999 => {
            if center.y - half.y >= hi || center.y + half.y <= lo {
                return None;
            }
            let q = rotation.conjugate() * Vec3::new(x - center.x, 0.0, z - center.z);
            let d = glam::Vec2::new(q.x.abs() - half.x, q.z.abs() - half.z);
            Some(d.max(glam::Vec2::ZERO).length() + d.max_element().min(0.0))
        }
        Collider::Heightfield(_) | Collider::Plane { .. } => None,
        _ => {
            let b = collider_bounds(s)?;
            if b.min.y >= hi || b.max.y <= lo {
                return None;
            }
            // o corpo é arredondado embaixo: sem isto, a rampa em que ele pisa contaria como parede. A
            // distância a uma forma convexa é convexa ao longo do eixo: busca ternária
            let (mut a, mut c) = (lo + raio.min(0.5 * (hi - lo)), hi);
            let em = |y: f32| s.signed_distance(Vec3::new(x, y, z)).0;
            for _ in 0..10 {
                let (m1, m2) = (a + (c - a) / 3.0, c - (c - a) / 3.0);
                if em(m1) < em(m2) {
                    c = m2;
                } else {
                    a = m1;
                }
            }
            Some(em(0.5 * (a + c)))
        }
    }
}

/// Onde o corpo cabe numa célula.
#[derive(Clone, Debug)]
pub(crate) struct Encaixe {
    /// Deslocamento a partir do centro, m.
    pub desvio: glam::Vec2,
    /// Folga ali, medida até o raio mais [`SOBRA`].
    pub folga: f32,
    /// O que há em volta da célula (`None` = nada ao alcance).
    pub perto: Option<Arc<Vizinhanca>>,
}

/// Terreno de uma coluna que pode barrar o corpo.
#[derive(Clone, Copy, Debug)]
struct Barranco {
    x0: f32,
    z0: f32,
    base: f32,
    terreno: f32,
}

/// O que pode encostar em quem está numa célula: junta uma vez, mede muitas.
#[derive(Clone, Debug, Default)]
pub(crate) struct Vizinhanca {
    x: f32,
    z: f32,
    /// Distância do centro até onde nada falta.
    alcance: f32,
    colisores: Vec<u32>,
    pontos: Vec<Ponto>,
    barrancos: Vec<Barranco>,
}

impl Vizinhanca {
    pub(crate) fn vazia(&self) -> bool {
        self.colisores.is_empty() && self.pontos.is_empty() && self.barrancos.is_empty()
    }

    /// Serve para medir folga de até `alcance` em (x, z)?
    fn serve(&self, x: f32, z: f32, alcance: f32) -> bool {
        (x - self.x).hypot(z - self.z) + alcance <= self.alcance + 1e-4
    }
}

impl NavWorld {
    /// Junta o que está a até `alcance` do ponto (x, z), nas alturas de quem está num piso de altura `h`
    /// ou a um degrau dele.
    fn vizinhanca(
        &self,
        slot: u32,
        x: f32,
        z: f32,
        h: f32,
        p: &AgentProfile,
        alcance: f32,
    ) -> Vizinhanca {
        // o vizinho da reta pode estar num piso um pouco acima ou abaixo
        let (lo, hi) = (h + p.altura_passo - 1.0, h + p.altura + 1.0);
        let mut v = Vizinhanca {
            x,
            z,
            alcance,
            ..Vizinhanca::default()
        };
        for i in self.obstaculos.perto(x, z) {
            let b = &self.obstaculos.caixas[i as usize];
            let d = (b.min.x - x).max(x - b.max.x).max(0.0);
            let e = (b.min.z - z).max(z - b.max.z).max(0.0);
            if d * d + e * e < alcance * alcance && b.min.y < hi && b.max.y > lo {
                v.colisores.push(i);
            }
        }
        let o = self.grid.origin;
        let faixa = |c: f32, o: f32| {
            (
                ((c - alcance - o) / self.cell).floor() as i32,
                ((c + alcance - o) / self.cell).floor() as i32,
            )
        };
        let ((x0, x1), (z0, z1)) = (faixa(x, o.x), faixa(z, o.z));
        // quase todo chão é liso e sem partículas: decide pelos tiles, não pelas colunas
        let interessa = |gx: i32, gz: i32| {
            self.find_col_from(slot, gx, gz).is_some_and(|(s, _)| {
                let t = self.tile(s);
                !t.pts.is_empty() || t.terreno_max > lo
            })
        };
        if ![(x0, z0), (x1, z0), (x0, z1), (x1, z1)]
            .into_iter()
            .any(|(gx, gz)| interessa(gx, gz))
        {
            return v;
        }
        let (gx, gz) = self.col_of_point(Vec3::new(x, h, z));
        for cz in z0..=z1 {
            for cx in x0..=x1 {
                let Some((s, c)) = self.find_col_from(slot, cx, cz) else {
                    continue;
                };
                let t = self.tile(s);
                v.pontos.extend(t.col_pontos(c).iter().filter(|q| {
                    q.y + q.r > lo && q.y - q.r < hi && (q.x - x).hypot(q.z - z) - q.r < alcance
                }));
                // terreno e planos: a coluna inteira, menos a própria (nela o piso é `h`)
                if (cx, cz) != (gx, gz) {
                    v.barrancos
                        .extend(
                            t.col_cells(c)
                                .iter()
                                .filter(|c| c.barranco(lo, hi))
                                .map(|c| Barranco {
                                    x0: o.x + cx as f32 * self.cell,
                                    z0: o.z + cz as f32 * self.cell,
                                    base: c.base,
                                    terreno: c.terreno,
                                }),
                        );
                }
            }
        }
        v
    }

    /// Folga horizontal em volta do eixo (x, z) de quem está num piso de altura `h`, medida até
    /// `alcance`.
    fn folga_em(
        &self,
        v: &Vizinhanca,
        x: f32,
        z: f32,
        h: f32,
        p: &AgentProfile,
        alcance: f32,
    ) -> f32 {
        let (lo, hi) = (h + p.altura_passo, h + p.altura);
        let mut d = alcance;
        for &i in &v.colisores {
            if let Some(k) = distancia(&self.colisores[i as usize].shape, x, z, lo, hi, p.raio) {
                d = d.min(k);
            }
        }
        for q in &v.pontos {
            if q.y + q.r > lo && q.y - q.r < hi {
                d = d.min((q.x - x).hypot(q.z - z) - q.r);
            }
        }
        for b in &v.barrancos {
            if b.base < hi && b.terreno > lo {
                let ex = (b.x0 - x).max(x - b.x0 - self.cell).max(0.0);
                let ez = (b.z0 - z).max(z - b.z0 - self.cell).max(0.0);
                // a coluna em que o ponto está é o piso dele
                if ex > 0.0 || ez > 0.0 {
                    d = d.min(ex.hypot(ez));
                }
            }
        }
        d
    }

    /// Como [`Self::folga_em`], num ponto avulso.
    pub(crate) fn folga(
        &self,
        slot: u32,
        x: f32,
        z: f32,
        h: f32,
        p: &AgentProfile,
        alcance: f32,
    ) -> f32 {
        let v = self.vizinhanca(slot, x, z, h, p, alcance);
        self.folga_em(&v, x, z, h, p, alcance)
    }

    /// Onde o corpo cabe na célula. `None` = não cabe em ponto nenhum dela.
    pub(crate) fn encaixe(
        &self,
        slot: u32,
        gx: i32,
        gz: i32,
        c: &NavCell,
        p: &AgentProfile,
    ) -> Option<Encaixe> {
        if !self.three_d() {
            return self.livre(slot, gx, gz, c.piso, p).then_some(Encaixe {
                desvio: glam::Vec2::ZERO,
                folga: f32::INFINITY,
                perto: None,
            });
        }
        let (cx, cz) = self.col_center(gx, gz);
        let alcance = p.raio + SOBRA;
        // serve também para a reta até a metade do caminho de cada vizinha
        let perto = self.vizinhanca(slot, cx, cz, c.piso, p, alcance + 0.75 * self.cell);
        if perto.vazia() {
            return Some(Encaixe {
                desvio: glam::Vec2::ZERO,
                folga: alcance,
                perto: None,
            });
        }
        let em = |v: glam::Vec2| self.folga_em(&perto, cx + v.x, cz + v.y, c.piso, p, alcance);
        let mut melhor = (glam::Vec2::ZERO, em(glam::Vec2::ZERO));
        if melhor.1 >= p.raio + CONFORTO {
            return Some(Encaixe {
                desvio: melhor.0,
                folga: melhor.1,
                perto: Some(Arc::new(perto)),
            });
        }
        let meia = 0.49 * self.cell;
        // a folga muda no máximo um metro por metro: nem na quina da célula ele caberia
        if melhor.1 + meia * std::f32::consts::SQRT_2 < p.raio - 1e-3 {
            return None;
        }
        let tentar = |v: glam::Vec2, melhor: &mut (glam::Vec2, f32)| {
            let f = em(v);
            if f > melhor.1 + 1e-4 {
                *melhor = (v, f);
            }
        };
        // malha de um oitavo de metro, e depois mais fina em volta do melhor
        for j in -2i32..=2 {
            for i in -2i32..=2 {
                if (i, j) != (0, 0) {
                    let v = glam::Vec2::new(i as f32, j as f32) * 0.5 * meia;
                    tentar(v, &mut melhor);
                }
            }
        }
        let mut passo = 0.25 * meia;
        for _ in 0..3 {
            if melhor.1 >= p.raio + CONFORTO {
                break;
            }
            let base = melhor.0;
            for (i, j) in [
                (1.0, 0.0),
                (-1.0, 0.0),
                (0.0, 1.0),
                (0.0, -1.0),
                (0.7, 0.7),
                (0.7, -0.7),
                (-0.7, 0.7),
                (-0.7, -0.7),
            ] {
                let v = (base + glam::Vec2::new(i, j) * passo)
                    .clamp(glam::Vec2::splat(-meia), glam::Vec2::splat(meia));
                tentar(v, &mut melhor);
            }
            passo *= 0.5;
        }
        (melhor.1 >= p.raio - 1e-3).then_some(Encaixe {
            desvio: melhor.0,
            folga: melhor.1,
            perto: Some(Arc::new(perto)),
        })
    }

    /// Como [`Self::reta_livre`], para um trecho curto dentro do alcance de `v`, num piso de altura `h`.
    pub(crate) fn trecho_livre(
        &self,
        v: &Vizinhanca,
        a: Vec3,
        b: Vec3,
        h: f32,
        p: &AgentProfile,
        minima: f32,
    ) -> bool {
        let n = ((b - a).with_y(0.0).length() / 0.06).ceil().max(1.0) as usize;
        (0..=n).all(|k| {
            let q = a.lerp(b, k as f32 / n as f32);
            self.folga_em(v, q.x, q.z, h, p, minima + 0.01) >= minima
        })
    }

    /// A reta entre dois pontos (pés) mantém folga de pelo menos `minima`. `perto` é o que já se juntou em
    /// volta de cada ponta, se há.
    pub(crate) fn reta_livre(
        &self,
        slot: u32,
        (a, b): (Vec3, Vec3),
        perto: [Option<&Vizinhanca>; 2],
        p: &AgentProfile,
        minima: f32,
    ) -> bool {
        let n = ((b - a).length() / 0.06).ceil().max(1.0) as usize;
        let alcance = minima + 0.01;
        let mut propria: Option<Vizinhanca> = None;
        (1..n).all(|k| {
            let q = a.lerp(b, k as f32 / n as f32);
            let pronta = perto
                .into_iter()
                .flatten()
                .find(|v| v.serve(q.x, q.z, alcance));
            let v = match pronta {
                Some(v) => v,
                None => {
                    if !propria.as_ref().is_some_and(|v| v.serve(q.x, q.z, alcance)) {
                        // um pouco adiante, para servir às próximas amostras
                        let c = a.lerp(b, ((k + 6) as f32 / n as f32).min(1.0));
                        propria =
                            Some(self.vizinhanca(slot, c.x, c.z, q.y, p, alcance + 13.0 * 0.06));
                    }
                    match &propria {
                        Some(v) => v,
                        None => return false,
                    }
                }
            };
            v.vazia() || self.folga_em(v, q.x, q.z, q.y, p, alcance) >= minima
        })
    }
}
