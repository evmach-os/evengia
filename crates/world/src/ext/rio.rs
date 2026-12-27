//! Rio com água simulada perto de quem passa (gerador `agua`, tipo `rio`, com `corrente`).
//!
//! O rio inteiro é desenhado pela definição, como sempre. Em volta do jogador, um trecho dele vira água de verdade no
//! `Sim` do mundo: entra por uma ponta e sai pela outra na velocidade da corrente, e o trecho anda com o jogador. É a
//! mesma água de qualquer outra: molha, apaga, faz boiar e leva o que cai nela.
//!
//! Só um punhado de metros em volta do jogador fica no nível ativo ([`crate::ext::lod`]), e o trecho é maior. A água
//! dele, e o que ela estiver levando, levam a marca [`ParticleFlags::MANTIDA`], que os níveis de detalhe respeitam:
//! o rio corre sem acordar as casas da margem.
//!
//! Quando o jogador se afasta, a água some e o rio volta a ser só desenhado. O trecho vai no save.

use crate::build::RIO_CORRENTE;
use crate::scene::{EntityKind, SceneEntity, SceneGame};
use crate::world::{World, WorldExtension};
use crate::{Value, WorldResult};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, BodyId, Collider, Dim, MaterialId, ParticleDesc, ParticleFlags, Phase, Sim};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// O trecho nasce com alguém a esta distância da margem, m, e acaba quando todos passam de [`SAI`].
const ENTRA: f32 = 18.0;
const SAI: f32 = 26.0;

/// O trecho anda quando o meio dele se afasta tanto assim de quem passa, m.
const FOLGA: f32 = 3.0;

/// Diferença de nível que um trecho aceita, m: numa queda a água de ponta a ponta não teria o mesmo nível.
const DEGRAU: f32 = 0.15;

/// De quantos em quantos passos a definição é conferida e se procura o que a água leva.
const CONFERE: u64 = 30;
const LEVA: u64 = 6;

/// Um corpo na água mais lento que isto, m/s, não está sendo levado.
const PARADO: f32 = 0.05;

/// Quanto das pontas, em espaçamentos, a corrente guia.
const PONTA: f32 = 4.0;

/// Declive que o meio do trecho faz de conta que tem, no máximo: o leito de um patamar é plano, e sem ele o atrito
/// frearia a água até o trecho encher. Vale enquanto a água está mais lenta que a corrente.
const DECLIVE: f32 = 0.06;

/// A entrada para quando o trecho passa do volume pedido por esta fração.
const SOBRA: f32 = 0.08;

/// Quanto o rio desenhado avança por baixo de cada ponta da água simulada, em espaçamentos.
const SOBREPOE: f32 = 7.0;

/// Quanto do começo, em espaçamentos, é uma esteira.
const ESTEIRA: f32 = 1.5;

/// Traçado do rio visto de cima.
#[derive(Clone, Debug)]
pub struct Tracado {
    pontos: Vec<Vec3>,
    larguras: Vec<f32>,
    /// Distância de cada ponto ao começo, m.
    ate: Vec<f32>,
}

/// Lugar no rio: distância ao longo dele, desvio para o lado e nível da água.
#[derive(Clone, Copy, Debug)]
struct NoRio {
    s: f32,
    lado: f32,
    nivel: f32,
    largura: f32,
    rumo: Vec2,
}

fn no_plano(p: Vec3) -> Vec2 {
    Vec2::new(p.x, p.z)
}

impl Tracado {
    fn novo(d: &SceneEntity, params: &Value) -> Option<Self> {
        let lista = |k: &str| params.get(k).and_then(Value::as_list);
        let pontos: Vec<Vec3> = (lista("pontos")?.iter())
            .filter_map(Value::as_vec3)
            .map(|p| d.transform.translation + p)
            .collect();
        if pontos.len() < 2 {
            return None;
        }
        let dadas: Vec<f32> = (lista("larguras").into_iter().flatten())
            .filter_map(Value::as_f32)
            .collect();
        let larguras = (0..pontos.len())
            .map(|k| {
                dadas
                    .get(k)
                    .or(dadas.last())
                    .copied()
                    .unwrap_or(2.0)
                    .max(0.2)
            })
            .collect();
        let mut ate = vec![0.0];
        for w in pontos.windows(2) {
            ate.push(ate[ate.len() - 1] + no_plano(w[0]).distance(no_plano(w[1])));
        }
        Some(Self {
            pontos,
            larguras,
            ate,
        })
    }

