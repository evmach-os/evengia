//! Colisores estáticos (terreno em grande escala, chão, paredes fixas).

use crate::campo::CampoPosto;
use crate::material::MaterialId;
use glam::{Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Distância devolvida por um mapa de alturas para pontos fora da grade dele (longe demais
/// para qualquer contato ou raio).
pub const HEIGHTFIELD_OUTSIDE: f32 = 1.0e30;

/// Mapa de alturas regular no plano XZ (Y para cima).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Heightfield {
    /// Canto mínimo (x, z) da grade; `origin.y` é somado às alturas.
    pub origin: Vec3,
    /// Lado da célula, m.
    pub cell: f32,
    /// Amostras em X.
    pub nx: u32,
    /// Amostras em Z.
    pub nz: u32,
    /// Alturas, `nx * nz`, linha a linha (z maior que x).
    pub heights: Vec<f32>,
}

/// Passo das diferenças da normal de contato do heightfield, em células (`common.wgsl` usa o
/// mesmo valor).
pub const HF_CONTACT_STEP: f32 = 0.05;

impl Heightfield {
    /// Altura da amostra (ix, iz), com o índice preso à grade.
    pub fn sample(&self, ix: i64, iz: i64) -> f32 {
        let x = ix.clamp(0, self.nx as i64 - 1) as usize;
        let z = iz.clamp(0, self.nz as i64 - 1) as usize;
        self.heights[z * self.nx as usize + x] + self.origin.y
    }

    /// O ponto (x, z) fica sobre a grade (com uma folga de milímetros nas bordas, para que
    /// mapas vizinhos que dividem a borda não deixem fresta). Em 2D (`nz <= 1`) só conta X.
    /// Fora da grade o mapa não existe: não colide nem é atingido por raios (um terreno em
    /// ladrilhos tem um mapa por região, e a borda de um ladrilho não pode valer como chão no
    /// mundo inteiro).
    #[inline]
    pub fn covers(&self, x: f32, z: f32) -> bool {
        let m = 1e-3 * self.cell.max(1.0);
        let x1 = self.origin.x + self.nx.saturating_sub(1) as f32 * self.cell;
        let z1 = self.origin.z + self.nz.saturating_sub(1) as f32 * self.cell;
        x >= self.origin.x - m
            && x <= x1 + m
            && (self.nz <= 1 || (z >= self.origin.z - m && z <= z1 + m))
    }

    /// Altura bilinear no ponto (x, z) do mundo (fora da grade, a da borda mais próxima).
    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let fx = (x - self.origin.x) / self.cell;
        let fz = (z - self.origin.z) / self.cell;
        let ix = fx.floor() as i64;
        let iz = fz.floor() as i64;
        let tx = fx - ix as f32;
        let tz = fz - iz as f32;
        let h00 = self.sample(ix, iz);
        let h10 = self.sample(ix + 1, iz);
        let h01 = self.sample(ix, iz + 1);
        let h11 = self.sample(ix + 1, iz + 1);
        let a = h00 + (h10 - h00) * tx;
        let b = h01 + (h11 - h01) * tx;
        a + (b - a) * tz
    }

    /// Normal de contato: a inclinação da própria célula no ponto (diferenças centrais com
    /// passo de 5% da célula). A [`Heightfield::normal_at`] olha meia célula para cada lado:
    /// num chão plano ao lado de um degrau ela sai inclinada, a distância `(y − h)·n.y` fica
    /// menor que a real e o colisor empurra para o lado, em todo subpasso, o que está apenas
    /// apoiado ali (a pilha de solo da borda de uma região ativa estourava para cima).
    pub fn contact_normal_at(&self, x: f32, z: f32) -> Vec3 {
        let e = self.cell * HF_CONTACT_STEP;
        let dx = self.height_at(x + e, z) - self.height_at(x - e, z);
        let dz = self.height_at(x, z + e) - self.height_at(x, z - e);
        Vec3::new(-dx, 2.0 * e, -dz).normalize_or(Vec3::Y)
    }

    /// Normal aproximada por diferenças centrais (meia célula para cada lado: suave, para
    /// inclinação de terreno; para contato use [`Heightfield::contact_normal_at`]).
    pub fn normal_at(&self, x: f32, z: f32) -> Vec3 {
        let e = self.cell * 0.5;
        let dx = self.height_at(x + e, z) - self.height_at(x - e, z);
        let dz = self.height_at(x, z + e) - self.height_at(x, z - e);
        Vec3::new(-dx, 2.0 * e, -dz).normalize_or(Vec3::Y)
    }
}

