//! Sono por ilhas.
//!
//! Uma **ilha** é um conjunto de partículas ligadas por restrições ou em contato. Depois de
//! `SimConfig::tempo_sono` com todas abaixo de `SimConfig::limiar_sono`, a ilha inteira dorme: vira
//! obstáculo parado, sem listas de vizinhos, sem subpassos e sem envio para a GPU. Acorda inteira
//! por contato, força, calor, edição, colisor que mudou, colisor móvel ou pedido
//! ([`Sim::acordar_regiao`], [`Sim::acordar_corpo`], [`Sim::acordar_particulas`]).
//!
//! Grãos soltos (areia, terra, pedras sem ligação) dormem **um a um**: num monte, o que rola não mantém
//! acordados os milhares de baixo. O que encosta em algo agitado espera, e um grão dormindo acorda se o
//! apoio dele se move. Um líquido adormece com a poça inteira e acorda partícula a partícula, onde alguma
//! vizinha escorre. Corpos ligados por restrições dormem e acordam por ilha.
//!
//! Nenhuma partícula solta fica dormindo sem o apoio que tinha: ao adormecer ela guarda quanto havia em volta,
//! entre vizinhas e colisores ([`EstadoSono::apoio`]), e uma varredura em rodízio acorda a que o perdeu. Não
//! depende de o aviso de quem saiu ter chegado: vale para a água atrás de uma comporta que se abriu.
//!
//! Quem sabe que um corpo só balança (uma árvore ao vento) o põe para dormir em movimento com
//! [`Sim::repousar`]: vira uma ilha como as outras, na pose em que está.
//!
//! Tudo aqui roda na CPU, no começo e no fim do passo, igual para os dois motores, e o estado
//! ([`EstadoSono`]) vai no snapshot.

use crate::collider::{Collider, StaticCollider, Superficie};
use crate::constraint::NONE_INDEX;
use crate::hash::HashRapido;
use crate::material::Phase;
use crate::math::Aabb;
use crate::particle::{BodyId, ParticleFlags};
use crate::sim::Sim;
use crate::solver::params::CONTACT_SLOP;
use crate::solver::view::SlicePtr;
use crate::solver::{K_GRID, PAR_LIGHT, PAR_MIN, equipe, levels};
use glam::Vec3;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// A cada quantos passos as ilhas são procuradas (só se houver partículas quietas há tempo
/// bastante).
pub const INTERVALO_ILHAS: u64 = 8;
/// Distância da temperatura ambiente, °C, acima da qual a partícula não dorme.
pub const CALOR_SEM_SONO: f32 = 30.0;

/// Assinatura de um colisor estático: a caixa dele e o hash do conteúdo (por linha de amostras num
/// mapa de alturas, para acordar só a faixa que mudou).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct MarcaColisor {
    /// Hash da forma sem as alturas (posição, tamanho).
    pub base: u64,
    /// Hash do conteúdo.
    pub linhas: Vec<u64>,
    /// Caixa.
    pub caixa: Aabb,
    /// Início em Z e lado da célula das linhas (0 = não é mapa de alturas).
    pub z0: f32,
    pub cell: f32,
}

/// Estado do sono, por partícula e por mundo.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EstadoSono {
    /// Passos seguidos abaixo do limiar.
    pub(crate) quieto: Vec<u16>,
    /// Ilha em que a partícula dorme (0 = nenhuma).
    pub(crate) ilha: Vec<u32>,
    /// Última ilha criada.
    pub(crate) ultima: u32,
    /// Regiões a acordar no começo do próximo passo.
    pub(crate) regioes: Vec<Aabb>,
    /// Partículas removidas desde o último passo (posição, raio): quem se apoiava nelas acorda.
    pub(crate) toques: Vec<(Vec3, f32)>,
    /// Gravidade vista no último passo.
    pub(crate) gravidade: Option<Vec3>,
    /// Colisores vistos no último passo.
    pub(crate) marcas: Vec<MarcaColisor>,
    /// Colisores móveis do último passo: um que some, aparece ou muda de lugar acorda em volta.
    pub(crate) moveis: Vec<(u64, Aabb)>,
    /// Já houve um passo (as marcas valem).
    pub(crate) iniciado: bool,
    /// Quanto apoio cada partícula solta tinha em volta ao adormecer (0 = não se sabe).
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub(crate) apoio: Vec<f32>,
    /// Fatias da varredura do apoio que faltam desde a última mudança.
    #[serde(deserialize_with = "crate::formato::novo_na_3")]
    pub(crate) varrer: u8,
}

/// Marca de um grão solto que dorme sozinho (não há ilha a acordar junto).
const SOLTA: u32 = u32::MAX;
/// Em `quieto`: posta para dormir por [`Sim::repousar`] desde o último passo. A velocidade ainda não foi
/// zerada: com um passo em voo na GPU, a pose que vale é a que ele trouxer.
const PEDIDO: u16 = u16::MAX;
/// Fração de uma poça que pode ainda não estar quieta quando ela adormece.
const POCA_INQUIETA: f32 = 0.2;
/// Velocidade, em limiares do sono, que impede a poça de adormecer.
pub const CORRE: f32 = 4.0;

#[inline]
fn dorme(f: ParticleFlags) -> bool {
    f.contains(ParticleFlags::SLEEPING)
}

impl Sim {
    /// A partícula está viva e dormindo.
    pub fn dormindo(&self, i: u32) -> bool {
        self.particles.is_alive(i) && dorme(self.particles.flags[i as usize])
    }

    /// Ilha em que a partícula dorme (`None` se está acordada ou foi posta para dormir sozinha com
    /// [`Sim::sleep`], ou é um grão solto, que dorme sozinho).
    pub fn ilha(&self, i: u32) -> Option<u32> {
        if !self.dormindo(i) {
            return None;
        }
        self.sono
            .ilha
            .get(i as usize)
            .copied()
            .filter(|&g| g != 0 && g != SOLTA)
    }

    /// Quantas partículas vivas dormem.
    pub fn total_dormindo(&self) -> u32 {
        self.particles
            .flags
            .iter()
            .filter(|f| dorme(**f) && !f.contains(ParticleFlags::DEAD))
            .count() as u32
    }

