//! Amostragem de clipes e mistura de poses na CPU (o render só recebe as matrizes prontas).

use crate::{Clipe, Interpolacao, Modelo, Valores};
use glam::{Mat4, Quat, Vec3};
use sim_core::Transform;

/// Transformações locais de todos os nós do modelo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PoseLocal {
    /// Uma por nó, na ordem de [`Modelo::nos`].
    pub nos: Vec<Transform>,
    /// Pesos das formas de expressão, por nó; vazio nos nós cuja malha não tem formas. O render usa só
    /// as [`crate::FORMAS_ATIVAS_MAX`] mais fortes ([`crate::formas_ativas`]).
    pub pesos: Vec<Vec<f32>>,
}

impl PoseLocal {
    /// Pose de repouso.
    pub fn repouso(modelo: &Modelo) -> Self {
        Self {
            nos: modelo.nos.iter().map(|n| n.local).collect(),
            pesos: (0..modelo.nos.len())
                .map(|i| modelo.pesos_iniciais(i))
                .collect(),
        }
    }
}

/// Chave anterior, chave seguinte e fração entre elas.
fn achar(tempos: &[f32], t: f32) -> Option<(usize, usize, f32)> {
    let ultimo = tempos.len().checked_sub(1)?;
    let depois = tempos.partition_point(|x| *x <= t);
    if depois == 0 {
        return Some((0, 0, 0.0));
    }
    if depois > ultimo {
        return Some((ultimo, ultimo, 0.0));
    }
    let (a, b) = (depois - 1, depois);
    let vao = tempos[b] - tempos[a];
    let f = if vao > 0.0 {
        (t - tempos[a]) / vao
    } else {
        0.0
    };
    Some((a, b, f))
}

fn vetor(v: &[Vec3], (a, b, f): (usize, usize, f32)) -> Option<Vec3> {
    Some(v.get(a)?.lerp(*v.get(b)?, f))
}

/// Aplica um clipe no instante `t` (s) sobre `pose`. `repetir` = volta ao começo no fim. Nós sem
/// canal ficam como estavam.
pub fn amostrar_clipe(clipe: &Clipe, t: f32, repetir: bool, pose: &mut PoseLocal) {
    let t = if clipe.duracao <= 0.0 || !t.is_finite() {
        0.0
    } else if repetir {
        t.rem_euclid(clipe.duracao)
    } else {
        t.clamp(0.0, clipe.duracao)
    };
    for canal in &clipe.canais {
        let Some(mut k) = achar(&canal.tempos, t) else {
            continue;
        };
        if canal.interpolacao == Interpolacao::Degrau {
            k.2 = 0.0;
        }
        if let Valores::Pesos { formas, valores } = &canal.valores {
            let n = *formas as usize;
            let trecho = |i: usize| valores.get(i * n..(i + 1) * n);
            // clipe de outra malha (quantidade diferente) não se aplica
            if let (Some(p), Some(a), Some(b)) = (
                pose.pesos.get_mut(canal.no as usize),
                trecho(k.0),
                trecho(k.1),
            ) && p.len() == n
            {
                for ((p, a), b) in p.iter_mut().zip(a).zip(b) {
                    *p = a + (b - a) * k.2;
                }
            }
            continue;
        }
        let Some(no) = pose.nos.get_mut(canal.no as usize) else {
            continue;
        };
        match &canal.valores {
            Valores::Translacao(v) => {
                if let Some(x) = vetor(v, k) {
                    no.translation = x;
                }
            }
            Valores::Escala(v) => {
                if let Some(x) = vetor(v, k) {
                    no.scale = x;
                }
            }
            Valores::Rotacao(v) => {
                if let (Some(a), Some(b)) = (v.get(k.0), v.get(k.1)) {
                    no.rotation = a.slerp(*b, k.2).normalize();
                }
            }
            Valores::Pesos { .. } => {}
        }
    }
}

/// Mistura `b` sobre `a` com peso 0..1.
pub fn misturar_poses(a: &mut PoseLocal, b: &PoseLocal, peso: f32) {
    let peso = peso.clamp(0.0, 1.0);
    for (x, y) in a.nos.iter_mut().zip(&b.nos) {
        x.translation = x.translation.lerp(y.translation, peso);
        x.scale = x.scale.lerp(y.scale, peso);
        x.rotation = x.rotation.slerp(y.rotation, peso).normalize();
    }
    for (x, y) in a.pesos.iter_mut().zip(&b.pesos) {
        for (x, y) in x.iter_mut().zip(y) {
            *x += (y - *x) * peso;
        }
    }
}

/// Matrizes de pele de um esqueleto (global da junta × inversa de repouso), no espaço do modelo.
/// Esqueleto inexistente devolve vazio.
pub fn matrizes_de_pele(modelo: &Modelo, esqueleto: usize, pose: &PoseLocal) -> Vec<Mat4> {
    let Some(e) = modelo.esqueletos.get(esqueleto) else {
        return Vec::new();
    };
    let mut globais: Vec<Mat4> = Vec::with_capacity(modelo.nos.len());
    for (i, no) in modelo.nos.iter().enumerate() {
        let t = pose.nos.get(i).copied().unwrap_or(no.local);
        let rotacao = if t.rotation.length_squared() > 0.0 {
            t.rotation
        } else {
            Quat::IDENTITY
        };
        let local = Mat4::from_scale_rotation_translation(t.scale, rotacao, t.translation);
        let pai = no.pai.and_then(|p| globais.get(p as usize)).copied();
        globais.push(pai.map_or(local, |p| p * local));
    }
    e.juntas
        .iter()
        .zip(&e.inversas)
        .map(|(j, inv)| globais.get(*j as usize).copied().unwrap_or(Mat4::IDENTITY) * *inv)
        .collect()
}