/// Forma de colisor estático.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Collider {
    /// Semiespaço `normal · x >= offset`.
    Plane {
        /// Normal unitária.
        normal: Vec3,
        /// Distância da origem.
        offset: f32,
    },
    /// Caixa orientada.
    Box {
        /// Centro.
        center: Vec3,
        /// Meias dimensões.
        half: Vec3,
        /// Rotação.
        rotation: Quat,
    },
    /// Esfera.
    Sphere {
        /// Centro.
        center: Vec3,
        /// Raio.
        radius: f32,
    },
    /// Cápsula.
    Capsule {
        /// Ponta A.
        a: Vec3,
        /// Ponta B.
        b: Vec3,
        /// Raio.
        radius: f32,
    },
    /// Terreno.
    Heightfield(Heightfield),
}

/// Colisor estático com material (atrito e sons vêm do material).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StaticCollider {
    /// Forma.
    pub shape: Collider,
    /// Material.
    pub material: MaterialId,
}

impl Collider {
    /// Teste barato de que o ponto com certeza não toca o colisor (mapa de alturas: fora da
    /// grade), para os laços por partícula pularem antes de [`Collider::signed_distance`].
    #[inline]
    pub fn out_of_reach(&self, p: Vec3) -> bool {
        match self {
            Collider::Heightfield(h) => !h.covers(p.x, p.z),
            _ => false,
        }
    }

    /// Distância com sinal do ponto à superfície (negativa = dentro) e normal para fora.
    pub fn signed_distance(&self, p: Vec3) -> (f32, Vec3) {
        match self {
            Collider::Plane { normal, offset } => (normal.dot(p) - offset, *normal),
            Collider::Sphere { center, radius } => {
                let d = p - *center;
                let l = d.length();
                (l - radius, if l > 1e-9 { d / l } else { Vec3::Y })
            }
            Collider::Capsule { a, b, radius } => {
                let ab = *b - *a;
                let t = ((p - *a).dot(ab) / ab.length_squared().max(1e-12)).clamp(0.0, 1.0);
                let c = *a + ab * t;
                let d = p - c;
                let l = d.length();
                (l - radius, if l > 1e-9 { d / l } else { Vec3::Y })
            }
            Collider::Box {
                center,
                half,
                rotation,
            } => {
                let inv = rotation.conjugate();
                let lp = inv * (p - *center);
                let q = lp.abs() - *half;
                let outside = q.max(Vec3::ZERO);
                let dist = outside.length() + q.max_element().min(0.0);
                // normal local: eixo de maior penetração (dentro) ou direção do excesso (fora)
                let ln = if outside.length_squared() > 0.0 {
                    (outside * lp.signum()).normalize_or(Vec3::Y)
                } else {
                    if q.x > q.y && q.x > q.z {
                        Vec3::X * lp.x.signum()
                    } else if q.y > q.z {
                        Vec3::Y * lp.y.signum()
                    } else {
                        Vec3::Z * lp.z.signum()
                    }
                };
                (dist, *rotation * ln)
            }
            Collider::Heightfield(h) => {
                if !h.covers(p.x, p.z) {
                    return (HEIGHTFIELD_OUTSIDE, Vec3::Y);
                }
                let y = h.height_at(p.x, p.z);
                let n = h.contact_normal_at(p.x, p.z);
                ((p.y - y) * n.y, n)
            }
        }
    }
}

