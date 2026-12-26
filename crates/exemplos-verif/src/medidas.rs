//! Medidas sobre as partículas do mundo: quantas há de cada material numa caixa, quantas estão
//! queimando, umidade e temperatura, centro de massa e velocidade média. Usadas para conferir o
//! que a simulação fez (fogo que se espalha, chuva que molha, lama, rio que corre).

use glam::Vec3;
use sim_core::{Aabb, MaterialId, ParticleFlags};
use std::collections::{BTreeMap, BTreeSet};
use world::{SceneGame, World};

/// Resumo de um conjunto de partículas.
#[derive(Clone, Debug, Default)]
pub struct Resumo {
    /// Quantidade.
    pub n: usize,
    /// Em combustão.
    pub queimando: usize,
    /// Umidade média, 0..1.
    pub umidade: f32,
    /// Temperatura média, °C.
    pub temperatura: f32,
    /// Temperatura máxima, °C.
    pub temp_max: f32,
    /// Centro (média das posições), m.
    pub centro: Vec3,
    /// Velocidade média, m/s.
    pub velocidade: Vec3,
}

/// Resume as partículas vivas do material (qualquer um, com `None`) dentro da caixa (ou todas).
pub fn resumir<G: SceneGame>(w: &World<G>, material: Option<&str>, caixa: Option<Aabb>) -> Resumo {
    let p = &w.sim.particles;
    let alvo = material.map(|m| w.materiais.id(m));
    let mut r = Resumo {
        temp_max: f32::NEG_INFINITY,
        ..Resumo::default()
    };
    let (mut su, mut st, mut sc, mut sv) = (0.0f64, 0.0f64, Vec3::ZERO, Vec3::ZERO);
    for i in p.alive() {
        let i = i as usize;
        if alvo.is_some_and(|m| p.material[i] != m) {
            continue;
        }
        if let Some(c) = &caixa
            && !c.contains(p.pos[i])
        {
            continue;
        }
        r.n += 1;
        if p.flags[i].contains(ParticleFlags::BURNING) {
            r.queimando += 1;
        }
        su += p.moisture[i] as f64;
        st += p.temperature[i] as f64;
        r.temp_max = r.temp_max.max(p.temperature[i]);
        sc += p.pos[i];
        sv += p.vel[i];
    }
    if r.n > 0 {
        let n = r.n as f32;
        r.umidade = (su / r.n as f64) as f32;
        r.temperatura = (st / r.n as f64) as f32;
        r.centro = sc / n;
        r.velocidade = sv / n;
    } else {
        r.temp_max = 0.0;
    }
    r
}

/// Quantas partículas vivas de cada material.
pub fn por_material<G: SceneGame>(w: &World<G>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for i in w.sim.particles.alive() {
        let m = w
            .materiais
            .name(w.sim.particles.material[i as usize])
            .to_string();
        *out.entry(m).or_insert(0) += 1;
    }
    out
}

/// Texto curto de uma contagem por material (os `n` maiores).
pub fn texto_por_material(m: &BTreeMap<String, usize>, n: usize) -> String {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    v.iter()
        .take(n)
        .map(|(k, q)| format!("{k} {q}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Caixa a partir de dois cantos.
pub fn caixa(min: [f32; 3], max: [f32; 3]) -> Aabb {
    Aabb::new(Vec3::from(min), Vec3::from(max))
}

/// Forma de um conjunto de entidades (construções, corpos): quantas partículas, altura média e
/// altura do topo. Comparar antes e depois de alguns segundos diz se ficou de pé.
#[derive(Clone, Copy, Debug, Default)]
pub struct Forma {
    /// Partículas.
    pub n: usize,
    /// Altura média, m.
    pub y_medio: f32,
    /// Altura do topo, m.
    pub y_topo: f32,
}

/// Forma das entidades vivas cujo id passa no filtro.
pub fn forma<G: SceneGame>(w: &World<G>, filtro: impl Fn(&str) -> bool) -> Forma {
    let p = &w.sim.particles;
    let mut f = Forma {
        y_topo: f32::NEG_INFINITY,
        ..Forma::default()
    };
    let mut soma = 0.0f64;
    for id in w.entities.keys().filter(|id| filtro(id)) {
        for i in w.entity_particles(id) {
            let i = i as usize;
            if !p.is_alive(i as u32) {
                continue;
            }
            f.n += 1;
            soma += p.pos[i].y as f64;
            f.y_topo = f.y_topo.max(p.pos[i].y);
        }
    }
    if f.n > 0 {
        f.y_medio = (soma / f.n as f64) as f32;
    } else {
        f.y_topo = 0.0;
    }
    f
}

/// A construção ficou de pé entre `antes` e `depois`: o topo e a média não se moveram (nem
/// para baixo nem para cima) mais do que `tolerancia` (m) e não sumiram partículas.
pub fn de_pe(antes: Forma, depois: Forma, tolerancia: f32) -> bool {
    antes.n > 0
        && depois.n * 10 >= antes.n * 9
        && (antes.y_topo - depois.y_topo).abs() <= tolerancia
        && (antes.y_medio - depois.y_medio).abs() <= tolerancia
}

/// Pegada de uma construção: a caixa das partículas da entidade (com os filhos) e os materiais
/// delas, tirada logo ao abrir. Serve para medir a construção depois pelo espaço, sem depender
/// das listas de partículas das entidades (que os níveis de detalhe refazem quando agregam e
/// devolvem regiões).
#[derive(Clone, Debug)]
pub struct Pegada {
    /// Caixa das partículas, alargada pela folga.
    pub caixa: Aabb,
    /// Materiais das partículas da construção.
    pub materiais: BTreeSet<MaterialId>,
}

/// Pegada da entidade `id` com folga `folga` (m) em volta e `acima` (m) por cima.
pub fn pegada<G: SceneGame>(w: &World<G>, id: &str, folga: f32, acima: f32) -> Option<Pegada> {
    let p = &w.sim.particles;
    let mut caixa = Aabb::EMPTY;
    let mut materiais = BTreeSet::new();
    for i in w.entity_particles(id) {
        if !p.is_alive(i) {
            continue;
        }
        caixa.grow(p.pos[i as usize]);
        materiais.insert(p.material[i as usize]);
    }
    if materiais.is_empty() {
        return None;
    }
    caixa.min -= Vec3::splat(folga);
    caixa.max += Vec3::new(folga, folga + acima, folga);
    Some(Pegada { caixa, materiais })
}

/// Forma das partículas vivas dentro da pegada com um dos materiais dela.
pub fn forma_na_pegada<G: SceneGame>(w: &World<G>, pg: &Pegada) -> Forma {
    let p = &w.sim.particles;
    let mut f = Forma {
        y_topo: f32::NEG_INFINITY,
        ..Forma::default()
    };
    let mut soma = 0.0f64;
    for i in p.alive() {
        let i = i as usize;
        if !pg.materiais.contains(&p.material[i]) || !pg.caixa.contains(p.pos[i]) {
            continue;
        }
        f.n += 1;
        soma += p.pos[i].y as f64;
        f.y_topo = f.y_topo.max(p.pos[i].y);
    }
    if f.n > 0 {
        f.y_medio = (soma / f.n as f64) as f32;
    } else {
        f.y_topo = 0.0;
    }
    f
}
