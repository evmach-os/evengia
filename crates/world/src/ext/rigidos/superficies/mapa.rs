//! Células de superfície de um modelo no espaço de repouso: quais existem, a área de cada uma e a que grupo
//! pertencem. Um só por arquivo de modelo, compartilhado pelas instâncias e pelo desenho.

use glam::Vec3;
use rayon::prelude::*;
use std::collections::BTreeMap;
use visual::Modelo;

/// Alvo de células da caixa inteira (16 × 8 × 24); só as que têm superfície existem.
const CELULAS: f32 = 3072.0;
/// Alvo de intervalos da grade de deformação: num carro, uns 25 cm de lado, para a frente achatar sem levar a
/// roda junto.
const INTERVALOS: f32 = 480.0;
/// Mais células que isto por eixo, só em peças muito finas.
const MAX_EIXO: u8 = 48;

/// Grupo de um vértice: células iguais de grupos diferentes são distintas (a mão junto do quadril, a roda
/// dentro do para-lama). 0 = carroceria; senão, índice do nó + 1: o osso dominante, a roda ou a parte solta.
pub type Grupo = u16;

/// Grade regular sobre a caixa do modelo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Grade {
    /// Canto de menor coordenada.
    pub origem: Vec3,
    /// Tamanho de um intervalo, m.
    pub passo: Vec3,
    /// Intervalos por eixo.
    pub n: [u8; 3],
}

impl Grade {
    fn nova(min: Vec3, max: Vec3, alvo: f32, limites: (u8, u8)) -> Self {
        let l = (max - min).max(Vec3::splat(1e-3));
        let lado = (l.element_product() / alvo).cbrt();
        let n = (l / lado)
            .round()
            .clamp(Vec3::splat(limites.0.into()), Vec3::splat(limites.1.into()));
        Self {
            origem: min,
            passo: l / n,
            n: [n.x as u8, n.y as u8, n.z as u8],
        }
    }

    /// Intervalo que contém o ponto; de fora, o mais perto.
    pub fn intervalo(&self, p: Vec3) -> [u8; 3] {
        let q = ((p - self.origem) / self.passo).floor();
        let f = |x: f32, n: u8| x.clamp(0.0, f32::from(n) - 1.0) as u8;
        [f(q.x, self.n[0]), f(q.y, self.n[1]), f(q.z, self.n[2])]
    }

    fn linear(&self, c: [u8; 3]) -> u32 {
        let [x, y, z] = c.map(u32::from);
        x + u32::from(self.n[0]) * (y + u32::from(self.n[1]) * z)
    }
}

/// Uma célula de superfície.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Celula {
    /// Posição média da superfície, no espaço do modelo em repouso.
    pub centro: Vec3,
    /// Normal média.
    pub normal: Vec3,
    /// Área da superfície dentro dela, m².
    pub area: f32,
    /// Grupo.
    pub grupo: Grupo,
}

/// Mapa de um modelo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapaSuperficie {
    /// Grade das células.
    pub grade: Grade,
    /// Grade de controle da deformação: um nó em cada canto de intervalo (`n + 1` por eixo).
    pub controle: Grade,
    /// `grupo << 16 | célula`, em ordem: a posição na lista é o índice da célula.
    chaves: Vec<u32>,
    /// Células, na ordem das chaves.
    pub celulas: Vec<Celula>,
    /// Grupo de cada nó sem pele (nós com pele usam o osso dominante).
    grupos: Vec<Grupo>,
    /// Grupos de partes soltas: amassam junto com a carroceria, presas ou não. As rodas não.
    partes: Vec<Grupo>,
}