    /// O de um rio com `corrente`; `None` para qualquer outra entidade.
    pub fn com_corrente(d: &SceneEntity) -> Option<Self> {
        let EntityKind::Gerador { tipo, params } = &d.kind else {
            return None;
        };
        let rio = tipo == "agua"
            && params.get_str("tipo", "lago") == "rio"
            && params.get_f32(RIO_CORRENTE, 0.0) > 0.0;
        rio.then(|| Self::novo(d, params)).flatten()
    }

    /// O de qualquer rio, com `corrente` ou não.
    pub fn de_rio(d: &SceneEntity) -> Option<Self> {
        match &d.kind {
            EntityKind::Gerador { tipo, params }
                if tipo == "agua" && params.get_str("tipo", "lago") == "rio" =>
            {
                Self::novo(d, params)
            }
            _ => None,
        }
    }

    /// Altura da superfície em (x, z), se há rio ali.
    pub fn nivel(&self, x: f32, z: f32) -> Option<f32> {
        let r = self.perto(Vec3::new(x, 0.0, z), 0.0, self.fim())?;
        ((0.0..=self.fim()).contains(&r.s) && r.lado.abs() < r.largura * 0.5).then_some(r.nivel)
    }

    /// Caixa do rio.
    pub fn caixa(&self) -> Aabb {
        let mut b = Aabb::EMPTY;
        for (p, l) in self.pontos.iter().zip(&self.larguras) {
            b.grow(*p - Vec3::new(*l, 0.0, *l));
            b.grow(*p + Vec3::new(*l, 0.0, *l));
        }
        b
    }

    /// Passa cada número do traçado a `f`, para quem guarda uma conta feita com ele.
    pub fn marcar(&self, mut f: impl FnMut(f32)) {
        for (p, l) in self.pontos.iter().zip(&self.larguras) {
            p.to_array().into_iter().chain([*l]).for_each(&mut f);
        }
    }

    /// O chão em `p` fica debaixo da água.
    pub fn cobre(&self, p: Vec3) -> bool {
        self.perto(p, 0.0, self.fim()).is_some_and(|x| {
            (0.0..=self.fim()).contains(&x.s) && x.lado.abs() < x.largura * 0.5 && p.y < x.nivel
        })
    }

    /// Altura da água em `p`, se ela cobre o chão ali.
    pub fn nivel_em(&self, p: Vec3) -> Option<f32> {
        let x = self.perto(p, 0.0, self.fim())?;
        self.cobre(p).then_some(x.nivel)
    }

    /// Distância de `p` à margem, m (negativa dentro da largura).
    pub fn a_margem(&self, p: Vec3) -> f32 {
        self.perto(p, 0.0, self.fim()).map_or(f32::INFINITY, |x| {
            let s = x.s.clamp(0.0, self.fim());
            no_plano(self.em(s).0).distance(no_plano(p)) - x.largura * 0.5
        })
    }

    fn fim(&self) -> f32 {
        self.ate[self.ate.len() - 1]
    }

    fn no_trecho(&self, k: usize, t: f32) -> (Vec3, f32, Vec2) {
        let (a, b) = (self.pontos[k], self.pontos[k + 1]);
        let largura = self.larguras[k] + (self.larguras[k + 1] - self.larguras[k]) * t;
        let rumo = (no_plano(b) - no_plano(a)).normalize_or(Vec2::X);
        (a.lerp(b, t), largura, rumo)
    }

    /// Meio do rio a `s` metros do começo: posição, largura e rumo.
    fn em(&self, s: f32) -> (Vec3, f32, Vec2) {
        let s = s.clamp(0.0, self.fim());
        let k = self.ate[1..]
            .partition_point(|a| *a < s)
            .min(self.pontos.len() - 2);
        let l = (self.ate[k + 1] - self.ate[k]).max(1e-6);
        self.no_trecho(k, (s - self.ate[k]) / l)
    }