/// Colisor que se move durante o passo (corpo rígido, plataforma, veículo). A pose é a do **início**
/// do passo; o solver a avança com as velocidades dadas em cada subpasso. Para as partículas ele tem
/// massa infinita durante o passo, e a reação volta em [`ImpulsoColisor`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColisorMovel {
    /// Identificação dada por quem criou (repetida na resposta; várias formas de um corpo podem usar
    /// a mesma chave: os impulsos delas são somados).
    pub chave: u64,
    /// Forma na pose do início do passo.
    pub shape: Collider,
    /// Material (atrito, restituição e sons).
    pub material: MaterialId,
    /// Centro de massa do corpo dono (ponto em torno do qual gira e se calcula o torque).
    pub centro: Vec3,
    /// Velocidade linear do centro, m/s.
    pub velocidade: Vec3,
    /// Velocidade angular, rad/s.
    pub angular: Vec3,
    /// Forma côncava por campo de distância. Com ela, `shape` não entra no solver (deixe a caixa do
    /// corpo, que serve a quem só olha `shape`).
    #[serde(default)]
    pub campo: Option<CampoPosto>,
    /// É um pé: o líquido que ele toca sai no máximo com a velocidade dele, senão a gota espremida embaixo sairia como
    /// bala. Quem flutua ou mergulha não usa: a pressão da água embaixo dele precisa andar livre.
    #[serde(skip)]
    pub pe: bool,
}

/// Forma de um colisor móvel num instante do passo.
#[derive(Clone, Debug)]
pub(crate) enum Forma {
    /// Primitiva.
    Primitiva(Collider),
    /// Campo de distância em grade.
    Campo(CampoPosto),
}

/// O que o contato precisa saber de uma forma.
pub(crate) trait Superficie {
    /// Distância com sinal e normal para fora.
    fn sdf(&self, p: Vec3) -> (f32, Vec3);
    /// O ponto com certeza não toca a forma.
    fn fora_de_alcance(&self, p: Vec3) -> bool;
    /// Não tem outro lado (plano, mapa de alturas): nada a atravessa.
    fn sem_outro_lado(&self) -> bool;
    /// Fração da distância que se pode andar sem passar da superfície.
    fn passo_seguro(&self) -> f32 {
        1.0
    }

    /// Distância e normal de contato de um ponto que foi de `a` a `b` (colisão contínua).
    ///
    /// Enquanto o centro não atravessa a superfície, é a distância em `b`. Se atravessou, a face mais
    /// próxima de `b` pode ser a do outro lado (ou não haver penetração nenhuma): valem o ponto e a
    /// normal de entrada, e a distância é ao plano da superfície ali. Mesma conta no WGSL
    /// (`collider_contact`).
    fn contato_continuo(&self, a: Vec3, b: Vec3) -> (f32, Vec3) {
        let fim = self.sdf(b);
        if self.sem_outro_lado() {
            return fim;
        }
        let caminho = b - a;
        let l = caminho.length();
        let (d0, _) = self.sdf(a);
        // começou dentro, ou longe demais para o centro alcançar a superfície
        if d0 <= 0.0 || d0 >= l || l <= 1e-9 {
            return fim;
        }
        let dir = caminho / l;
        let perto = 1e-3 * l;
        let mut t = d0 * self.passo_seguro();
        for _ in 0..crate::solver::params::CCD_ITERS {
            let q = a + dir * t;
            let (d, n) = self.sdf(q);
            if d <= perto {
                return if dir.dot(n) < 0.0 {
                    (d + (b - q).dot(n), n)
                } else {
                    fim
                };
            }
            t += d * self.passo_seguro();
            if t >= l {
                break;
            }
        }
        fim
    }
}

impl Superficie for Collider {
    #[inline]
    fn sdf(&self, p: Vec3) -> (f32, Vec3) {
        self.signed_distance(p)
    }
    #[inline]
    fn fora_de_alcance(&self, p: Vec3) -> bool {
        self.out_of_reach(p)
    }
    #[inline]
    fn sem_outro_lado(&self) -> bool {
        matches!(self, Collider::Plane { .. } | Collider::Heightfield(_))
    }
}

