//! Resposta dos colisores móveis: junta o impulso dos contatos, o empuxo e o arrasto do líquido.
//!
//! Os contatos com sólidos vêm do solver (o deslocamento que o colisor causou em cada partícula, em
//! ponto fixo). Com líquidos, o empurrão partícula a partícula é ruidoso demais para sustentar um
//! corpo leve, então a troca é calculada com as partículas do fim do passo:
//!
//! - **empuxo**: o peso do líquido deslocado, isto é, o volume do corpo abaixo do nível do líquido **em
//!   volta** dele. Não depende de haver partícula encostada em cada face: um corpo no fundo, sem espaço
//!   para partículas embaixo, continua sendo empurrado para cima;
//! - **recipiente** (campo de distância, ou um corpo de várias formas com um vão entre elas, como um cocho
//!   de tábuas): o ar do vão também desloca água, até o nível de fora passar da borda (o barco se enche e
//!   só o material conta). O líquido que está no vão pesa no corpo;
//! - **arrasto**: pela velocidade relativa do líquido em cada ponto molhado da superfície.
//!
//! Roda na CPU nos dois motores, logo a resposta é a mesma conta.

use super::contact::{ACUM_ESCALA, ACUM_POR_COLISOR};
use crate::campo::CampoDistancia;
use crate::collider::{ColisorMovel, Collider, Forma, ImpulsoColisor, Superficie};
use crate::math::Aabb;
use crate::sim::{Dim, Sim};
use glam::{Mat3, Quat, Vec3};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::sync::Arc;

/// Coeficiente de arrasto de pressão (face contra o fluxo).
const ARRASTO: f32 = 1.0;
/// Fração do arrasto de pressão do lado de trás (sucção da esteira).
const ESTEIRA: f32 = 0.3;
/// Coeficiente de atrito de superfície.
const ATRITO_PELE: f32 = 0.01;
/// Velocidade de referência do arrasto viscoso (lama, mel), m/s por unidade de viscosidade.
const VISCOSO: f32 = 2.0;
/// Uma pasta (lama, terra encharcada, lava) cede no limite de escoamento e, cedendo, afina: a parte viscosa
/// cresce com esta potência da velocidade (Herschel-Bulkley).
const PASTA_EXPOENTE: f32 = 0.3;
/// Velocidade, m/s, em que a parte viscosa da pasta que já cedeu vale o mesmo que a de um líquido.
const PASTA_REF: f32 = 0.1;
/// Fração da quantidade de movimento relativa do líquido deslocado que o arrasto troca por passo, no
/// máximo (corpos leves não invertem a velocidade).
const TROCA_MAX: f32 = 0.25;
/// Amortecimento das ondas que um corpo na superfície levanta ao subir e descer, fração do crítico.
const ONDAS: f32 = 0.25;
/// Lado das colunas em que se mede o nível do líquido em volta do corpo, em raios.
const COLUNA: f32 = 2.5;
/// Fração das colunas em volta que precisam ter líquido, do fundo do corpo até a superfície, para o empuxo
/// valer inteiro, e a que ainda não é nada (um jato ou uma pilha de grãos num lado só).
const COBERTURA: f32 = 0.25;
const COBERTURA_MIN: f32 = 0.1;
/// Amostras de volume por eixo nas formas primitivas.
const FATIAS: i32 = 6;
/// Nós por eixo da grade de volume de um campo de distância.
const NOS_VOLUME: u32 = 32;
/// Direções "para cima" distintas por unidade ao guardar o volume de um campo.
const PASSOS_DIRECAO: f32 = 32.0;

/// Volume abaixo do nível e a área que ele tem na linha d'água, em torno de um ponto.
#[derive(Clone, Copy, Debug, Default)]
struct Deslocado {
    volume: f32,
    /// Soma de posição × volume.
    momento: Vec3,
    /// Área na linha d'água, soma de posição × área e de cada produto de coordenadas × área.
    area: f32,
    area1: Vec3,
    area2: [f32; 6],
}

impl Deslocado {
    /// Junta uma fatia: `v` de volume abaixo do nível e `a` de área na linha d'água, em `p`.
    #[inline]
    fn somar(&mut self, p: Vec3, v: f32, a: f32) {
        self.volume += v;
        self.momento += p * v;
        if a > 0.0 {
            self.area += a;
            self.area1 += p * a;
            let q = [
                p.x * p.x,
                p.y * p.y,
                p.z * p.z,
                p.x * p.y,
                p.x * p.z,
                p.y * p.z,
            ];
            for (s, q) in self.area2.iter_mut().zip(q) {
                *s += q * a;
            }
        }
    }

    /// As mesmas somas vistas de um espaço girado por `q`.
    fn girado(self, q: Quat) -> Self {
        let r = Mat3::from_quat(q);
        let [xx, yy, zz, xy, xz, yz] = self.area2;
        let m = Mat3::from_cols(
            Vec3::new(xx, xy, xz),
            Vec3::new(xy, yy, yz),
            Vec3::new(xz, yz, zz),
        );
        let m = r * m * r.transpose();
        Self {
            momento: q * self.momento,
            area1: q * self.area1,
            area2: [
                m.x_axis.x, m.y_axis.y, m.z_axis.z, m.x_axis.y, m.x_axis.z, m.y_axis.z,
            ],
            ..self
        }
    }

    /// Rigidez vertical, do giro em torno da origem das posições, e o centro da linha d'água. `cima` no mesmo
    /// espaço das posições; `gamma`: peso do líquido por volume.
    fn rigidez(&self, cima: Vec3, gamma: f32) -> (f32, Mat3, Vec3) {
        let [xx, yy, zz, xy, xz, yz] = self.area2;
        let m = Mat3::from_cols(
            Vec3::new(xx, xy, xz),
            Vec3::new(xy, yy, yz),
            Vec3::new(xz, yz, zz),
        );
        // um giro pequeno muda a altura de cada ponto da linha d'água, e o empuxo muda de braço
        let c = Mat3::from_cols(
            Vec3::X.cross(cima),
            Vec3::Y.cross(cima),
            Vec3::Z.cross(cima),
        );
        let deitado = Mat3::IDENTITY - Mat3::from_cols(cima * cima.x, cima * cima.y, cima * cima.z);
        let k = c * m * c.transpose() + deitado * self.momento.dot(cima);
        (
            gamma * self.area,
            (deitado * k * deitado) * gamma,
            self.area1 / self.area.max(1e-12),
        )
    }
}

