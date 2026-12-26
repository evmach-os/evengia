//! Consultas espaciais para outros módulos: vizinhos num raio e lançamento de raios (câmera em
//! terceira pessoa, visão dos agentes, mira).
//!
//! As consultas usam a grade do último subpasso quando ela está em dia com as partículas e caem
//! numa varredura linear (mesmo resultado, mais lenta) quando não está. Partículas
//! `NO_COLLIDE` não entram na grade e não aparecem nas consultas.
//!
//! O raio tem espessura contra as partículas ([`ESPESSURA_RAIO`]): numa rede de esferas de raio
//! `r` encostadas (espaçamento `2r`), a diagonal entre quatro centros fica a `r·√2` deles e um
//! raio fino passaria pela fresta (chão de partículas "furado" para a câmera, a mira e a visão
//! dos agentes).

use crate::collider::Superficie;
use crate::material::{MaterialId, Phase};
use crate::math::Aabb;
use crate::particle::{BodyId, ParticleFlags};
use crate::sim::Sim;
use glam::Vec3;

/// O que o raio acertou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RayTarget {
    /// Partícula (índice).
    Particle(u32),
    /// Colisor estático (índice em `Sim::colliders`).
    Collider(usize),
}

/// Resultado de [`Sim::raycast`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    /// O que foi atingido.
    pub target: RayTarget,
    /// Distância ao longo do raio (direção normalizada), m.
    pub t: f32,
    /// Ponto de impacto.
    pub point: Vec3,
    /// Normal da superfície no ponto.
    pub normal: Vec3,
}

/// Superfície sólida mais próxima de uma partícula de líquido ([`Sim::contornos`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contorno {
    /// Distância do centro da partícula à superfície, m (negativa dentro). Encostada, vale um raio.
    /// `f32::INFINITY`: nada no alcance, ou a partícula não é líquida.
    pub distancia: f32,
    /// Normal da superfície, para o lado do líquido.
    pub normal: Vec3,
    /// Material do sólido.
    pub material: MaterialId,
}

impl Contorno {
    /// Nada por perto.
    pub const LONGE: Self = Self {
        distancia: f32::INFINITY,
        normal: Vec3::ZERO,
        material: MaterialId(0),
    };
}

/// Fator do raio das partículas no teste do raio: 1,5 cobre a fresta de `r·√2` de uma rede de
/// esferas encostadas.
pub const ESPESSURA_RAIO: f32 = 1.5;

/// Acerto do raio com espessura numa partícula (`dir` unitário): o raio acerta a esfera de raio
/// `r · ESPESSURA_RAIO` e o ponto vale o contato com a esfera de verdade (na direção do centro),
/// projetado no raio — acerto de frente igual ao da esfera de verdade, frestas fechadas e sem
/// saltos entre uma esfera e a vizinha. Devolve `t` e a normal. Com a origem dentro da esfera
/// inflada (mas fora da de verdade) vale só a esfera de verdade: raios que nascem rente a uma
/// superfície (pés, olhos) não batem na hora.
#[inline]
fn ray_particle(o: Vec3, dir: Vec3, c: Vec3, r: f32) -> Option<(f32, Vec3)> {
    let re = r * ESPESSURA_RAIO;
    if (o - c).length_squared() < re * re {
        let t = ray_sphere(o, dir, c, r)?;
        let n = (o + dir * t - c).normalize_or(-dir);
        return Some((t, n));
    }
    let t = ray_sphere(o, dir, c, re)?;
    let n = (o + dir * t - c).normalize_or(-dir);
    let contato = c + n * r;
    Some(((contato - o).dot(dir).max(t), n))
}

/// Interseção raio-esfera (`dir` unitário): menor `t >= 0`.
#[inline]
fn ray_sphere(o: Vec3, dir: Vec3, c: Vec3, r: f32) -> Option<f32> {
    let oc = o - c;
    let b = oc.dot(dir);
    let cc = oc.length_squared() - r * r;
    if cc > 0.0 && b > 0.0 {
        return None;
    }
    let disc = b * b - cc;
    if disc < 0.0 {
        return None;
    }
    let t = -b - disc.sqrt();
    Some(t.max(0.0))
}

