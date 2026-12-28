//! Terreno, construções e corpos de partículas vistos pelo mundo rígido: um corpo estático por
//! colisor do `Sim` e um por célula de 1 m com partículas sólidas perto de quem se move. Só o que
//! mudou é refeito.

use crate::ext::passagens::{CELULA, Grao, Graos};
use glam::{Quat, Vec3};
use rigid::{Camadas, CorpoDesc, CorpoId, Forma, MundoRigido};
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Collider, Dim, ParticleFlags, Phase, Sim, StaticCollider, Transform};
use std::collections::{BTreeMap, BTreeSet};

/// Até onde, em volta da caixa interna de um recipiente, um grão está ao lado dele, m.
const BEIRA: f32 = 0.6;
/// Acima desta velocidade a partícula não serve de apoio (é um projétil: quem empurra é o `Sim`).
const RAPIDA: f32 = 3.0;
/// Grãos encostados que um grão ao lado de um recipiente precisa ter para servir de apoio.
const APOIO_MIN: usize = 3;
/// De quantos em quantos passos o conteúdo dos mapas de altura é conferido.
const CONFERE_ALTURAS: u64 = 6;

type Celula = [i32; 3];

/// Passagens que dormem ao alcance de quem se move.
pub(super) type PassagensPerto = Vec<std::sync::Arc<Graos>>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Cenario {
    /// Chave do colisor → (repetições, conteúdo, corpo).
    fixos: BTreeMap<u64, (u32, u64, Option<CorpoId>)>,
    /// Célula → (assinatura, corpo).
    celulas: BTreeMap<Celula, (u64, Option<CorpoId>)>,
    /// Corpos das células (contatos com eles são contatos com partículas).
    corpos: BTreeSet<CorpoId>,
}

/// FNV-1a de 64 bits por palavra.
struct Resumo(u64);

impl Resumo {
    fn novo() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn u(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x0100_0000_01b3);
        self.0 ^= self.0 >> 29;
    }
    fn f(&mut self, v: f32) {
        self.u(u64::from(v.to_bits()));
    }
    fn v(&mut self, v: Vec3) {
        self.f(v.x);
        self.f(v.y);
        self.f(v.z);
    }
}

/// Partículas vivas por célula procurada até onde a passada única compensa.
const POR_CELULA: usize = 2000;

/// Identidade do colisor. A de um mapa de alturas não inclui as alturas, para editá-las trocar a
/// forma do mesmo corpo.
pub(super) fn chave(c: &StaticCollider) -> u64 {
    let mut h = Resumo::novo();
    h.u(u64::from(c.material.0));
    match &c.shape {
        Collider::Plane { normal, offset } => {
            h.u(1);
            h.v(*normal);
            h.f(*offset);
        }
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            h.u(2);
            h.v(*center);
            h.v(*half);
            for x in rotation.to_array() {
                h.f(x);
            }
        }
        Collider::Sphere { center, radius } => {
            h.u(3);
            h.v(*center);
            h.f(*radius);
        }
        Collider::Capsule { a, b, radius } => {
            h.u(4);
            h.v(*a);
            h.v(*b);
            h.f(*radius);
        }
        Collider::Heightfield(f) => {
            h.u(5);
            h.v(f.origin);
            h.f(f.cell);
            h.u(u64::from(f.nx));
            h.u(u64::from(f.nz));
        }
    }
    h.0
}

fn conteudo(c: &Collider) -> u64 {
    let Collider::Heightfield(f) = c else {
        return 0;
    };
    let mut h = Resumo::novo();
    for x in &f.heights {
        h.f(*x);
    }
    h.0
}

/// Forma, posição e rotação de um colisor do `Sim`.
fn do_sim(c: &Collider) -> (Forma, Vec3, Quat) {
    match c {
        Collider::Plane { normal, offset } => (
            Forma::Semiespaco { normal: *normal },
            *normal * *offset,
            Quat::IDENTITY,
        ),
        Collider::Box {
            center,
            half,
            rotation,
        } => (Forma::Caixa(*half), *center, *rotation),
        Collider::Sphere { center, radius } => (Forma::Esfera(*radius), *center, Quat::IDENTITY),
        Collider::Capsule { a, b, radius } => {
            let d = *b - *a;
            (
                Forma::Capsula {
                    meia_altura: d.length() * 0.5,
                    raio: *radius,
                },
                (*a + *b) * 0.5,
                Quat::from_rotation_arc(Vec3::Y, d.normalize_or(Vec3::Y)),
            )
        }
        Collider::Heightfield(h) => (
            Forma::Alturas {
                celula: h.cell,
                nx: h.nx,
                nz: h.nz,
                alturas: h.heights.clone(),
            },
            h.origin,
            Quat::IDENTITY,
        ),
    }
}

