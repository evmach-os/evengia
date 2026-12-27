//! Geometria estática da simulação (colisores) como malha de terreno (3D) ou contornos (2D).

use super::{MatVisual, paisagem};
use crate::debug::LineSegment;
use crate::hibridos::transformar_caixa;
use crate::terrain::{TerrainColoring, TerrainLayer, TerrainMesh, TerrainVertex};
use glam::{Quat, Vec3};
use sim_core::{Aabb, Collider, MaterialId, Transform};
use std::collections::BTreeSet;
use std::sync::Arc;
use world::quadro::{InstanciaModelo, QuadroMundo};
use world::scene::{EntityKind, Region};
use world::scene::{Horizonte, TipoCorpo};

/// Hash rápido de palavras de 64 bits.
struct Mistura(u64);

impl Mistura {
    fn u(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 ^= self.0 >> 29;
    }

    fn f(&mut self, x: f32) {
        self.u(x.to_bits() as u64);
    }

    fn v(&mut self, v: Vec3) {
        self.u(((v.x.to_bits() as u64) << 32) | v.y.to_bits() as u64);
        self.f(v.z);
    }

    fn q(&mut self, q: Quat) {
        self.u(((q.x.to_bits() as u64) << 32) | q.y.to_bits() as u64);
        self.u(((q.z.to_bits() as u64) << 32) | q.w.to_bits() as u64);
    }
}

/// Pinturas de material ativas: (região, transformação, material novo, só este material).
pub(super) fn pinturas(
    q: &QuadroMundo,
) -> Vec<(&Region, &Transform, MaterialId, Option<MaterialId>)> {
    q.entidades
        .lista
        .iter()
        .filter_map(|e| e.def.as_deref())
        .filter_map(|d| match &d.kind {
            EntityKind::PinturaMaterial {
                regiao,
                material,
                apenas,
            } => Some((
                regiao,
                &d.transform,
                q.materiais.id(material),
                apenas.as_ref().map(|a| q.materiais.id(a)),
            )),
            _ => None,
        })
        .collect()
}

/// Chave da geometria estática: muda quando colisores, limites, pinturas ou cores mudam.
pub(super) fn static_key(q: &QuadroMundo, srgb: bool) -> u64 {
    let mut h = Mistura(0xcbf2_9ce4_8422_2325);
    h.u(srgb as u64);
    h.u(matches!(q.dim, sim_core::Dim::D2) as u64);
    h.f(q.plano_z);
    if let Some(b) = q.limites {
        h.v(b.min);
        h.v(b.max);
    }
    h.u(q.chao);
    h.u(q.materiais.revisao);
    match q.horizonte {
        Horizonte::Automatico => h.u(0),
        Horizonte::Desligado => h.u(1),
        Horizonte::Altura(y) => h.f(y),
    }
    // pinturas e corpos parados: a revisão da entidade muda com a definição, e a pose vai junto
    let entidade = |h: &mut Mistura, i: usize| {
        let (Some(e), Some(s)) = (q.entidades.lista.get(i), q.estados.get(i)) else {
            return;
        };
        h.u(e.revisao);
        h.v(s.pose.translation);
        h.q(s.pose.rotation);
        h.v(s.pose.scale);
    };
    for (i, e) in q.entidades.lista.iter().enumerate() {
        if matches!(
            e.def.as_deref().map(|d| &d.kind),
            Some(EntityKind::PinturaMaterial { .. })
        ) {
            entidade(&mut h, i);
        }
    }
    for m in q.modelos.iter().filter(|m| parado(m)) {
        entidade(&mut h, m.entidade as usize);
        h.u(m.modelo.is_some() as u64);
    }
    h.0
}

pub(super) fn camada(mats: &[MatVisual], m: MaterialId) -> TerrainLayer {
    let mv = mats.get(m.index()).unwrap_or(&mats[0]);
    TerrainLayer {
        color: [mv.color.x, mv.color.y, mv.color.z, 1.0],
        roughness: mv.roughness,
    }
}