    /// O lugar do rio mais perto de um ponto, procurado só entre `de` e `ate`.
    fn perto(&self, p: Vec3, de: f32, ate: f32) -> Option<NoRio> {
        let q = no_plano(p);
        let mut melhor: Option<(f32, NoRio)> = None;
        for k in 0..self.pontos.len() - 1 {
            if self.ate[k + 1] < de || self.ate[k] > ate {
                continue;
            }
            let (a, b) = (no_plano(self.pontos[k]), no_plano(self.pontos[k + 1]));
            let d = b - a;
            // nas pontas a reta segue: quem passa delas tem de ser visto fora
            let t = (q - a).dot(d) / d.length_squared().max(1e-9);
            let (primeiro, ultimo) = (
                k == 0 || self.ate[k] <= de,
                k + 2 == self.pontos.len() || self.ate[k + 1] >= ate,
            );
            let t = t.clamp(
                if primeiro { f32::NEG_INFINITY } else { 0.0 },
                if ultimo { f32::INFINITY } else { 1.0 },
            );
            let (m, largura, rumo) = self.no_trecho(k, t.clamp(0.0, 1.0));
            let meio = a + d * t;
            let longe = q.distance_squared(meio);
            if melhor.as_ref().is_none_or(|x| longe < x.0) {
                melhor = Some((
                    longe,
                    NoRio {
                        s: self.ate[k] + t * (self.ate[k + 1] - self.ate[k]),
                        lado: rumo.perp_dot(q - meio),
                        nivel: m.y,
                        largura,
                        rumo,
                    },
                ));
            }
        }
        melhor.map(|x| x.1)
    }

    /// Parte do rio em volta de `s` sem degrau no nível.
    fn patamar(&self, s: f32) -> (f32, f32) {
        let nivel = self.em(s).0.y;
        let igual = |k: usize| (self.pontos[k].y - nivel).abs() <= DEGRAU;
        let k = self.ate[1..]
            .partition_point(|a| *a < s)
            .min(self.pontos.len() - 2);
        let (mut i, mut j) = (k + 1, k);
        while i > 0 && igual(i - 1) {
            i -= 1;
        }
        while j + 1 < self.pontos.len() && igual(j + 1) {
            j += 1;
        }
        if i > j {
            (s, s)
        } else {
            (self.ate[i], self.ate[j])
        }
    }
}

/// O que não muda num rio.
#[derive(Clone, Debug)]
struct Rio {
    def: SceneEntity,
    tracado: Arc<Tracado>,
    corrente: f32,
    /// Comprimento do trecho simulado, m.
    janela: f32,
    espacamento: f32,
    maximo: usize,
    material: MaterialId,
}

impl Rio {
    fn novo(d: &SceneEntity, materiais: &materials::MaterialRegistry) -> Option<Self> {
        let EntityKind::Gerador { tipo, params } = &d.kind else {
            return None;
        };
        let corrente = params.get_f32(RIO_CORRENTE, 0.0);
        if tipo != "agua" || params.get_str("tipo", "lago") != "rio" || corrente <= 0.0 {
            return None;
        }
        let maximo = params.get("max_particulas").and_then(Value::as_i64);
        Some(Self {
            tracado: Arc::new(Tracado::novo(d, params)?),
            corrente: corrente.min(4.0),
            janela: params.get_f32("janela", 30.0).clamp(6.0, 200.0),
            espacamento: params.get_f32("espacamento", 0.3).max(0.05),
            maximo: maximo.unwrap_or(20_000).max(1) as usize,
            material: materiais.id(params.get_str("material", "agua")),
            def: d.clone(),
        })
    }

    /// Trecho simulado para quem está em `s`: junto de uma queda, o pedaço plano mais perto.
    fn trecho(&self, s: f32) -> Option<(f32, f32)> {
        (0..=ENTRA as i32)
            .flat_map(|d| [s - d as f32, s + d as f32])
            .filter(|s| (0.0..=self.tracado.fim()).contains(s))
            .find_map(|s| self.trecho_em(s))
    }

    fn trecho_em(&self, s: f32) -> Option<(f32, f32)> {
        let (de, ate) = self.tracado.patamar(s);
        let meia = self.janela * 0.5;
        let c = s.clamp(
            (de + meia).min((de + ate) * 0.5),
            (ate - meia).max((de + ate) * 0.5),
        );
        let t = ((c - meia).max(de), (c + meia).min(ate));
        (t.1 - t.0 > 6.0 * self.espacamento * PONTA).then_some(t)
    }

