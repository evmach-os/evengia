//! Mata por área: onde fica cada árvore de cenário de um pedaço de mundo, por semente.
//!
//! Só decide lugar, espécie, idade, giro e tamanho; o desenho e o corpo dos troncos ficam com quem usa. O
//! plantio depende só dos parâmetros e do que há em volta ([`Arredores`]): o mesmo pedido dá a mesma mata.
//!
//! - grupos e clareiras saem de um ruído de `escala` metros; na beira dos grupos ficam as mais novas;
//! - a mata cai com a inclinação do chão e some onde ele passa do limite;
//! - cada espécie tem a faixa de altitude e a umidade em que vive; perto da água é mais úmido.

use crate::GenError;
use crate::noise::{Noise, NoiseBasis, Octaves};
use crate::tree::{TreeParams, TreeSpecies};
use glam::{Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::collections::BTreeMap;

/// Teto de árvores por hectare no miolo dos grupos.
pub const DENSIDADE_MAX: f32 = 400.0;

/// Teto de arbustos por hectare no miolo dos grupos.
pub const ARBUSTOS_MAX: f32 = 1500.0;

/// Teto de plantas de uma mata, com o sub-bosque.
pub const ARVORES_MAX: usize = 200_000;

/// Até onde a água deixa o chão mais úmido, m.
const ALCANCE_DA_AGUA: f32 = 90.0;

/// Onde uma espécie vive e com que idades aparece.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EspecieDaMata {
    /// Espécie.
    pub especie: TreeSpecies,
    /// Quanto dela em relação às outras.
    pub peso: f32,
    /// Altitude mais baixa e mais alta, m.
    pub altitude: [f32; 2],
    /// Umidade de que mais gosta, 0..1.
    pub umidade: f32,
    /// Idades, anos, da mais nova para a mais velha. Cada uma é uma forma a mais na memória.
    pub idades: Vec<f32>,
}

impl Default for EspecieDaMata {
    fn default() -> Self {
        Self {
            especie: TreeSpecies::Carvalho,
            peso: 1.0,
            altitude: [-1.0e4, 1.0e4],
            umidade: 0.5,
            idades: vec![5.0, 12.0],
        }
    }
}

/// Círculo sem árvores, em coordenadas do mundo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Livre {
    /// Centro (x, z), m.
    pub centro: [f32; 2],
    /// Raio, m.
    pub raio: f32,
}

/// Entidades da cena que a mata contorna.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evitar {
    /// Etiqueta das entidades.
    pub tag: String,
    /// Distância que fica livre em volta da forma delas (em volta do ponto, nas que não têm contorno), m.
    pub folga: f32,
}

/// Arbustos embaixo das árvores.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubBosque {
    /// Arbustos por hectare no miolo dos grupos; 0 = sem sub-bosque.
    pub densidade: f32,
    /// Espécies (vazio = samambaia, azaleia e aveleira).
    pub especies: Vec<EspecieDaMata>,
}

impl SubBosque {
    fn escolhidas(&self) -> Vec<EspecieDaMata> {
        if self.densidade <= 0.0 || !self.especies.is_empty() {
            return self.especies.clone();
        }
        let e = |especie, umidade, peso, idades: [f32; 2]| EspecieDaMata {
            especie,
            umidade,
            peso,
            idades: idades.to_vec(),
            ..EspecieDaMata::default()
        };
        vec![
            e(TreeSpecies::Samambaia, 0.7, 2.0, [2.0, 6.0]),
            e(TreeSpecies::Azaleia, 0.5, 0.8, [4.0, 12.0]),
            e(TreeSpecies::Aveleira, 0.4, 0.6, [3.0, 7.0]),
        ]
    }
}