    /// Todas as partículas móveis do corpo dormem (`false` se ele não tem nenhuma).
    pub fn corpo_dormindo(&self, corpo: BodyId) -> bool {
        let p = &self.particles;
        let mut alguma = false;
        for i in 0..p.len() {
            if p.body[i] == corpo && p.inv_mass[i] > 0.0 && p.is_alive(i as u32) {
                if !dorme(p.flags[i]) {
                    return false;
                }
                alguma = true;
            }
        }
        alguma
    }

    /// Põe `ids` para dormir juntas, como uma ilha, mesmo em movimento e com as ligações tensas: a pose fica a
    /// do começo do próximo passo e a velocidade zera. Acordam todas no mesmo passo pelo que acorda qualquer
    /// ilha (contato, calor, edição, colisor, [`Sim::acordar_particulas`]); o vento não acorda.
    ///
    /// Devolve a ilha, para [`Sim::em_repouso`]. `None`, sem mudar nada, se o sono está desligado, se não há
    /// partícula móvel entre elas, se alguma queima ou nasceu depois do último passo, ou se nada firme as segura
    /// (ligação a uma fixa, pino ou colisor encostado): quem cai ou boia ficaria parado no lugar. As mortas,
    /// fixas, cinemáticas e de gás ficam de fora.
    pub fn repousar(&mut self, ids: &[u32]) -> Option<u32> {
        let p = &self.particles;
        let fora = ParticleFlags::FIXED.0 | ParticleFlags::KINEMATIC.0;
        let moveis: Vec<usize> = ids
            .iter()
            .filter(|&&i| p.is_alive(i))
            .map(|&i| i as usize)
            .filter(|&i| {
                p.inv_mass[i] > 0.0 && p.flags[i].0 & fora == 0 && p.phase[i] != Phase::Gas
            })
            .collect();
        let impede = |&i: &usize| {
            p.flags[i].contains(ParticleFlags::BURNING) || p.nascidas.contains(&(i as u32))
        };
        if !self.config.sono
            || moveis.is_empty()
            || moveis.iter().any(impede)
            || !self.algo_firme_segura(&moveis)
        {
            return None;
        }
        let n = p.len();
        let s = &mut self.sono;
        s.quieto.resize(n, 0);
        s.ilha.resize(n, 0);
        s.ultima = ((s.ultima + 1) % SOLTA).max(1);
        for i in moveis {
            s.ilha[i] = s.ultima;
            s.quieto[i] = PEDIDO;
            self.particles.flags[i].insert(ParticleFlags::SLEEPING);
        }
        Some(s.ultima)
    }

    /// Partículas soltas criadas agora com [`ParticleFlags::SLEEPING`], no lugar em que já dormiam: seguem
    /// dormindo uma a uma, como se nunca tivessem saído, e o apoio que têm passa a ser conferido. As outras de
    /// `ids` ficam como estão.
    pub fn continuar_dormindo(&mut self, ids: &[u32]) {
        let n = self.particles.len();
        let s = &mut self.sono;
        s.quieto.resize(n, 0);
        s.ilha.resize(n, 0);
        s.apoio.resize(n, 0.0);
        for i in ids.iter().map(|&i| i as usize) {
            if dorme(self.particles.flags[i]) {
                self.particles.vel[i] = Vec3::ZERO;
                s.ilha[i] = SOLTA;
                s.quieto[i] = PEDIDO;
                // 0 = não se sabe: vale o que houver na primeira conferência
                s.apoio[i] = 0.0;
                s.varrer = FATIAS;
            }
        }
    }

    /// Partículas criadas agora com [`ParticleFlags::SLEEPING`], de um corpo já assentado: seguem dormindo juntas,
    /// como uma ilha só, e acordam pelo que acorda qualquer ilha. As outras de `ids` ficam como estão.
    pub fn continuar_dormindo_juntas(&mut self, ids: &[u32]) {
        let n = self.particles.len();
        let s = &mut self.sono;
        s.quieto.resize(n, 0);
        s.ilha.resize(n, 0);
        s.ultima = ((s.ultima + 1) % SOLTA).max(1);
        for i in ids.iter().map(|&i| i as usize) {
            if dorme(self.particles.flags[i]) {
                self.particles.vel[i] = Vec3::ZERO;
                s.ilha[i] = s.ultima;
                s.quieto[i] = PEDIDO;
            }
        }
    }

    /// Alguma de `ids` encosta num colisor estático (com 10% do raio de folga).
    pub fn encosta_em_colisor(&self, ids: &[u32]) -> bool {
        let p = &self.particles;
        let (mut caixa, mut raio) = (Aabb::EMPTY, 0.0f32);
        for i in ids.iter().map(|&i| i as usize) {
            caixa.grow(p.pos[i]);
            raio = raio.max(p.radius[i]);
        }
        let folga = Vec3::splat(1.1 * raio);
        self.colliders.iter().any(|c| {
            let b = c.shape.aabb();
            b.min.cmple(caixa.max + folga).all()
                && b.max.cmpge(caixa.min - folga).all()
                && (ids.iter().map(|&i| i as usize))
                    .any(|i| c.shape.sdf(p.pos[i]).0 < 1.1 * p.radius[i])
        })
    }

    /// Tira um colisor sem acordar quem está em volta: para os que só guardavam o lugar de um corpo que
    /// entra agora, e que ele substitui.
    pub fn retirar_colisor_provisorio(&mut self, c: &StaticCollider) {
        let Some(k) = self.colliders.iter().position(|x| x == c) else {
            return;
        };
        if self.sono.marcas.len() == self.colliders.len()
            && self.sono.marcas[k].caixa == c.shape.aabb()
        {
            self.sono.marcas.remove(k);
        }
        self.colliders.remove(k);
    }