/// Ponto da superfície: posição, normal para fora e área.
type Amostra = (Vec3, Vec3, f32);

/// Direções do icosaedro: integram exatamente funções quadráticas na esfera.
fn icosaedro() -> [Vec3; 12] {
    let g = 0.5 * (1.0 + 5.0f32.sqrt());
    let l = (1.0 + g * g).sqrt();
    let (a, b) = (1.0 / l, g / l);
    [
        Vec3::new(0.0, a, b),
        Vec3::new(0.0, a, -b),
        Vec3::new(0.0, -a, b),
        Vec3::new(0.0, -a, -b),
        Vec3::new(a, b, 0.0),
        Vec3::new(a, -b, 0.0),
        Vec3::new(-a, b, 0.0),
        Vec3::new(-a, -b, 0.0),
        Vec3::new(b, 0.0, a),
        Vec3::new(b, 0.0, -a),
        Vec3::new(-b, 0.0, a),
        Vec3::new(-b, 0.0, -a),
    ]
}

/// Pontos da superfície e volume do colisor (vazio para planos e mapas de altura).
fn amostrar(c: &Collider) -> (Vec<Amostra>, f32) {
    use std::f32::consts::PI;
    match c {
        Collider::Plane { .. } | Collider::Heightfield(_) => (Vec::new(), 0.0),
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            let mut v = Vec::with_capacity(24);
            for eixo in 0..3 {
                let (u, w) = ((eixo + 1) % 3, (eixo + 2) % 3);
                let area = half[u] * half[w];
                for lado in [-1.0f32, 1.0] {
                    let mut n = Vec3::ZERO;
                    n[eixo] = lado;
                    for (a, b) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                        let mut p = n * *half;
                        p[u] = a * half[u];
                        p[w] = b * half[w];
                        v.push((*center + *rotation * p, *rotation * n, area));
                    }
                }
            }
            (v, 8.0 * half.x * half.y * half.z)
        }
        Collider::Sphere { center, radius } => {
            let area = 4.0 * PI * radius * radius / 12.0;
            let v = icosaedro().map(|n| (*center + n * *radius, n, area));
            (v.to_vec(), 4.0 / 3.0 * PI * radius.powi(3))
        }
        Collider::Capsule { a, b, radius } => {
            let r = *radius;
            let eixo = *b - *a;
            let l = eixo.length();
            let u = if l > 1e-6 { eixo / l } else { Vec3::Y };
            // o eixo Y do icosaedro não tem direções no equador: cada ponta fica com metade
            let q = Quat::from_rotation_arc(Vec3::Y, u);
            let area = 4.0 * PI * r * r / 12.0;
            let mut v: Vec<Amostra> = icosaedro()
                .iter()
                .map(|d| {
                    // pontos exatamente no equador vão para a ponta A ou B pelo sinal de X
                    let na_b = d.y > 1e-6 || (d.y.abs() <= 1e-6 && d.x > 0.0);
                    let n = q * *d;
                    (if na_b { *b } else { *a } + n * r, n, area)
                })
                .collect();
            if l > 1e-6 {
                let area = 2.0 * PI * r * l / 12.0;
                for t in [0.25, 0.75] {
                    for k in 0..6 {
                        let ang = PI / 3.0 * k as f32;
                        let n = q * Vec3::new(ang.cos(), 0.0, ang.sin());
                        v.push((*a + eixo * t + n * r, n, area));
                    }
                }
            }
            (v, PI * r * r * (l + 4.0 / 3.0 * r))
        }
    }
}

/// Volume de um campo de distância para uma direção "para cima" no espaço do corpo: o material e o ar
/// que ele prende.
#[derive(Debug, Default)]
pub(crate) struct Boia {
    dims: [i32; 3],
    lado: f32,
    origem: Vec3,
    /// Fração de material de cada nó.
    material: Vec<f32>,
    /// Altura em que o líquido de fora entra no nó passando pela borda (−∞: aberto; ∞: vão fechado).
    borda: Vec<f32>,
}

/// Volumes já calculados: (revisão do campo ou resumo das formas, direção); `None`: sem vão.
pub(crate) type Boias = BTreeMap<(u64, [i8; 3]), Option<Arc<Boia>>>;

impl Boia {
    fn nova(c: &CampoDistancia, cima: Vec3) -> Self {
        let d = c.dims();
        let passo = d.iter().map(|&n| n.div_ceil(NOS_VOLUME)).max().unwrap_or(1);
        let lado = c.celula() * passo as f32;
        let dims = d.map(|n| n.div_ceil(passo) as i32);
        Self::medir(dims, lado, c.origem(), |p| c.distancia(p).0, cima)
    }

    /// Volume de um corpo de várias formas, no espaço dele. `None` se não há vão entre elas.
    fn das_formas(formas: &[Collider], cima: Vec3) -> Option<Self> {
        let mut caixa = Aabb::EMPTY;
        for f in formas {
            let c = f.aabb();
            caixa.grow(c.min);
            caixa.grow(c.max);
        }
        let tam = caixa.size();
        let lado = (tam.max_element() / (NOS_VOLUME - 4) as f32).max(1e-3);
        // dois nós de folga em volta, para o lado de fora ficar aberto
        let dims = (tam / lado).ceil().as_ivec3().to_array().map(|n| n + 5);
        let origem = caixa.center() - Vec3::from_array(dims.map(|n| 0.5 * (n - 1) as f32)) * lado;
        let dist = |p: Vec3| {
            (formas.iter())
                .map(|f| f.signed_distance(p).0)
                .fold(f32::INFINITY, f32::min)
        };
        let b = Self::medir(dims, lado, origem, dist, cima);
        let vao = |(m, b): (&f32, &f32)| *m <= 0.0 && *b > f32::NEG_INFINITY;
        b.material.iter().zip(&b.borda).any(vao).then_some(b)
    }