/// Parâmetros do gerador `mata`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MataParams {
    /// Versão do formato.
    pub versao: u32,
    /// Semente.
    pub seed: u64,
    /// Lados do retângulo (x, z) em volta da entidade, m. Vale sem `contorno`.
    pub tamanho: [f32; 2],
    /// Contorno (x, z) em volta da entidade, m.
    pub contorno: Vec<[f32; 2]>,
    /// Árvores por hectare no miolo dos grupos.
    pub densidade: f32,
    /// Tamanho dos grupos e das clareiras, m.
    pub escala: f32,
    /// Parte da área aberta, 0..1.
    pub clareiras: f32,
    /// Mudas por árvore crescida, na beira dos grupos e embaixo deles.
    pub mudas: f32,
    /// Inclinação do chão, graus: até a primeira a mata é cheia, a partir da segunda não há nenhuma.
    pub inclinacao: [f32; 2],
    /// Umidade longe da água, 0..1.
    pub umidade: f32,
    /// Espécies (vazio = carvalho, bétula e pinheiro).
    pub especies: Vec<EspecieDaMata>,
    /// Formas diferentes de cada espécie e idade.
    pub formas: u32,
    /// Espaçamento usado para montar as árvores, m (o da `arvore`).
    pub espacamento: f32,
    /// Círculos sem árvores.
    pub livres: Vec<Livre>,
    /// O que a mata contorna.
    pub evitar: Vec<Evitar>,
    /// Arbustos embaixo das árvores. Sem isto a mata não tem nenhum, e com ele as árvores são as mesmas.
    pub sub_bosque: SubBosque,
    /// Os troncos perto de quem se move seguram corpos e câmera.
    pub colisor: bool,
}

impl Default for MataParams {
    fn default() -> Self {
        Self {
            versao: crate::GENERATOR_FORMAT_VERSION,
            seed: 1,
            tamanho: [100.0, 100.0],
            contorno: Vec::new(),
            densidade: 110.0,
            escala: 90.0,
            clareiras: 0.4,
            mudas: 0.3,
            inclinacao: [18.0, 38.0],
            umidade: 0.4,
            especies: Vec::new(),
            formas: 2,
            espacamento: 0.2,
            livres: Vec::new(),
            evitar: Vec::new(),
            sub_bosque: SubBosque::default(),
            colisor: true,
        }
    }
}

impl MataParams {
    /// Espécies pedidas, ou as três de costume.
    fn escolhidas(&self) -> Vec<EspecieDaMata> {
        if !self.especies.is_empty() {
            return self.especies.clone();
        }
        let e = |especie, umidade, idades: [f32; 3]| EspecieDaMata {
            especie,
            umidade,
            idades: idades.to_vec(),
            ..EspecieDaMata::default()
        };
        vec![
            e(TreeSpecies::Carvalho, 0.5, [5.0, 12.0, 18.0]),
            e(TreeSpecies::Betula, 0.75, [4.0, 9.0, 14.0]),
            e(TreeSpecies::Pinheiro, 0.3, [5.0, 12.0, 18.0]),
        ]
    }

    /// Confere os valores.
    pub fn validar(&self) -> Result<(), GenError> {
        let ruim = |m: String| Err(GenError::InvalidParam(format!("mata: {m}")));
        let numeros = [
            self.tamanho[0],
            self.tamanho[1],
            self.densidade,
            self.escala,
            self.clareiras,
            self.mudas,
            self.inclinacao[0],
            self.inclinacao[1],
            self.umidade,
            self.espacamento,
            self.sub_bosque.densidade,
        ];
        if numeros.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return ruim("os números precisam ser zero ou mais".into());
        }
        if self.densidade > DENSIDADE_MAX {
            return ruim(format!("densidade acima de {DENSIDADE_MAX} por hectare"));
        }
        if self.sub_bosque.densidade > ARBUSTOS_MAX {
            return ruim(format!("sub_bosque acima de {ARBUSTOS_MAX} por hectare"));
        }
        if !self.contorno.is_empty() && self.contorno.len() < 3 {
            return ruim("o contorno precisa de três pontos ou mais".into());
        }
        if let Some(e) = self.escolhidas().iter().find(|e| e.especie.arbusto()) {
            return ruim(format!("{:?} é arbusto: vai em `sub_bosque`", e.especie));
        }
        let baixas = self.sub_bosque.escolhidas();
        if let Some(e) = baixas.iter().find(|e| !e.especie.arbusto()) {
            return ruim(format!("{:?} não é arbusto: vai em `especies`", e.especie));
        }
        for e in self.escolhidas().into_iter().chain(baixas) {
            if e.especie == TreeSpecies::Coqueiro {
                return ruim("o coqueiro ainda não entra na mata: use `arvore_cenario`".into());
            }
            if e.idades.is_empty() || e.idades.iter().any(|i| !(0.5..=200.0).contains(i)) {
                return ruim(format!(
                    "{:?} precisa de idades de 0,5 a 200 anos",
                    e.especie
                ));
            }
        }
        Ok(())
    }
}