pub(super) fn parado(m: &InstanciaModelo) -> bool {
    m.def
        .fisica
        .as_ref()
        .is_some_and(|f| f.tipo == TipoCorpo::Estatico && !f.sensor)
}

/// Colisores que são o corpo de um modelo parado: o modelo já é desenhado, e uma segunda superfície
/// no mesmo plano cintilaria. Um colisor é de um modelo quando cabe na caixa dele (as peças de uma
/// malha oca) ou tem o mesmo centro (forma dada à mão, que pode ser maior que a malha).
struct CorposDeModelo {
    modelos: Vec<(Aabb, Vec3)>,
    /// Origem de cada árvore de cenário: a ponta `a` da cápsula do tronco dela.
    arvores: BTreeSet<[u32; 3]>,
    matas: Arc<Vec<Arc<world::ext::mata::Plantio>>>,
}

fn bits(p: Vec3) -> [u32; 3] {
    // -0 e 0 são o mesmo lugar
    (p + Vec3::ZERO).to_array().map(f32::to_bits)
}

impl CorposDeModelo {
    fn do_quadro(q: &QuadroMundo) -> Self {
        let origem = |e: &std::sync::Arc<world::quadro::EntidadeQuadro>| {
            let d = e.def.as_deref()?;
            let EntityKind::Gerador { tipo, .. } = &d.kind else {
                return None;
            };
            (tipo == world::build::ARVORE_CENARIO).then(|| bits(d.transform.translation))
        };
        Self {
            matas: q.matas.clone(),
            arvores: q.entidades.lista.iter().filter_map(origem).collect(),
            modelos: (q.modelos)
                .iter()
                .filter(|m| parado(m))
                .map(|m| {
                    let mundo = m.pose.matrix();
                    let centro = m.def.fisica.as_ref().map_or(Vec3::ZERO, |f| f.centro);
                    let caixa = m
                        .modelo
                        .as_ref()
                        .map_or(Aabb::EMPTY, |x| transformar_caixa(&x.limites, &mundo));
                    let folga = Vec3::splat(0.02);
                    (
                        Aabb::new(caixa.min - folga, caixa.max + folga),
                        mundo.transform_point3(centro),
                    )
                })
                .collect(),
        }
    }

    fn e_de_modelo(&self, c: &Collider) -> bool {
        if let Collider::Capsule { a, .. } = c
            && (self.arvores.contains(&bits(*a)) || world::ext::mata::e_tronco(&self.matas, c))
        {
            return true;
        }
        let (centro, meia) = match c {
            Collider::Box {
                center,
                half,
                rotation,
            } => {
                let m = glam::Mat3::from_quat(*rotation);
                (
                    *center,
                    m.x_axis.abs() * half.x + m.y_axis.abs() * half.y + m.z_axis.abs() * half.z,
                )
            }
            Collider::Sphere { center, radius } => (*center, Vec3::splat(*radius)),
            Collider::Capsule { a, b, radius } => (
                (*a + *b) * 0.5,
                (*a - *b).abs() * 0.5 + Vec3::splat(*radius),
            ),
            Collider::Plane { .. } | Collider::Heightfield(_) => return false,
        };
        self.modelos.iter().any(|(caixa, c0)| {
            c0.distance_squared(centro) < 1e-4
                || (centro - meia).cmpge(caixa.min).all() && (centro + meia).cmple(caixa.max).all()
        })
    }
}

/// Extensão usada para planos (infinitos): os limites da simulação ou 200 m em volta da origem.
fn extensao(q: &QuadroMundo) -> Aabb {
    q.limites
        .unwrap_or(Aabb::new(Vec3::splat(-100.0), Vec3::splat(100.0)))
}

/// Base (u, v) do plano de normal `n` com `u × v = n`.
fn base_do_plano(n: Vec3) -> (Vec3, Vec3) {
    let referencia = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let u = referencia.cross(n).normalize_or(Vec3::X);
    let v = n.cross(u);
    (u, v)
}

