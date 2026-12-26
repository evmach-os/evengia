//! Batida por área: a lataria toma a forma do que ela atingiu.
//!
//! A face que bateu vira uma grade de colunas ao longo da pancada. Cada coluna sabe quanto falta para o obstáculo
//! tocá-la (um raio por coluna, de quem chama); um recuo `D` esmaga em cada uma `D − folga`. A chapa cede a
//! pressão quase constante, então a energia diz o volume esmagado, e o volume, o `D`: muro reto achata a frente
//! toda, poste abre uma vala, e a mesma energia entra mais fundo no poste.

use super::{
    Canal, ELASTICA, Estrago, Grupo, MapaSuperficie, PASSO_CONTROLE, Superficie, octaedro, soma_u8,
};
use glam::{Vec2, Vec3};
use materials::DeformacaoDef;
use std::sync::Arc;

/// Comprimento de uma dobra da chapa, m: a pressão de esmagamento é `limite × espessura / DOBRA`.
const DOBRA: f32 = 0.27;
/// Lado de uma coluna, m, e quantas por eixo no máximo.
const LADO: f32 = 0.16;
const MAX_COLUNAS: usize = 16;
/// Quanto a chapa vizinha é arrastada, por coluna de distância.
const ARRASTE: f32 = 0.55;
/// Zona que se dobra atrás da face, em múltiplos do recuo.
const ZONA: f32 = 2.4;
/// Quanto o capô sobe no meio da dobra, em fração do recuo.
const SOBE: f32 = 0.55;

/// Uma coluna da face atingida.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Coluna {
    /// Ponto mais avançado da lataria nela, no modelo em repouso já amassado.
    pub(super) ponto: Vec3,
    /// Profundidade desse ponto ao longo da pancada.
    s: f32,
    /// Alguma célula cai nela.
    pub(super) tem: bool,
}

/// A face que bateu, vista de frente.
pub(super) struct Face {
    direcao: Vec3,
    u: Vec3,
    v: Vec3,
    canto: Vec2,
    lado: Vec2,
    n: [usize; 2],
    pub(super) colunas: Vec<Coluna>,
}

impl Face {
    /// `direcao` é para onde a lataria é empurrada. `None` = não há superfície.
    /// `fora` são os grupos que já se soltaram.
    pub(super) fn nova(
        s: &Superficie,
        mapa: &MapaSuperficie,
        direcao: Vec3,
        fora: &[Grupo],
    ) -> Option<Self> {
        let d = direcao.try_normalize()?;
        // a vertical da face perto da vertical do modelo, para as colunas não girarem de uma batida para outra
        let ref_v = if d.y.abs() > 0.9 { Vec3::Z } else { Vec3::Y };
        let u = ref_v.cross(d).normalize();
        let v = d.cross(u);
        let no_plano = |p: Vec3| Vec2::new(p.dot(u), p.dot(v));
        let pontos: Vec<Vec3> = mapa
            .celulas
            .iter()
            .filter(|c| mapa.na_chapa(c.grupo) && !fora.contains(&c.grupo))
            .map(|c| c.centro + s.deslocamento(mapa, c.centro))
            .collect();
        let (mut a, mut b) = (Vec2::INFINITY, Vec2::NEG_INFINITY);
        for p in &pontos {
            (a, b) = (a.min(no_plano(*p)), b.max(no_plano(*p)));
        }
        if !(a.is_finite() && b.is_finite()) {
            return None;
        }
        let folga = mapa.grade.passo.max_element() * 0.5;
        let (a, b) = (a - folga, b + folga);
        let n = ((b - a) / LADO)
            .ceil()
            .clamp(Vec2::ONE, Vec2::splat(MAX_COLUNAS as f32));
        let mut f = Self {
            direcao: d,
            u,
            v,
            canto: a,
            lado: (b - a) / n,
            n: [n.x as usize, n.y as usize],
            colunas: Vec::new(),
        };
        f.colunas = vec![
            Coluna {
                ponto: Vec3::ZERO,
                s: f32::INFINITY,
                tem: false,
            };
            f.n[0] * f.n[1]
        ];
        for p in pontos {
            let k = f.coluna(p);
            let s = p.dot(d);
            if s < f.colunas[k].s {
                f.colunas[k] = Coluna {
                    ponto: p,
                    s,
                    tem: true,
                };
            }
        }
        Some(f)
    }