    fn medir(
        dims: [i32; 3],
        lado: f32,
        origem: Vec3,
        distancia: impl Fn(Vec3) -> f32,
        cima: Vec3,
    ) -> Self {
        let total = (dims[0] * dims[1] * dims[2]) as usize;
        let ponto = |k: usize| {
            let k = k as i32;
            let (x, y, z) = (k % dims[0], k / dims[0] % dims[1], k / (dims[0] * dims[1]));
            (
                [x, y, z],
                origem + Vec3::new(x as f32, y as f32, z as f32) * lado,
            )
        };
        let dist: Vec<f32> = (0..total).map(|k| distancia(ponto(k).1)).collect();
        // a parede é engrossada em meio nó: nenhuma, por fina que seja, deixa passar entre dois nós
        let fechado: Vec<bool> = dist.iter().map(|&d| d < 0.5 * lado).collect();
        let altura: Vec<f32> = (0..total).map(|k| ponto(k).1.dot(cima)).collect();
        // inundação por prioridade a partir da borda da grade: cada nó fica com a menor altura que o
        // líquido precisa atingir para chegar nele
        let mut borda = vec![f32::INFINITY; total];
        let ordem = |h: f32| (h / lado * 1024.0) as i32;
        let mut fila = BinaryHeap::new();
        let na_borda = |p: [i32; 3]| (0..3).any(|a| p[a] == 0 || p[a] == dims[a] - 1);
        for k in 0..total {
            if !fechado[k] && na_borda(ponto(k).0) {
                borda[k] = altura[k];
                fila.push(Reverse((ordem(altura[k]), k)));
            }
        }
        let vizinhos = |p: [i32; 3]| {
            [
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ]
            .into_iter()
            .map(move |d: [i32; 3]| [p[0] + d[0], p[1] + d[1], p[2] + d[2]])
            .filter(move |q| (0..3).all(|a| q[a] >= 0 && q[a] < dims[a]))
            .map(move |q| (q[0] + dims[0] * (q[1] + dims[1] * q[2])) as usize)
        };
        while let Some(Reverse((h, k))) = fila.pop() {
            if h > ordem(borda[k]) {
                continue;
            }
            for q in vizinhos(ponto(k).0) {
                let b = borda[k].max(altura[q]);
                if !fechado[q] && b < borda[q] {
                    borda[q] = b;
                    fila.push(Reverse((ordem(b), q)));
                }
            }
        }
        // na casca da parede vale o vão ao lado; nó aberto não prende ar
        let mut fim = vec![f32::NEG_INFINITY; total];
        for k in 0..total {
            fim[k] = if fechado[k] {
                vizinhos(ponto(k).0)
                    .filter(|&q| !fechado[q])
                    .map(|q| borda[q])
                    .filter(|&b| b > altura[k] + 0.5 * lado)
                    .fold(f32::NEG_INFINITY, f32::max)
            } else if borda[k] > altura[k] + 0.5 * lado {
                borda[k]
            } else {
                f32::NEG_INFINITY
            };
        }
        Self {
            dims,
            lado,
            origem,
            material: dist
                .iter()
                .map(|d| (0.5 - d / lado).clamp(0.0, 1.0))
                .collect(),
            borda: fim,
        }
    }

    /// O ponto (no espaço do corpo) está no vão: devolve a altura da borda.
    fn vao(&self, p: Vec3) -> Option<f32> {
        let g = ((p - self.origem) / self.lado).round().as_ivec3();
        let fora = (0..3).any(|a| g[a] < 0 || g[a] >= self.dims[a]);
        if fora {
            return None;
        }
        let k = (g.x + self.dims[0] * (g.y + self.dims[1] * g.z)) as usize;
        (self.borda[k] > f32::NEG_INFINITY).then_some(self.borda[k])
    }

    /// O que o corpo desloca com o líquido de fora na altura `nivel` (tudo no espaço do corpo, posições em
    /// torno de `centro`).
    fn deslocado(&self, cima: Vec3, nivel: f32, centro: Vec3) -> Deslocado {
        let v = self.lado.powi(3);
        let mut soma = Deslocado::default();
        let mut k = 0;
        for z in 0..self.dims[2] {
            for y in 0..self.dims[1] {
                for x in 0..self.dims[0] {
                    let (m, b) = (self.material[k], self.borda[k]);
                    k += 1;
                    let ocupa = if b > nivel { 1.0 } else { m };
                    if ocupa <= 0.0 {
                        continue;
                    }
                    let p = self.origem + Vec3::new(x as f32, y as f32, z as f32) * self.lado;
                    let f = (nivel - p.dot(cima)) / self.lado + 0.5;
                    if f > 0.0 {
                        let a = if f < 1.0 { ocupa * v / self.lado } else { 0.0 };
                        soma.somar(p - centro, f.min(1.0) * ocupa * v, a);
                    }
                }
            }
        }
        soma
    }
}

/// Volume de um corpo na direção atual e onde o espaço dele está no mundo.
struct Casco {
    boia: Arc<Boia>,
    posicao: Vec3,
    rotacao: Quat,
}

impl Casco {
    /// Altura da borda do vão em que o ponto do mundo está, no espaço do corpo.
    fn vao(&self, x: Vec3) -> Option<f32> {
        self.boia.vao(self.rotacao.conjugate() * (x - self.posicao))
    }

    /// Impulso e torque do que está no vão, volume deslocado e o centro dele.
    fn medir(
        &self,
        sim: &Sim,
        volta: &Volta,
        centro: Vec3,
        cima: Vec3,
        dt: f32,
    ) -> (Vec3, Vec3, Deslocado) {
        let p = &sim.particles;
        let gl = sim.config.gravity.length();
        let base = self.posicao.dot(cima);
        let inv = self.rotacao.conjugate();
        let local = (self.boia).deslocado(
            inv * cima,
            volta.nivel - base,
            inv * (centro - self.posicao),
        );
        let desloca = local.girado(self.rotacao);
        // o que está no vão pesa no corpo enquanto o nível de fora não passa da borda
        let (mut peso, mut giro) = (Vec3::ZERO, Vec3::ZERO);
        for &i in &volta.perto {
            let x = p.pos[i];
            let borda = self.vao(x);
            if let Some(b) = borda {
                // (com pouca água em volta, a passagem é gradual)
                let conta = if b + base > volta.nivel {
                    1.0
                } else {
                    1.0 - volta.firmeza
                };
                // no seco vale a massa da partícula. Boiando, a mesma conta do empuxo de fora (o cubo que ela
                // ocupa no nível, não a esfera): senão um barco cheio até a borda não afundaria
                let massa = 1.0 / p.inv_mass[i].max(1e-12);
                let cheia = sim.materials.get(p.material[i]).density * (2.0 * p.radius[i]).powi(3);
                let m = massa + (cheia - massa) * volta.firmeza;
                let f = cima * (-m * conta * gl * dt);
                peso += f;
                giro += (x - centro).cross(f);
            }
        }
        (peso, giro, desloca)
    }
}