    /// Alguma de `quem` está ligada a uma partícula fixa ou a um pino, ou encosta num colisor.
    fn algo_firme_segura(&self, quem: &[usize]) -> bool {
        let (p, c) = (&self.particles, &self.constraints);
        let mut entre = vec![false; p.len()];
        quem.iter().for_each(|&i| entre[i] = true);
        let presa = |ids: &[u32]| {
            let vivas = || ids.iter().filter(|&&k| p.is_alive(k)).map(|&k| k as usize);
            vivas().any(|i| entre[i])
                && vivas().any(|i| crate::solver::is_fixed(p.flags[i], p.inv_mass[i]))
        };
        if c.distance.iter().any(|d| !d.broken && presa(&[d.a, d.b]))
            || c.pins
                .iter()
                .any(|k| entre.get(k.particle as usize) == Some(&true))
            || c.volume.iter().any(|v| presa(&v.p))
            || c.angle.iter().any(|a| presa(&[a.a, a.b, a.c]))
            || c.muscle.iter().any(|m| presa(&[m.a, m.b]))
            || c.shape.iter().any(|g| presa(&g.particles))
        {
            return true;
        }
        let toca = |sdf: &dyn Fn(Vec3) -> f32| {
            quem.iter()
                .any(|&i| sdf(p.pos[i]) < p.radius[i] * (1.0 + 2.0 * CONTACT_SLOP))
        };
        self.colliders.iter().any(|k| toca(&|x| k.shape.sdf(x).0))
            || self.moveis.iter().any(|m| {
                let f = m.forma_em(0.0);
                toca(&|x| f.sdf(x).0)
            })
    }

    /// A ilha devolvida por [`Sim::repousar`] continua dormindo inteira.
    pub fn em_repouso(&self, ilha: u32) -> bool {
        if ilha == 0 || ilha == SOLTA {
            return false;
        }
        let p = &self.particles;
        let mut alguma = false;
        for (i, _) in (self.sono.ilha.iter().enumerate()).filter(|(_, g)| **g == ilha) {
            if p.is_alive(i as u32) {
                if !dorme(p.flags[i]) {
                    return false;
                }
                alguma = true;
            }
        }
        alguma
    }

    /// Acorda tudo o que toca a caixa, com as ilhas inteiras, no começo do próximo passo. Use ao
    /// mudar algo que o solver não vê (terreno editado por fora, porta aberta, explosão de script).
    pub fn acordar_regiao(&mut self, regiao: Aabb) {
        self.sono.regioes.push(regiao);
    }

    /// Acorda as partículas dadas; as ilhas delas acordam inteiras no começo do próximo passo.
    pub fn acordar_particulas(&mut self, ids: &[u32]) {
        for &i in ids {
            self.wake(i);
        }
    }

    /// Acorda um corpo (e as ilhas de que ele faz parte). Devolve quantas partículas dele dormiam.
    pub fn acordar_corpo(&mut self, corpo: BodyId) -> u32 {
        let mut n = 0;
        for i in 0..self.particles.len() {
            if self.particles.body[i] == corpo && self.dormindo(i as u32) {
                self.wake(i as u32);
                n += 1;
            }
        }
        n
    }

    /// Acorda o mundo inteiro.
    pub fn acordar_tudo(&mut self) {
        for i in 0..self.particles.len() as u32 {
            self.wake(i);
        }
    }

    /// Subpassos pedidos para um corpo (articulado, com músculos): a ilha de restrições dele e o que
    /// está em volta rodam com pelo menos `n` subpassos, sem impor isso ao resto do mundo. `0`
    /// volta ao padrão.
    pub fn definir_subpassos(&mut self, corpo: BodyId, n: u32) {
        if n == 0 {
            self.subpassos.remove(&corpo);
        } else {
            self.subpassos.insert(corpo, n.min(256));
        }
    }

    /// Subpassos pedidos para um corpo com [`Sim::definir_subpassos`].
    pub fn subpassos_de(&self, corpo: BodyId) -> Option<u32> {
        self.subpassos.get(&corpo).copied()
    }
}

/// Assinaturas dos colisores atuais.
fn marcar(sim: &Sim) -> Vec<MarcaColisor> {
    // só alturas de terreno compensam repartir
    let alturas = |c: &StaticCollider| match &c.shape {
        Collider::Heightfield(f) => f.heights.len(),
        _ => 0,
    };
    let min = if sim.colliders.iter().map(alturas).sum::<usize>() > 100_000 {
        2
    } else {
        1024
    };
    let marca = |c: &StaticCollider| {
        let mut h = HashRapido::default();
        h.u64(c.material.0 as u64);
        let mut m = MarcaColisor {
            base: 0,
            linhas: Vec::new(),
            caixa: c.shape.aabb(),
            z0: 0.0,
            cell: 0.0,
        };
        match &c.shape {
            Collider::Plane { normal, offset } => {
                h.reais(&[normal.x, normal.y, normal.z, *offset]);
            }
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
            Collider::Heightfield(f) => {
                h.u64(4);
                h.reais(&[f.origin.x, f.origin.y, f.origin.z, f.cell]);
                h.par(f.nx, f.nz);
                m.z0 = f.origin.z;
                m.cell = f.cell;
                m.linhas = f
                    .heights
                    .chunks(f.nx.max(1) as usize)
                    .map(|l| {
                        let mut h = HashRapido::default();
                        h.reais(l);
                        h.finish()
                    })
                    .collect();
            }
        }
        m.base = h.finish();
        m
    };
    equipe::juntar(sim.colliders.len(), min, 1, |r, o| {
        o.extend(sim.colliders[r].iter().map(marca));
    })
}

/// Regiões que mudaram entre as marcas `a` e `b` (colisor criado, removido ou alterado).
fn mudancas(a: &[MarcaColisor], b: &[MarcaColisor], out: &mut Vec<Aabb>) {
    let mut usados = vec![false; b.len()];
    for (k, x) in a.iter().enumerate() {
        // o mesmo colisor costuma estar no mesmo índice; remoções deslocam os seguintes
        let par = (b.get(k).is_some_and(|y| y.base == x.base) && !usados[k])
            .then_some(k)
            .or_else(|| (0..b.len()).find(|&q| !usados[q] && b[q].base == x.base));
        let Some(q) = par else {
            out.push(x.caixa);
            continue;
        };
        usados[q] = true;
        let y = &b[q];
        if x.linhas == y.linhas {
            continue;
        }
        let dif = |k: &usize| x.linhas.get(*k) != y.linhas.get(*k);
        let total = x.linhas.len().max(y.linhas.len());
        if let (Some(i), Some(j)) = ((0..total).find(dif), (0..total).rev().find(dif)) {
            let mut c = Aabb {
                min: x.caixa.min.min(y.caixa.min),
                max: x.caixa.max.max(y.caixa.max),
            };
            c.min.z = x.z0 + (i as f32 - 1.0) * x.cell;
            c.max.z = x.z0 + (j as f32 + 1.0) * x.cell;
            out.push(c);
        }
    }
    out.extend(
        b.iter()
            .zip(&usados)
            .filter(|(_, u)| !**u)
            .map(|(y, _)| y.caixa),
    );
}