    fn lugar(&self, p: Vec3) -> Vec2 {
        (Vec2::new(p.dot(self.u), p.dot(self.v)) - self.canto) / self.lado
    }

    fn coluna(&self, p: Vec3) -> usize {
        let q = self.lugar(p).max(Vec2::ZERO);
        let (x, y) = (q.x as usize, q.y as usize);
        x.min(self.n[0] - 1) + self.n[0] * y.min(self.n[1] - 1)
    }

    /// Valor de coluna interpolado no ponto.
    fn em(&self, valores: &[f32], p: Vec3) -> f32 {
        let q = self.lugar(p) - 0.5;
        let c = q.floor();
        let f = q - c;
        let pega = |dx: f32, dy: f32| {
            let x = (c.x + dx).clamp(0.0, self.n[0] as f32 - 1.0) as usize;
            let y = (c.y + dy).clamp(0.0, self.n[1] as f32 - 1.0) as usize;
            valores[x + self.n[0] * y]
        };
        let a = pega(0.0, 0.0) * (1.0 - f.x) + pega(1.0, 0.0) * f.x;
        let b = pega(0.0, 1.0) * (1.0 - f.x) + pega(1.0, 1.0) * f.x;
        a * (1.0 - f.y) + b * f.y
    }

    /// Recuo de cada coluna para gastar `energia`, dada a folga de cada uma até o obstáculo (infinita = nada à
    /// frente). `maximo` é o fim de curso.
    fn recuos(&self, folgas: &[f32], energia: f32, pressao: f32, maximo: f32) -> Vec<f32> {
        let menor = folgas.iter().copied().fold(f32::INFINITY, f32::min);
        if !menor.is_finite() || pressao <= 0.0 {
            return vec![0.0; folgas.len()];
        }
        let area = self.lado.x * self.lado.y;
        let gasta = |d: f32| -> f32 {
            let v: f32 = folgas.iter().map(|f| (d - (f - menor)).max(0.0)).sum();
            v * area * pressao
        };
        let (mut a, mut b) = (0.0, maximo);
        if gasta(b) > energia {
            for _ in 0..24 {
                let m = 0.5 * (a + b);
                if gasta(m) > energia { b = m } else { a = m }
            }
        }
        let mut r: Vec<f32> = folgas.iter().map(|f| (b - (f - menor)).max(0.0)).collect();
        // a chapa é uma só: quem afunda arrasta os vizinhos, uma vez de ida e uma de volta em cada eixo
        let [nx, ny] = self.n;
        for y in 0..ny {
            for x in 1..nx {
                r[x + nx * y] = r[x + nx * y].max(r[x - 1 + nx * y] * ARRASTE);
            }
            for x in (0..nx - 1).rev() {
                r[x + nx * y] = r[x + nx * y].max(r[x + 1 + nx * y] * ARRASTE);
            }
        }
        for x in 0..nx {
            for y in 1..ny {
                r[x + nx * y] = r[x + nx * y].max(r[x + nx * (y - 1)] * ARRASTE);
            }
            for y in (0..ny - 1).rev() {
                r[x + nx * y] = r[x + nx * y].max(r[x + nx * (y + 1)] * ARRASTE);
            }
        }
        r
    }
}

