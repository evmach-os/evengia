//! Edição da simulação: criação de restrições com valores de repouso calculados, impulsos,
//! alvos cinemáticos, sono, remoção de corpos e compactação determinística.
//!
//! Toda mudança de topologia feita por estas funções invalida o cache de coloração; mudanças
//! feitas direto em `sim.constraints` são detectadas pela chave de topologia no próximo passo
//! (ou com [`Sim::invalidate_topology`]).

use crate::constraint::{
    AeroFace, AngleConstraint, DistanceConstraint, MuscleConstraint, NONE_INDEX, PinConstraint,
    ShapeMatchGroup, VolumeConstraint,
};
use crate::event::SimEvent;
use crate::particle::{BodyId, ParticleFlags};
use crate::sim::{Dim, Sim};
use crate::solver::{distance::volume_and_grads, shape::rest_offsets};
use glam::{Quat, Vec3};

impl Sim {
    /// Remove várias partículas de uma vez (e todas as restrições que as usam). Grupos de shape
    /// matching perdem os membros removidos e têm os deslocamentos de repouso recentrados.
    pub fn despawn_particles(&mut self, ids: &[u32]) {
        let n = self.particles.len();
        let mut dead = vec![false; n];
        let mut any = false;
        for &i in ids {
            if self.particles.is_alive(i) {
                dead[i as usize] = true;
                any = true;
            }
        }
        if !any {
            return;
        }
        // ordem determinística de liberação dos slots: crescente
        for (i, &d) in dead.iter().enumerate() {
            if d {
                let (x, r) = (self.particles.pos[i], self.particles.radius[i]);
                self.sono.toques.push((x, r));
                self.particles.kill(i as u32);
                self.kinematic_targets.remove(&(i as u32));
            }
        }
        let is_dead = |k: u32| k != NONE_INDEX && (k as usize) < n && dead[k as usize];
        let c = &mut self.constraints;
        c.distance.retain(|d| !is_dead(d.a) && !is_dead(d.b));
        c.volume.retain(|v| !v.p.iter().any(|&k| is_dead(k)));
        c.muscle.retain(|m| !is_dead(m.a) && !is_dead(m.b));
        c.angle
            .retain(|a| !is_dead(a.a) && !is_dead(a.b) && !is_dead(a.c));
        c.pins.retain(|p| !is_dead(p.particle));
        c.aero.retain(|f| !f.p.iter().any(|&k| is_dead(k)));
        let inv = &self.particles.inv_mass;
        for g in &mut c.shape {
            if g.particles.iter().any(|&k| is_dead(k)) {
                let mut parts = Vec::new();
                let mut offs = Vec::new();
                for (k, &pi) in g.particles.iter().enumerate() {
                    if !is_dead(pi) {
                        parts.push(pi);
                        offs.push(g.rest_offsets.get(k).copied().unwrap_or(Vec3::ZERO));
                    }
                }
                // recentra os deslocamentos de repouso com os pesos do solver
                let rel = recenter(&parts, &offs, inv);
                g.particles = parts;
                g.rest_offsets = rel;
            }
        }
        self.manter_grupos(|g| g.particles.len() >= 2);
    }

    /// Tira os grupos de shape matching em que `fica` dá `false`, cada um com a sua rotação. Tirar só de
    /// `constraints.shape` deixa os grupos seguintes com a rotação de outro.
    pub fn manter_grupos(&mut self, fica: impl FnMut(&ShapeMatchGroup) -> bool) {
        let antes = self.constraints.shape.len();
        reter_grupos(&mut self.constraints.shape, &mut self.shape_rotations, fica);
        // nenhum saiu (uma gota que some não tem grupo): as cores continuam valendo
        if self.constraints.shape.len() != antes {
            self.cache.invalidate();
        }
    }