/// Deslocamento de um colisor móvel, m, que não acorda quem está em volta.
const TREMOR: f32 = 1.0e-3;
/// Velocidade de um colisor móvel, m/s, abaixo da qual só o deslocamento acumulado acorda.
const VELOCIDADE_TREMOR: f32 = 0.02;

/// Célula de uma posição para a busca de toques.
fn celula(p: Vec3, inv: f32) -> [i32; 3] {
    crate::grid::cell_coord(p, inv)
}

/// Partículas novas começam sem histórico de sono (o slot pode ter sido de outra).
pub(crate) fn consumir_nascidas(sim: &mut Sim) {
    for i in std::mem::take(&mut sim.particles.nascidas) {
        if let (Some(q), Some(g)) = (
            sim.sono.quieto.get_mut(i as usize),
            sim.sono.ilha.get_mut(i as usize),
        ) {
            // a de [`Sim::continuar_dormindo`] e a de [`Sim::continuar_dormindo_juntas`] já nascem com o delas
            if *g != 0 && *q == PEDIDO && dorme(sim.particles.flags[i as usize]) {
                continue;
            }
            *q = 0;
            *g = 0;
        }
    }
}

/// Começo do passo: aplica os pedidos de acordar e propaga pelas ilhas.
pub(crate) fn inicio(sim: &mut Sim) {
    let n = sim.particles.len();
    sim.sono.quieto.resize(n, 0);
    sim.sono.ilha.resize(n, 0);
    consumir_nascidas(sim);
    // os pedidos de repouso param aqui, na pose que o último passo deixou
    for (i, q) in sim.sono.quieto.iter_mut().enumerate() {
        if *q == PEDIDO {
            *q = 0;
            // a solta já veio parada: se tem velocidade, foi empurrada depois e acorda
            if dorme(sim.particles.flags[i]) && sim.sono.ilha[i] != SOLTA {
                sim.particles.vel[i] = Vec3::ZERO;
                sim.particles.prev[i] = sim.particles.pos[i];
            }
        }
    }
    let mut regioes = std::mem::take(&mut sim.sono.regioes);
    let toques = std::mem::take(&mut sim.sono.toques);
    // colisores: a comparação com a cópia do último passo é o caso comum (nada mudou)
    if !sim.sono.iniciado || sim.cache.colisores_vistos.as_ref() != Some(&sim.colliders) {
        let novas = marcar(sim);
        if sim.sono.iniciado {
            mudancas(&sim.sono.marcas, &novas, &mut regioes);
        }
        sim.sono.marcas = novas;
        sim.cache.colisores_vistos = Some(sim.colliders.clone());
        sim.cache.revisao_colisores += 1;
    }
    // a referência só muda quando o colisor sai da tolerância: o tremor de um corpo apoiado ou boiando não
    // acorda nada, e um movimento lento acorda assim que se acumula
    let moveis: Vec<(u64, Aabb)> = (sim.moveis.iter().enumerate())
        .map(|(k, m)| {
            let c = m.forma_em(0.0).aabb();
            let perto = |a: Vec3, b: Vec3| a == b || (a - b).abs().max_element() < TREMOR;
            match sim.sono.moveis.get(k) {
                Some((chave, r))
                    if *chave == m.chave && perto(r.min, c.min) && perto(r.max, c.max) =>
                {
                    (m.chave, *r)
                }
                _ => (m.chave, c),
            }
        })
        .collect();
    for (a, b) in [(&sim.sono.moveis, &moveis), (&moveis, &sim.sono.moveis)] {
        regioes.extend(a.iter().filter(|x| !b.contains(x)).map(|x| x.1));
    }
    sim.sono.moveis = moveis;
    let primeiro = !sim.sono.iniciado;
    sim.sono.iniciado = true;
    let g = sim.config.gravity;
    let gravidade_mudou = sim.sono.gravidade.is_some_and(|a| a != g);
    sim.sono.gravidade = Some(g);
    if sim.particles.flags.iter().all(|f| !dorme(*f)) {
        sim.sono.ilha.iter_mut().for_each(|g| *g = 0);
        return;
    }
    pancadas(sim);
    let tudo = gravidade_mudou;
    let desligado = !sim.config.sono;
    // colisores móveis e cinemáticas em movimento, com o caminho do passo
    let dt = sim.config.dt;
    let mut caixas: Vec<Aabb> = Vec::new();
    for m in &sim.moveis {
        let (a, b) = (m.forma_em(0.0).aabb(), m.forma_em(dt).aabb());
        let giro = m.angular.length() * 0.5 * (a.max - a.min).length();
        if m.velocidade.length() + giro > VELOCIDADE_TREMOR {
            caixas.push(Aabb {
                min: a.min.min(b.min),
                max: a.max.max(b.max),
            });
        }
    }
    let mut pontos = toques;
    for (&i, &t) in &sim.kinematic_targets {
        if sim.particles.is_alive(i) {
            let (x, r) = (
                sim.particles.pos[i as usize],
                sim.particles.radius[i as usize],
            );
            if (t - x).length() > 1e-4 {
                pontos.push((t, r));
            }
        }
    }
    let rmax = sim
        .particles
        .radius
        .iter()
        .copied()
        .chain(pontos.iter().map(|p| p.1))
        .fold(1e-3f32, f32::max);
    let inv = 1.0 / (2.5 * rmax);
    let mut celulas: Vec<([i32; 3], usize)> = pontos
        .iter()
        .enumerate()
        .map(|(k, p)| (celula(p.0, inv), k))
        .collect();
    celulas.sort_unstable();
    let p = &mut sim.particles;
    let (pos, radius, vel) = (&p.pos, &p.radius, &p.vel);
    let ilha = &sim.sono.ilha;
    let caiu = |c: &Aabb, x: Vec3, r: f32| {
        x.cmpge(c.min - Vec3::splat(r)).all() && x.cmple(c.max + Vec3::splat(r)).all()
    };
    let n = p.flags.len();
    let flags = SlicePtr::new(&mut p.flags);
    equipe::cada(n, PAR_LIGHT, 256, |i| {
        // SAFETY: cada índice uma vez.
        let f = unsafe { flags.get(i) };
        if !dorme(*f) || f.contains(ParticleFlags::DEAD) {
            return;
        }
        let (x, r) = (pos[i], radius[i] * 1.5);
        let perto = || {
            let c = celula(x, inv);
            (-1..=1).any(|dz| {
                (-1..=1).any(|dy| {
                    (-1..=1).any(|dx| {
                        let k = [c[0] + dx, c[1] + dy, c[2] + dz];
                        let s = celulas.partition_point(|q| q.0 < k);
                        celulas[s..].iter().take_while(|q| q.0 == k).any(|q| {
                            let (y, ry) = pontos[q.1];
                            (x - y).length() < 1.25 * (radius[i] + ry)
                        })
                    })
                })
            })
        };
        if tudo
                || (desligado && ilha[i] != 0)
                // escrita por fora numa partícula parada
                || vel[i] != Vec3::ZERO
                || (ilha[i] != 0 && f.contains(ParticleFlags::BURNING))
                || (!primeiro && regioes.iter().any(|c| caiu(c, x, r)))
                || caixas.iter().any(|c| caiu(c, x, r))
                || (!celulas.is_empty() && perto())
        {
            f.remove(ParticleFlags::SLEEPING);
        }
    });
    propagar(sim);
}