/// A partícula sustenta corpos rígidos: sólida ou granular, sem ser gás, líquido ou projétil.
fn sustenta(sim: &Sim, i: u32) -> bool {
    let p = &sim.particles;
    let k = i as usize;
    p.is_alive(i)
        && !p.flags[k].contains(ParticleFlags::NO_COLLIDE)
        && p.phase[k] == Phase::Solid
        && !p.escoa(i)
        && (p.inv_mass[k] == 0.0 || !p.flags[k].contains(ParticleFlags::RAMAGEM))
        && (p.inv_mass[k] == 0.0 || p.vel[k].length_squared() < RAPIDA * RAPIDA)
}

/// Um corpo perto de grãos.
pub(super) struct Perto {
    /// Onde procurar chão para ele.
    pub zona: Aabb,
    /// Caixa do corpo.
    pub corpo: Aabb,
    /// Quanto ele anda na horizontal num passo, m, se corre e abre caminho; senão zero.
    pub avanco: Vec3,
}

/// O grão está na frente de um corpo que corre: não é parede, o `Sim` o empurra e cobra a massa dele. O que fica
/// abaixo da caixa do corpo continua sendo chão.
fn no_caminho(sim: &Sim, i: u32, corpos: &[Perto]) -> bool {
    let k = i as usize;
    if sim.particles.inv_mass[k] == 0.0 {
        return false;
    }
    let (q, r) = (sim.particles.pos[k], sim.particles.radius[k]);
    corpos.iter().any(|c| {
        // dois passos: o contato é previsto um passo antes
        let a = c.avanco * 2.0;
        let folga = Vec3::new(r, 0.0, r) * 1.5;
        let (min, max) = (
            c.corpo.min.min(c.corpo.min + a),
            c.corpo.max.max(c.corpo.max + a),
        );
        a != Vec3::ZERO
            && q.y + r > c.corpo.min.y + r * 0.5
            && Aabb::new(min - folga - Vec3::Y * r, max + folga + Vec3::Y * r).contains(q)
    })
}

/// Rapidez horizontal a partir da qual um corpo abre caminho na areia, m/s.
pub(super) const ABRE_CAMINHO: f32 = RAPIDA;

fn celula_de(p: Vec3, d2: bool) -> Celula {
    let q = (p / CELULA).floor().as_ivec3();
    [q.x, q.y, if d2 { 0 } else { q.z }]
}

/// A partícula é da carga de um recipiente (pose e caixa local): está dentro dele ou no monte que passa da
/// borda. Virar bloco parado ali prenderia as paredes: a força entre os dois cresce a cada passo, até lançá-lo.
pub(super) fn da_carga(t: &Transform, b: &Aabb, p: Vec3, raio: f32) -> bool {
    let q = t.rotation.conjugate() * (p - t.translation);
    if b.contains(q) {
        return true;
    }
    let de_pe = (t.rotation * Vec3::Y).y > 0.5;
    de_pe
        && (b.max.y..b.max.y + b.size().y * 0.5).contains(&q.y)
        && (b.min.x - raio..=b.max.x + raio).contains(&q.x)
        && (b.min.z - raio..=b.max.z + raio).contains(&q.z)
}

impl Cenario {
    /// O corpo é de partículas.
    pub(super) fn de_particulas(&self, id: CorpoId) -> bool {
        self.corpos.contains(&id)
    }

    /// O corpo é um colisor estático do `Sim`; devolve a chave dele.
    pub(super) fn fixo(&self, id: CorpoId) -> Option<u64> {
        self.fixos
            .iter()
            .find(|(_, (_, _, c))| *c == Some(id))
            .map(|(k, _)| *k)
    }