    /// Solta partículas que deixaram de ser parte de um sólido (viraram pó, líquido ou gás): saem do corpo,
    /// perdem ligações, músculos, pinos e faces, e deixam o grupo rígido. O que sobra de cada grupo é
    /// recalculado e, se ficou em pedaços que não se tocam, cada pedaço vira um grupo próprio e cai
    /// sozinho. Elas e quem elas apoiavam acordam.
    pub fn soltar_particulas(&mut self, ids: &[u32]) {
        let n = self.particles.len();
        let mut sai = vec![false; n];
        for &i in ids {
            if self.particles.is_alive(i) {
                let k = i as usize;
                sai[k] = true;
                self.sono
                    .toques
                    .push((self.particles.pos[k], self.particles.radius[k]));
                self.wake(i);
                self.particles.body[k] = BodyId::NONE;
                self.particles.flags[k].remove(ParticleFlags::NO_SELF_COLLIDE);
            }
        }
        let fora = |k: u32| k != NONE_INDEX && (k as usize) < n && sai[k as usize];
        let c = &mut self.constraints;
        // as pontas que sobram também acordam: perderam um apoio
        let mut acordar: Vec<u32> = Vec::new();
        for d in &c.distance {
            if fora(d.a) != fora(d.b) {
                acordar.push(if fora(d.a) { d.b } else { d.a });
            }
        }
        c.distance.retain(|d| !fora(d.a) && !fora(d.b));
        c.volume.retain(|v| !v.p.iter().any(|&k| fora(k)));
        c.muscle.retain(|m| !fora(m.a) && !fora(m.b));
        c.angle.retain(|a| !fora(a.a) && !fora(a.b) && !fora(a.c));
        c.pins.retain(|p| !fora(p.particle));
        c.aero.retain(|f| !f.p.iter().any(|&k| fora(k)));
        self.shape_rotations.resize(c.shape.len(), Quat::IDENTITY);
        if c.shape.iter().any(|g| g.particles.iter().any(|&k| fora(k))) {
            let grupos = std::mem::take(&mut c.shape);
            let giros = std::mem::take(&mut self.shape_rotations);
            for (g, giro) in grupos.into_iter().zip(giros) {
                if !g.particles.iter().any(|&k| fora(k)) {
                    c.shape.push(g);
                    self.shape_rotations.push(giro);
                    continue;
                }
                let resto: Vec<(u32, Vec3)> = (g.particles.iter().copied())
                    .zip(g.rest_offsets.iter().copied())
                    .filter(|&(k, _)| !fora(k))
                    .collect();
                acordar.extend(resto.iter().map(|r| r.0));
                for pedaco in pedacos(&resto, &self.particles.radius) {
                    if pedaco.len() < 2 {
                        // sozinha, não há forma a manter
                        for (k, _) in pedaco {
                            self.particles.body[k as usize] = BodyId::NONE;
                            // pode estar dentro de outras peças: sai sem ser lançada
                            self.particles.flags[k as usize].insert(ParticleFlags::POSTA);
                        }
                        continue;
                    }
                    let (parts, offs): (Vec<u32>, Vec<Vec3>) = pedaco.into_iter().unzip();
                    c.shape.push(ShapeMatchGroup {
                        rest_offsets: recenter(&parts, &offs, &self.particles.inv_mass),
                        particles: parts,
                        ..g.clone()
                    });
                    self.shape_rotations.push(giro);
                }
            }
        }
        for k in acordar {
            self.wake(k);
        }
        self.cache.invalidate();
    }

    /// Liga partículas que viraram sólido (gelo, lava que esfriou, lama que secou) às vizinhas encostadas
    /// do mesmo material: `ligacao(material)` dá a compliance e o limite de quebra, ou `None` se ele não
    /// forma peça. Devolve quantas ligações criou.
    pub fn ligar_solidas(
        &mut self,
        ids: &[u32],
        ligacao: impl Fn(crate::MaterialId) -> Option<(f32, f32)>,
    ) -> usize {
        let p = &self.particles;
        let mut nova = vec![false; p.len()];
        for &i in ids {
            nova[i as usize] = p.is_alive(i);
        }
        let rmax = ids
            .iter()
            .map(|&i| p.radius[i as usize])
            .fold(0.0, f32::max);
        if rmax <= 0.0 {
            return 0;
        }
        // ligações que já existem entre elas
        let mut ha: Vec<(u32, u32)> = (self.constraints.distance.iter())
            .filter(|d| !d.broken && (d.a as usize) < p.len() && (d.b as usize) < p.len())
            .filter(|d| nova[d.a as usize] || nova[d.b as usize])
            .map(|d| (d.a.min(d.b), d.a.max(d.b)))
            .collect();
        ha.sort_unstable();
        let mut grade = crate::grid::SpatialGrid::new(FOLGA_LIGACAO * 2.0 * rmax);
        grade.build(&p.pos, p.alive());
        let mut criar = Vec::new();
        for &i in ids {
            let k = i as usize;
            let Some((compliance, quebra)) = ligacao(p.material[k]).filter(|_| nova[k]) else {
                continue;
            };
            grade.for_each_near(p.pos[k], |j| {
                let q = j as usize;
                let solida = p.phase[q] == crate::Phase::Solid && !p.escoa(j);
                if q == k || (nova[q] && j < i) || !solida || p.material[q] != p.material[k] {
                    return;
                }
                let d = (p.pos[k] - p.pos[q]).length();
                let par = (i.min(j), i.max(j));
                if d <= FOLGA_LIGACAO * (p.radius[k] + p.radius[q])
                    && d > 1e-6
                    && ha.binary_search(&par).is_err()
                {
                    criar.push(
                        DistanceConstraint::new(par.0, par.1, d, compliance)
                            .with_break_strain(quebra),
                    );
                }
            });
        }
        let n = criar.len();
        if n > 0 {
            self.constraints.distance.extend(criar);
            self.cache.invalidate();
        }
        n
    }