impl MapaSuperficie {
    /// Mede a superfície visível do nível mais fino. `separados` são os nós das rodas e das partes soltas.
    pub fn novo(m: &Modelo, separados: &[u32]) -> Self {
        let mut grupos: Vec<Grupo> = Vec::with_capacity(m.nos.len());
        for (k, no) in m.nos.iter().enumerate() {
            let do_pai = no
                .pai
                .and_then(|p| grupos.get(p as usize))
                .copied()
                .unwrap_or(0);
            grupos.push(if separados.contains(&(k as u32)) {
                k as Grupo + 1
            } else {
                do_pai
            });
        }
        let mut s = Self {
            grade: Grade::nova(m.limites.min, m.limites.max, CELULAS, (1, MAX_EIXO)),
            controle: Grade::nova(m.limites.min, m.limites.max, INTERVALOS, (1, 15)),
            grupos,
            ..Self::default()
        };
        let lado = s.grade.passo.min_element().max(1e-3);
        let globais = super::super::animacao::globais(m, &visual::PoseLocal::repouso(m));
        let mut soma: BTreeMap<u32, (Vec3, Vec3, f32)> = BTreeMap::new();
        for (k, (no, g)) in m.nos.iter().zip(&globais).enumerate() {
            if no.e_colisor() {
                continue;
            }
            let Some(nivel) = no
                .malha
                .and_then(|i| m.malhas.get(i as usize))
                .and_then(|x| x.niveis.first())
            else {
                continue;
            };
            for parte in &nivel.partes {
                for t in parte.indices.as_chunks::<3>().0 {
                    let i = [t[0] as usize, t[1] as usize, t[2] as usize];
                    let Some(p) = i
                        .iter()
                        .map(|i| parte.posicoes.get(*i).map(|p| g.transform_point3(*p)))
                        .collect::<Option<Vec<Vec3>>>()
                    else {
                        continue;
                    };
                    let normal = (p[1] - p[0]).cross(p[2] - p[0]);
                    let area = normal.length() * 0.5;
                    if !(area > 0.0 && area.is_finite()) {
                        continue;
                    }
                    let grupo = s.grupo(m, k, parte, i[0]);
                    // amostras no triângulo, a meia célula umas das outras
                    let maior = (p[1] - p[0])
                        .length()
                        .max((p[2] - p[1]).length())
                        .max((p[0] - p[2]).length());
                    let n = (maior / (lado * 0.5)).ceil().clamp(1.0, 64.0) as u32;
                    let fatia = area / (n * n) as f32;
                    for a in 0..n {
                        for b in 0..(2 * (n - a) - 1) {
                            // centros dos n² triângulos menores
                            let (u, v) = (a as f32, (b / 2) as f32);
                            let c = if b % 2 == 0 { 1.0 / 3.0 } else { 2.0 / 3.0 };
                            let (u, v) = ((u + c) / n as f32, (v + c) / n as f32);
                            let q = p[0] + (p[1] - p[0]) * u + (p[2] - p[0]) * v;
                            let chave = s.chave(q, grupo);
                            let e = soma.entry(chave).or_default();
                            e.0 += q * fatia;
                            e.1 += normal.normalize_or_zero() * fatia;
                            e.2 += fatia;
                        }
                    }
                }
            }
        }
        for (k, (p, n, a)) in soma {
            s.chaves.push(k);
            s.celulas.push(Celula {
                centro: p / a,
                normal: n.normalize_or(Vec3::Y),
                area: a,
                grupo: (k >> 16) as Grupo,
            });
        }
        s
    }

    fn chave(&self, p: Vec3, grupo: Grupo) -> u32 {
        u32::from(grupo) << 16 | self.grade.linear(self.grade.intervalo(p))
    }

    fn grupo(&self, m: &Modelo, no: usize, parte: &visual::Parte, vertice: usize) -> Grupo {
        let osso = || {
            let e = m.esqueletos.get(m.nos[no].esqueleto? as usize)?;
            let (j, w) = (parte.juntas.get(vertice)?, parte.pesos.get(vertice)?);
            let w = w.to_array();
            // empate: a primeira
            let k = (0..4).fold(0, |a, b| if w[b] > w[a] { b } else { a });
            Some(*e.juntas.get(j[k] as usize)? as Grupo + 1)
        };
        osso().unwrap_or_else(|| self.grupos.get(no).copied().unwrap_or(0))
    }

    /// Diz quais dos nós separados são partes da lataria.
    pub fn com_partes(mut self, nos: &[u32]) -> Self {
        self.partes = nos.iter().map(|k| *k as Grupo + 1).collect();
        self
    }