/// Forma vista do espaço `(posicao, rotacao)`, arredondada: o volume guardado não depende de quando foi
/// calculado.
fn no_corpo(c: &Collider, posicao: Vec3, rotacao: Quat) -> Collider {
    let r = |v: Vec3| (v * 1024.0).round() / 1024.0;
    let l = |x: Vec3| r(rotacao.conjugate() * (x - posicao));
    match c {
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            let q = rotacao.conjugate() * *rotation;
            let q = if q.w < 0.0 { -q } else { q };
            Collider::Box {
                center: l(*center),
                half: r(*half),
                rotation: Quat::from_vec4((glam::Vec4::from(q) * 256.0).round()).normalize(),
            }
        }
        Collider::Sphere { center, radius } => Collider::Sphere {
            center: l(*center),
            radius: *radius,
        },
        Collider::Capsule { a, b, radius } => Collider::Capsule {
            a: l(*a),
            b: l(*b),
            radius: *radius,
        },
        outra => outra.clone(),
    }
}

fn resumir(c: &Collider, h: &mut crate::hash::HashRapido) {
    match c {
        Collider::Box {
            center,
            half,
            rotation,
        } => {
            h.u64(1);
            h.reais(&center.to_array());
            h.reais(&half.to_array());
            h.reais(&rotation.to_array());
        }
        Collider::Sphere { center, radius } => {
            h.u64(2);
            h.reais(&[center.x, center.y, center.z, *radius]);
        }
        Collider::Capsule { a, b, radius } => {
            h.u64(3);
            h.reais(&a.to_array());
            h.reais(&b.to_array());
            h.reais(&[*radius]);
        }
        Collider::Plane { .. } | Collider::Heightfield(_) => h.u64(4),
    }
}

/// Direção arredondada: o volume guardado não depende de quando foi calculado.
fn direcao(cima: Vec3) -> [i8; 3] {
    (cima * PASSOS_DIRECAO).round().to_array().map(|v| v as i8)
}

/// O que uma primitiva desloca com o líquido na altura `nivel`, com posições em torno de `em`.
fn abaixo(c: &Collider, cima: Vec3, nivel: f32, volume: f32, em: Vec3) -> Deslocado {
    // caixa local que contém a forma
    let (centro, meia, q) = match c {
        Collider::Box {
            center,
            half,
            rotation,
        } => (*center, *half, *rotation),
        Collider::Sphere { center, radius } => (*center, Vec3::splat(*radius), Quat::IDENTITY),
        Collider::Capsule { a, b, radius } => {
            let e = *b - *a;
            let l = e.length();
            let u = if l > 1e-6 { e / l } else { Vec3::Y };
            let q = Quat::from_rotation_arc(Vec3::Y, u);
            (
                0.5 * (*a + *b),
                Vec3::new(*radius, 0.5 * l + *radius, *radius),
                q,
            )
        }
        Collider::Plane { .. } | Collider::Heightfield(_) => return Deslocado::default(),
    };
    let n = FATIAS as f32;
    // meia altura de uma célula na vertical: a passagem pelo nível é gradual
    let eixo = q.conjugate() * cima;
    let s = (eixo.abs() * meia).element_sum() / n;
    let altura = (2.0 * s).max(1e-9);
    // (posição, fração abaixo do nível) das amostras dentro da forma
    let mut amostras = Vec::with_capacity((FATIAS * FATIAS * FATIAS) as usize);
    for z in 0..FATIAS {
        for y in 0..FATIAS {
            for x in 0..FATIAS {
                let t = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * (2.0 / n) - 1.0;
                let p = centro + q * (t * meia);
                if matches!(c, Collider::Box { .. }) || c.signed_distance(p).0 <= 0.0 {
                    amostras.push((p, (nivel - p.dot(cima)) / altura + 0.5));
                }
            }
        }
    }
    let v = volume / amostras.len().max(1) as f32;
    let mut soma = Deslocado::default();
    for (p, f) in amostras {
        if f > 0.0 {
            let a = if f < 1.0 { v / altura } else { 0.0 };
            soma.somar(p - em, f.min(1.0) * v, a);
        }
    }
    soma
}

/// Líquido perto de um corpo (todas as formas de uma chave).
struct Volta {
    perto: Vec<usize>,
    /// Nível do líquido em volta e quanto confiar nele (0 = seco).
    nivel: f32,
    firmeza: f32,
    rho: f32,
    visc: f32,
    /// Fração do líquido que é pasta e o limite de escoamento médio dela, Pa.
    pasta: f32,
    limite: f32,
    /// Velocidade média.
    vel: Vec3,
}

impl Volta {
    /// Tensão viscosa numa superfície que anda a `v` m/s no líquido, Pa. A da pasta tem dois trechos: até
    /// ceder, a do líquido; depois, o limite de escoamento mais o que afina.
    fn tensao(&self, v: f32) -> f32 {
        let k = self.rho * self.visc * VISCOSO;
        let reta = k * v;
        let cedida = self.limite + k * PASTA_REF * (v / PASTA_REF).powf(PASTA_EXPOENTE);
        reta + (cedida.min(reta) - reta) * self.pasta
    }
}