    /// Acrescenta uma restrição de volume (tetraedro `p`) ou de área (triângulo, `p[3] ==
    /// NONE_INDEX`) com o valor de repouso das posições atuais. Devolve o índice.
    pub fn add_volume(&mut self, p: [u32; 4], compliance: f32) -> usize {
        let tetra = p[3] != NONE_INDEX;
        let mut x = [Vec3::ZERO; 4];
        let cnt = if tetra { 4 } else { 3 };
        for k in 0..cnt {
            x[k] = self.particles.pos[p[k] as usize];
        }
        let (rest, _) = volume_and_grads(x, tetra, self.config.dim == Dim::D2);
        self.constraints.volume.push(VolumeConstraint {
            p,
            rest,
            compliance,
        });
        self.cache.invalidate();
        self.constraints.volume.len() - 1
    }

    /// Cria um grupo de shape matching com as partículas dadas (deslocamentos de repouso
    /// calculados das posições atuais). Uma partícula pertence a no máximo um grupo: se já
    /// estiver em outro, sai dele. `fracture` permite dividir o grupo quando as ligações
    /// estruturais entre seus membros quebram (crie as ligações com
    /// [`Sim::add_bonds_within`]). Devolve o índice do grupo.
    pub fn add_shape_group(&mut self, particles: &[u32], stiffness: f32, fracture: bool) -> usize {
        let mut parts: Vec<u32> = Vec::with_capacity(particles.len());
        for &i in particles {
            if self.particles.is_alive(i) && !parts.contains(&i) {
                parts.push(i);
            }
        }
        // tira de grupos anteriores
        let n = self.particles.len();
        let mut mine = vec![false; n];
        for &i in &parts {
            mine[i as usize] = true;
        }
        let inv = &self.particles.inv_mass;
        for g in &mut self.constraints.shape {
            if g.particles
                .iter()
                .any(|&k| (k as usize) < n && mine[k as usize])
            {
                let mut ps = Vec::new();
                let mut offs = Vec::new();
                for (k, &pi) in g.particles.iter().enumerate() {
                    if (pi as usize) >= n || !mine[pi as usize] {
                        ps.push(pi);
                        offs.push(g.rest_offsets.get(k).copied().unwrap_or(Vec3::ZERO));
                    }
                }
                g.rest_offsets = recenter(&ps, &offs, inv);
                g.particles = ps;
            }
        }
        self.shape_rotations
            .resize(self.constraints.shape.len(), Quat::IDENTITY);
        let mut keep_idx = Vec::new();
        for (gi, g) in self.constraints.shape.iter().enumerate() {
            if g.particles.len() >= 2 {
                keep_idx.push(gi);
            }
        }
        if keep_idx.len() != self.constraints.shape.len() {
            let shapes = std::mem::take(&mut self.constraints.shape);
            let rots = std::mem::take(&mut self.shape_rotations);
            for gi in keep_idx {
                self.constraints.shape.push(shapes[gi].clone());
                self.shape_rotations.push(rots[gi]);
            }
        }
        let offsets = rest_offsets(&parts, &self.particles.pos, &self.particles.inv_mass);
        let body = parts
            .first()
            .map(|&i| self.particles.body[i as usize])
            .unwrap_or(BodyId::NONE);
        self.constraints.shape.push(ShapeMatchGroup {
            particles: parts,
            rest_offsets: offsets,
            stiffness: stiffness.clamp(0.0, 1.0),
            body,
            allow_fracture: fracture,
        });
        self.shape_rotations.push(Quat::IDENTITY);
        self.cache.invalidate();
        self.constraints.shape.len() - 1
    }