    /// O grupo é de chapa: a grade de deformação o move.
    pub fn na_chapa(&self, g: Grupo) -> bool {
        g == 0 || self.partes.contains(&g)
    }

    /// Grupo de um nó sem pele.
    pub fn grupo_do_no(&self, no: usize) -> Grupo {
        self.grupos.get(no).copied().unwrap_or(0)
    }

    /// Índice da célula de um ponto do modelo em repouso; sem ela, a mais perto do grupo.
    pub fn celula(&self, p: Vec3, grupo: Grupo) -> Option<u32> {
        if let Ok(k) = self.chaves.binary_search(&self.chave(p, grupo)) {
            return Some(k as u32);
        }
        let (mut a, mut b) = self.faixa(grupo);
        if a == b {
            // osso que só aparece misturado a outros
            (a, b) = (0, self.celulas.len());
        }
        (a..b)
            .min_by(|x, y| {
                let d = |k: usize| self.celulas[k].centro.distance_squared(p);
                d(*x).total_cmp(&d(*y))
            })
            .map(|k| k as u32)
    }

    /// Faixa das células de um grupo.
    pub(super) fn faixa(&self, grupo: Grupo) -> (usize, usize) {
        let g = u32::from(grupo);
        (
            self.chaves.partition_point(|k| k >> 16 < g),
            self.chaves.partition_point(|k| k >> 16 <= g),
        )
    }

    /// Célula de cada vértice de uma parte desenhada no nó `no`, para o render pôr no vértice. Vazio = o
    /// modelo não tem superfície.
    pub fn celulas_dos_vertices(&self, m: &Modelo, no: usize, parte: &visual::Parte) -> Vec<u32> {
        let g = super::super::animacao::globais(m, &visual::PoseLocal::repouso(m))
            .get(no)
            .copied()
            .unwrap_or_default();
        parte
            .posicoes
            .par_iter()
            .enumerate()
            .map(|(i, p)| self.celula(g.transform_point3(*p), self.grupo(m, no, parte, i)))
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// Quanto um ponto do modelo em repouso saiu do lugar.
    pub fn deslocamento(&self, controle: &[[i16; 3]], p: Vec3) -> Vec3 {
        if controle.is_empty() {
            return Vec3::ZERO;
        }
        let g = &self.controle;
        let c = g.intervalo(p);
        let canto = g.origem + g.passo * Vec3::from_array(c.map(f32::from));
        let f = ((p - canto) / g.passo).clamp(Vec3::ZERO, Vec3::ONE);
        let [nx, ny, _] = g.n.map(|n| n as usize + 1);
        let mut d = Vec3::ZERO;
        for k in 0..8usize {
            let lado = [k & 1, k >> 1 & 1, k >> 2];
            let peso: f32 = (0..3)
                .map(|e| if lado[e] == 1 { f[e] } else { 1.0 - f[e] })
                .product();
            let i = [0, 1, 2].map(|e| c[e] as usize + lado[e]);
            if let Some(v) = controle.get(i[0] + nx * (i[1] + ny * i[2])) {
                d += Vec3::from_array(v.map(f32::from)) * (super::PASSO_CONTROLE * peso);
            }
        }
        d
    }

    /// Medida da caixa do modelo, m.
    pub fn tamanho(&self) -> Vec3 {
        self.controle.passo * Vec3::from_array(self.controle.n.map(f32::from))
    }

    /// Nós da grade de controle.
    pub fn nos_de_controle(&self) -> usize {
        self.controle
            .n
            .iter()
            .map(|n| *n as usize + 1)
            .product::<usize>()
    }

    /// Posição de repouso de um nó de controle (ordem x, depois y, depois z).
    pub fn no_de_controle(&self, k: usize) -> Vec3 {
        let [x, y, _] = self.controle.n.map(|n| n as usize + 1);
        self.controle.origem
            + self.controle.passo
                * Vec3::new((k % x) as f32, (k / x % y) as f32, (k / (x * y)) as f32)
    }
}