impl Superficie for Forma {
    #[inline]
    fn sdf(&self, p: Vec3) -> (f32, Vec3) {
        match self {
            Forma::Primitiva(c) => c.signed_distance(p),
            Forma::Campo(c) => c.signed_distance(p),
        }
    }
    #[inline]
    fn fora_de_alcance(&self, p: Vec3) -> bool {
        matches!(self, Forma::Primitiva(c) if c.out_of_reach(p))
    }
    #[inline]
    fn sem_outro_lado(&self) -> bool {
        matches!(self, Forma::Primitiva(c) if c.sem_outro_lado())
    }
    /// A interpolação da grade pode crescer um pouco mais que a distância andada.
    #[inline]
    fn passo_seguro(&self) -> f32 {
        match self {
            Forma::Primitiva(_) => 1.0,
            Forma::Campo(_) => crate::solver::params::CAMPO_PASSO,
        }
    }
}

impl Forma {
    /// Caixa que a contém.
    pub(crate) fn aabb(&self) -> crate::math::Aabb {
        match self {
            Forma::Primitiva(c) => c.aabb(),
            Forma::Campo(c) => c.aabb(),
        }
    }
}

/// O que um corpo recebeu das partículas no último passo. Some `impulso` ao momento linear e
/// `torque` ao angular do corpo dono.
///
/// O líquido é calculado na pose prevista do **fim** do passo, com a velocidade do começo. Quem sabe a massa
/// resolve de forma implícita, com `h` igual a `passo`: `(M + h·C + h²·K)·Δv = impulso` (e o mesmo no giro).
/// Rigidez e amortecimento zero: some o impulso como está.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpulsoColisor {
    /// Chave do colisor.
    pub chave: u64,
    /// Impulso total (contato + empuxo + arrasto), N·s.
    pub impulso: Vec3,
    /// Impulso angular total em torno do centro, N·m·s.
    pub torque: Vec3,
    /// Parte do impulso que veio do líquido (empuxo e arrasto), N·s.
    pub fluido: Vec3,
    /// Fração do volume abaixo do nível do líquido em volta, 0..1 (num recipiente, 1 quando desloca o
    /// volume do próprio material).
    pub submerso: f32,
    /// Contatos de partículas no passo (somados nos subpassos).
    pub contatos: u32,
    /// Parte do torque que veio do líquido, N·m·s.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub torque_fluido: Vec3,
    /// Só o empuxo do volume deslocado, N·s, contido em `fluido` (sem o arrasto nem o peso do que está dentro
    /// do corpo).
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub empuxo: Vec3,
    /// Torque do empuxo, N·m·s, contido em `torque_fluido`.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub torque_empuxo: Vec3,
    /// Centro da área que o corpo ocupa na linha d'água, no mundo.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub ponto: Vec3,
    /// Quanto o empuxo cai por metro que o corpo sobe, N/m: densidade × gravidade × área na linha d'água.
    /// Zero fora d'água e todo submerso.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub rigidez: f32,
    /// Quanto o torque do líquido cai por radiano de giro em torno do centro, N·m/rad (simétrica). Negativa na
    /// direção em que o corpo é instável.
    #[serde(deserialize_with = "crate::formato::matriz_nova_na_3")]
    pub rigidez_giro: Mat3,
    /// Quanto a força do líquido cai por m/s do corpo, N·s/m.
    #[serde(deserialize_with = "crate::formato::matriz_nova_na_3")]
    pub amortecimento: Mat3,
    /// Quanto o torque do líquido cai por rad/s do corpo, N·m·s/rad.
    #[serde(deserialize_with = "crate::formato::matriz_nova_na_3")]
    pub amortecimento_giro: Mat3,
    /// Segundos em que este impulso foi somado.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub passo: f32,
}