    /// Liga com restrições estruturais todos os pares de `particles` a até `max_dist` (centros),
    /// com comprimento de repouso atual, `compliance` e limite de quebra. Determinístico (pares
    /// i<j na ordem da lista). Devolve quantas ligações foram criadas.
    pub fn add_bonds_within(
        &mut self,
        particles: &[u32],
        max_dist: f32,
        compliance: f32,
        break_strain: f32,
    ) -> usize {
        let mut count = 0;
        let md2 = max_dist * max_dist;
        for (k, &a) in particles.iter().enumerate() {
            for &b in &particles[k + 1..] {
                if a == b || !self.particles.is_alive(a) || !self.particles.is_alive(b) {
                    continue;
                }
                let d = self.particles.pos[a as usize] - self.particles.pos[b as usize];
                let l2 = d.length_squared();
                if l2 <= md2 && l2 > 1e-12 {
                    self.constraints.distance.push(
                        DistanceConstraint::new(a, b, l2.sqrt(), compliance)
                            .with_break_strain(break_strain),
                    );
                    count += 1;
                }
            }
        }
        if count > 0 {
            self.cache.invalidate();
        }
        count
    }

    /// Acrescenta um músculo e devolve o índice.
    pub fn add_muscle(&mut self, m: MuscleConstraint) -> usize {
        self.constraints.muscle.push(m);
        self.cache.invalidate();
        self.constraints.muscle.len() - 1
    }

    /// Acrescenta um limite de ângulo no vértice `b` do caminho a-b-c. Devolve o índice.
    pub fn add_angle(
        &mut self,
        a: u32,
        b: u32,
        c: u32,
        min_angle: f32,
        max_angle: f32,
        compliance: f32,
    ) -> usize {
        self.constraints.angle.push(AngleConstraint {
            a,
            b,
            c,
            min_angle,
            max_angle,
            compliance,
        });
        self.cache.invalidate();
        self.constraints.angle.len() - 1
    }

    /// Prende uma partícula a um ponto do mundo. Devolve o índice do pino.
    pub fn add_pin(&mut self, particle: u32, target: Vec3, compliance: f32) -> usize {
        self.constraints.pins.push(PinConstraint {
            particle,
            target,
            compliance,
        });
        self.cache.invalidate();
        self.constraints.pins.len() - 1
    }

    /// Acrescenta uma face aerodinâmica (tecido, folha). Devolve o índice.
    pub fn add_aero_face(&mut self, p: [u32; 3], drag: f32, lift: f32) -> usize {
        self.constraints.aero.push(AeroFace { p, drag, lift });
        self.cache.invalidate();
        self.constraints.aero.len() - 1
    }

    /// Força recoloração e reconstrução das listas derivadas no próximo passo (use depois de
    /// editar índices de restrições existentes diretamente).
    pub fn invalidate_topology(&mut self) {
        self.cache.invalidate();
    }

    /// Soma um impulso (N·s) à partícula e a acorda.
    pub fn apply_impulse(&mut self, i: u32, impulse: Vec3) {
        if !self.particles.is_alive(i) {
            return;
        }
        let k = i as usize;
        let w = self.particles.inv_mass[k];
        let f = self.particles.flags[k];
        if w <= 0.0 || f.contains(ParticleFlags::FIXED) || f.contains(ParticleFlags::KINEMATIC) {
            return;
        }
        self.particles.vel[k] += impulse * w;
        if self.config.dim == Dim::D2 {
            self.particles.vel[k].z = 0.0;
        }
        self.wake(i);
    }

    /// Soma um impulso (N·s) a um corpo inteiro: a mesma variação de velocidade
    /// `impulso / massa total` em todas as partículas móveis dele (e acorda o corpo).
    pub fn apply_body_impulse(&mut self, body: BodyId, impulse: Vec3) {
        let parts = self.body_particles(body);
        let mut mass = 0.0f32;
        for &i in &parts {
            let w = self.particles.inv_mass[i as usize];
            if w > 0.0 {
                mass += 1.0 / w;
            }
        }
        if mass <= 0.0 {
            return;
        }
        let dv = impulse / mass;
        for &i in &parts {
            let k = i as usize;
            let f = self.particles.flags[k];
            if self.particles.inv_mass[k] > 0.0
                && !f.contains(ParticleFlags::FIXED)
                && !f.contains(ParticleFlags::KINEMATIC)
            {
                self.particles.vel[k] += dv;
                self.particles.flags[k].remove(ParticleFlags::SLEEPING);
            }
        }
    }