    /// Acompanha `sim.colliders`. `proprios` são as chaves dos que vieram de entidades híbridas (já
    /// têm corpo exato).
    pub(super) fn atualizar_fixos(
        &mut self,
        m: &mut MundoRigido,
        sim: &Sim,
        proprios: &BTreeSet<u64>,
    ) {
        let conferir = sim.step_index.is_multiple_of(CONFERE_ALTURAS);
        let mut vistos: BTreeMap<u64, u32> = BTreeMap::new();
        for c in &sim.colliders {
            let k = chave(c);
            if proprios.contains(&k) {
                continue;
            }
            let n = vistos.entry(k).or_insert(0);
            *n += 1;
            if *n > 1 {
                continue;
            }
            match self.fixos.get_mut(&k) {
                Some((_, antes, corpo)) => {
                    if conferir && matches!(c.shape, Collider::Heightfield(_)) {
                        let agora = conteudo(&c.shape);
                        if agora != *antes {
                            *antes = agora;
                            let (f, _, _) = do_sim(&c.shape);
                            if let Some(id) = corpo
                                && let Err(e) = m.trocar_forma(*id, &f, Vec3::ZERO)
                            {
                                tracing::warn!("rigidos: terreno não atualizado: {e}");
                            }
                        }
                    }
                }
                None => {
                    let (forma, posicao, rotacao) = do_sim(&c.shape);
                    let atrito = sim.materials.get(c.material).friction;
                    let corpo = m.criar(&CorpoDesc {
                        forma,
                        posicao,
                        rotacao,
                        atrito,
                        ..CorpoDesc::default()
                    });
                    if let Err(e) = &corpo {
                        tracing::warn!("rigidos: colisor do cenário ignorado: {e}");
                    }
                    self.fixos.insert(k, (1, conteudo(&c.shape), corpo.ok()));
                }
            }
        }
        self.fixos.retain(|k, (_, _, corpo)| {
            let fica = vistos.contains_key(k);
            if !fica && let Some(id) = corpo {
                m.remover(*id);
            }
            fica
        });
    }

    /// Refaz as células de partículas em volta das caixas dadas e larga as que ficaram longe.
    /// A carga de um dos `recipientes` (pose e caixa local) não conta ([`da_carga`]).
    pub(super) fn atualizar_celulas(
        &mut self,
        m: &mut MundoRigido,
        sim: &Sim,
        perto: &[Perto],
        recipientes: &[(Transform, Aabb)],
        dormem: &PassagensPerto,
    ) {
        let d2 = sim.config.dim == Dim::D2;
        let mut querem: BTreeSet<Celula> = BTreeSet::new();
        if sim.particles.alive_count() > 0 || !dormem.is_empty() {
            for a in perto.iter().map(|c| &c.zona) {
                if !(a.min.is_finite() && a.max.is_finite()) || a.size().max_element() > 64.0 {
                    continue;
                }
                let (i, f) = (celula_de(a.min, d2), celula_de(a.max, d2));
                for x in i[0]..=f[0] {
                    for y in i[1]..=f[1] {
                        for z in i[2]..=f[2] {
                            querem.insert([x, y, z]);
                        }
                    }
                }
            }
        }
        let sai: Vec<Celula> = self
            .celulas
            .keys()
            .filter(|c| !querem.contains(*c))
            .copied()
            .collect();
        for c in sai {
            if let Some((_, Some(id))) = self.celulas.remove(&c) {
                self.corpos.remove(&id);
                m.remover(id);
            }
        }
        let meia = CELULA * 0.5;
        // cada consulta à grade do `Sim` visita milhares de células finas, quase todas vazias: até uma boa
        // quantidade de partículas, uma passada só por todas sai muito mais barata. O resultado é o mesmo.
        let mut juntas: Option<BTreeMap<Celula, Vec<u32>>> =
            (sim.particles.alive_count() <= querem.len() * POR_CELULA).then(BTreeMap::new);
        if let Some(j) = &mut juntas {
            let (mut min, mut max) = ([i32::MAX; 3], [i32::MIN; 3]);
            for c in &querem {
                for k in 0..3 {
                    min[k] = min[k].min(c[k]);
                    max[k] = max[k].max(c[k]);
                }
            }
            for i in sim.particles.alive() {
                let c = celula_de(sim.particles.pos[i as usize], d2);
                if (0..3).all(|k| c[k] >= min[k] && c[k] <= max[k]) && querem.contains(&c) {
                    j.entry(c).or_default().push(i);
                }
            }
        }
        for c in querem {
            let centro = Vec3::new(
                (c[0] as f32 + 0.5) * CELULA,
                (c[1] as f32 + 0.5) * CELULA,
                if d2 {
                    sim.config.plane_z
                } else {
                    (c[2] as f32 + 0.5) * CELULA
                },
            );
            let mut dentro = match &mut juntas {
                Some(j) => j.remove(&c).unwrap_or_default(),
                None => sim.neighbors_within(centro, meia * 1.7321),
            };
            dentro.retain(|i| {
                let p = sim.particles.pos[*i as usize];
                if celula_de(p, d2) != c || !sustenta(sim, *i) || no_caminho(sim, *i, perto) {
                    return false;
                }
                // grão solto ao lado de um recipiente (caído na folga dele) não é chão: parado, travaria o
                // recipiente; o `Sim` o empurra
                let folga = Vec3::splat(BEIRA);
                let mut ao_lado = false;
                for (t, b) in recipientes {
                    if da_carga(t, b, p, sim.particles.radius[*i as usize]) {
                        return false;
                    }
                    let q = t.rotation.conjugate() * (p - t.translation);
                    // o que está embaixo é apoio, solto ou não
                    ao_lado |=
                        q.y >= b.min.y && Aabb::new(b.min - folga, b.max + folga).contains(q);
                }
                if !ao_lado || sim.particles.inv_mass[*i as usize] == 0.0 {
                    return true;
                }
                let r = sim.particles.radius[*i as usize];
                let juntos = sim
                    .neighbors_within(p, r * 3.0)
                    .into_iter()
                    .filter(|j| j != i && sustenta(sim, *j))
                    .count();
                juntos >= APOIO_MIN
            });
            let mut h = Resumo::novo();
            for i in &dentro {
                let k = *i as usize;
                // um quarto de raio de movimento já refaz
                let passo = (sim.particles.radius[k] * 0.25).max(1e-3);
                let q = (sim.particles.pos[k] / passo).round().as_ivec3();
                h.u(u64::from(*i));
                h.u(q.x as u32 as u64 | (q.y as u32 as u64) << 32);
                h.u(q.z as u32 as u64);
            }
            // o que dorme fora do `Sim` não se move: basta a posição
            let parados: Vec<Grao> = (dormem.iter()).flat_map(|g| g.na_celula(c)).collect();
            for g in &parados {
                h.v(g.pos);
            }
            let antigo = self.celulas.get(&c).copied();
            if antigo.is_some_and(|(a, _)| a == h.0) {
                continue;
            }
            let graos: Vec<Grao> = (dentro.iter())
                .map(|i| {
                    let (p, k) = (&sim.particles, *i as usize);
                    Grao {
                        pos: p.pos[k],
                        raio: p.radius[k],
                        material: p.material[k],
                    }
                })
                .chain(parados)
                .collect();
            let forma = (!graos.is_empty()).then(|| caixas(&graos, centro));
            let corpo = match (antigo.and_then(|(_, id)| id), forma) {
                (Some(id), Some(f)) => m.trocar_forma(id, &f, Vec3::ZERO).ok().map(|()| id),
                (Some(id), None) => {
                    self.corpos.remove(&id);
                    m.remover(id);
                    None
                }
                (None, Some(forma)) => {
                    let mat = graos[0].material;
                    m.criar(&CorpoDesc {
                        forma,
                        posicao: centro,
                        atrito: sim.materials.get(mat).friction,
                        camadas: Camadas {
                            membro: Camadas::PARTICULAS,
                            aceita: Camadas::TODAS & !Camadas::SENSOR,
                        },
                        ..CorpoDesc::default()
                    })
                    .ok()
                }
                (None, None) => None,
            };
            if let Some(id) = corpo {
                self.corpos.insert(id);
            }
            self.celulas.insert(c, (h.0, corpo));
        }
    }
}