    /// Caixa do trecho, com folga para a água que se espalha.
    fn caixa(&self, de: f32, ate: f32) -> Aabb {
        let mut b = Aabb::EMPTY;
        let n = (ate - de).ceil().max(1.0) as u32;
        for k in 0..=n {
            let (p, l, _) = self.tracado.em(de + (ate - de) * k as f32 / n as f32);
            let r = Vec3::new(l * 0.5 + 4.0, 0.0, l * 0.5 + 4.0);
            b.grow(p - r - Vec3::Y * 6.0);
            b.grow(p + r + Vec3::Y * 3.0);
        }
        b
    }
}

/// Trecho com água simulada (vai no save).
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Trecho {
    /// Entidade do rio.
    id: String,
    de: f32,
    ate: f32,
    /// Quanto a esteira da entrada já andou desde a última fileira, m.
    avanco: f32,
    /// Fileiras que já entraram.
    vez: i32,
    /// Partículas de uma fileira com a água no nível, em lugares igualmente espaçados da entrada à saída.
    cabem: Vec<f32>,
}

/// Trecho simulado, para o quadro.
#[derive(Clone, Debug, PartialEq)]
pub struct TrechoVivo {
    /// Entidade do rio.
    pub id: String,
    /// Começo e fim ao longo dele, m.
    pub de: f32,
    /// Fim.
    pub ate: f32,
}

/// Número em 0..1 de cada lugar da grade, bem espalhado entre vizinhos.
fn espalhado(i: i32, j: i32) -> f32 {
    (f64::from(i) * 0.754_877_666 + f64::from(j) * 0.569_840_291).rem_euclid(1.0) as f32
}

/// Altura do terreno.
fn chao(sim: &Sim, x: f32, z: f32) -> f32 {
    (sim.colliders.iter())
        .filter_map(|c| match &c.shape {
            Collider::Heightfield(h) if h.covers(x, z) => Some(h.height_at(x, z)),
            _ => None,
        })
        .fold(f32::NEG_INFINITY, f32::max)
}

/// Puxa a velocidade no plano para `alvo`; para cima e para baixo quem manda é a física.
fn guiar(v: &mut Vec3, alvo: Vec3) {
    v.x += (alvo.x - v.x) * 0.5;
    v.z += (alvo.z - v.z) * 0.5;
}

/// A partícula é água de um trecho.
fn do_rio(sim: &Sim, k: usize) -> bool {
    let p = &sim.particles;
    p.flags[k].contains(ParticleFlags::MANTIDA)
        && !p.body[k].is_some()
        && p.phase[k] == Phase::Liquid
}

impl Rio {
    /// Alturas das partículas de uma coluna cheia até `nivel`, do fundo para cima. A profundidade quase nunca é um
    /// número inteiro de camadas: a sobra vira uma camada a mais em parte das colunas (`sorte`, 0..1), e o volume
    /// do conjunto sai certo.
    fn coluna(
        &self,
        sim: &Sim,
        (x, z): (f32, f32),
        nivel: f32,
        sorte: f32,
    ) -> impl Iterator<Item = f32> + use<> {
        let e = self.espacamento;
        let chao = chao(sim, x, z);
        let camadas = (nivel - chao) / e;
        let n = if camadas.is_finite() && camadas > 0.0 {
            (camadas + sorte) as u32
        } else {
            0
        };
        (0..n).map(move |k| chao + (k as f32 + 0.5) * e)
    }

    /// Lugares da fileira `vez`, atravessada no rio em `s`.
    fn fileira(&self, sim: &Sim, s: f32, vez: i32) -> Vec<Vec3> {
        let (m, l, rumo) = self.tracado.em(s);
        let e = self.espacamento;
        let n = (l / e).floor() as i32;
        let lado = Vec2::new(-rumo.y, rumo.x);
        let mut out = Vec::new();
        for k in 0..n {
            let q = no_plano(m) + lado * ((k as f32 + 0.5) * e - n as f32 * e * 0.5);
            let ys = self.coluna(sim, (q.x, q.y), m.y, espalhado(k, vez));
            out.extend(ys.map(|y| Vec3::new(q.x, y, q.y)));
        }
        out
    }

    /// Quantas partículas cabem numa fileira em `s`: a média de várias, porque uma só tem camadas a mais ou a menos.
    fn cabem(&self, sim: &Sim, s: f32) -> f32 {
        let n: usize = (0..16).map(|k| self.fileira(sim, s, k).len()).sum();
        n.max(1) as f32 / 16.0
    }

