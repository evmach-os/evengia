//! Passo em voo: o resultado de um passo lançado na GPU, aplicado **sempre** no começo do passo
//! seguinte.
//!
//! Entre o lançamento e a aplicação o resto da engine continua lendo e editando a simulação. A
//! [`Sombra`] guarda o estado que foi enviado; na aplicação, cada campo que ninguém mexeu recebe o
//! resultado, e o que foi editado recebe o resultado **mais a edição** (impulso somado à velocidade,
//! calor somado à temperatura). Partículas removidas ou trocadas nesse meio-tempo ficam como estão. A
//! ordem não depende de quando a GPU termina.
//!
//! O passo em voo faz parte do estado: ao serializar ou copiar a [`Sim`], ele é esperado e vai junto.
//! Este módulo não depende da feature `gpu`: um snapshot tirado com a GPU pode ser aberto sem ela.

use super::params::COMPACT_INTERVAL;
#[cfg(feature = "gpu")]
use super::view::SlicePtr;
use super::{ImpactRec, StepStats, events, flutuacao, shape};
use crate::collider::ColisorMovel;
use crate::event::SimEvent;
use crate::particle::ParticleFlags;
use crate::sim::Sim;
use glam::{Quat, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Mutex;

/// Estado das partículas como foi enviado.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sombra {
    pub(crate) pos: Vec<Vec3>,
    pub(crate) vel: Vec<Vec3>,
    /// Inverso de massa, raio, temperatura, umidade e dano.
    pub(crate) esc: Vec<[f32; 5]>,
    pub(crate) flags: Vec<ParticleFlags>,
}

#[cfg(feature = "gpu")]
impl Sombra {
    /// Ajusta para `n` partículas e preenche cada campo com `f`, reaproveitando os vetores.
    pub(crate) fn preencher(
        &mut self,
        n: usize,
        pos: impl Fn(usize) -> Vec3 + Sync + Send,
        vel: impl Fn(usize) -> Vec3 + Sync + Send,
        esc: impl Fn(usize) -> ([f32; 5], ParticleFlags) + Sync + Send,
    ) {
        self.pos.resize(n, Vec3::ZERO);
        self.vel.resize(n, Vec3::ZERO);
        self.esc.resize(n, [0.0; 5]);
        self.flags.resize(n, ParticleFlags::NONE);
        let (a, b, c, d) = (
            SlicePtr::new(&mut self.pos),
            SlicePtr::new(&mut self.vel),
            SlicePtr::new(&mut self.esc),
            SlicePtr::new(&mut self.flags),
        );
        super::equipe::cada(n, super::PAR_LIGHT, 1024, |i| {
            // SAFETY: cada índice uma vez.
            unsafe {
                *a.get(i) = pos(i);
                *b.get(i) = vel(i);
                (*c.get(i), *d.get(i)) = esc(i);
            }
        });
    }

    /// Copia o estado atual.
    pub(crate) fn copiar(&mut self, sim: &Sim) {
        let p = &sim.particles;
        self.preencher(
            p.len(),
            |i| p.pos[i],
            |i| p.vel[i],
            |i| {
                let e = [
                    p.inv_mass[i],
                    p.radius[i],
                    p.temperature[i],
                    p.moisture[i],
                    p.damage[i],
                ];
                (e, p.flags[i])
            },
        );
    }
}