/// Uma caixa por partícula, com as vizinhas alinhadas em X fundidas: um piso de partículas fica
/// plano, sem as covas entre as esferas.
fn caixas(graos: &[Grao], centro: Vec3) -> Forma {
    let mut v: Vec<(i32, i32, Vec3, f32)> = graos
        .iter()
        .map(|x| {
            let (q, r) = (x.pos, x.raio.max(1e-3));
            let g = r * 0.2;
            (
                (q.y / g).round() as i32,
                (q.z / g).round() as i32,
                q - centro,
                r,
            )
        })
        .collect();
    v.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.x.total_cmp(&b.2.x)));
    let mut partes: Vec<(Vec3, Quat, Forma)> = Vec::new();
    let mut k = 0;
    while k < v.len() {
        let (y, z, inicio, r) = v[k];
        let mut fim = inicio;
        let mut j = k + 1;
        while j < v.len()
            && (v[j].0, v[j].1) == (y, z)
            && v[j].3 == r
            && v[j].2.x - fim.x <= 2.1 * r
        {
            fim.x = v[j].2.x;
            j += 1;
        }
        let meio = Vec3::new((inicio.x + fim.x) * 0.5, inicio.y, inicio.z);
        let m = Vec3::new((fim.x - inicio.x) * 0.5 + r, r, r);
        partes.push((meio, Quat::IDENTITY, Forma::Caixa(m)));
        k = j;
    }
    Forma::Composta(partes)
}