    /// [`Self::cabem`] da entrada à saída, a cada metro mais ou menos.
    fn ao_longo(&self, sim: &Sim, de: f32, ate: f32) -> Vec<f32> {
        let n = (ate - de).ceil().max(1.0) as u32;
        let em = |k: u32| self.cabem(sim, de + (ate - de) * k as f32 / n as f32);
        (0..=n).map(em).collect()
    }

    /// Põe água nos lugares dados, com a velocidade da corrente, até o teto do rio.
    fn por(&self, sim: &mut Sim, onde: Vec<(Vec3, Vec2)>) {
        let ha = (sim.particles.alive())
            .filter(|&i| do_rio(sim, i as usize))
            .count();
        for (pos, rumo) in onde.into_iter().take(self.maximo.saturating_sub(ha)) {
            sim.spawn_particle(ParticleDesc {
                pos,
                vel: Vec3::new(rumo.x, 0.0, rumo.y) * self.corrente,
                radius: self.espacamento * 0.5,
                material: self.material,
                moisture: 1.0,
                phase: Phase::Liquid,
                flags: ParticleFlags::MANTIDA,
                ..ParticleDesc::default()
            });
        }
    }

    /// Enche de `a` a `b`, sem pôr gota onde já há alguma coisa: duas partículas no mesmo lugar saltariam.
    fn encher(&self, sim: &mut Sim, a: f32, b: f32) {
        let t = &self.tracado;
        let e = self.espacamento;
        let casa = |p: Vec3| (p / e).floor().as_ivec3().to_array();
        let caixa = self.caixa(a, b);
        let mut ha: BTreeMap<[i32; 3], Vec<(Vec3, f32)>> = BTreeMap::new();
        for i in sim.particles.alive() {
            let (p, r) = (
                sim.particles.pos[i as usize],
                sim.particles.radius[i as usize],
            );
            if caixa.contains(p) {
                ha.entry(casa(p)).or_default().push((p, r));
            }
        }
        let ocupado = |p: Vec3| {
            let c = casa(p);
            (0..27).any(|k| {
                let v = [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1];
                (ha.get(&v).into_iter().flatten())
                    .any(|(q, r)| q.distance(p) < 0.85 * (r + e * 0.5))
            })
        };
        let (mut lo, mut hi) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        let n = ((b - a) / e).ceil().max(1.0) as u32;
        for k in 0..=n {
            let (p, l, _) = t.em(a + (b - a) * k as f32 / n as f32);
            lo = lo.min(no_plano(p) - Vec2::splat(l * 0.5));
            hi = hi.max(no_plano(p) + Vec2::splat(l * 0.5));
        }
        let (i0, i1) = ((lo / e).floor(), (hi / e).ceil());
        let mut onde = Vec::new();
        for iz in i0.y as i32..=i1.y as i32 {
            for ix in i0.x as i32..=i1.x as i32 {
                let (x, z) = ((ix as f32 + 0.5) * e, (iz as f32 + 0.5) * e);
                let Some(r) = t.perto(Vec3::new(x, 0.0, z), a, b) else {
                    continue;
                };
                if r.s < a || r.s >= b || r.lado.abs() > r.largura * 0.5 {
                    continue;
                }
                let ys = self.coluna(sim, (x, z), r.nivel, espalhado(ix, iz));
                onde.extend(
                    ys.map(|y| (Vec3::new(x, y, z), r.rumo))
                        .filter(|p| !ocupado(p.0)),
                );
            }
        }
        self.por(sim, onde);
    }
}

impl Trecho {
    /// Muda o trecho: tira o que ficou para trás e enche o que falta.
    fn mudar(&mut self, r: &Rio, sim: &mut Sim, de: f32, ate: f32) {
        let (a, b) = (self.de, self.ate);
        (self.de, self.ate) = (de, ate);
        let fora: Vec<u32> = (sim.particles.alive())
            .filter(|&i| do_rio(sim, i as usize))
            .filter(|&i| {
                let x = r.tracado.perto(sim.particles.pos[i as usize], de, ate);
                x.is_none_or(|x| x.s < de || x.s > ate)
            })
            .collect();
        sim.despawn_particles(&fora);
        if de >= b || ate <= a {
            r.encher(sim, de, ate);
        } else {
            if de < a {
                r.encher(sim, de, a);
            }
            if ate > b {
                r.encher(sim, b, ate);
            }
        }
        self.avanco = 0.0;
        self.cabem = r.ao_longo(sim, de, ate);
    }

