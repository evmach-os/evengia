//! Troca da frente do modelo entre +Z (glTF) e -Z (engine).

use crate::{Modelo, Valores};
use glam::{Mat4, Quat, Vec3, Vec4};

/// Meia volta em Y de um ponto ou direção.
pub fn girar_vetor(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, -v.z)
}

/// A mesma rotação vista depois da meia volta.
pub fn girar_rotacao(q: Quat) -> Quat {
    Quat::from_xyzw(-q.x, q.y, -q.z, q.w)
}

/// A mesma transformação vista depois da meia volta.
pub fn girar_matriz(m: Mat4) -> Mat4 {
    let g = Mat4::from_diagonal(Vec4::new(-1.0, 1.0, -1.0, 1.0));
    g * m * g
}

impl Modelo {
    /// Vira o modelo 180° em Y. O giro entra em todos os espaços locais, e não só na raiz: vértices,
    /// formas, nós, inversas, clipes, luzes e limites. Assim nó sem giro continua sem giro, a malha de
    /// cada nó já olha para o lado certo e um objeto preso a um osso encaixa como no arquivo. Chamar
    /// duas vezes devolve o original.
    pub fn girar_frente(&mut self) {
        for m in &mut self.malhas {
            for p in m.niveis.iter_mut().flat_map(|n| &mut n.partes) {
                for v in p.posicoes.iter_mut().chain(&mut p.normais) {
                    *v = girar_vetor(*v);
                }
                for t in &mut p.tangentes {
                    *t = girar_vetor(t.truncate()).extend(t.w);
                }
                for f in &mut p.formas {
                    for v in f
                        .posicoes
                        .iter_mut()
                        .chain(&mut f.normais)
                        .chain(&mut f.tangentes)
                    {
                        *v = girar_vetor(*v);
                    }
                }
            }
            girar_caixa(&mut m.limites);
        }
        girar_caixa(&mut self.limites);
        for n in &mut self.nos {
            n.local.translation = girar_vetor(n.local.translation);
            n.local.rotation = girar_rotacao(n.local.rotation);
        }
        for i in self.esqueletos.iter_mut().flat_map(|e| &mut e.inversas) {
            *i = girar_matriz(*i);
        }
        for l in &mut self.luzes {
            l.direcao = girar_vetor(l.direcao);
        }
        for c in self.clipes.iter_mut().flat_map(|c| &mut c.canais) {
            match &mut c.valores {
                Valores::Translacao(v) => v.iter_mut().for_each(|x| *x = girar_vetor(*x)),
                Valores::Rotacao(v) => v.iter_mut().for_each(|x| *x = girar_rotacao(*x)),
                // a escala por eixo não muda com meia volta em Y
                Valores::Escala(_) | Valores::Pesos { .. } => {}
            }
        }
    }
}

fn girar_caixa(c: &mut sim_core::Aabb) {
    let (a, b) = (c.min, c.max);
    c.min = Vec3::new(-b.x, a.y, -b.z);
    c.max = Vec3::new(-a.x, b.y, -a.z);
}