struct Malha {
    v: Vec<TerrainVertex>,
    i: Vec<u32>,
}

impl Malha {
    fn vert(&mut self, p: Vec3, n: Vec3, l: &TerrainLayer) -> u32 {
        self.v.push(TerrainVertex {
            cobertura: 0.0,
            fertil: 0.0,
            position: p.to_array(),
            normal: n.to_array(),
            color: l.color,
            roughness: l.roughness,
        });
        (self.v.len() - 1) as u32
    }

    /// Grade `n × n` sobre o retângulo `c ± u·a ± v·b`, de frente para `u × v`.
    fn grade(&mut self, c: Vec3, u: Vec3, v: Vec3, a: f32, b: f32, n: u32, l: &TerrainLayer) {
        let normal = u.cross(v).normalize_or(Vec3::Y);
        let base = self.v.len() as u32;
        for j in 0..=n {
            for i in 0..=n {
                let s = (i as f32 / n as f32) * 2.0 - 1.0;
                let t = (j as f32 / n as f32) * 2.0 - 1.0;
                self.vert(c + u * (s * a) + v * (t * b), normal, l);
            }
        }
        let linha = n + 1;
        for j in 0..n {
            for i in 0..n {
                let v00 = base + j * linha + i;
                let v10 = v00 + 1;
                let v01 = v00 + linha;
                let v11 = v01 + 1;
                self.i.extend_from_slice(&[v00, v10, v01, v10, v11, v01]);
            }
        }
    }

    /// Cápsula de `a` a `b` (esfera quando `a == b`), normais para fora.
    fn capsula(&mut self, a: Vec3, b: Vec3, r: f32, l: &TerrainLayer) {
        let eixo = (b - a).normalize_or(Vec3::Y);
        let (u, _) = base_do_plano(eixo);
        let v = u.cross(eixo);
        const ANEIS: u32 = 16;
        const GOMOS: u32 = 28;
        let base = self.v.len() as u32;
        let mut aneis = 0;
        // hemisfério de cima (em b) e de baixo (em a); o equador aparece duas vezes
        for (metade, centro) in [(0u32, b), (1u32, a)] {
            for k in 0..=ANEIS / 2 {
                let i = metade * (ANEIS / 2) + k;
                let theta = i as f32 / ANEIS as f32 * std::f32::consts::PI;
                for j in 0..=GOMOS {
                    let phi = j as f32 / GOMOS as f32 * std::f32::consts::TAU;
                    let d = u * (theta.sin() * phi.cos())
                        + eixo * theta.cos()
                        + v * (theta.sin() * phi.sin());
                    self.vert(centro + d * r, d, l);
                }
                aneis += 1;
            }
        }
        let linha = GOMOS + 1;
        for i in 0..aneis - 1 {
            for j in 0..GOMOS {
                let p00 = base + i * linha + j;
                let p01 = p00 + 1;
                let p10 = p00 + linha;
                let p11 = p10 + 1;
                self.i.extend_from_slice(&[p00, p01, p10, p01, p11, p10]);
            }
        }
    }
}