/// Resultado de um passo, na ordem original das partículas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResultadoPasso {
    /// Estado enviado.
    pub(crate) antes: Sombra,
    /// Estado depois do passo.
    pub(crate) depois: Sombra,
    /// Impacto e respingo mais fortes de cada partícula.
    pub(crate) impacto: Vec<ImpactRec>,
    /// Restrições de distância que quebraram: (índice no envio, a, b).
    pub(crate) quebras: Vec<(u32, u32, u32)>,
    /// Saída dos músculos, no índice do envio: (a, b, tensão, comprimento).
    pub(crate) musculos: Vec<(u32, u32, f32, f32)>,
    /// Rotação dos grupos: (primeira partícula, quantidade, rotação).
    pub(crate) grupos: Vec<(u32, u32, Quat)>,
    /// Colisores móveis do passo e o que receberam (ponto fixo).
    pub(crate) moveis: Vec<ColisorMovel>,
    pub(crate) acum: Vec<i64>,
    /// Estatísticas.
    pub(crate) stats: StepStats,
    /// Passo de tempo.
    pub(crate) dt: f32,
    /// Passos rodados (mais de um só no uso direto do `GpuSolver`).
    pub(crate) passos: u32,
    /// Resto das posições de `depois` (vazio perto da origem; ver [`crate::Particles::resto`]).
    #[serde(deserialize_with = "crate::formato::novo_na_4")]
    pub(crate) resto: Vec<Vec3>,
}

/// Espera o resultado (bloqueia). Sem a feature `gpu` ninguém lança passos.
#[cfg_attr(not(feature = "gpu"), allow(dead_code))]
type Espera = Box<dyn FnOnce() -> Result<ResultadoPasso, String> + Send>;

#[derive(Default)]
enum Estado {
    #[default]
    Nenhum,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    Lancado(Espera),
    Pronto(Box<ResultadoPasso>),
    Falhou(String),
}

/// Passo lançado e ainda não aplicado (vazio na CPU).
#[derive(Default)]
pub struct Voo(Mutex<Estado>);

impl std::fmt::Debug for Voo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let e = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f.write_str(match &*e {
            Estado::Nenhum => "Voo(nenhum)",
            Estado::Lancado(_) => "Voo(lançado)",
            Estado::Pronto(_) => "Voo(pronto)",
            Estado::Falhou(_) => "Voo(falhou)",
        })
    }
}

impl Voo {
    /// Guarda um passo lançado.
    #[cfg(feature = "gpu")]
    pub(crate) fn lancar(&mut self, espera: Espera) {
        *self.0.get_mut().unwrap_or_else(|e| e.into_inner()) = Estado::Lancado(espera);
    }

    /// Há um passo lançado.
    #[cfg(feature = "gpu")]
    pub(crate) fn ha(&mut self) -> bool {
        !matches!(
            self.0.get_mut().unwrap_or_else(|e| e.into_inner()),
            Estado::Nenhum
        )
    }

    fn resolver(e: &mut Estado) {
        if let Estado::Lancado(_) = e
            && let Estado::Lancado(f) = std::mem::take(e)
        {
            *e = match f() {
                Ok(r) => Estado::Pronto(Box::new(r)),
                Err(c) => Estado::Falhou(c),
            };
        }
    }

    /// Tira o passo lançado, esperando por ele.
    pub(crate) fn tomar(&mut self) -> Option<Result<Box<ResultadoPasso>, String>> {
        let e = self.0.get_mut().unwrap_or_else(|e| e.into_inner());
        Self::resolver(e);
        match std::mem::take(e) {
            Estado::Pronto(r) => Some(Ok(r)),
            Estado::Falhou(c) => Some(Err(c)),
            _ => None,
        }
    }

    fn com<R>(&self, f: impl FnOnce(Result<Option<&ResultadoPasso>, &str>) -> R) -> R {
        let mut e = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Self::resolver(&mut e);
        match &*e {
            Estado::Pronto(r) => f(Ok(Some(r))),
            Estado::Falhou(c) => f(Err(c)),
            _ => f(Ok(None)),
        }
    }
}

impl Clone for Voo {
    fn clone(&self) -> Self {
        Self(Mutex::new(self.com(|r| match r {
            Ok(Some(r)) => Estado::Pronto(Box::new(r.clone())),
            Ok(None) => Estado::Nenhum,
            Err(c) => Estado::Falhou(c.to_string()),
        })))
    }
}

impl Serialize for Voo {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.com(|r| {
            let v: Result<Option<&ResultadoPasso>, &str> = r;
            v.serialize(s)
        })
    }
}