/// Ilhas com alguma partícula acordada acordam inteiras.
pub(crate) fn propagar(sim: &mut Sim) {
    let flags = &sim.particles.flags;
    let ilha = &mut sim.sono.ilha;
    if ilha.len() != flags.len() {
        ilha.resize(flags.len(), 0);
    }
    let mut acordar: Vec<u32> = ilha
        .iter()
        .zip(flags)
        .filter(|(g, f)| **g != 0 && **g != SOLTA && !dorme(**f))
        .map(|(g, _)| *g)
        .collect();
    // grão solto acordado: só ele
    for (g, _) in ilha
        .iter_mut()
        .zip(flags)
        .filter(|(g, f)| **g == SOLTA && !dorme(**f))
    {
        *g = 0;
    }
    if acordar.is_empty() {
        return;
    }
    acordar.sort_unstable();
    acordar.dedup();
    let quieto = &mut sim.sono.quieto;
    quieto.resize(sim.particles.flags.len(), 0);
    for ((g, f), q) in ilha
        .iter_mut()
        .zip(sim.particles.flags.iter_mut())
        .zip(quieto.iter_mut())
    {
        if *g != 0 && acordar.binary_search(g).is_ok() {
            f.remove(ParticleFlags::SLEEPING);
            *g = 0;
            *q = 0;
        }
    }
}

pub(crate) fn raiz(pai: &mut [u32], mut x: u32) -> u32 {
    while pai[x as usize] != x {
        pai[x as usize] = pai[pai[x as usize] as usize];
        x = pai[x as usize];
    }
    x
}

pub(crate) fn unir(pai: &mut [u32], a: u32, b: u32) {
    let (a, b) = (raiz(pai, a), raiz(pai, b));
    if a != b {
        // raiz = menor índice: não depende da ordem das uniões
        pai[a.max(b) as usize] = a.min(b);
    }
}

/// Em quantas buscas de ilhas a varredura do apoio passa por todas as partículas.
const FATIAS: u8 = 8;
/// Alcance do apoio, em distâncias de contato.
const APOIO_ALCANCE: f32 = 1.6;
/// Queda do apoio que acorda: a de uma vizinha encostada que se foi (0,375), com folga para o tremor das que
/// ficaram.
const APOIO_PERDIDO: f32 = 0.25;
/// Quanto vale um colisor encostado: o plano ocupa o lugar de umas três vizinhas.
const APOIO_COLISOR: f32 = 3.0;

/// Quem está em volta de uma partícula: as outras e os colisores.
struct Volta<'a> {
    sim: &'a Sim,
    grade: levels::LevelGrid,
    moveis: Vec<(Aabb, crate::collider::Forma)>,
}

impl<'a> Volta<'a> {
    fn nova(sim: &'a Sim, mut grade: levels::LevelGrid) -> Self {
        let p = &sim.particles;
        let classe: Vec<u8> = (0..p.len())
            .map(|i| {
                let fora = ParticleFlags::DEAD.0 | ParticleFlags::NO_COLLIDE.0;
                (p.flags[i].0 & fora == 0 && p.phase[i] != Phase::Gas) as u8 * K_GRID
            })
            .collect();
        let lv = levels::Levels::compute(&p.radius, &classe);
        let planar = sim.config.dim == crate::sim::Dim::D2;
        grade.build(&p.pos, &p.radius, lv, planar, |i| classe[i] != 0);
        Self {
            sim,
            grade,
            moveis: (sim.moveis.iter())
                .map(|m| m.forma_em(sim.config.dt))
                .map(|f| (f.aabb(), f))
                .collect(),
        }
    }

    /// Quanto apoio `i` tem em volta: cada vizinha e cada colisor pesa mais quanto mais perto. Nunca é zero
    /// para quem encosta em algo.
    fn apoio(&self, i: u32) -> f32 {
        let p = &self.sim.particles;
        let (x, r) = (p.pos[i as usize], p.radius[i as usize]);
        // `d`: distância entre centros sobre a de contato
        let peso = |d: f32| (1.0 - d / APOIO_ALCANCE).max(0.0);
        let mut soma = 0.0f32;
        self.grade.for_each_candidate(x, r, false, 0, |j, xj, _| {
            if j != i {
                soma += peso((xj - x).length() / (r + p.radius[j as usize]));
            }
        });
        // a superfície do colisor no lugar da de uma vizinha de mesmo raio
        let lim = (2.0 * APOIO_ALCANCE - 1.0) * r;
        let perto = |c: &Aabb| {
            let l = Vec3::splat(lim);
            x.cmpge(c.min - l).all() && x.cmple(c.max + l).all()
        };
        let mut tocar = |d: f32| soma += APOIO_COLISOR * peso((d.max(0.0) + r) / (2.0 * r));
        for (c, marca) in self.sim.colliders.iter().zip(&self.sim.sono.marcas) {
            if perto(&marca.caixa) {
                tocar(c.shape.sdf(x).0);
            }
        }
        for (caixa, f) in &self.moveis {
            if perto(caixa) {
                tocar(f.sdf(x).0);
            }
        }
        soma
    }
}