/// Chão num ponto.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chao {
    /// Altura, m.
    pub altura: f32,
    /// Inclinação, graus.
    pub inclinacao: f32,
}

/// Traço grosso no plano: um trecho de rio, um lado de contorno ou um ponto.
#[derive(Clone, Copy, Debug)]
struct Traco {
    a: Vec2,
    b: Vec2,
    raio: f32,
}

impl Traco {
    fn distancia(&self, p: Vec2) -> f32 {
        let d = self.b - self.a;
        let t = ((p - self.a).dot(d) / d.length_squared().max(1e-9)).clamp(0.0, 1.0);
        p.distance(self.a + d * t) - self.raio
    }
}

/// Lado das células de [`Formas`], m.
const CASA: f32 = 32.0;

/// Formas no plano, com busca por perto.
#[derive(Clone, Debug, Default)]
pub struct Formas {
    tracos: Vec<Traco>,
    casas: BTreeMap<(i32, i32), Vec<u32>>,
    poligonos: Vec<(Vec2, Vec2, Vec<Vec2>)>,
}

fn dentro(p: Vec2, c: &[Vec2]) -> bool {
    let mut d = false;
    for k in 0..c.len() {
        let (a, b) = (c[k], c[(k + 1) % c.len()]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            d = !d;
        }
    }
    d
}

impl Formas {
    fn traco(&mut self, t: Traco, alcance: f32) {
        let r = Vec2::splat(t.raio + alcance);
        let (lo, hi) = (t.a.min(t.b) - r, t.a.max(t.b) + r);
        let k = self.tracos.len() as u32;
        let casa = |v: f32| (v / CASA).floor() as i32;
        for z in casa(lo.y)..=casa(hi.y) {
            for x in casa(lo.x)..=casa(hi.x) {
                self.casas.entry((x, z)).or_default().push(k);
            }
        }
        self.tracos.push(t);
    }

    /// Linha com meia largura por ponto, achada até `alcance` metros além dela.
    pub fn linha(&mut self, pontos: &[Vec2], meia: impl Fn(usize) -> f32, alcance: f32) {
        if let [a] = pontos {
            let raio = meia(0);
            self.traco(Traco { a: *a, b: *a, raio }, alcance);
        }
        for (k, w) in pontos.windows(2).enumerate() {
            let (a, b) = (w[0], w[1]);
            let raio = meia(k).max(meia(k + 1));
            self.traco(Traco { a, b, raio }, alcance);
        }
    }

    /// Área cheia, com `folga` metros em volta, achada até `alcance` metros além dela.
    pub fn area(&mut self, contorno: &[Vec2], folga: f32, alcance: f32) {
        let mut c = contorno.to_vec();
        c.extend(contorno.first());
        self.linha(&c, |_| folga, alcance);
        let caixa = |f: fn(Vec2, Vec2) -> Vec2, v| contorno.iter().copied().fold(Vec2::splat(v), f);
        self.poligonos.push((
            caixa(Vec2::min, f32::INFINITY),
            caixa(Vec2::max, f32::NEG_INFINITY),
            contorno.to_vec(),
        ));
    }

    /// Quantos traços há.
    pub fn quantas(&self) -> usize {
        self.tracos.len()
    }

    /// Distância até a forma mais perto, m: zero ou menos por dentro, infinita sem nenhuma por perto.
    pub fn distancia(&self, p: Vec2) -> f32 {
        let casa = ((p.x / CASA).floor() as i32, (p.y / CASA).floor() as i32);
        let perto = self.casas.get(&casa).into_iter().flatten();
        let d = perto
            .map(|&k| self.tracos[k as usize].distancia(p))
            .fold(f32::INFINITY, f32::min);
        let cheio = self
            .poligonos
            .iter()
            .any(|(lo, hi, c)| p.cmpge(*lo).all() && p.cmple(*hi).all() && dentro(p, c));
        if cheio { d.min(0.0) } else { d }
    }
}