impl<'de> Deserialize<'de> for Voo {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Result::<Option<Box<ResultadoPasso>>, String>::deserialize(d)?;
        Ok(Self(Mutex::new(match v {
            Ok(Some(r)) => Estado::Pronto(r),
            Ok(None) => Estado::Nenhum,
            Err(c) => Estado::Falhou(c),
        })))
    }
}

/// Resultado `r`, ou o resultado mais o que foi editado desde o envio (`a` → `x`).
#[inline]
fn juntar(x: f32, a: f32, r: f32) -> f32 {
    if x.to_bits() == a.to_bits() {
        r
    } else {
        r + (x - a)
    }
}

#[inline]
fn juntar3(x: Vec3, a: Vec3, r: Vec3) -> Vec3 {
    if x == a { r } else { r + (x - a) }
}

/// Aplica o resultado de um passo e o encerra (eventos, fratura, limites, tempo, sono).
///
/// Devolve o resultado gasto, para os vetores dele serem reaproveitados.
pub(crate) fn aplicar(sim: &mut Sim, mut r: ResultadoPasso) -> ResultadoPasso {
    sim.events.clear();
    let n = r.antes.pos.len().min(sim.particles.len());
    // slots que trocaram de partícula depois do envio não recebem nada
    let mut valida = vec![true; n];
    for &i in &sim.particles.nascidas {
        if let Some(v) = valida.get_mut(i as usize) {
            *v = false;
        }
    }
    let p = &mut sim.particles;
    let (a, d) = (&r.antes, &r.depois);
    let viva = |f: ParticleFlags| !f.contains(ParticleFlags::DEAD);
    for ((v, f), g) in valida.iter_mut().zip(&p.flags).zip(&a.flags) {
        *v = *v && viva(*f) && viva(*g);
    }
    let mut sairam: Vec<u32> = Vec::new();
    for (i, v) in valida.iter().enumerate() {
        if *v && !viva(d.flags[i]) {
            sairam.push(i as u32);
        }
    }
    let v = &valida;
    p.pos[..n]
        .par_iter_mut()
        .zip(p.prev[..n].par_iter_mut())
        .zip(p.vel[..n].par_iter_mut())
        .enumerate()
        .with_min_len(super::PAR_LIGHT)
        .for_each(|(i, ((x, xp), u))| {
            if v[i] {
                *x = juntar3(*x, a.pos[i], d.pos[i]);
                *u = juntar3(*u, a.vel[i], d.vel[i]);
                *xp = *x;
            }
        });
    if r.resto.is_empty() {
        p.resto.clear();
    } else {
        p.resto.resize(p.pos.len(), Vec3::ZERO);
        for (i, x) in r.resto.iter().enumerate().take(n) {
            if v[i] {
                p.resto[i] = *x;
            }
        }
    }
    p.inv_mass[..n]
        .par_iter_mut()
        .zip(p.radius[..n].par_iter_mut())
        .zip(p.temperature[..n].par_iter_mut())
        .zip(p.moisture[..n].par_iter_mut())
        .zip(p.damage[..n].par_iter_mut())
        .zip(p.flags[..n].par_iter_mut())
        .enumerate()
        .with_min_len(super::PAR_LIGHT)
        .for_each(|(i, (((((im, rr), t), w), dmg), f))| {
            if !v[i] || !viva(d.flags[i]) {
                return;
            }
            let (x, y) = (&a.esc[i], &d.esc[i]);
            // massa e raio: a proporção que o passo mudou (gota que molhou) sobre o valor atual
            if y[0] != x[0] {
                *im = if *im == x[0] { y[0] } else { *im * y[0] / x[0] };
            }
            if y[1] != x[1] {
                *rr = if *rr == x[1] { y[1] } else { *rr * y[1] / x[1] };
            }
            *t = juntar(*t, x[2], y[2]);
            *w = juntar(*w, x[3], y[3]).max(0.0);
            *dmg = juntar(*dmg, x[4], y[4]).clamp(0.0, 1.0);
            let mexidos = f.0 ^ a.flags[i].0;
            f.0 = (d.flags[i].0 & !mexidos) | (f.0 & mexidos);
        });
    // músculos e rotações: só saídas e partida a quente; valem se ainda são os mesmos
    for (m, o) in sim.constraints.muscle.iter_mut().zip(&r.musculos) {
        if (m.a, m.b) == (o.0, o.1) {
            (m.tension, m.length) = (o.2, o.3);
        }
    }
    sim.shape_rotations
        .resize(sim.constraints.shape.len(), Quat::IDENTITY);
    for ((g, q), o) in sim
        .constraints
        .shape
        .iter()
        .zip(&mut sim.shape_rotations)
        .zip(&r.grupos)
    {
        if g.particles.first() == Some(&o.0) && g.particles.len() == o.1 as usize {
            *q = o.2;
        }
    }
    // quebras: remoções feitas desde o envio só aproximam as restrições do começo da lista
    let dist = &mut sim.constraints.distance;
    let mut novas = Vec::new();
    for &(k, qa, qb) in &r.quebras {
        let ok = |i: u32| valida.get(i as usize).copied().unwrap_or(false);
        if !ok(qa) || !ok(qb) || dist.is_empty() {
            continue;
        }
        let topo = (k as usize).min(dist.len() - 1);
        let achada = (0..=topo)
            .rev()
            .find(|&q| dist[q].a == qa && dist[q].b == qb && !dist[q].broken);
        if let Some(q) = achada {
            dist[q].broken = true;
            novas.push(q as u32);
        }
    }
    novas.sort_unstable();
    if !novas.is_empty() {
        super::ensure_topology(sim);
    }
    for &k in &novas {
        let d = sim.constraints.distance[k as usize];
        let p = &sim.particles;
        let (a, b) = (d.a as usize, d.b as usize);
        sim.events.push(SimEvent::Break {
            pos: (p.pos[a] + p.pos[b]) * 0.5,
            a: d.a,
            b: d.b,
            kind: d.kind,
            material: p.material[a],
        });
    }
    sim.cache.new_breaks = novas;
    let mut impacto = std::mem::take(&mut r.impacto);
    impacto.resize(sim.particles.len(), ImpactRec::default());
    for (x, v) in impacto.iter_mut().zip(&valida) {
        if !v {
            *x = ImpactRec::default();
        }
    }
    r.impacto = std::mem::replace(&mut sim.cache.impact, impacto);
    let cores = sim.cache.stats.colors;
    sim.cache.stats = StepStats {
        colors: cores,
        ..r.stats
    };
    flutuacao::responder(sim, &r.moveis, &r.acum, r.dt);
    encerrar(sim, r.dt, r.passos.max(1), &sairam);
    r
}