/// Acorda a partícula solta que dorme sem o apoio que tinha. O apoio que sai depressa já a acorda no contato;
/// o que escorre devagar, ou o que some sem ninguém acordado por perto, não. Confere todas as que têm alguém
/// acordado perto e uma fatia das outras por vez, até passar por todas depois da última mudança.
fn conferir_apoio(sim: &mut Sim) {
    let p = &sim.particles;
    if sim.config.gravity == Vec3::ZERO || !sim.sono.ilha.contains(&SOLTA) {
        return;
    }
    let acordados: Vec<u32> = (0..p.len())
        .filter(|&i| {
            let fora = ParticleFlags::DEAD.0 | ParticleFlags::NO_COLLIDE.0;
            p.flags[i].0 & fora == 0 && p.inv_mass[i] > 0.0 && !dorme(p.flags[i])
        })
        .map(|i| i as u32)
        .collect();
    if !acordados.is_empty() {
        sim.sono.varrer = FATIAS;
    } else if sim.sono.varrer == 0 {
        return;
    }
    let grade = std::mem::take(&mut sim.cache.grade_sono);
    let volta = Volta::nova(sim, grade);
    let (p, ilha) = (&sim.particles, &sim.sono.ilha);
    let solta = |k: usize| ilha[k] == SOLTA && dorme(p.flags[k]);
    let mut ver: Vec<u32> = equipe::juntar(acordados.len(), PAR_MIN, 64, |r, v| {
        for &i in &acordados[r] {
            let (x, r) = (p.pos[i as usize], p.radius[i as usize]);
            volta.grade.for_each_candidate(x, r, false, 0, |j, xj, _| {
                let lim = 1.5 * (r + p.radius[j as usize]);
                if solta(j as usize) && (x - xj).length_squared() < lim * lim {
                    v.push(j);
                }
            });
        }
    });
    let fatia = (sim.step_index / INTERVALO_ILHAS % FATIAS as u64) as usize;
    let resto = (fatia..p.len()).step_by(FATIAS as usize);
    ver.extend(resto.filter(|&k| solta(k)).map(|k| k as u32));
    ver.sort_unstable();
    ver.dedup();
    let guardado = &sim.sono.apoio;
    let tinha = |i: u32| guardado.get(i as usize).copied().unwrap_or(0.0);
    // (partícula, apoio a guardar; 0 = perdeu)
    let agora: Vec<(u32, f32)> = equipe::juntar(ver.len(), PAR_MIN, 64, |r, v| {
        v.extend(ver[r].iter().filter_map(|&i| {
            let (antes, agora) = (tinha(i), volta.apoio(i));
            if antes == 0.0 {
                // estado salvo antes de isto existir: vale o que há agora
                return Some((i, agora));
            }
            (agora < antes - APOIO_PERDIDO).then_some((i, 0.0))
        }));
    });
    sim.cache.grade_sono = volta.grade;
    sim.sono.varrer = sim.sono.varrer.saturating_sub(1);
    sim.sono.apoio.resize(sim.particles.len(), 0.0);
    for (i, m) in agora {
        let i = i as usize;
        sim.sono.apoio[i] = m;
        if m == 0.0 {
            sim.particles.flags[i].remove(ParticleFlags::SLEEPING);
            sim.sono.ilha[i] = 0;
            sim.sono.quieto[i] = 0;
            sim.sono.varrer = FATIAS;
        }
    }
}

/// Tamanho da peça que sente uma pancada, m: o pedaço da estrutura a até esta distância do ponto atingido.
const PECA: f32 = 0.6;
/// Lado das células em que se procura quem vai bater, m.
const LADO_BATIDA: f32 = 0.25;