    /// Partículas do trecho com a água no nível.
    fn volume(&self, espacamento: f32) -> f32 {
        let media = self.cabem.iter().sum::<f32>() / self.cabem.len() as f32;
        (media * (self.ate - self.de) / espacamento).max(1.0)
    }

    /// Velocidade da água em `s`: a mesma vazão da entrada, pela seção que o leito tem ali.
    fn velocidade(&self, corrente: f32, s: f32) -> f32 {
        let n = self.cabem.len() - 1;
        let x = ((s - self.de) / (self.ate - self.de) * n as f32).clamp(0.0, n as f32);
        let k = (x as usize).min(n.saturating_sub(1));
        let aqui = self.cabem[k] + (self.cabem[(k + 1).min(n)] - self.cabem[k]) * (x - k as f32);
        corrente * (self.cabem[0] / aqui).clamp(0.3, 2.0)
    }

    /// Antes da física do passo: a corrente nas pontas, a fileira que entra e a que sai.
    ///
    /// A entrada é uma esteira: a água anda por cima do leito na velocidade da corrente, sem ceder ao que há na
    /// frente. Ela mede o volume do trecho e fecha quando ele passa do pedido: nem num leito que freia a água, nem com
    /// alguém represando, o trecho enche sem fim. No meio, um empurrão suave faz o papel do declive que o leito não tem.
    /// A saída puxa a mesma vazão da entrada.
    fn correr(&mut self, r: &Rio, sim: &mut Sim) {
        let t = &r.tracado;
        let (dt, e) = (sim.config.dt, r.espacamento);
        let (esteira, ponta) = (ESTEIRA * e, PONTA * e);
        let caixa = r.caixa(self.de, self.ate);
        let puxa = sim.config.gravity.length() * DECLIVE * dt;
        // a esteira desacelera, e para, quando há água demais: represado, o rio não enche sem fim
        let ha = (sim.particles.alive())
            .filter(|&i| do_rio(sim, i as usize))
            .count() as f32;
        let sobra = ha / self.volume(e) - 1.0;
        let entra = r.corrente * (1.0 - sobra / SOBRA).clamp(0.0, 1.0);
        let mut fora = Vec::new();
        let mut na_saida = Vec::new();
        for i in 0..sim.particles.len() as u32 {
            let k = i as usize;
            let p = &sim.particles;
            if !p.is_alive(i) || p.body[k].is_some() || p.phase[k] != Phase::Liquid {
                continue;
            }
            let meu = p.flags[k].contains(ParticleFlags::MANTIDA);
            let pos = p.pos[k];
            let x = Some(pos)
                .filter(|p| caixa.contains(*p))
                .and_then(|p| t.perto(p, self.de, self.ate));
            let Some(x) = x.filter(|x| x.s <= self.ate && x.s >= self.de - e) else {
                if meu {
                    fora.push(i);
                }
                continue;
            };
            let dentro = x.lado.abs() < x.largura * 0.5 + 1.0;
            if !dentro || !meu {
                // a que transbordou é água solta como outra qualquer; a que caiu no rio (chuva, balde) passa a ser dele
                let entra = dentro && p.material[k] == r.material && pos.y < x.nivel;
                let f = &mut sim.particles.flags[k];
                if entra {
                    f.insert(ParticleFlags::MANTIDA);
                } else {
                    f.remove(ParticleFlags::MANTIDA);
                    if meu {
                        f.remove(ParticleFlags::KINEMATIC);
                    }
                }
                continue;
            }
            let rumo = Vec3::new(x.rumo.x, 0.0, x.rumo.y);
            if x.s < self.de + esteira {
                let y = pos.y.max(chao(sim, pos.x, pos.z) + e * 0.5);
                let p = &mut sim.particles;
                p.flags[k].insert(ParticleFlags::KINEMATIC);
                p.vel[k] = rumo * entra;
                p.pos[k].y = y;
                continue;
            }
            let p = &mut sim.particles;
            p.flags[k].remove(ParticleFlags::KINEMATIC);
            if x.s < self.de + ponta {
                guiar(&mut p.vel[k], rumo * entra);
            } else if x.s > self.ate - ponta {
                na_saida.push((k, rumo));
            } else {
                let falta = self.velocidade(r.corrente, x.s) - p.vel[k].dot(rumo);
                p.vel[k] += rumo * falta.clamp(0.0, puxa);
            }
        }
        // a saída só puxa: quem segura o nível é a entrada. Se as duas o segurassem, uma fecharia a outra
        let sai = self.velocidade(r.corrente, self.ate - ponta * 0.5)
            * (1.0 + 4.0 * sobra).clamp(0.5, 1.5);
        for (k, rumo) in na_saida {
            guiar(&mut sim.particles.vel[k], rumo * sai);
        }
        sim.despawn_particles(&fora);
        self.avanco += entra * dt;
        while self.avanco >= e {
            self.avanco -= e;
            self.vez = (self.vez + 1) % 10_000;
            let rumo = t.em(self.de).2;
            let fila = r.fileira(sim, self.de + self.avanco, self.vez);
            r.por(sim, fila.into_iter().map(|q| (q, rumo)).collect());
        }
    }