impl Superficie {
    /// Esmaga a face contra um obstáculo. `folgas` acompanha `face.colunas`; `rodas` são centro e raio, que a
    /// chapa não pode invadir.
    pub(super) fn esmagar(
        &mut self,
        mapa: &MapaSuperficie,
        def: &DeformacaoDef,
        face: &Face,
        folgas: &[f32],
        rodas: &[(Vec3, f32)],
        energia: f32,
    ) -> Estrago {
        let mut saida = Estrago::default();
        let resistencia = def.limite * def.espessura;
        let plastica = (energia - ELASTICA * resistencia) * def.ductilidade.clamp(0.0, 1.0);
        if plastica.is_nan() || plastica <= 0.0 || resistencia <= 0.0 {
            return saida;
        }
        let d = face.direcao;
        let tamanho = mapa.controle.passo * Vec3::from_array(mapa.controle.n.map(f32::from));
        let curso = tamanho.dot(d.abs()) * def.esmagamento_max.clamp(0.0, 0.9);
        // só conta a coluna que tem lataria
        let folgas: Vec<f32> = folgas
            .iter()
            .zip(&face.colunas)
            .map(|(f, c)| if c.tem { *f } else { f32::INFINITY })
            .collect();
        let recuos = face.recuos(&folgas, plastica, resistencia / DOBRA, curso);
        let fundo = recuos.iter().copied().fold(0.0, f32::max);
        if fundo <= 0.0 {
            return saida;
        }
        self.energia += plastica;
        let frentes: Vec<f32> = {
            let maior = face
                .colunas
                .iter()
                .filter(|c| c.tem)
                .map(|c| c.s)
                .fold(f32::NEG_INFINITY, f32::max);
            face.colunas
                .iter()
                .map(|c| if c.tem { c.s } else { maior })
                .collect()
        };
        let passo = mapa.controle.passo.dot(d.abs());
        let teto = tamanho * def.esmagamento_max.clamp(0.0, 0.9);
        let velho = self.controle.clone();
        let onde = |k: usize| {
            let v = velho.get(k).copied().unwrap_or_default();
            Vec3::from_array(v.map(f32::from)) * PASSO_CONTROLE
        };
        let n = mapa.nos_de_controle();
        let nos = Arc::make_mut(&mut self.controle);
        nos.resize(n, [0; 3]);
        for (k, no) in nos.iter_mut().enumerate() {
            let antes = onde(k);
            let p = mapa.no_de_controle(k) + antes;
            let recuo = face.em(&recuos, p);
            if recuo <= 1e-4 {
                continue;
            }
            // atrás da face a dobra vai morrendo; o nó da grade à frente dela anda inteiro
            let zona = (recuo * ZONA).max(passo * 1.2);
            let x = ((p.dot(d) - face.em(&frentes, p)) / zona).max(0.0);
            if x >= 1.0 {
                continue;
            }
            let mut anda = d * (recuo * (1.0 - x));
            // o capô sobe no meio da zona dobrada: a chapa não some, vira onda. Abaixo dele nada sobe
            let altura = ((p.y - mapa.controle.origem.y) / tamanho.y).clamp(0.0, 1.0);
            let capo = ((altura - 0.38) / 0.17).clamp(0.0, 1.0);
            if d.y.abs() < 0.5 {
                anda.y += recuo * SOBE * 4.0 * x * (1.0 - x) * capo;
            }
            for (centro, raio) in rodas {
                // coluna da roda: para antes do pneu
                let lado = (p - *centro).dot(face.u).abs();
                let altura = (p - *centro).dot(face.v);
                let falta = (*centro - p).dot(d) - raio - 0.03;
                if lado < raio * 0.6 && altura < *raio && falta > -raio {
                    let sobra = falta.max(0.0);
                    let a = anda.dot(d);
                    if a > sobra {
                        anda -= d * (a - sobra);
                    }
                }
            }
            let depois = (antes + anda).clamp(-teto, teto);
            saida.fundo = saida.fundo.max((depois - antes).length());
            // o `as` satura em ±2 m
            *no = (depois / PASSO_CONTROLE)
                .round()
                .to_array()
                .map(|x| x as i16);
        }
        saida.raio =
            (recuos.iter().filter(|r| **r > 0.0).count() as f32 * face.lado.x * face.lado.y
                / std::f32::consts::PI)
                .sqrt();
        self.revisao_forma = self.revisao_forma.wrapping_add(1);
        let oct = octaedro(d);
        let deslocadas: Vec<Vec3> = mapa.celulas.iter().map(|c| c.centro).collect();
        for ((c, m), p) in self
            .celulas_mut(mapa)
            .iter_mut()
            .zip(&mapa.celulas)
            .zip(deslocadas)
        {
            if !mapa.na_chapa(m.grupo) {
                continue;
            }
            let recuo = face.em(&recuos, p);
            let atras = p.dot(d) - face.em(&frentes, p);
            // tinta riscada em quem encostou, já na batida leve
            let encosta = (1.0 - atras / 0.12).clamp(0.0, 1.0) * (-m.normal.dot(d)).max(0.0);
            if recuo > 0.002 && encosta > 0.0 {
                let k = &mut c.canais[Canal::Arranhao as usize];
                *k = soma_u8(*k, 255.0 * encosta * (0.35 + recuo * 4.0).min(1.0));
                c.direcao = oct;
            }
            let dobra = (1.0 - atras.max(0.0) / (recuo * ZONA).max(0.05)).clamp(0.0, 1.0);
            if dobra > 0.0 && recuo > 0.01 {
                c.vinco = soma_u8(c.vinco, 255.0 * dobra * (recuo / 0.25).min(1.0));
                c.direcao = oct;
            }
        }
        saida
    }
}