/// Acorda a estrutura em que soltas (gota, grão, pedra) vão bater neste passo, se o impulso, sozinho ou com os outros
/// do mesmo passo, dá à peça atingida a velocidade que acorda: `SimConfig::wake_speed` para o líquido, e para o sólido
/// a que já conta como sair do lugar (duas vezes `SimConfig::limiar_sono`). Não basta a velocidade de quem bate: uma
/// gota de chuva não acorda um telhado, uma pedra acorda, e uma enxurrada também.
///
/// Antes do passo, e não depois: quem dorme é um obstáculo parado, e a pancada que ele recebesse dormindo se perderia.
fn pancadas(sim: &mut Sim) {
    let (p, presa) = (&sim.particles, &sim.cache.presa);
    let n = p.len();
    if presa.len() != n {
        return;
    }
    let (minima, dt) = (sim.config.wake_speed, sim.config.dt);
    let ligada = |k: usize| {
        presa[k] != 0
            && dorme(p.flags[k])
            && p.is_alive(k as u32)
            && p.phase[k] == Phase::Solid
            && p.inv_mass[k] > 0.0
    };
    let fora = ParticleFlags::DEAD.0
        | ParticleFlags::SLEEPING.0
        | ParticleFlags::FIXED.0
        | ParticleFlags::KINEMATIC.0
        | ParticleFlags::NO_COLLIDE.0;
    let vem: Vec<u32> = (0..n)
        .filter(|&i| {
            presa[i] == 0
                && p.flags[i].0 & fora == 0
                && p.inv_mass[i] > 0.0
                && p.phase[i] != Phase::Gas
                && p.vel[i].length_squared() > minima * minima
        })
        .map(|i| i as u32)
        .collect();
    if vem.is_empty() {
        return;
    }
    let maior = (0..n).filter(|&k| ligada(k)).map(|k| p.radius[k]);
    let Some(maior) = maior.reduce(f32::max) else {
        return;
    };
    // células por onde cada uma passa, com a folga de quem ela pode tocar
    let inv = 1.0 / LADO_BATIDA;
    let alcance = |i: usize| 1.1 * (p.radius[i] + maior);
    let mut celulas: Vec<([i32; 3], u32)> = Vec::new();
    for (q, &i) in vem.iter().enumerate() {
        let (i, a) = (i as usize, Vec3::splat(alcance(i as usize)));
        let anda = p.vel[i].clamp_length_max(sim.config.max_velocity) * dt;
        let trechos = (anda.length() * inv).ceil().max(1.0);
        for k in 0..trechos as u32 {
            let (x, y) = (
                p.pos[i] + anda * (k as f32 / trechos),
                p.pos[i] + anda * ((k + 1) as f32 / trechos),
            );
            let (lo, hi) = (celula(x.min(y) - a, inv), celula(x.max(y) + a, inv));
            for cz in lo[2]..=hi[2] {
                for cy in lo[1]..=hi[1] {
                    for cx in lo[0]..=hi[0] {
                        celulas.push(([cx, cy, cz], q as u32));
                    }
                }
            }
        }
    }
    celulas.sort_unstable();
    celulas.dedup();
    // a primeira que cada uma toca: (distância até tocar, partícula, massa que o impulso acorda)
    let mut alvo = vec![(f32::MAX, u32::MAX, 0.0f32); vem.len()];
    for k in (0..n).filter(|&k| ligada(k)) {
        let c = celula(p.pos[k], inv);
        let s = celulas.partition_point(|q| q.0 < c);
        for &(_, q) in celulas[s..].iter().take_while(|q| q.0 == c) {
            let i = vem[q as usize] as usize;
            let v = p.vel[i].length();
            let (d, rel) = (p.vel[i] / v, p.pos[k] - p.pos[i]);
            let r = 1.1 * (p.radius[i] + p.radius[k]);
            let ao_longo = rel.dot(d);
            let lado2 = rel.length_squared() - ao_longo * ao_longo;
            if ao_longo <= 0.0 || lado2 >= r * r {
                continue;
            }
            let toca = (ao_longo - (r * r - lado2).sqrt()).max(0.0);
            if toca > v.min(sim.config.max_velocity) * dt || toca >= alvo[q as usize].0 {
                continue;
            }
            let quique = |i: usize| sim.materials.get(p.material[i]).restitution;
            let normal = (rel - d * toca).normalize_or(d).dot(d).max(0.0);
            let j = v * normal * (1.0 + 0.5 * (quique(i) + quique(k))) / p.inv_mass[i];
            let acorda = match p.phase[i] {
                Phase::Liquid => minima,
                _ => minima.min(2.0 * sim.config.limiar_sono),
            };
            alvo[q as usize] = (toca, k as u32, j / acorda);
        }
    }
    // pancadas juntas por estrutura e por célula
    let ilha = &sim.sono.ilha;
    let de = |k: usize| (ilha.get(k).copied().unwrap_or(0), p.body[k]);
    let mut golpes = std::collections::BTreeMap::<_, (f32, Vec3, u32)>::new();
    for &(_, k, j) in alvo.iter().filter(|a| a.1 != u32::MAX && a.2 > 0.0) {
        let x = p.pos[k as usize];
        let c = golpes
            .entry((de(k as usize), celula(x, 1.0 / PECA)))
            .or_insert((0.0, Vec3::ZERO, k));
        c.0 += j;
        c.1 += x * j;
    }
    if golpes.is_empty() {
        return;
    }
    let golpes: Vec<_> = (golpes.into_iter())
        .map(|((quem, _), (j, x, k))| (quem, j, x / j, k))
        .collect();
    let mut massa = vec![0.0f32; golpes.len()];
    for k in (0..n).filter(|&k| ligada(k)) {
        for (g, m) in golpes.iter().zip(&mut massa) {
            if de(k) == g.0 && p.pos[k].distance_squared(g.2) < PECA * PECA {
                *m += 1.0 / p.inv_mass[k];
            }
        }
    }
    let mut acordar = Vec::new();
    for (g, m) in golpes.iter().zip(&massa) {
        let perto =
            |o: &&(_, f32, Vec3, u32)| o.0 == g.0 && o.2.distance_squared(g.2) < PECA * PECA;
        let j: f32 = golpes.iter().filter(perto).map(|o| o.1).sum();
        if j > *m {
            acordar.push(g.3);
        }
    }
    for k in acordar {
        sim.particles.flags[k as usize].remove(ParticleFlags::SLEEPING);
    }
}