    /// Define onde uma partícula cinemática deve estar no fim do próximo passo: ela anda em
    /// linha reta até lá (com velocidade `(alvo - pos) / dt`, que arrasta o que encosta nela),
    /// chega exatamente e para. Marca a partícula como `KINEMATIC`.
    pub fn set_kinematic_target(&mut self, i: u32, target: Vec3) {
        if !self.particles.is_alive(i) {
            return;
        }
        let mut t = target;
        if self.config.dim == Dim::D2 {
            t.z = self.config.plane_z;
        }
        self.particles.flags[i as usize].insert(ParticleFlags::KINEMATIC);
        self.kinematic_targets.insert(i, t);
    }

    /// Acorda uma partícula (e o grupo de shape matching dela, no fim do próximo passo).
    pub fn wake(&mut self, i: u32) {
        if self.particles.is_alive(i) {
            self.particles.flags[i as usize].remove(ParticleFlags::SLEEPING);
        }
    }

    /// Põe uma partícula para dormir (vira obstáculo parado até um contato forte).
    pub fn sleep(&mut self, i: u32) {
        if self.particles.is_alive(i) {
            let k = i as usize;
            self.particles.flags[k].insert(ParticleFlags::SLEEPING);
            self.particles.vel[k] = Vec3::ZERO;
        }
    }

    /// Partículas vivas de um corpo, em ordem crescente.
    pub fn body_particles(&self, body: BodyId) -> Vec<u32> {
        self.particles
            .alive()
            .filter(|&i| self.particles.body[i as usize] == body)
            .collect()
    }

    /// Centro de massa de um corpo (partículas móveis; fixas contam com peso 1). `None` se o
    /// corpo não tem partículas.
    pub fn body_center_of_mass(&self, body: BodyId) -> Option<Vec3> {
        let mut m = 0.0f64;
        let mut c = glam::DVec3::ZERO;
        for i in self.particles.alive() {
            let k = i as usize;
            if self.particles.body[k] != body {
                continue;
            }
            let w = self.particles.inv_mass[k];
            let mass = if w > 0.0 { 1.0 / w as f64 } else { 1.0 };
            m += mass;
            c += self.particles.pos[k].as_dvec3() * mass;
        }
        (m > 0.0).then(|| (c / m).as_vec3())
    }

    /// Quebra as restrições de distância `ks` de fora do passo (fogo soltando um ligante,
    /// script): marca, emite `SimEvent::Break`, acorda as pontas e divide na hora os grupos
    /// fraturáveis que ficaram em partes, como numa quebra do solver. Índices inválidos ou já
    /// quebrados são ignorados. Devolve quantas quebraram agora.
    pub fn break_distances(&mut self, ks: &[usize]) -> usize {
        let mut quebradas: Vec<u32> = Vec::new();
        for &k in ks {
            let Some(d) = self.constraints.distance.get_mut(k) else {
                continue;
            };
            if d.broken {
                continue;
            }
            d.broken = true;
            let (a, b, kind) = (d.a, d.b, d.kind);
            quebradas.push(k as u32);
            let p = &self.particles;
            if p.is_alive(a) && p.is_alive(b) {
                self.events.push(SimEvent::Break {
                    pos: (p.pos[a as usize] + p.pos[b as usize]) * 0.5,
                    a,
                    b,
                    kind,
                    material: p.material[a as usize],
                });
            }
            self.wake(a);
            self.wake(b);
        }
        if !quebradas.is_empty() && !self.constraints.shape.is_empty() {
            crate::solver::ensure_topology(self);
            self.cache.new_breaks = quebradas.clone();
            crate::solver::shape::split_fractured(self);
        }
        quebradas.len()
    }

    /// Remove todas as partículas de um corpo (e as restrições que as usam). Devolve quantas.
    pub fn remove_body(&mut self, body: BodyId) -> usize {
        let parts = self.body_particles(body);
        self.despawn_particles(&parts);
        parts.len()
    }