/// Mede o líquido em volta de um corpo de caixa `caixa`. `no_vao` diz quem está dentro dele (não conta
/// no nível) e `outro_corpo`, se há outro corpo móvel num ponto.
///
/// Só empurra o líquido **ligado** ao corpo. O nível sai das colunas que encostam nele e chegam ao seu fundo e,
/// delas, das vizinhas em que a água continua na mesma altura; e só vale com líquido ou chão logo embaixo. Gotas
/// paradas na borda de um poço, com a água lá no fundo, ou respingos ao lado não seguram nada.
fn em_volta(
    sim: &Sim,
    liquidas: &[u32],
    rmax: f32,
    caixa: &Aabb,
    cima: Vec3,
    no_vao: impl Fn(Vec3) -> bool,
    outro_corpo: impl Fn(Vec3) -> bool,
) -> Option<Volta> {
    let p = &sim.particles;
    let margem = Vec3::splat(2.0 * COLUNA * rmax);
    let (lo, hi) = (caixa.min - margem, caixa.max + margem);
    let perto: Vec<usize> = liquidas
        .iter()
        .map(|&i| i as usize)
        .filter(|&i| p.pos[i].cmpge(lo).all() && p.pos[i].cmple(hi).all())
        .collect();
    if perto.is_empty() {
        return None;
    }
    let planar = sim.config.dim == Dim::D2;
    // plano horizontal: X e Z na gravidade comum
    let (u, v) = if cima.y > 0.999 {
        (Vec3::X, Vec3::Z)
    } else {
        cima.any_orthonormal_pair()
    };
    let faixa = |e: Vec3| {
        let c = caixa.center().dot(e);
        let m = 0.5 * (caixa.size() * e.abs()).element_sum();
        (c - m, c + m)
    };
    let c = COLUNA * rmax;
    let ((ua, ub), (va, vb)) = (faixa(u), faixa(v));
    let nu = (((ub - ua) / c).ceil() as usize + 4).min(64);
    let nv = if planar {
        1
    } else {
        (((vb - va) / c).ceil() as usize + 4).min(64)
    };
    // colunas a partir de duas antes do corpo, ajustadas para caber um número inteiro
    let (cu, cv) = (
        (ub - ua + 4.0 * c) / nu as f32,
        (vb - va + 4.0 * c) / nv as f32,
    );
    let (u0, v0) = (ua - 2.0 * c, va - 2.0 * c);
    // por coluna: (altura, raio, altura de líquido que representa) de cada partícula
    let mut pilhas: Vec<Vec<(f32, f32, f32)>> = vec![Vec::new(); nu * nv];
    let fundo = caixa.center().dot(cima) - 0.5 * (caixa.size() * cima.abs()).element_sum();
    // colunas com líquido encostado no fundo do corpo, por baixo
    let mut embaixo = vec![false; nu * nv];
    // quem já caiu mais que o próprio diâmetro está em queda livre: a cascata que enche um poço não pesa sobre a água
    // de baixo como uma coluna parada, e o topo dela não é o nível
    let queda = -(4.0 * sim.config.gravity.length() * rmax).sqrt();
    let (mut rho, mut visc, mut vel) = (0.0f32, 0.0f32, Vec3::ZERO);
    let (mut pastas, mut limite) = (0u32, 0.0f32);
    for &i in &perto {
        let (x, r) = (p.pos[i], p.radius[i]);
        let m = sim.materials.get(p.material[i]);
        rho += m.density;
        let q = m.rheology_at(p.moisture[i]);
        visc += q.viscosity;
        if m.granular || q.yield_stress > 0.0 {
            pastas += 1;
            limite += q.yield_stress;
        }
        vel += p.vel[i];
        if no_vao(x) {
            continue;
        }
        let a = ((x.dot(u) - u0) / cu).max(0.0) as usize;
        let b = if planar {
            0
        } else {
            ((x.dot(v) - v0) / cv).max(0.0) as usize
        };
        if a >= nu || b >= nv {
            continue;
        }
        let h = x.dot(cima);
        embaixo[a + nu * b] |= h < fundo + r && h > fundo - 4.0 * rmax;
        if p.vel[i].dot(cima) < queda {
            continue;
        }
        // altura de líquido que a partícula representa na coluna (uma por cubo de lado 2r)
        let cheia = if planar {
            4.0 * r * r / cu
        } else {
            8.0 * r * r * r / (cu * cv)
        };
        pilhas[a + nu * b].push((h, r, cheia));
    }
    // (partículas, altura de líquido, base, topo) de cada coluna, de baixo até a primeira superfície: depois de um vão
    // em que cabe uma partícula já é outra água, como a da beira de um canal acima do poço
    let cols: Vec<(u32, f32, f32, f32)> = (pilhas.iter_mut())
        .map(|pilha| {
            pilha.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut k = (0u32, 0.0f32, f32::MAX, f32::MIN);
            for &(h, r, cheia) in pilha.iter() {
                if k.0 > 0 && h - r > k.3 + 2.0 * rmax {
                    break;
                }
                k = (k.0 + 1, k.1 + cheia, k.2.min(h - r), k.3.max(h + r));
            }
            k
        })
        .collect();
    let meio = |q: usize| {
        (
            u0 + ((q % nu) as f32 + 0.5) * cu,
            v0 + ((q / nu) as f32 + 0.5) * cv,
        )
    };
    // acima e abaixo do corpo não há nível a medir (uma película em cima dele não o afunda)
    let dentro = |q: usize| {
        let (x, y) = meio(q);
        x > ua && x < ub && (planar || (y > va && y < vb))
    };
    // gotas soltas no ar não são líquido parado: a coluna precisa estar cheia
    let cheia = |q: usize| {
        let (n, cheia, base, topo) = cols[q];
        !dentro(q) && n > 0 && cheia >= 0.4 * (topo - base)
    };
    let vizinhas = |q: usize| {
        let (a, b) = ((q % nu) as i32, (q / nu) as i32);
        (-1..=1)
            .flat_map(move |j| (-1..=1).map(move |i| (a + i, b + j)))
            .filter(move |&(x, y)| x >= 0 && y >= 0 && x < nu as i32 && y < nv as i32)
            .map(move |(x, y)| x as usize + nu * y as usize)
    };
    // as que encostam no corpo e chegam ao fundo dele: a água de uma calha ao lado da borda está mais alta, mas não
    // em volta
    let mut ligada: Vec<bool> = (0..cols.len())
        .map(|q| cheia(q) && cols[q].2 <= fundo + rmax && vizinhas(q).any(dentro))
        .collect();
    let mut fila: Vec<usize> = (0..cols.len()).filter(|&q| ligada[q]).collect();
    while let Some(q) = fila.pop() {
        for k in vizinhas(q) {
            // a água só continua na vizinha se as duas têm uma altura em comum
            let juntas = cols[k].2 < cols[q].3 && cols[q].2 < cols[k].3;
            if !ligada[k] && juntas && cheia(k) {
                ligada[k] = true;
                fila.push(k);
            }
        }
    }
    let mut lados = (0..cols.len()).filter(|&q| !dentro(q)).count() as u32;
    // a ligação pode subir por uma cascata até o canal que enche o poço: a água de lá está ligada, mas não em volta.
    // Só banha o corpo a coluna que chega ao fundo dele
    for (l, c) in ligada.iter_mut().zip(&cols) {
        *l &= c.2 <= fundo + 2.0 * rmax;
    }
    let molhadas = ligada.iter().filter(|l| **l).count() as u32;
    let soma: f32 = (cols.iter().zip(&ligada))
        .filter(|(_, l)| **l)
        .map(|(c, _)| c.3)
        .sum();
    let nivel = soma / molhadas.max(1) as f32;
    if molhadas > 0 && (molhadas as f32) < COBERTURA * lados as f32 {
        // parede não é lado seco: num canto ou no fim de um canal, só conta o contorno por onde a água passaria
        let livre = |q: usize| {
            let (x, y) = meio(q);
            let p = u * x
                + v * if planar { sim.config.plane_z } else { y }
                + cima * (fundo + 0.5 * rmax);
            !(sim.colliders.iter())
                .any(|c| !c.shape.out_of_reach(p) && c.shape.signed_distance(p).0 < 0.0)
        };
        let secas = (0..cols.len()).filter(|&q| !dentro(q) && !ligada[q] && livre(q));
        lados = molhadas + secas.count() as u32;
    }
    let mut firmeza = ((molhadas as f32 / lados.max(1) as f32 - COBERTURA_MIN)
        / (COBERTURA - COBERTURA_MIN))
        .clamp(0.0, 1.0);
    if firmeza > 0.0 {
        // perto do chão ou de outro corpo, a água chega por baixo dele sem caber uma partícula. A distância é a
        // mesma em que uma gota embaixo conta: entre as duas o empuxo sumiria e o corpo ficaria preso no fundo
        let chao = |q: usize| {
            let (x, y) = meio(q);
            let p = u * x + v * if planar { sim.config.plane_z } else { y } + cima * fundo;
            sim.raycast(p, -cima, 4.0 * rmax).is_some()
                || outro_corpo(p - cima * rmax)
                || outro_corpo(p - cima * (3.0 * rmax))
        };
        let todas = (0..cols.len()).filter(|&q| dentro(q)).count().max(1);
        let basta = (COBERTURA * todas as f32).ceil() as usize;
        let mut tem = (0..cols.len()).filter(|&q| dentro(q) && embaixo[q]).count();
        for (q, &molhada) in embaixo.iter().enumerate() {
            if tem >= basta {
                break;
            }
            tem += usize::from(dentro(q) && !molhada && chao(q));
        }
        firmeza *= (tem as f32 / basta as f32).min(1.0);
    }
    let n = perto.len() as f32;
    Some(Volta {
        nivel,
        firmeza,
        perto,
        rho: rho / n,
        visc: visc / n,
        pasta: pastas as f32 / n,
        limite: limite / pastas.max(1) as f32,
        vel: vel / n,
    })
}