/// Fim de passo comum aos dois motores: fratura dos grupos, eventos agregados, sono, limites, tempo e
/// compactação periódica. `sairam`: partículas que a GPU viu sair dos limites; só são removidas junto com as que a
/// CPU acha fora, porque remover muda os índices de ligações e grupos de que a fratura precisa.
pub(crate) fn encerrar(sim: &mut Sim, dt: f32, passos: u32, sairam: &[u32]) {
    sim.cache.stats.breaks = sim.cache.new_breaks.len() as u32;
    shape::split_fractured(sim);
    let recs = std::mem::take(&mut sim.cache.impact);
    let p = &sim.particles;
    events::aggregate_events(
        &p.pos,
        &p.material,
        |i| p.is_alive(i as u32),
        &recs,
        sim.config.impact_threshold,
        &mut sim.events,
    );
    sim.cache.impact = recs;
    super::thermal::dormentes(sim);
    events::acordar_grupos(sim);
    crate::sono::propagar(sim);
    events::enforce_bounds(sim, sairam);
    let antes = sim.step_index / COMPACT_INTERVAL;
    sim.time += dt as f64 * passos as f64;
    sim.step_index += passos as u64;
    if sim.config.auto_compact
        && sim.step_index / COMPACT_INTERVAL > antes
        && sim.constraints.distance.iter().any(|d| d.broken)
    {
        sim.compact();
    }
    crate::sono::fim(sim);
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::constraint::DistanceConstraint;
    use crate::particle::{BodyId, ParticleDesc};

    const R: f32 = 0.05;

    /// Fileira de `n` partículas em `z`, com um grupo fraturável e `n - 1` ligações em ordem.
    fn fileira(sim: &mut Sim, z: f32, n: u32, corpo: u32) -> Vec<u32> {
        let ids: Vec<u32> = (0..n)
            .map(|k| {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(k as f32 * 2.0 * R, 1.0, z),
                    radius: R,
                    mass: 1.0,
                    body: BodyId(corpo),
                    ..Default::default()
                })
            })
            .collect();
        for p in ids.windows(2) {
            sim.add_distance(DistanceConstraint::new(p[0], p[1], 2.0 * R, 0.0));
        }
        sim.add_shape_group(&ids, 1.0, true);
        ids
    }

    /// Volta de um passo em que nada andou, com as ligações `quebras` partidas e as partículas `saem` fora.
    fn volta(sim: &mut Sim, quebras: &[usize], saem: &[u32]) {
        sim.sono.iniciado = false;
        let p = &sim.particles;
        let antes = Sombra {
            pos: p.pos.clone(),
            vel: p.vel.clone(),
            esc: (0..p.len())
                .map(|i| {
                    let (t, w, d) = (p.temperature[i], p.moisture[i], p.damage[i]);
                    [p.inv_mass[i], p.radius[i], t, w, d]
                })
                .collect(),
            flags: p.flags.clone(),
        };
        let mut depois = antes.clone();
        for &i in saem {
            depois.flags[i as usize] = ParticleFlags::DEAD;
        }
        let d = &sim.constraints.distance;
        let r = ResultadoPasso {
            antes,
            depois,
            quebras: quebras
                .iter()
                .map(|&k| (k as u32, d[k].a, d[k].b))
                .collect(),
            dt: sim.config.dt,
            passos: 1,
            ..Default::default()
        };
        sim.particles.nascidas.clear();
        aplicar(sim, r);
    }

    fn grupos(sim: &Sim) -> Vec<Vec<u32>> {
        let mut g: Vec<_> = sim
            .constraints
            .shape
            .iter()
            .map(|g| g.particles.clone())
            .collect();
        g.sort();
        g
    }

    /// Quebra a última ligação da lista no passo em que saem partículas ligadas no começo dela.
    #[test]
    fn quebra_no_fim_com_saida_no_comeco() {
        let mut sim = Sim::new(Default::default());
        let sai = fileira(&mut sim, 0.0, 4, 1);
        let peca = fileira(&mut sim, 1.0, 4, 2);
        let ultima = sim.constraints.distance.len() - 1;
        volta(&mut sim, &[ultima], &sai);
        assert_eq!(grupos(&sim), [peca[..3].to_vec()]);
        assert!(peca.iter().all(|&i| sim.particles.is_alive(i)));
        assert!(!sai.iter().any(|&i| sim.particles.is_alive(i)));
        assert_eq!(sim.cache.stats.breaks, 1);
    }

    /// Com outras peças depois, o índice velho cai na ligação e no grupo de outra: só a que quebrou se divide.
    #[test]
    fn so_a_peca_que_quebrou_se_divide() {
        let mut sim = Sim::new(Default::default());
        let sai = fileira(&mut sim, 0.0, 4, 1);
        let quebra = fileira(&mut sim, 1.0, 4, 2);
        let mut inteiras: Vec<_> = (3..6).map(|c| fileira(&mut sim, c as f32, 4, c)).collect();
        // a do meio da segunda fileira
        volta(&mut sim, &[4], &sai);
        inteiras.push(quebra[..2].to_vec());
        inteiras.push(quebra[2..].to_vec());
        inteiras.sort();
        assert_eq!(grupos(&sim), inteiras);
        let vivas = sim.constraints.distance.iter().filter(|d| !d.broken);
        assert_eq!(vivas.count(), 2 + 3 * 3);
    }
}