    /// O que a água leva fica com ela: um tronco boiando sai dos poucos metros ativos em volta do jogador.
    fn levar(&self, r: &Rio, sim: &mut Sim) {
        let caixa = r.caixa(self.de, self.ate);
        // de cada corpo que toca o trecho: soma das velocidades, partículas e quantas estão na água
        let mut corpos: BTreeMap<BodyId, (Vec3, u32, u32)> = BTreeMap::new();
        let p = &sim.particles;
        for i in p.alive() {
            let k = i as usize;
            if !p.body[k].is_some() {
                continue;
            }
            let c = corpos.entry(p.body[k]).or_default();
            c.0 += p.vel[k];
            c.1 += 1;
            if caixa.contains(p.pos[k])
                && let Some(x) = r.tracado.perto(p.pos[k], self.de, self.ate)
                && (self.de..=self.ate).contains(&x.s)
                && x.lado.abs() < x.largura * 0.5
                && p.pos[k].y < x.nivel + r.espacamento
            {
                c.2 += 1;
            }
        }
        let leva: BTreeSet<BodyId> = (corpos.iter())
            .filter(|(_, (v, n, molhadas))| *molhadas > 0 && v.length() > PARADO * *n as f32)
            .map(|(b, _)| *b)
            .collect();
        for k in 0..sim.particles.len() {
            let p = &mut sim.particles;
            if p.body[k].is_some() {
                if leva.contains(&p.body[k]) {
                    p.flags[k].insert(ParticleFlags::MANTIDA);
                } else {
                    p.flags[k].remove(ParticleFlags::MANTIDA);
                }
            }
        }
    }
}

/// Extensão dos rios.
#[derive(Default)]
pub struct RioExtension {
    rios: Vec<Rio>,
    trecho: Option<Trecho>,
}

/// Nome da extensão.
pub const NAME: &str = "rio";

impl RioExtension {
    /// Extensão vazia.
    pub fn new() -> Self {
        Self::default()
    }

    /// O trecho com água simulada: o desenho do rio abre espaço para ela.
    pub fn vivo(&self) -> Option<TrechoVivo> {
        let t = self.trecho.as_ref()?;
        let r = self.rios.iter().find(|r| r.def.id == t.id)?;
        // o desenho entra por baixo das pontas, onde a superfície das gotas se encolhe
        let ponta = (SOBREPOE * r.espacamento).min((t.ate - t.de) * 0.4);
        Some(TrechoVivo {
            id: t.id.clone(),
            de: t.de + ponta,
            ate: t.ate - ponta,
        })
    }

    /// Quem está de pé num rio com corrente: fração da altura debaixo d'água e velocidade da água. Vale no rio inteiro
    /// e sai da definição: longe do jogador não há gotas.
    pub fn molhado(&self, pes: Vec3, altura: f32) -> Option<(f32, Vec3)> {
        self.rios.iter().find_map(|r| {
            let x = r.tracado.perto(pes, 0.0, r.tracado.fim())?;
            let dentro = (0.0..=r.tracado.fim()).contains(&x.s) && x.lado.abs() < x.largura * 0.5;
            let fundo = x.nivel - pes.y;
            // muito abaixo do nível é outro lugar, não o leito
            (dentro && fundo > 0.0 && fundo < 12.0).then(|| {
                let v = Vec3::new(x.rumo.x, 0.0, x.rumo.y) * r.corrente;
                ((fundo / altura.max(0.1)).min(1.0), v)
            })
        })
    }