/// O que o líquido faz numa forma de um corpo.
#[derive(Clone, Copy, Debug, Default)]
struct Resposta {
    impulso: Vec3,
    torque: Vec3,
    /// Parte do empuxo.
    empuxo: Vec3,
    torque_empuxo: Vec3,
    /// Fração submersa do volume.
    submerso: f32,
    rigidez: f32,
    /// Soma de ponto × rigidez.
    ponto: Vec3,
    rigidez_giro: Mat3,
    amortecimento: Mat3,
    amortecimento_giro: Mat3,
}

impl Resposta {
    /// Acrescenta o empuxo de um volume deslocado em torno de `centro`.
    fn empurrar(&mut self, d: &Deslocado, centro: Vec3, cima: Vec3, gamma: f32, dt: f32) {
        let f = cima * (gamma * d.volume * dt);
        let t = (d.momento / d.volume.max(1e-12)).cross(f);
        self.impulso += f;
        self.torque += t;
        self.empuxo += f;
        self.torque_empuxo += t;
        let (k, giro, ponto) = d.rigidez(cima, gamma);
        self.rigidez += k;
        self.ponto += (centro + ponto) * k;
        self.rigidez_giro += giro;
    }
}

/// Impulso e torque do líquido numa forma de um corpo, e a fração submersa do volume dela. `empurra`: o
/// empuxo desta forma conta (num recipiente de várias formas ele é do corpo inteiro).
fn do_liquido(
    sim: &Sim,
    m: &ColisorMovel,
    volta: &Volta,
    casco: Option<&Casco>,
    empurra: bool,
    cima: Vec3,
    rmax: f32,
    dt: f32,
) -> Resposta {
    let forma = m.forma_em(dt);
    let gl = sim.config.gravity.length();
    let p = &sim.particles;
    let centro = m.centro + m.velocidade * dt;
    // empuxo: peso do líquido deslocado, no centro do volume deslocado
    let mut r = Resposta::default();
    let (pontos, volume, desloca) = match (&forma, casco) {
        (Forma::Campo(c), Some(b)) => {
            let (peso, giro, desloca) = b.medir(sim, volta, centro, cima, dt);
            (r.impulso, r.torque) = (peso, giro);
            let pontos: Vec<Amostra> = c
                .campo
                .amostras()
                .iter()
                .map(|&(p, n, a)| (c.posicao + c.rotacao * p, c.rotacao * n, a))
                .collect();
            (pontos, c.campo.volume(), desloca)
        }
        (Forma::Primitiva(c), _) => {
            let (pontos, volume) = amostrar(c);
            (pontos, volume, abaixo(c, cima, volta.nivel, volume, centro))
        }
        (Forma::Campo(_), None) => return r,
    };
    let submerso = desloca.volume * volta.firmeza;
    if empurra {
        r.empurrar(&desloca, centro, cima, volta.rho * gl * volta.firmeza, dt);
    }
    // ondas: subindo e descendo na superfície o corpo perde energia para o líquido (submerso, não)
    let fracao = (submerso / volume.max(1e-12)).min(1.0);
    let caixa = forma.aabb();
    let altura = (caixa.size() * cima.abs()).element_sum().max(1e-6);
    let base = caixa.size().element_product() / altura;
    if submerso > 0.0 {
        let omega = (gl * base / submerso).sqrt().min(0.5 / dt);
        let sobe = (m.velocidade - volta.vel).dot(cima);
        let raso = 4.0 * fracao * (1.0 - fracao);
        let c = 2.0 * ONDAS * raso * omega * volta.rho * submerso;
        r.impulso -= cima * (c * sobe * dt);
        r.amortecimento += Mat3::from_cols(cima * cima.x, cima * cima.y, cima * cima.z) * c;
    }
    // arrasto nos pontos que têm líquido encostado
    let concava = matches!(forma, Forma::Campo(_));
    let alcance = 2.5 * rmax;
    let (mut arrasto, mut t_arrasto) = (Vec3::ZERO, Vec3::ZERO);
    let (mut molhada, mut total) = (0.0f32, 0.0f32);
    for (x, normal, area) in pontos {
        total += area;
        let (mut q, mut vf) = (0u32, Vec3::ZERO);
        for &i in &volta.perto {
            let d = p.pos[i] - x;
            // (na forma côncava só molha quem está do lado de fora do material neste ponto)
            if d.length_squared() < alcance * alcance && (!concava || d.dot(normal) > 0.0) {
                q += 1;
                vf += p.vel[i];
            }
        }
        if q == 0 {
            continue;
        }
        molhada += area;
        let braco = x - centro;
        let u = vf / q as f32 - (m.velocidade + m.angular.cross(braco));
        let un = u.dot(normal);
        let ut = u - normal * un;
        let rho = volta.rho;
        let pressao = 0.5 * rho * ARRASTO * un * un * if un < 0.0 { -1.0 } else { ESTEIRA };
        let pele = ut * (0.5 * rho * ATRITO_PELE * ut.length());
        let viscosa = u.normalize_or_zero() * volta.tensao(u.length());
        let f = (normal * pressao + pele + viscosa) * (area * dt);
        arrasto += f;
        t_arrasto += braco.cross(f);
    }
    // o arrasto é explícito: limitado pela quantidade de movimento do líquido deslocado
    let tam = forma.aabb().size().length();
    let relativa = (volta.vel - m.velocidade).length() + m.angular.length() * 0.5 * tam;
    let teto =
        TROCA_MAX * volta.rho * volume.max(submerso) * (molhada / total.max(1e-12)) * relativa;
    let a = arrasto
        .length()
        .max(t_arrasto.length() / (0.5 * tam).max(1e-6));
    let escala = if a > teto && a > 0.0 { teto / a } else { 1.0 };
    r.impulso += arrasto * escala;
    r.torque += t_arrasto * escala;
    r.submerso = fracao;
    // o arrasto cresce com a velocidade: a razão entre os dois serve de inclinação
    if relativa > 1e-3 {
        r.amortecimento += Mat3::IDENTITY * (arrasto.length() * escala / (relativa * dt));
    }
    let giro = m.angular.length();
    if giro > 1e-3 {
        r.amortecimento_giro += Mat3::IDENTITY * (t_arrasto.length() * escala / (giro * dt));
    }
    r
}