/// Fim do passo: conta o tempo parado de cada partícula e põe para dormir as ilhas quietas.
pub(crate) fn fim(sim: &mut Sim) {
    let n = sim.particles.len();
    sim.sono.quieto.resize(n, 0);
    sim.sono.ilha.resize(n, 0);
    if !sim.config.sono {
        return;
    }
    let p = &sim.particles;
    let lim2 = sim.config.limiar_sono * sim.config.limiar_sono;
    let amb = sim.config.ambient_temperature;
    let acordada = |i: usize| -> bool {
        let f = p.flags[i];
        p.inv_mass[i] > 0.0
            && f.0
                & (ParticleFlags::DEAD.0
                    | ParticleFlags::FIXED.0
                    | ParticleFlags::KINEMATIC.0
                    | ParticleFlags::SLEEPING.0)
                == 0
    };
    let conta = |(i, q): (usize, &mut u16)| {
        let quieta = acordada(i)
            && p.phase[i] != Phase::Gas
            && !p.flags[i].contains(ParticleFlags::BURNING)
            && p.vel[i].length_squared() < lim2
            && (p.temperature[i] - amb).abs() < CALOR_SEM_SONO;
        *q = if *q == PEDIDO && dorme(p.flags[i]) {
            // pedido feito com este passo em voo: vale no começo do próximo
            PEDIDO
        } else if quieta {
            q.saturating_add(1).min(PEDIDO - 1)
        } else {
            0
        };
    };
    if n >= PAR_LIGHT {
        sim.sono
            .quieto
            .par_iter_mut()
            .enumerate()
            .with_min_len(PAR_MIN)
            .for_each(conta);
    } else {
        sim.sono.quieto.iter_mut().enumerate().for_each(conta);
    }
    if !sim.step_index.is_multiple_of(INTERVALO_ILHAS) {
        return;
    }
    conferir_apoio(sim);
    let p = &sim.particles;
    let acordada = |i: usize| -> bool {
        let f = p.flags[i];
        p.inv_mass[i] > 0.0
            && f.0
                & (ParticleFlags::DEAD.0
                    | ParticleFlags::FIXED.0
                    | ParticleFlags::KINEMATIC.0
                    | ParticleFlags::SLEEPING.0)
                == 0
    };
    let passos = (sim.config.tempo_sono / sim.config.dt.max(1e-6))
        .ceil()
        .clamp(1.0, u16::MAX as f32) as u16;
    if !sim.sono.quieto.iter().any(|&q| q >= passos) {
        return;
    }
    let quieto = &sim.sono.quieto;
    let mut pai: Vec<u32> = (0..n as u32).collect();
    let c = &sim.constraints;
    let mut ligada = vec![false; n];
    let mut ligar = |ids: &[u32]| {
        let mut a = None;
        for &k in ids {
            if k == NONE_INDEX || k as usize >= n || !acordada(k as usize) {
                continue;
            }
            ligada[k as usize] = true;
            match a {
                None => a = Some(k),
                Some(a) => unir(&mut pai, a, k),
            }
        }
    };
    for d in c.distance.iter().filter(|d| !d.broken) {
        ligar(&[d.a, d.b]);
    }
    for v in &c.volume {
        ligar(&v.p);
    }
    for a in &c.angle {
        ligar(&[a.a, a.b, a.c]);
    }
    for m in &c.muscle {
        ligar(&[m.a, m.b]);
    }
    for g in &c.shape {
        ligar(&g.particles);
    }
    // contatos entre as acordadas, pela grade em níveis (pares na ordem da grade)
    let classe: Vec<u8> = (0..n)
        .map(|i| {
            if acordada(i) && !p.flags[i].contains(ParticleFlags::NO_COLLIDE) {
                K_GRID
            } else {
                0
            }
        })
        .collect();
    let planar = sim.config.dim == crate::sim::Dim::D2;
    let lv = levels::Levels::compute(&p.radius, &classe);
    let mut grade = std::mem::take(&mut sim.cache.grade_sono);
    grade.build(&p.pos, &p.radius, lv, planar, |i| classe[i] != 0);
    let ids = grade.sorted();
    let pares: Vec<(u32, u32)> = equipe::juntar(ids.len(), PAR_MIN, 64, |r, v| {
        for &i in &ids[r] {
            let k = i as usize;
            let l = grade.level(i).max(0) as usize;
            grade.for_each_candidate(p.pos[k], p.radius[k], false, l, |j, xj, _| {
                let lim = (p.radius[k] + p.radius[j as usize]) * (1.0 + 2.0 * CONTACT_SLOP);
                if j != i && (p.pos[k] - xj).length_squared() < lim * lim {
                    v.push((i, j));
                }
            });
        }
    });
    sim.cache.grade_sono = grade;
    // grão ou líquido solto: sem restrição nenhuma
    let grao = |i: u32| !ligada[i as usize];
    let mut junto = vec![false; n];
    for (a, b) in pares {
        if grao(a) && grao(b) && p.escoa(a) && p.escoa(b) {
            // a poça adormece junta
            unir(&mut pai, a, b);
        } else if grao(a) || grao(b) {
            // não une: só não dorme quem encosta em algo agitado
            for (x, y) in [(a, b), (b, a)] {
                junto[y as usize] |= quieto[x as usize] < passos;
            }
        } else {
            unir(&mut pai, a, b);
        }
    }
    // uma partícula agitada, ou um músculo ativo, mantém a ilha acordada
    let mut agitada = vec![false; n];
    // numa poça, poucas lentas demais para dormir não seguram o resto (ela dorme inteira: parte dormindo e
    // parte acordada ficariam se empurrando), mas nenhuma pode estar escorrendo de verdade
    let mut poca = vec![(0u32, 0u32); n];
    let corre = CORRE * sim.config.limiar_sono;
    for (i, &q) in quieto.iter().enumerate() {
        if !acordada(i) {
            continue;
        }
        let r = raiz(&mut pai, i as u32) as usize;
        let inquieta = q < passos || junto[i];
        if grao(i as u32) && p.escoa(i as u32) {
            poca[r].0 += inquieta as u32;
            poca[r].1 += 1;
            agitada[r] |= p.vel[i].length() > corre;
        } else if inquieta {
            agitada[r] = true;
        }
    }
    for (a, (inquietas, total)) in agitada.iter_mut().zip(poca) {
        *a |= inquietas as f32 > POCA_INQUIETA * total as f32;
    }
    for m in &c.muscle {
        if m.activation > 0.01 && (m.a as usize) < n && acordada(m.a as usize) {
            let r = raiz(&mut pai, m.a);
            agitada[r as usize] = true;
        }
    }
    let mut id_da_raiz = vec![0u32; n];
    let mut novas: Vec<(usize, u32)> = Vec::new();
    for i in 0..n {
        if !acordada(i) {
            continue;
        }
        let r = raiz(&mut pai, i as u32) as usize;
        if agitada[r] {
            continue;
        }
        if grao(i as u32) {
            novas.push((i, SOLTA));
            continue;
        }
        if id_da_raiz[r] == 0 {
            sim.sono.ultima = ((sim.sono.ultima + 1) % SOLTA).max(1);
            id_da_raiz[r] = sim.sono.ultima;
        }
        novas.push((i, id_da_raiz[r]));
    }
    // as soltas guardam o apoio que têm; sem nenhum, não dormem
    let soltas: Vec<u32> = (novas.iter())
        .filter(|n| n.1 == SOLTA)
        .map(|n| n.0 as u32)
        .collect();
    sim.sono.apoio.resize(n, 0.0);
    if !soltas.is_empty() && sim.config.gravity != Vec3::ZERO {
        let grade = std::mem::take(&mut sim.cache.grade_sono);
        let volta = Volta::nova(sim, grade);
        let apoios: Vec<f32> = equipe::juntar(soltas.len(), PAR_MIN, 64, |r, v| {
            v.extend(soltas[r].iter().map(|&i| volta.apoio(i)));
        });
        sim.cache.grade_sono = volta.grade;
        for (&i, m) in soltas.iter().zip(apoios) {
            sim.sono.apoio[i as usize] = m;
        }
        novas.retain(|&(i, g)| g != SOLTA || sim.sono.apoio[i] > 0.0);
    }
    for (i, g) in novas {
        sim.sono.ilha[i] = g;
        let p = &mut sim.particles;
        p.flags[i].insert(ParticleFlags::SLEEPING);
        p.vel[i] = Vec3::ZERO;
        p.prev[i] = p.pos[i];
    }
}