/// Malha de toda a geometria estática (3D), com as pinturas de material aplicadas.
pub(super) fn build_mesh(q: &QuadroMundo, mats: &[MatVisual]) -> TerrainMesh {
    let mut m = Malha {
        v: Vec::new(),
        i: Vec::new(),
    };
    let ext = extensao(q);
    let modelos = CorposDeModelo::do_quadro(q);
    let clima = paisagem::fator_do_clima(q);
    let cobertura = |m| paisagem::cobertura_do_material(q.materiais.name(m));
    let mut faixas: Vec<(usize, MaterialId)> = Vec::new();
    for c in q.terreno.iter().filter(|c| !modelos.e_de_modelo(&c.shape)) {
        let inicio = m.v.len();
        let l = camada(mats, c.material);
        match &c.shape {
            Collider::Heightfield(hf) => {
                let t = TerrainMesh::from_heightfield(hf, &TerrainColoring::Uniforme(l));
                let base = m.v.len() as u32;
                m.v.extend_from_slice(&t.vertices);
                m.i.extend(t.indices.iter().map(|i| i + base));
            }
            Collider::Plane { normal, offset } => {
                let n = normal.normalize_or(Vec3::Y);
                let centro = ext.center();
                let c0 = centro - n * (n.dot(centro) - offset);
                let meia = ext.size().length() * 0.5;
                let (u, v) = base_do_plano(n);
                m.grade(c0, u, v, meia, meia, 64, &l);
            }
            Collider::Box {
                center,
                half,
                rotation,
            } => {
                let r = *rotation;
                let eixos = [r * Vec3::X, r * Vec3::Y, r * Vec3::Z];
                let h = [half.x, half.y, half.z];
                for k in 0..3 {
                    for sinal in [1.0f32, -1.0] {
                        let n = eixos[k] * sinal;
                        let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                        // u × v = n
                        let (u, v, hu, hv) = if sinal > 0.0 {
                            (eixos[a], eixos[b], h[a], h[b])
                        } else {
                            (eixos[b], eixos[a], h[b], h[a])
                        };
                        let divisoes = ((hu.max(hv) / 2.0).ceil() as u32).clamp(1, 32);
                        m.grade(*center + n * h[k], u, v, hu, hv, divisoes, &l);
                    }
                }
            }
            Collider::Sphere { center, radius } => m.capsula(*center, *center, *radius, &l),
            Collider::Capsule { a, b, radius } => m.capsula(*a, *b, *radius, &l),
        }
        if matches!(c.shape, Collider::Heightfield(_) | Collider::Plane { .. }) {
            let x = cobertura(c.material);
            m.v[inicio..].iter_mut().for_each(|v| {
                v.cobertura = x;
                v.fertil = clima;
            });
        }
        faixas.push((inicio, c.material));
    }
    // pinturas de material sobre a geometria estática
    let ps = pinturas(q);
    if !ps.is_empty() {
        let total = m.v.len();
        for (k, &(inicio, material)) in faixas.iter().enumerate() {
            let fim = faixas.get(k + 1).map_or(total, |f| f.0);
            for vert in &mut m.v[inicio..fim] {
                let p = Vec3::from_array(vert.position);
                for &(regiao, t, novo, apenas) in &ps {
                    if apenas.is_some_and(|a| a != material) {
                        continue;
                    }
                    if regiao.contains_world(t, p) {
                        let l = camada(mats, novo);
                        vert.color = l.color;
                        vert.roughness = l.roughness;
                        vert.cobertura = cobertura(novo);
                    }
                }
            }
        }
    }
    TerrainMesh::new(m.v, m.i)
}

/// Cor do chão para o horizonte de cenas sem mapa de alturas: a do maior colisor deitado, ou terra.
pub(super) fn cor_do_chao(q: &QuadroMundo, mats: &[MatVisual]) -> Vec3 {
    let terra = q
        .materiais
        .defs()
        .iter()
        .position(|d| d.name == "terra")
        .and_then(|i| mats.get(i))
        .map_or(Vec3::new(0.16, 0.11, 0.07), |m| m.color);
    q.terreno
        .iter()
        .find_map(|c| match &c.shape {
            Collider::Plane { normal, .. } if normal.y > 0.99 => {
                mats.get(c.material.index()).map(|m| m.color)
            }
            _ => None,
        })
        .unwrap_or(terra)
}