// (o padrão de `Mat3` é a identidade)
impl Default for ImpulsoColisor {
    fn default() -> Self {
        Self {
            chave: 0,
            impulso: Vec3::ZERO,
            torque: Vec3::ZERO,
            fluido: Vec3::ZERO,
            submerso: 0.0,
            contatos: 0,
            torque_fluido: Vec3::ZERO,
            empuxo: Vec3::ZERO,
            torque_empuxo: Vec3::ZERO,
            ponto: Vec3::ZERO,
            rigidez: 0.0,
            rigidez_giro: Mat3::ZERO,
            amortecimento: Mat3::ZERO,
            amortecimento_giro: Mat3::ZERO,
            passo: 0.0,
        }
    }
}

impl ColisorMovel {
    /// Velocidade da superfície no ponto `p`.
    #[inline]
    pub fn velocidade_em(&self, p: Vec3) -> Vec3 {
        self.velocidade + self.angular.cross(p - self.centro)
    }

    /// Rotação acumulada em `t` segundos.
    #[inline]
    pub fn giro(&self, t: f32) -> Quat {
        Quat::from_scaled_axis(self.angular * t)
    }

    /// Forma usada no solver depois de `t` segundos de passo.
    pub(crate) fn forma_em(&self, t: f32) -> Forma {
        match &self.campo {
            Some(c) => {
                let q = self.giro(t);
                Forma::Campo(CampoPosto {
                    campo: c.campo.clone(),
                    posicao: self.centro + self.velocidade * t + q * (c.posicao - self.centro),
                    rotacao: q * c.rotacao,
                })
            }
            None => Forma::Primitiva(self.em(t)),
        }
    }

    /// Primitiva (`shape`) depois de `t` segundos de passo. Mapas de altura e planos só transladam.
    pub fn em(&self, t: f32) -> Collider {
        let d = self.velocidade * t;
        let q = self.giro(t);
        let leva = |p: Vec3| self.centro + d + q * (p - self.centro);
        match &self.shape {
            Collider::Plane { normal, offset } => Collider::Plane {
                normal: *normal,
                offset: offset + normal.dot(d),
            },
            Collider::Box {
                center,
                half,
                rotation,
            } => Collider::Box {
                center: leva(*center),
                half: *half,
                rotation: q * *rotation,
            },
            Collider::Sphere { center, radius } => Collider::Sphere {
                center: leva(*center),
                radius: *radius,
            },
            Collider::Capsule { a, b, radius } => Collider::Capsule {
                a: leva(*a),
                b: leva(*b),
                radius: *radius,
            },
            Collider::Heightfield(h) => {
                let mut h = h.clone();
                h.origin += d;
                Collider::Heightfield(h)
            }
        }
    }
}

impl Collider {
    /// Caixa que contém o colisor (planos: o mundo todo).
    pub fn aabb(&self) -> crate::math::Aabb {
        let (min, max) = match self {
            Collider::Plane { .. } => (Vec3::splat(f32::MIN), Vec3::splat(f32::MAX)),
            Collider::Box {
                center,
                half,
                rotation,
            } => {
                let m = glam::Mat3::from_quat(*rotation);
                let e = m.x_axis.abs() * half.x + m.y_axis.abs() * half.y + m.z_axis.abs() * half.z;
                (*center - e, *center + e)
            }
            Collider::Sphere { center, radius } => (
                *center - Vec3::splat(*radius),
                *center + Vec3::splat(*radius),
            ),
            Collider::Capsule { a, b, radius } => (
                a.min(*b) - Vec3::splat(*radius),
                a.max(*b) + Vec3::splat(*radius),
            ),
            Collider::Heightfield(h) => {
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                for &y in &h.heights {
                    lo = lo.min(y);
                    hi = hi.max(y);
                }
                if lo > hi {
                    (lo, hi) = (0.0, 0.0);
                }
                let ex = h.nx.saturating_sub(1) as f32 * h.cell;
                let ez = h.nz.saturating_sub(1) as f32 * h.cell;
                (
                    Vec3::new(h.origin.x, h.origin.y + lo, h.origin.z),
                    Vec3::new(h.origin.x + ex, h.origin.y + hi, h.origin.z + ez),
                )
            }
        };
        crate::math::Aabb { min, max }
    }
}