/// Preenche [`Sim::impulsos`] com a resposta dos colisores `moveis` de um passo de `dt`. `contato`: 7
/// inteiros por colisor, como em `contact::acumular`.
pub(crate) fn responder(sim: &mut Sim, moveis: &[ColisorMovel], contato: &[i64], dt: f32) {
    sim.impulsos.clear();
    if moveis.is_empty() {
        return;
    }
    let p = &sim.particles;
    let liquidas: Vec<u32> = (0..p.len() as u32)
        .filter(|&i| p.escoa(i) && !p.flags[i as usize].contains(crate::ParticleFlags::NO_COLLIDE))
        .collect();
    let rmax = liquidas
        .iter()
        .map(|&i| p.radius[i as usize])
        .fold(0.0f32, f32::max);
    let g = sim.config.gravity;
    let mut boias = std::mem::take(&mut sim.cache.boias);
    let mut fluido = vec![Resposta::default(); moveis.len()];
    if !liquidas.is_empty() && g != Vec3::ZERO {
        let cima = -g.normalize();
        let mut volume = |chave: u64, cima: Vec3, nova: &dyn Fn(Vec3) -> Option<Boia>| {
            let d = direcao(cima);
            if boias.len() > 64 {
                boias.clear();
            }
            boias
                .entry((chave, d))
                .or_insert_with(|| {
                    let d = Vec3::from_array(d.map(|v| v as f32));
                    nova(d.normalize_or(Vec3::Y)).map(Arc::new)
                })
                .clone()
        };
        // volume dos campos na direção atual
        let casco_de: Vec<Option<Casco>> = moveis
            .iter()
            .map(|m| match m.forma_em(dt) {
                Forma::Campo(c) => {
                    let cima = c.rotacao.conjugate() * cima;
                    let nova = |d| Some(Boia::nova(&c.campo, d));
                    volume(c.campo.revisao(), cima, &nova).map(|boia| Casco {
                        boia,
                        posicao: c.posicao,
                        rotacao: c.rotacao,
                    })
                }
                Forma::Primitiva(_) => None,
            })
            .collect();
        // formas de cada corpo: o nível é medido em volta do corpo inteiro
        let mut corpos: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
        for (k, m) in moveis.iter().enumerate() {
            let c = m.forma_em(dt).aabb();
            if c.min.x > -1.0e6 && c.max.x < 1.0e6 {
                corpos.entry(m.chave).or_default().push(k);
            }
        }
        // corpo de várias formas: o vão entre elas, se houver líquido por perto
        let molhado = |a: &Aabb| {
            let m = Vec3::splat(2.0 * rmax);
            let (lo, hi) = (a.min - m, a.max + m);
            (liquidas.iter().map(|&i| p.pos[i as usize]))
                .any(|x| x.cmpge(lo).all() && x.cmple(hi).all())
        };
        let corpos: Vec<(Vec<usize>, Option<Casco>)> = (corpos.into_values())
            .map(|ks| {
                let formas: Vec<Collider> = (ks.iter())
                    .filter_map(|&k| match moveis[k].forma_em(dt) {
                        Forma::Primitiva(c) => Some(c),
                        Forma::Campo(_) => None,
                    })
                    .collect();
                let eixo = formas.iter().find_map(|f| match f {
                    Collider::Box {
                        center, rotation, ..
                    } => Some((*center, *rotation)),
                    _ => None,
                });
                let mut caixa = Aabb::EMPTY;
                for f in &formas {
                    let c = f.aabb();
                    caixa.grow(c.min);
                    caixa.grow(c.max);
                }
                // (três formas é o mínimo para cercar um vão)
                let casco = eixo
                    .filter(|_| formas.len() >= 3 && formas.len() == ks.len() && molhado(&caixa))
                    .and_then(|(posicao, rotacao)| {
                        let locais: Vec<Collider> = (formas.iter())
                            .map(|f| no_corpo(f, posicao, rotacao))
                            .collect();
                        let mut h = crate::hash::HashRapido::default();
                        for f in &locais {
                            resumir(f, &mut h);
                        }
                        let nova = |d| Boia::das_formas(&locais, d);
                        let boia = volume(h.finish(), rotacao.conjugate() * cima, &nova)?;
                        Some(Casco {
                            boia,
                            posicao,
                            rotacao,
                        })
                    });
                (ks, casco)
            })
            .collect();
        let s: &Sim = sim;
        let forcas = |(ks, casco): &(Vec<usize>, Option<Casco>)| -> Vec<(usize, Resposta)> {
            let mut caixa = Aabb::EMPTY;
            for &k in ks {
                let c = moveis[k].forma_em(dt).aabb();
                caixa.grow(c.min);
                caixa.grow(c.max);
            }
            let no_vao = |x: Vec3| {
                (casco.iter())
                    .chain(ks.iter().filter_map(|&k| casco_de[k].as_ref()))
                    .any(|c| c.vao(x).is_some())
            };
            let chave = moveis[ks[0]].chave;
            let outro_corpo = |x: Vec3| {
                (moveis.iter().filter(|m| m.chave != chave)).any(|m| {
                    let f = m.forma_em(dt);
                    !f.fora_de_alcance(x) && f.sdf(x).0 < rmax
                })
            };
            let Some(v) = em_volta(s, &liquidas, rmax, &caixa, cima, no_vao, outro_corpo) else {
                return Vec::new();
            };
            let mut r: Vec<(usize, Resposta)> = (ks.iter())
                .map(|&k| {
                    let c = casco_de[k].as_ref();
                    let f = do_liquido(s, &moveis[k], &v, c, casco.is_none(), cima, rmax, dt);
                    (k, f)
                })
                .collect();
            if let Some(c) = casco {
                // o corpo todo: empuxo do volume com o ar do vão, menos o peso do que está nele
                let m = &moveis[ks[0]];
                let centro = m.centro + m.velocidade * dt;
                let (peso, giro, desloca) = c.medir(s, &v, centro, cima, dt);
                let gamma = v.rho * s.config.gravity.length() * v.firmeza;
                let q = &mut r[0].1;
                q.impulso += peso;
                q.torque += giro;
                q.empurrar(&desloca, centro, cima, gamma, dt);
            }
            r
        };
        let r = super::equipe::juntar(corpos.len(), 8, 1, |r, o| {
            o.extend(corpos[r].iter().flat_map(forcas));
        });
        for (k, f) in r {
            fluido[k] = f;
        }
    }
    sim.cache.boias = boias;
    let mut por_chave: BTreeMap<u64, (ImpulsoColisor, u32)> = BTreeMap::new();
    for (k, (m, f)) in moveis.iter().zip(fluido).enumerate() {
        let (fi, ft, molhado) = (f.impulso, f.torque, f.submerso);
        let mut v = [0.0f32; 6];
        let c = contato.get(k * ACUM_POR_COLISOR..(k + 1) * ACUM_POR_COLISOR);
        if let Some(c) = c {
            for (v, c) in v.iter_mut().zip(c) {
                *v = (*c as f64 / ACUM_ESCALA as f64) as f32;
            }
        }
        let (r, n) = por_chave.entry(m.chave).or_insert((
            ImpulsoColisor {
                chave: m.chave,
                ..Default::default()
            },
            0,
        ));
        r.impulso += Vec3::new(v[0], v[1], v[2]) + fi;
        r.torque += Vec3::new(v[3], v[4], v[5]) + ft;
        r.fluido += fi;
        r.torque_fluido += ft;
        r.empuxo += f.empuxo;
        r.torque_empuxo += f.torque_empuxo;
        r.passo = dt;
        r.rigidez += f.rigidez;
        r.ponto += f.ponto;
        r.rigidez_giro += f.rigidez_giro;
        r.amortecimento += f.amortecimento;
        r.amortecimento_giro += f.amortecimento_giro;
        r.submerso += molhado;
        r.contatos += c.map_or(0, |c| c[6] as u32);
        *n += 1;
    }
    sim.impulsos = por_chave
        .into_values()
        .map(|(mut r, n)| {
            r.submerso /= n as f32;
            if r.rigidez > 0.0 {
                r.ponto /= r.rigidez;
            }
            r
        })
        .collect();
}