/// O que há no lugar da mata.
#[derive(Clone, Debug, Default)]
pub struct Arredores {
    /// Onde não nasce árvore, já com a folga.
    pub evita: Formas,
    /// Água que deixa o chão úmido.
    pub agua: Formas,
}

impl Arredores {
    /// Alcance com que a água deve ser posta em [`Self::agua`], m.
    pub const ALCANCE_DA_AGUA: f32 = ALCANCE_DA_AGUA;
}

/// Árvore da mata.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArvoreDaMata {
    /// Pé, m.
    pub pe: Vec3,
    /// Giro em volta do tronco, rad.
    pub giro: f32,
    /// Tamanho em relação à forma.
    pub escala: f32,
    /// Forma, em [`Mata::formas`].
    pub forma: u16,
}

/// Mata plantada.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mata {
    /// Formas usadas: cada árvore é uma delas, girada e escalada.
    pub formas: Vec<TreeParams>,
    /// Árvores, na ordem do plantio.
    pub arvores: Vec<ArvoreDaMata>,
}

fn degrau(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 0..1 em volta de uma faixa, com as beiras suaves.
fn na_faixa(x: f32, [lo, hi]: [f32; 2]) -> f32 {
    let beira = ((hi - lo) * 0.15).clamp(1.0, 40.0);
    degrau(lo - beira, lo + beira, x) * (1.0 - degrau(hi - beira, hi + beira, x))
}

/// Planta a mata em volta de `centro`. `chao` devolve `None` onde não há chão.
pub fn plantar(
    p: &MataParams,
    centro: Vec3,
    chao: impl Fn(f32, f32) -> Option<Chao> + Sync,
    em_volta: &Arredores,
) -> Result<Mata, GenError> {
    p.validar()?;
    let (arvoredo, baixas) = (p.escolhidas(), p.sub_bosque.escolhidas());
    let sementes = p.formas.clamp(1, 8);
    let mut formas = Vec::new();
    // primeira forma de cada espécie
    let mut primeira = Vec::new();
    for e in arvoredo.iter().chain(&baixas) {
        primeira.push(formas.len());
        for &idade_anos in &e.idades {
            for s in 0..sementes {
                formas.push(TreeParams {
                    especie: e.especie,
                    idade_anos,
                    seed: u64::from(s) + 1,
                    // o do arbusto sai do tamanho dele
                    espacamento: if e.especie.arbusto() {
                        0.0
                    } else {
                        p.espacamento
                    },
                    folhas_por_ponta: 1,
                    ..TreeParams::default()
                });
            }
        }
    }
    if formas.len() > usize::from(u16::MAX) {
        return Err(GenError::InvalidParam("mata: formas demais".into()));
    }
    if p.densidade <= 0.0 && baixas.is_empty() {
        return Ok(Mata::default());
    }
    let meio = Vec2::new(centro.x, centro.z);
    let contorno: Vec<Vec2> = if p.contorno.is_empty() {
        let [x, z] = p.tamanho.map(|v| v * 0.5);
        [(-x, -z), (x, -z), (x, z), (-x, z)]
            .map(|(x, z)| meio + Vec2::new(x, z))
            .to_vec()
    } else {
        (p.contorno.iter())
            .map(|c| meio + Vec2::from_array(*c))
            .collect()
    };
    let (lo, hi) = contorno.iter().fold(
        (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
        |(lo, hi), c| (lo.min(*c), hi.max(*c)),
    );
    let ruido = |k: u64| Noise::new(p.seed.wrapping_mul(31).wrapping_add(k));
    let (grupos, manchas, idades, casa_de) = (ruido(1), ruido(2), ruido(3), ruido(4));
    let macio = Octaves {
        octaves: 4,
        ..Octaves::default()
    };
    // do ruído à parte da área: os extremos quase não aparecem
    let abre = (p.clareiras.clamp(0.0, 1.0) - 0.5) * 0.9;
    let escala = p.escala.max(5.0);
    let casa = 100.0 / p.densidade.max(1e-3).sqrt();
    let casa_baixa = 100.0 / p.sub_bosque.densidade.max(1e-3).sqrt();
    // a segunda passada é das mudas, numa grade mais fina
    // e a terceira, a do sub-bosque; cada uma tem os próprios sorteios
    let tem = |sim: bool, quantas: f32| if sim { quantas } else { 0.0 };
    let passadas = [
        (casa, tem(p.densidade > 0.0, 1.0), 0u64),
        (
            casa * 0.72,
            tem(p.densidade > 0.0, p.mudas.min(1.0) * 0.52),
            1,
        ),
        (casa_baixa, tem(p.sub_bosque.densidade > 0.0, 1.0), 2),
    ];
    let mut arvores: Vec<ArvoreDaMata> = Vec::new();
    for (lado, quantas, passada) in passadas {
        if quantas <= 0.0 {
            continue;
        }
        let (especies, primeira) = if passada == 2 {
            (&baixas, &primeira[arvoredo.len()..])
        } else {
            (&arvoredo, &primeira[..arvoredo.len()])
        };
        let n = ((hi - lo) / lado).ceil().max(Vec2::ONE);
        if n.x * n.y > 4.0e6 {
            return Err(GenError::InvalidParam("mata: área grande demais".into()));
        }
        let linhas: Vec<Vec<ArvoreDaMata>> = (0..n.y as u32)
            .into_par_iter()
            .map(|iz| {
                let mut out = Vec::new();
                for ix in 0..n.x as u32 {
                    let mut g = DetRng::new(p.seed ^ (passada << 60))
                        .fork(u64::from(iz) << 32 | u64::from(ix));
                    let q = lo
                        + Vec2::new(
                            ix as f32 + 0.5 + g.range_f32(-0.4, 0.4),
                            iz as f32 + 0.5 + g.range_f32(-0.4, 0.4),
                        ) * lado;
                    let sorte = g.next_f32();
                    let grupo = grupos.fbm2(NoiseBasis::Simplex, q / escala, &macio);
                    // a beira do grupo é larga: a mata rareia, não termina numa linha
                    let cheio = degrau(abre - 0.1, abre + 0.1, grupo);
                    let sozinha = 0.035;
                    let mancha = manchas.simplex2(q.x / 17.0, q.y / 17.0) * 0.5 + 0.5;
                    let mut quer = (cheio * (0.62 + 0.38 * mancha)).max(sozinha) * quantas;
                    if passada == 1 {
                        // mudas: mais na beira do que na sombra das grandes
                        quer *= 0.35 + 2.6 * cheio * (1.0 - cheio);
                    }
                    if sorte >= quer || !dentro(q, &contorno) || em_volta.evita.distancia(q) <= 0.0
                    {
                        continue;
                    }
                    if p.livres
                        .iter()
                        .any(|l| q.distance(Vec2::from_array(l.centro)) < l.raio)
                    {
                        continue;
                    }
                    let Some(c) = chao(q.x, q.y) else {
                        continue;
                    };
                    let plano = 1.0 - degrau(p.inclinacao[0], p.inclinacao[1], c.inclinacao);
                    if plano <= 0.0 || sorte >= quer * plano {
                        continue;
                    }
                    let d = em_volta.agua.distancia(q).max(0.0);
                    let umido = (p.umidade
                        + 0.55 * (1.0 - degrau(5.0, ALCANCE_DA_AGUA, d))
                        + 0.18 * casa_de.simplex2(q.x / 140.0 + 9.0, q.y / 140.0))
                    .clamp(0.0, 1.0);
                    let pesos: Vec<f32> = especies
                        .iter()
                        .enumerate()
                        .map(|(k, e)| {
                            // cada espécie domina em manchas próprias
                            let n = casa_de.simplex2(q.x / 70.0 + 37.0 * k as f32, q.y / 70.0);
                            let gosto = (umido - e.umidade) / 0.28;
                            e.peso.max(0.0)
                                * na_faixa(c.altura, e.altitude)
                                * (-gosto * gosto).exp().max(0.02)
                                * (1.6 * n).exp()
                        })
                        .collect();
                    let soma: f32 = pesos.iter().sum();
                    // no fim da faixa de altitude de todas a mata acaba aos poucos
                    let vive = especies
                        .iter()
                        .map(|e| na_faixa(c.altura, e.altitude))
                        .fold(0.0, f32::max);
                    if soma <= 1e-6 || sorte >= quer * plano * vive {
                        continue;
                    }
                    let mut x = g.next_f32() * soma;
                    let k = pesos
                        .iter()
                        .position(|w| {
                            x -= w;
                            x <= 0.0
                        })
                        .unwrap_or(pesos.len() - 1);
                    let quantas_idades = especies[k].idades.len();
                    let idade = if passada == 1 {
                        0
                    } else {
                        // trechos mais velhos e mais novos; na beira e no alto, menores
                        let v = idades.simplex2(q.x / 60.0, q.y / 60.0) * 0.3
                            + 0.25
                            + 0.45 * cheio
                            + g.range_f32(-0.3, 0.3);
                        ((v.clamp(0.0, 0.999)) * quantas_idades as f32) as usize
                    };
                    let forma =
                        primeira[k] + idade * sementes as usize + g.below(sementes) as usize;
                    let escala = g.range_f32(0.85, 1.3);
                    out.push(ArvoreDaMata {
                        // no barranco o lado de baixo do tronco não fica no ar
                        pe: Vec3::new(q.x, c.altura - 0.12 * c.inclinacao.to_radians().tan(), q.y),
                        giro: g.range_f32(0.0, std::f32::consts::TAU),
                        escala,
                        forma: forma as u16,
                    });
                }
                out
            })
            .collect();
        arvores.extend(linhas.into_iter().flatten());
    }
    if arvores.len() > ARVORES_MAX {
        return Err(GenError::InvalidParam(format!(
            "mata: {} plantas, o teto é {ARVORES_MAX}: divida a área ou baixe a densidade",
            arvores.len()
        )));
    }
    Ok(Mata { formas, arvores })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plano(_: f32, _: f32) -> Option<Chao> {
        Some(Chao {
            altura: 10.0,
            inclinacao: 0.0,
        })
    }

    fn grande() -> MataParams {
        MataParams {
            tamanho: [600.0, 600.0],
            ..MataParams::default()
        }
    }

    #[test]
    fn mesma_semente_mesma_mata() {
        let p = grande();
        let a = plantar(&p, Vec3::ZERO, plano, &Arredores::default()).expect("mata");
        let b = plantar(&p, Vec3::ZERO, plano, &Arredores::default()).expect("mata");
        assert_eq!(a, b);
        let outra = MataParams { seed: 2, ..p };
        let c = plantar(&outra, Vec3::ZERO, plano, &Arredores::default()).expect("mata");
        assert_ne!(a.arvores, c.arvores);
        // 36 ha: nem deserto nem a densidade do miolo em toda parte
        println!("{} árvores", a.arvores.len());
        assert!(
            (900..3600).contains(&a.arvores.len()),
            "{}",
            a.arvores.len()
        );
    }

    /// O sub-bosque é só somado: as árvores de uma mata já aprovada não saem do lugar.
    #[test]
    fn sub_bosque_nao_muda_as_arvores() {
        let sem = plantar(&grande(), Vec3::ZERO, plano, &Arredores::default()).expect("mata");
        let p = MataParams {
            sub_bosque: SubBosque {
                densidade: 300.0,
                especies: Vec::new(),
            },
            ..grande()
        };
        let com = plantar(&p, Vec3::ZERO, plano, &Arredores::default()).expect("mata");
        let (n, f) = (sem.arvores.len(), sem.formas.len());
        assert_eq!(sem.arvores[..], com.arvores[..n]);
        assert_eq!(sem.formas[..], com.formas[..f]);
        assert!(sem.formas.iter().all(|t| !t.especie.arbusto()));
        let baixas = &com.arvores[n..];
        assert!(baixas.len() > n, "{} arbustos", baixas.len());
        assert!(
            (baixas.iter()).all(|a| com.formas[usize::from(a.forma)].especie.arbusto()),
            "árvore no sub-bosque"
        );
        let trocada = MataParams {
            especies: vec![EspecieDaMata {
                especie: TreeSpecies::Buxo,
                ..EspecieDaMata::default()
            }],
            ..grande()
        };
        assert!(trocada.validar().is_err());
    }

    #[test]
    fn rareia_na_ladeira_e_some_no_paredao() {
        let chao = |x: f32, _: f32| {
            Some(Chao {
                altura: 0.0,
                inclinacao: if x < -100.0 {
                    5.0
                } else if x < 100.0 {
                    28.0
                } else {
                    45.0
                },
            })
        };
        let m = plantar(&grande(), Vec3::ZERO, chao, &Arredores::default()).expect("mata");
        let em = |a: f32, b: f32| {
            m.arvores
                .iter()
                .filter(|t| (a..b).contains(&t.pe.x))
                .count()
        };
        let (cheia, rala, nada) = (em(-300.0, -100.0), em(-100.0, 100.0), em(100.0, 300.0));
        assert!(rala * 10 < cheia * 8 && rala > 0, "{cheia} e {rala}");
        assert_eq!(nada, 0);
    }

    #[test]
    fn contorna_o_que_mandam() {
        let mut v = Arredores::default();
        let rio = [Vec2::new(-300.0, 0.0), Vec2::new(300.0, 0.0)];
        v.evita.linha(&rio, |_| 5.0, 0.0);
        let praca = [(-50.0, 60.0), (50.0, 60.0), (50.0, 160.0), (-50.0, 160.0)];
        let praca = praca.map(|(x, z)| Vec2::new(x, z));
        v.evita.area(&praca, 3.0, 0.0);
        let p = MataParams {
            livres: vec![Livre {
                centro: [0.0, -100.0],
                raio: 40.0,
            }],
            ..grande()
        };
        let m = plantar(&p, Vec3::ZERO, plano, &v).expect("mata");
        for t in &m.arvores {
            let q = Vec2::new(t.pe.x, t.pe.z);
            assert!(q.y.abs() >= 5.0, "no rio: {q}");
            assert!(
                q.distance(Vec2::new(0.0, -100.0)) >= 40.0,
                "no círculo: {q}"
            );
            let fora = q.x < -53.0 || q.x > 53.0 || q.y < 57.0 || q.y > 163.0;
            // o canto da folga é redondo
            assert!(fora || !dentro(q, &praca), "na praça: {q}");
        }
    }

    #[test]
    fn altitude_e_agua_escolhem_a_especie() {
        let especie = |especie, altitude, umidade| EspecieDaMata {
            especie,
            altitude,
            umidade,
            ..EspecieDaMata::default()
        };
        let p = MataParams {
            especies: vec![
                especie(TreeSpecies::Pinheiro, [200.0, 900.0], 0.4),
                especie(TreeSpecies::Carvalho, [-10.0, 250.0], 0.3),
                especie(TreeSpecies::Betula, [-10.0, 250.0], 0.95),
            ],
            ..grande()
        };
        let mut v = Arredores::default();
        let rio = [Vec2::new(-300.0, -300.0), Vec2::new(-300.0, 300.0)];
        v.agua.linha(&rio, |_| 2.0, Arredores::ALCANCE_DA_AGUA);
        let contar = |altura: f32, de: f32, ate: f32| {
            let chao = move |_: f32, _: f32| {
                Some(Chao {
                    altura,
                    inclinacao: 0.0,
                })
            };
            let m = plantar(&p, Vec3::ZERO, chao, &v).expect("mata");
            let mut n = [0usize; 3];
            for t in m.arvores.iter().filter(|t| (de..ate).contains(&t.pe.x)) {
                n[match m.formas[usize::from(t.forma)].especie {
                    TreeSpecies::Pinheiro => 0,
                    TreeSpecies::Carvalho => 1,
                    _ => 2,
                }] += 1;
            }
            n
        };
        let alto = contar(500.0, -300.0, 300.0);
        assert!(alto[0] > 0 && alto[1] + alto[2] == 0, "{alto:?}");
        let (beira, longe) = (contar(20.0, -300.0, -260.0), contar(20.0, 0.0, 300.0));
        assert!(beira[2] > beira[1], "na beira {beira:?}");
        assert!(longe[1] > longe[2], "longe {longe:?}");
        assert_eq!(contar(2000.0, -300.0, 300.0), [0; 3]);
    }
}