/// Contornos da geometria estática no plano 2D (`z = plane_z`).
pub(super) fn build_lines_2d(q: &QuadroMundo, mats: &[MatVisual]) -> Vec<LineSegment> {
    let z = q.plano_z;
    let ext = extensao(q);
    let mut out = Vec::new();
    let mut linha = |a: Vec3, b: Vec3, c: [f32; 4]| {
        out.push(LineSegment {
            a: Vec3::new(a.x, a.y, z),
            b: Vec3::new(b.x, b.y, z),
            color: c,
            width_px: 3.0,
        });
    };
    let circulo = |c: Vec3, r: f32, cor: [f32; 4], linha: &mut dyn FnMut(Vec3, Vec3, [f32; 4])| {
        let n = 32;
        for k in 0..n {
            let a0 = k as f32 / n as f32 * std::f32::consts::TAU;
            let a1 = (k + 1) as f32 / n as f32 * std::f32::consts::TAU;
            linha(
                c + Vec3::new(a0.cos(), a0.sin(), 0.0) * r,
                c + Vec3::new(a1.cos(), a1.sin(), 0.0) * r,
                cor,
            );
        }
    };
    let modelos = CorposDeModelo::do_quadro(q);
    for c in q.terreno.iter().filter(|c| !modelos.e_de_modelo(&c.shape)) {
        let l = camada(mats, c.material);
        let cor = l.color;
        match &c.shape {
            Collider::Plane { normal, offset } => {
                let n = Vec3::new(normal.x, normal.y, 0.0).normalize_or(Vec3::Y);
                let d = Vec3::new(-n.y, n.x, 0.0);
                let centro = Vec3::new(ext.center().x, ext.center().y, 0.0);
                let c0 = centro - n * (n.dot(centro) - offset);
                let meia = ext.size().length() * 0.5;
                linha(c0 - d * meia, c0 + d * meia, cor);
            }
            Collider::Box {
                center,
                half,
                rotation,
            } => {
                let cantos = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                    .map(|(x, y)| *center + *rotation * Vec3::new(x * half.x, y * half.y, 0.0));
                for k in 0..4 {
                    linha(cantos[k], cantos[(k + 1) % 4], cor);
                }
            }
            Collider::Sphere { center, radius } => {
                let dz = z - center.z;
                if dz.abs() < *radius {
                    circulo(*center, (radius * radius - dz * dz).sqrt(), cor, &mut linha);
                }
            }
            Collider::Capsule { a, b, radius } => {
                let d = Vec3::new(b.x - a.x, b.y - a.y, 0.0).normalize_or(Vec3::X);
                let p = Vec3::new(-d.y, d.x, 0.0) * *radius;
                linha(*a + p, *b + p, cor);
                linha(*a - p, *b - p, cor);
                circulo(*a, *radius, cor, &mut linha);
                circulo(*b, *radius, cor, &mut linha);
            }
            Collider::Heightfield(hf) => {
                let mut anterior: Option<Vec3> = None;
                for ix in 0..hf.nx.max(2) {
                    let x = hf.origin.x + ix as f32 * hf.cell;
                    let p = Vec3::new(x, hf.height_at(x, z), z);
                    if let Some(a) = anterior {
                        linha(a, p, cor);
                    }
                    anterior = Some(p);
                }
            }
        }
    }
    out
}

/// Recuo do preenchimento 2D atrás do plano das partículas, m.
const ATRAS_2D: f32 = 0.4;