/// Resposta dos colisores móveis depois de um passo na CPU.
pub(crate) fn recolher(sim: &mut Sim) {
    let moveis = std::mem::take(&mut sim.moveis);
    let acum = std::mem::take(&mut sim.cache.acum);
    let dt = sim.config.dt;
    responder(sim, &moveis, &acum, dt);
    sim.moveis = moveis;
    sim.cache.acum = acum;
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Lama da biblioteca, bem molhada: o corpo que anda devagar sente o limite da receita, e o que anda
    /// depressa sente bem menos que o proporcional. O líquido segue proporcional.
    #[test]
    fn tensao_da_pasta_fica_perto_do_limite() {
        let volta = |pasta: f32, limite: f32| Volta {
            perto: Vec::new(),
            nivel: 0.0,
            firmeza: 0.0,
            rho: 1700.0,
            visc: 0.5,
            pasta,
            limite,
            vel: Vec3::ZERO,
        };
        let limite = 200.0;
        let lama = volta(1.0, limite);
        let devagar = lama.tensao(0.15);
        assert!((1.0..1.5).contains(&(devagar / limite)), "{devagar} Pa");
        let (um, dez) = (lama.tensao(1.0), lama.tensao(10.0));
        assert!((2.0..3.0).contains(&(um / limite)), "{um} Pa");
        assert!(dez / um < 2.0, "{um} e {dez} Pa");
        let mel = volta(0.0, 0.0);
        assert!((mel.tensao(10.0) / mel.tensao(1.0) - 10.0).abs() < 1e-3);
        // nunca segura mais que o líquido de mesma viscosidade, e não dá salto
        let mut antes = 0.0;
        for k in 1..2000 {
            let v = k as f32 * 0.005;
            let t = lama.tensao(v);
            assert!(
                t <= mel.tensao(v) + 1e-2 && t >= antes && t - antes < 10.0,
                "{v} m/s: {t} Pa"
            );
            antes = t;
        }
    }
}