impl Sim {
    fn grid_in_sync(&self) -> bool {
        // partículas criadas ou removidas desde a montagem deixam a grade para trás
        !self.grid.is_empty() && self.grid.versao == self.particles.versao
    }

    /// Atualiza a grade de vizinhança com as posições atuais (útil antes de muitas consultas depois
    /// de criar ou mover partículas sem dar passo). A montagem só acontece na primeira consulta.
    pub fn refresh_grid(&mut self) {
        crate::solver::build_public_grid(self);
    }

    /// Partículas vivas e colidíveis com centro a até `r` de `p`, em ordem crescente.
    pub fn neighbors_within(&self, p: Vec3, r: f32) -> Vec<u32> {
        let r2 = r * r;
        let pos = &self.particles.pos;
        let mut out = Vec::new();
        if self.grid_in_sync() {
            let cell = self.grid.cell;
            // a grade é montada no fim de cada passo, nas posições finais; a folga de 0,1
            // célula cobre pequenos deslocamentos feitos por edição entre passos
            let k = ((r + 0.1 * cell) / cell).ceil() as i32;
            let c = crate::grid::cell_coord(p, self.grid.inv_cell());
            let zr = if self.grid.planar() { 0 } else { k };
            for dz in -zr..=zr {
                for dy in -k..=k {
                    for dx in -k..=k {
                        self.grid
                            .for_each_in_cell([c[0] + dx, c[1] + dy, c[2] + dz], &mut |j| {
                                if self.particles.is_alive(j)
                                    && (pos[j as usize] - p).length_squared() <= r2
                                {
                                    out.push(j);
                                }
                            });
                    }
                }
            }
            out.sort_unstable();
        } else {
            for j in self.particles.alive() {
                let k = j as usize;
                if !self.particles.flags[k].contains(ParticleFlags::NO_COLLIDE)
                    && (pos[k] - p).length_squared() <= r2
                {
                    out.push(j);
                }
            }
        }
        out
    }

    /// Superfície sólida mais próxima de cada partícula de líquido, a até `alcance` raios dela: colisores
    /// parados, móveis (na pose do fim do passo) e partículas sólidas. Um item por índice de partícula. O
    /// desenho usa para levar a superfície do líquido até a parede em vez de fechá-la numa borda redonda.
    pub fn contornos(&self, alcance: f32, out: &mut Vec<Contorno>) {
        use rayon::prelude::*;
        let p = &self.particles;
        let moveis: Vec<_> = (self.moveis.iter())
            .map(|m| (m.forma_em(self.config.dt), m.material))
            .map(|(f, m)| (f.aabb(), f, m))
            .collect();
        let parados: Vec<_> = self.colliders.iter().map(|c| (c.shape.aabb(), c)).collect();
        let na_grade = self.grid_in_sync();
        if na_grade {
            self.grid.montar_agora();
        }
        (0..p.len())
            .into_par_iter()
            .with_min_len(256)
            .map(|i| {
                let mut melhor = Contorno::LONGE;
                let liquida = p.phase[i] == Phase::Liquid || p.escoa(i as u32);
                if !liquida || p.flags[i].contains(ParticleFlags::DEAD) {
                    return melhor;
                }
                let (x, lim) = (p.pos[i], alcance * p.radius[i]);
                let perto = |c: &Aabb| {
                    let l = Vec3::splat(lim);
                    x.cmpge(c.min - l).all() && x.cmple(c.max + l).all()
                };
                let mut ver = |distancia: f32, normal: Vec3, material: MaterialId| {
                    if distancia < lim && distancia < melhor.distancia {
                        melhor = Contorno {
                            distancia,
                            normal,
                            material,
                        };
                    }
                };
                for (caixa, c) in &parados {
                    if perto(caixa) && !c.shape.out_of_reach(x) {
                        let (d, n) = c.shape.signed_distance(x);
                        ver(d, n, c.material);
                    }
                }
                for (caixa, f, m) in &moveis {
                    if perto(caixa) && !f.fora_de_alcance(x) {
                        let (d, n) = f.sdf(x);
                        ver(d, n, *m);
                    }
                }
                if na_grade {
                    self.grid.for_each_near(x, |j| {
                        let j = j as usize;
                        let solida = p.phase[j] == Phase::Solid && !p.escoa(j as u32);
                        if j != i && solida && !p.flags[j].contains(ParticleFlags::DEAD) {
                            let d = x - p.pos[j];
                            let l = d.length();
                            ver(l - p.radius[j], d.normalize_or(Vec3::Y), p.material[j]);
                        }
                    });
                }
                melhor
            })
            .collect_into_vec(out);
    }