/// Interior da geometria estática no plano 2D: o chão é cheio, não só o contorno.
pub(super) fn build_fill_2d(q: &QuadroMundo, mats: &[MatVisual]) -> TerrainMesh {
    let z = q.plano_z - ATRAS_2D;
    let ext = extensao(q);
    let fundo = ext.min.y - 5.0;
    let mut m = Malha {
        v: Vec::new(),
        i: Vec::new(),
    };
    let modelos = CorposDeModelo::do_quadro(q);
    for c in q.terreno.iter().filter(|c| !modelos.e_de_modelo(&c.shape)) {
        let l = camada(mats, c.material);
        let mut leque = |pontos: &[Vec3]| {
            let base = m.v.len() as u32;
            for p in pontos {
                m.vert(Vec3::new(p.x, p.y, z), Vec3::Z, &l);
            }
            for k in 1..pontos.len() as u32 - 1 {
                m.i.extend([base, base + k, base + k + 1]);
            }
        };
        let disco = |c: Vec3, r: f32| -> Vec<Vec3> {
            (0..40)
                .map(|k| {
                    let a = k as f32 / 40.0 * std::f32::consts::TAU;
                    c + Vec3::new(a.cos(), a.sin(), 0.0) * r
                })
                .collect()
        };
        match &c.shape {
            Collider::Plane { normal, offset } => {
                let n = Vec3::new(normal.x, normal.y, 0.0).normalize_or(Vec3::Y);
                let d = Vec3::new(-n.y, n.x, 0.0) * ext.size().length();
                let c0 = ext.center() - n * (n.dot(ext.center()) - offset);
                let baixo = n * ext.size().length();
                leque(&[c0 - d, c0 - d - baixo, c0 + d - baixo, c0 + d]);
            }
            Collider::Box {
                center,
                half,
                rotation,
            } => {
                let p = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                    .map(|(x, y)| *center + *rotation * Vec3::new(x * half.x, y * half.y, 0.0));
                leque(&p);
            }
            Collider::Sphere { center, radius } => {
                let dz = q.plano_z - center.z;
                if dz.abs() < *radius {
                    leque(&disco(*center, (radius * radius - dz * dz).sqrt()));
                }
            }
            Collider::Capsule { a, b, radius } => {
                let d = Vec3::new(b.x - a.x, b.y - a.y, 0.0).normalize_or(Vec3::X);
                let p = Vec3::new(-d.y, d.x, 0.0) * *radius;
                leque(&[*a - p, *b - p, *b + p, *a + p]);
                leque(&disco(*a, *radius));
                leque(&disco(*b, *radius));
            }
            Collider::Heightfield(hf) => {
                for ix in 0..hf.nx.max(2) - 1 {
                    let x = [ix, ix + 1].map(|k| hf.origin.x + k as f32 * hf.cell);
                    let [a, b] = x.map(|x| Vec3::new(x, hf.height_at(x, q.plano_z), 0.0));
                    let pe = |p: Vec3| Vec3::new(p.x, fundo.min(p.y), 0.0);
                    leque(&[a, pe(a), pe(b), b]);
                }
            }
        }
    }
    TerrainMesh::new(m.v, m.i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use world::scene::{FisicaDef, ModeloDef};

    fn caixa(center: Vec3, half: Vec3) -> Collider {
        Collider::Box {
            center,
            half,
            rotation: Quat::IDENTITY,
        }
    }

    #[test]
    fn colisor_de_modelo_nao_e_desenhado_de_novo() {
        let modelo = visual::Modelo {
            limites: Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0)),
            ..Default::default()
        };
        let mut q = QuadroMundo::default();
        q.modelos.push(InstanciaModelo {
            entidade: 0,
            def: Arc::new(ModeloDef {
                fisica: Some(FisicaDef::default()),
                ..Default::default()
            }),
            modelo: Some(Arc::new(modelo)),
            pose: Transform {
                translation: Vec3::X * 10.0,
                ..Default::default()
            },
            cor: [1.0; 4],
            pele: Default::default(),
            nos: Default::default(),
            pesos: Default::default(),
            superficie: None,
            visivel: true,
            na_mao: None,
        });
        let m = CorposDeModelo::do_quadro(&q);
        let x = Vec3::X * 10.0;
        assert!(m.e_de_modelo(&caixa(x, Vec3::ONE)));
        // parede de uma malha oca, e forma maior que a malha
        assert!(m.e_de_modelo(&caixa(x + Vec3::X * 0.9, Vec3::new(0.1, 1.0, 1.0))));
        assert!(m.e_de_modelo(&caixa(x, Vec3::splat(1.5))));
        // o chão embaixo dele continua
        assert!(!m.e_de_modelo(&caixa(x - Vec3::Y * 2.0, Vec3::new(20.0, 1.0, 20.0))));
        assert!(!m.e_de_modelo(&Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0
        }));
    }
}
