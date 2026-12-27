//! Construção que nasce assentada.
//!
//! Montada pela geometria, uma construção ainda cede alguns milímetros sob o próprio peso e balança por mais de um
//! segundo antes de dormir. Aqui isso acontece fora do quadro, com o mesmo solver, num `Sim` à parte: ela entra no
//! mundo já na pose de repouso e dormindo, com todas as peças e ligações, e acorda como qualquer outra.
//!
//! Vale para a que se apoia só na própria fundação (partículas fixas): aí a pose não depende do lugar nem do
//! terreno, e casas iguais dividem a mesma conta.
//!
//! O lago `nivelada` também assenta à parte ([`assentar_agua`]), sobre os colisores que já estão no mundo.

use crate::scene::{EntityKind, SceneEntity};
use crate::tarefa::Tarefa;
use glam::Vec3;
use parking_lot::Mutex;
use sim_core::{BodyId, Motor, ParticleFlags as F, Sim};
use sim_lod::PreservedSet;
use std::sync::Arc;

/// Passos de assentamento, no máximo: a que não para até aqui nasce acordada, como foi montada.
const PASSOS: u32 = 120;
/// Velocidade que sobra de um passo para o outro: só encurta o balanço, a pose de repouso é a mesma.
const AMORTECE: f32 = 0.8;
/// Assentada: todas abaixo desta velocidade, m/s, por [`QUIETOS`] passos seguidos.
const QUIETA_MS: f32 = 0.01;
const QUIETOS: u32 = 6;
/// Assentamentos lembrados.
const LEMBRADOS: usize = 32;

/// Quanto cada partícula andou e o dano que ganhou até assentar, na ordem do conjunto.
type Assento = Option<Vec<(Vec3, f32)>>;
type Memoria = Vec<([u8; 32], Tarefa<Arc<Assento>>)>;

/// A entidade é uma construção que o gerador monta.
pub(crate) fn assenta(e: &SceneEntity) -> bool {
    matches!(&e.kind, EntityKind::Gerador { tipo, .. } if matches!(tipo.as_str(), "construcao" | "construção"))
}

/// Põe o conjunto na pose de repouso, dormindo. `montada` é a mesma construção sem deslocamento nem rotação, com
/// as partículas na mesma ordem, e `gira` leva um vetor dela ao mundo. Devolve se assentou.
pub(crate) fn assentar(
    set: &mut PreservedSet,
    montada: Sim,
    corpo: BodyId,
    gira: impl Fn(Vec3) -> Vec3,
) -> bool {
    let Some(tarefa) = pedir(montada, corpo) else {
        return false;
    };
    let Some(assento) = tarefa.esperar().and_then(|a| a.as_ref().as_ref()) else {
        return false;
    };
    if assento.len() != set.particles.len() {
        return false;
    }
    for (p, (andou, dano)) in set.particles.iter_mut().zip(assento) {
        if p.inv_mass > 0.0 && !p.flags.contains(F::FIXED) {
            p.pos += gira(*andou);
            p.prev = p.pos;
            p.vel = Vec3::ZERO;
            p.damage = p.damage.max(*dano);
            p.flags.insert(F::SLEEPING);
        }
    }
    true
}

/// A conta desta construção, a que já foi feita se houver uma igual.
fn pedir(montada: Sim, corpo: BodyId) -> Option<Tarefa<Arc<Assento>>> {
    static MEMORIA: Mutex<Memoria> = Mutex::new(Vec::new());
    let p = &montada.particles;
    let fixa = |i: usize| p.inv_mass[i] <= 0.0 || p.flags[i].contains(F::FIXED);
    if !(0..p.len()).any(fixa) {
        return None;
    }
    // tudo o que entra na conta: partículas, ligações, materiais e configuração
    let chave = *blake3::hash(&postcard::to_allocvec(&montada).ok()?).as_bytes();
    let mut m = MEMORIA.lock();
    if let Some((_, t)) = m.iter().find(|(c, _)| *c == chave) {
        return Some(t.clone());
    }
    if m.len() >= LEMBRADOS {
        m.remove(0);
    }
    let t = Tarefa::nova(move || Arc::new(calcular(montada, corpo)));
    m.push((chave, t.clone()));
    Some(t)
}