    /// Compactação determinística: remove restrições de distância quebradas, restrições que apontam para partículas mortas e grupos com menos de duas
    /// partículas, preservando a ordem relativa das restantes. Índices de restrições mudam.
    /// Devolve quantas restrições foram removidas.
    pub fn compact(&mut self) -> usize {
        let before = self.constraints.count() + self.constraints.aero.len();
        let p = &self.particles;
        let alive = |k: u32| p.is_alive(k);
        let c = &mut self.constraints;
        c.distance.retain(|d| !d.broken && alive(d.a) && alive(d.b));
        c.volume
            .retain(|v| v.p.iter().all(|&k| k == NONE_INDEX || alive(k)));
        c.muscle.retain(|m| alive(m.a) && alive(m.b));
        c.angle.retain(|a| alive(a.a) && alive(a.b) && alive(a.c));
        c.pins.retain(|pin| alive(pin.particle));
        c.aero.retain(|f| f.p.iter().all(|&k| alive(k)));
        reter_grupos(&mut c.shape, &mut self.shape_rotations, |g| {
            g.particles.len() >= 2 && g.particles.iter().all(|&k| alive(k))
        });
        self.cache.invalidate();
        before - (self.constraints.count() + self.constraints.aero.len())
    }
}

/// Tira grupos e as rotações deles, que são listas paralelas.
fn reter_grupos(
    grupos: &mut Vec<ShapeMatchGroup>,
    giros: &mut Vec<Quat>,
    fica: impl FnMut(&ShapeMatchGroup) -> bool,
) {
    let ficam: Vec<bool> = grupos.iter().map(fica).collect();
    giros.resize(grupos.len(), Quat::IDENTITY);
    let mut f = ficam.iter();
    grupos.retain(|_| f.next() == Some(&true));
    let mut f = ficam.iter();
    giros.retain(|_| f.next() == Some(&true));
}

/// Distância entre centros até a qual duas partículas formam uma peça, em somas de raios (a diagonal da
/// rede fica de fora).
const FOLGA_LIGACAO: f32 = 1.2;

/// Divide o que sobrou de um grupo (partícula, posição de repouso) nos pedaços que ainda se tocam, na ordem
/// da primeira partícula de cada um.
fn pedacos(resto: &[(u32, Vec3)], raio: &[f32]) -> Vec<Vec<(u32, Vec3)>> {
    let r = |k: usize| raio[resto[k].0 as usize];
    let rmax = (0..resto.len()).map(r).fold(1e-6, f32::max);
    let pos: Vec<Vec3> = resto.iter().map(|x| x.1).collect();
    let mut grade = crate::grid::SpatialGrid::new(2.0 * rmax * FOLGA_PEDACO);
    grade.build(&pos, 0..resto.len() as u32);
    let mut de = vec![usize::MAX; resto.len()];
    let mut out: Vec<Vec<(u32, Vec3)>> = Vec::new();
    let mut fila = Vec::new();
    for k in 0..resto.len() {
        if de[k] != usize::MAX {
            continue;
        }
        let q = out.len();
        de[k] = q;
        fila.push(k);
        while let Some(a) = fila.pop() {
            grade.for_each_near(pos[a], |b| {
                let b = b as usize;
                let lim = FOLGA_PEDACO * (r(a) + r(b));
                if de[b] == usize::MAX && (pos[a] - pos[b]).length_squared() <= lim * lim {
                    de[b] = q;
                    fila.push(b);
                }
            });
        }
        // na ordem do grupo original
        out.push(
            (0..resto.len())
                .filter(|&b| de[b] == q)
                .map(|b| resto[b])
                .collect(),
        );
    }
    out
}

/// Idem, para continuar no mesmo pedaço (com a diagonal da face da rede).
const FOLGA_PEDACO: f32 = 1.5;

/// Recentra deslocamentos de repouso no centro de massa (pesos do solver).
fn recenter(parts: &[u32], offs: &[Vec3], inv_mass: &[f32]) -> Vec<Vec3> {
    let mut tmp: Vec<Vec3> = vec![Vec3::ZERO; inv_mass.len()];
    for (k, &pi) in parts.iter().enumerate() {
        if (pi as usize) < tmp.len() {
            tmp[pi as usize] = offs[k];
        }
    }
    rest_offsets(parts, &tmp, inv_mass)
}