    fn conferir<G: SceneGame>(&mut self, w: &World<G>) {
        let novos = || {
            w.defs
                .values()
                .filter(|d| Rio::novo(d, &w.materiais).is_some())
        };
        if !novos().eq(self.rios.iter().map(|r| &r.def)) {
            self.rios = novos().filter_map(|d| Rio::novo(d, &w.materiais)).collect();
        }
    }

    /// Acaba com o trecho: a água some e o que ela levava volta a ser do mundo.
    fn acabar(&mut self, sim: &mut Sim) {
        if self.trecho.take().is_none() {
            return;
        }
        let agua: Vec<u32> = (sim.particles.alive())
            .filter(|&i| do_rio(sim, i as usize))
            .collect();
        sim.despawn_particles(&agua);
        for f in &mut sim.particles.flags {
            f.remove(ParticleFlags::MANTIDA);
        }
    }

    /// Onde alguém está mais perto de um rio: rio, lugar nele e distância à margem.
    fn mais_perto(&self, focos: &[Vec3]) -> Option<(usize, f32, f32)> {
        let mut melhor: Option<(usize, f32, f32)> = None;
        for (k, r) in self.rios.iter().enumerate() {
            for p in focos {
                let Some(x) = r.tracado.perto(*p, 0.0, r.tracado.fim()) else {
                    continue;
                };
                let s = x.s.clamp(0.0, r.tracado.fim());
                let (m, l, _) = r.tracado.em(s);
                let d = no_plano(m).distance(no_plano(*p)) - l * 0.5;
                // muito acima ou abaixo não é perto
                if (p.y - m.y).abs() < 15.0 && melhor.is_none_or(|b| d < b.2) {
                    melhor = Some((k, s, d));
                }
            }
        }
        melhor
    }
}

impl<G: SceneGame> WorldExtension<G> for RioExtension {
    fn name(&self) -> &str {
        NAME
    }

    fn on_build(&mut self, w: &mut World<G>) -> WorldResult<()> {
        self.conferir(w);
        Ok(())
    }

    fn on_restore(&mut self, w: &mut World<G>) {
        self.conferir(w);
    }

    fn before_step(&mut self, w: &mut World<G>) {
        let passo = w.sim.step_index;
        if passo.is_multiple_of(CONFERE) {
            let antes = self.rios.iter().map(|r| r.def.clone()).collect::<Vec<_>>();
            self.conferir(w);
            if !antes.iter().eq(self.rios.iter().map(|r| &r.def)) {
                self.acabar(&mut w.sim);
            }
        }
        if w.sim.config.dim != Dim::D3 || self.rios.is_empty() && self.trecho.is_none() {
            return;
        }
        let limite = if self.trecho.is_some() { SAI } else { ENTRA };
        let perto = self.mais_perto(&w.sim_foci()).filter(|x| x.2 < limite);
        let lugar = perto.and_then(|(k, s, _)| Some((k, self.rios[k].trecho(s)?)));
        let Some((k, (de, ate))) = lugar else {
            self.acabar(&mut w.sim);
            return;
        };
        if self
            .trecho
            .as_ref()
            .is_some_and(|t| t.id != self.rios[k].def.id)
        {
            self.acabar(&mut w.sim);
        }
        let r = &self.rios[k];
        let t = match &mut self.trecho {
            Some(t) => {
                if ((de + ate) - (t.de + t.ate)).abs() * 0.5 > FOLGA {
                    t.mudar(r, &mut w.sim, de, ate);
                }
                t
            }
            nada => {
                r.encher(&mut w.sim, de, ate);
                nada.insert(Trecho {
                    id: r.def.id.clone(),
                    de,
                    ate,
                    avanco: 0.0,
                    vez: 0,
                    cabem: r.ao_longo(&w.sim, de, ate),
                })
            }
        };
        t.correr(r, &mut w.sim);
        if passo.is_multiple_of(LEVA) {
            t.levar(r, &mut w.sim);
        }
    }

    /// Nas eras não há rio correndo: a água dele não é matéria do mundo.
    fn on_fast_forward(&mut self, w: &mut World<G>, _dt_mundo: f64) {
        self.acabar(&mut w.sim);
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&self.trecho).map_err(|e| e.to_string())
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.trecho = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        let b = postcard::to_allocvec(&self.trecho).unwrap_or_default();
        self.trecho.is_some().then(|| super::hash_bytes(&b))
    }
}