fn calcular(mut sim: Sim, corpo: BodyId) -> Assento {
    let n = sim.particles.len();
    let antes = sim.particles.pos.clone();
    let ligacoes = |s: &Sim| (s.constraints.distance.iter().filter(|d| !d.broken)).count();
    let inteiras = ligacoes(&sim);
    let x = generators::construcao::exigencia(&sim, corpo);
    let subpassos =
        generators::construcao::subpassos(x, sim.config.gravity.length(), sim.config.dt);
    sim.definir_subpassos(corpo, subpassos);
    let mut quietos = 0;
    for _ in 0..PASSOS {
        sim.step();
        let quieta = (sim.particles.vel.iter()).all(|v| v.length() < QUIETA_MS);
        quietos = if quieta { quietos + 1 } else { 0 };
        if quietos >= QUIETOS {
            break;
        }
        sim.particles.vel.iter_mut().for_each(|v| *v *= AMORTECE);
    }
    // a que rompe ou não para se resolve à vista, no mundo
    (quietos >= QUIETOS && sim.particles.len() == n && ligacoes(&sim) == inteiras).then(|| {
        let p = &sim.particles;
        (antes.iter().zip(&p.pos).zip(&p.damage))
            .map(|((a, b), d)| (*b - *a, *d))
            .collect()
    })
}

/// Configuração do `Sim` à parte: a do mundo, sem o que não faz parte do peso.
fn config(mundo: &sim_core::SimConfig) -> sim_core::SimConfig {
    sim_core::SimConfig {
        sono: false,
        thermal: false,
        auto_compact: false,
        bounds: None,
        wind: Vec3::ZERO,
        ambient_humidity: 0.5,
        ..mundo.clone()
    }
}

/// O `Sim` da conta: sempre na CPU, para o resultado não depender da placa.
pub(crate) fn sim_a_parte(mundo: &sim_core::SimConfig) -> Sim {
    let mut s = Sim::new(config(mundo));
    s.definir_motor(Motor::Cpu);
    s
}

/// Passos de assentamento da água, no máximo.
const PASSOS_AGUA: u32 = 900;
/// Velocidade que sobra de um passo para o outro na água. Mais freio que isto esconde a acomodação que ela ainda
/// faria sozinha, e o lago abre andando.
const AMORTECE_AGUA: f32 = 0.95;
/// Água assentada: velocidade média quadrática abaixo desta, m/s, por [`QUIETOS`] passos seguidos.
const AGUA_QUIETA_MS: f32 = 0.02;
/// Lagos lembrados: reabrir a cena não refaz a conta.
const LAGOS: usize = 8;
/// Onde cada gota parou; `None` se a água não parou.
type Lagos = Vec<([u8; 32], Option<Vec<Vec3>>)>;

/// Deixa a água parar antes de ela entrar no mundo, sobre os colisores de `mundo`. O que não é colisor (gente,
/// pedra solta) entra depois e a move como sempre.
pub(crate) fn assentar_agua(
    mundo: &Sim,
    registro: &materials::MaterialRegistry,
    agua: &mut generators::ParticleAsset,
) {
    static MEMORIA: Mutex<Lagos> = Mutex::new(Vec::new());
    let mut sim = sim_a_parte(&mundo.config);
    sim.config.bounds = mundo.config.bounds;
    sim.materials = registro.table();
    sim.colliders = mundo.colliders.clone();
    let opcoes = generators::SpawnOptions {
        self_collide: true,
        ..Default::default()
    };
    let nascidas = agua
        .spawn_with(
            &mut sim,
            registro,
            &sim_core::Transform::IDENTITY,
            BodyId::NONE,
            &opcoes,
        )
        .particles;
    if nascidas.len() != agua.particles.len() {
        return;
    }
    let chave = postcard::to_allocvec(&sim).map(|b| *blake3::hash(&b).as_bytes());
    let Ok(chave) = chave else { return };
    let mut m = MEMORIA.lock();
    if !m.iter().any(|(c, _)| *c == chave) {
        let mut quietos = 0;
        for _ in 0..PASSOS_AGUA {
            sim.step();
            let v = &mut sim.particles.vel;
            let rms = (v.iter().map(|v| v.length_squared()).sum::<f32>() / v.len() as f32).sqrt();
            quietos = if rms < AGUA_QUIETA_MS { quietos + 1 } else { 0 };
            if quietos >= QUIETOS {
                break;
            }
            v.iter_mut().for_each(|v| *v *= AMORTECE_AGUA);
        }
        if m.len() >= LAGOS {
            m.remove(0);
        }
        // a que não para (escorre para fora da bacia) se resolve à vista, no mundo
        let pos = nascidas.iter().map(|&i| sim.particles.pos[i as usize]);
        m.push((chave, (quietos >= QUIETOS).then(|| pos.collect())));
    }
    if let Some((_, Some(pos))) = m.iter().find(|(c, _)| *c == chave) {
        for (p, x) in agua.particles.iter_mut().zip(pos) {
            p.pos = *x;
        }
    }
}