    /// Lança um raio de `origin` na direção `dir` até `max_dist` e devolve o primeiro acerto em
    /// partícula (esfera, com a espessura de [`ESPESSURA_RAIO`]: não passa pelas frestas de um
    /// chão de partículas) ou colisor estático.
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<RayHit> {
        self.raycast_ignoring(origin, dir, max_dist, BodyId::NONE)
    }

    /// Como [`Sim::raycast`], ignorando as partículas do corpo `ignore` (ex.: o próprio
    /// personagem da câmera). `BodyId::NONE` não ignora nada.
    pub fn raycast_ignoring(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_dist: f32,
        ignore: BodyId,
    ) -> Option<RayHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO || max_dist <= 0.0 {
            return None;
        }
        let mut best: Option<RayHit> = None;
        let mut best_t = max_dist;
        // colisores estáticos (marcha por distância com sinal)
        for (ci, c) in self.colliders.iter().enumerate() {
            if let Some((t, n)) = march_collider(&c.shape, origin, dir, best_t) {
                best_t = t;
                best = Some(RayHit {
                    target: RayTarget::Collider(ci),
                    t,
                    point: origin + dir * t,
                    normal: n,
                });
            }
        }
        // partículas
        let p = &self.particles;
        let test = |j: u32, best: &mut Option<RayHit>, best_t: &mut f32| {
            let k = j as usize;
            if !p.is_alive(j) || (ignore.is_some() && p.body[k] == ignore) {
                return;
            }
            if let Some((t, normal)) = ray_particle(origin, dir, p.pos[k], p.radius[k])
                && t < *best_t
            {
                *best_t = t;
                *best = Some(RayHit {
                    target: RayTarget::Particle(j),
                    t,
                    point: origin + dir * t,
                    normal,
                });
            }
        };
        if self.grid_in_sync() {
            // percorre as células ao longo do raio (passo de meia célula) e testa a vizinhança
            let cell = self.grid.cell;
            let inv = self.grid.inv_cell();
            let step = cell * 0.5;
            let mut s = 0.0f32;
            let mut last = [i32::MIN; 3];
            while s <= best_t + cell {
                let c = crate::grid::cell_coord(origin + dir * s, inv);
                if c != last {
                    last = c;
                    self.grid
                        .for_each_near_cell(c, |j| test(j, &mut best, &mut best_t));
                }
                s += step;
                if s > max_dist + cell {
                    break;
                }
            }
        } else {
            for j in p.alive() {
                if !p.flags[j as usize].contains(ParticleFlags::NO_COLLIDE) {
                    test(j, &mut best, &mut best_t);
                }
            }
        }
        best
    }
}

/// Marcha de esferas sobre a distância com sinal de um colisor até `max_t`.
fn march_collider(
    shape: &crate::collider::Collider,
    origin: Vec3,
    dir: Vec3,
    max_t: f32,
) -> Option<(f32, Vec3)> {
    use crate::collider::Collider;
    // planos: solução exata
    if let Collider::Plane { normal, offset } = shape {
        let d0 = normal.dot(origin) - offset;
        let dn = normal.dot(dir);
        if d0 <= 0.0 {
            return Some((0.0, *normal));
        }
        if dn >= 0.0 {
            return None;
        }
        let t = -d0 / dn;
        return (t <= max_t).then_some((t, *normal));
    }
    let factor = if matches!(shape, Collider::Heightfield(_)) {
        0.5
    } else {
        1.0
    };
    let mut t = 0.0f32;
    for _ in 0..256 {
        let p = origin + dir * t;
        let (d, n) = shape.signed_distance(p);
        if d <= 1e-4 {
            return Some((t, n));
        }
        t += (d * factor).max(1e-3);
        if t > max_t {
            return None;
        }
    }
    None
}
