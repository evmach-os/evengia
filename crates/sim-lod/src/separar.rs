//! Separa, antes de entrarem no passo, as partículas soltas que voltam do nível reduzido: cada fundida
//! é redividida sem saber das vizinhas, e o solver desfaria a sobreposição com um jato.

use crate::reduced::{empty_like, loose_mask};
use rayon::prelude::*;
use sim_core::{BodyId, Dim, ParticleDesc, ParticleFlags, Phase, Sim, SpatialGrid, Vec3};

/// Voltas de relaxação.
const VOLTAS: usize = 32;
/// O mesmo no acerto de [`encaixar_soltas`].
const VOLTAS_NO_ENCAIXE: usize = 6;
/// Distância entre centros que se procura, em somas de raios.
const ALVO: f32 = 0.96;
/// O mesmo entre uma no lugar e uma que já estava no `Sim`: só a que ocupou o lugar dela a empurra, e não a
/// vizinha com que ela já se dava.
const ALVO_NO_LUGAR: f32 = 0.88;
/// Sobra de sobreposição que já não empurra ninguém, na mesma medida.
const FOLGA: f32 = 0.02;
/// Passos em que o que voltou se assenta sozinho, no máximo.
const ASSENTAR: usize = 6;
/// Velocidade, m/s, que o solver ainda dá num desses passos quando já está assentado.
const ASSENTADO: f32 = 0.3;

/// Empurra para fora umas das outras, das que já estavam no `Sim` e dos colisores as partículas soltas de
/// `voltaram`, cada uma com `true` se não está onde estava ao sair. Só elas se mexem, e a velocidade delas não
/// muda. As que estão no lugar só saem dele se outra as aperta. Onde não há espaço, o excesso sobe.
pub fn separar_soltas(sim: &mut Sim, voltaram: &[(u32, bool)]) {
    separar(sim, voltaram, VOLTAS, true);
}

/// Acerto final de `ids`, já separadas, contra o que andou para o lugar delas: só as apertadas se mexem, em
/// poucas voltas e sem assentar.
pub fn encaixar_soltas(sim: &mut Sim, ids: &[u32]) {
    let p = &sim.particles;
    let mut delas = vec![false; p.len()];
    let mut maior = 0.0f32;
    let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for &i in ids {
        let k = i as usize;
        delas[k] = true;
        maior = maior.max(p.radius[k]);
        min = min.min(p.pos[k]);
        max = max.max(p.pos[k]);
    }
    let folga = Vec3::splat(3.0 * maior);
    let (min, max) = (min - folga, max + folga);
    let outras = p.alive().filter(|&i| {
        let (k, x) = (i as usize, p.pos[i as usize]);
        !delas[k]
            && p.phase[k] != Phase::Gas
            && p.radius[k] <= 2.0 * maior
            && x.cmpge(min).all()
            && x.cmple(max).all()
    });
    let mut grade = SpatialGrid::new((3.0 * maior).max(1e-3));
    grade.set_planar(sim.config.dim == Dim::D2);
    grade.build(&p.pos, outras);
    let apertada = |&i: &u32| {
        let (x, r) = (p.pos[i as usize], p.radius[i as usize]);
        let mut aperto = false;
        grade.for_each_near(x, |j| {
            let q = j as usize;
            aperto |= x.distance(p.pos[q]) < (ALVO_NO_LUGAR - FOLGA) * (r + p.radius[q]);
        });
        aperto || fora_dos_moveis(sim, x, r, 0.0) != x
    };
    let apertadas: Vec<(u32, bool)> = (ids.par_iter().with_min_len(64))
        .filter(|i| apertada(i))
        .map(|&i| (i, false))
        .collect();
    separar(sim, &apertadas, VOLTAS_NO_ENCAIXE, false);
}

fn separar(sim: &mut Sim, voltaram: &[(u32, bool)], voltas: usize, assenta: bool) {
    if voltaram.is_empty() {
        return;
    }
    let soltas = loose_mask(sim);
    let mut ids: Vec<u32> = (voltaram.iter().map(|v| v.0))
        .filter(|&i| soltas.get(i as usize) == Some(&true))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return;
    }
    // de volta e ainda no lugar de antes: entre duas assim não há o que separar
    let mut no_lugar = vec![false; sim.particles.len()];
    for &(i, andou) in voltaram {
        no_lugar[i as usize] = !andou;
    }
    let mut move_se = vec![false; sim.particles.len()];
    let p = &sim.particles;
    let mut maior = 0.0f32;
    let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for &i in &ids {
        let k = i as usize;
        move_se[k] = true;
        maior = maior.max(p.radius[k]);
        min = min.min(p.pos[k]);
        max = max.max(p.pos[k]);
    }
    let folga = Vec3::splat(8.0 * maior);
    let (min, max) = (min - folga, max + folga);
    // as grandes demais para a célula (pedras) ficam para o contato do próprio passo
    let perto: Vec<u32> = p
        .alive()
        .filter(|&i| {
            let k = i as usize;
            let x = p.pos[k];
            p.phase[k] != Phase::Gas
                && p.radius[k] <= 2.0 * maior
                && x.cmpge(min).all()
                && x.cmple(max).all()
        })
        .collect();
    let plano = sim.config.dim == Dim::D2;
    let mut grade = SpatialGrid::new(3.0 * maior);
    grade.set_planar(plano);
    for _ in 0..voltas {
        grade.build(&sim.particles.pos, perto.iter().copied());
        let p = &sim.particles;
        // cada uma lê só as posições da volta anterior: o número de threads não muda o resultado
        let passo = |&i: &u32| -> (Vec3, f32) {
            let mut pior = 0.0f32;
            let k = i as usize;
            let (x, r) = (p.pos[k], p.radius[k]);
            let (mut soma, mut n) = (Vec3::ZERO, 0.0f32);
            grade.for_each_near(x, |j| {
                let q = j as usize;
                if j == i || (no_lugar[k] && no_lugar[q]) {
                    return;
                }
                let alvo = if no_lugar[k] && !move_se[q] {
                    ALVO_NO_LUGAR
                } else {
                    ALVO
                };
                let soma_r = r + p.radius[q];
                let v = x - p.pos[q];
                let dist = v.length();
                if dist >= alvo * soma_r {
                    return;
                }
                pior = pior.max(alvo - dist / soma_r);
                let rumo = if dist > 1e-3 * soma_r {
                    v / dist
                } else {
                    rumo_do_par(i, j, plano)
                };
                let parte = if move_se[q] { 0.5 } else { 1.0 };
                soma += rumo * ((alvo * soma_r - dist) * parte);
                n += 1.0;
            });
            if no_lugar[k] && n == 0.0 {
                // só sai do lugar se um corpo o ocupou
                let livre = fora_dos_moveis(sim, x, r, 0.0);
                return (livre, if livre == x { pior } else { ALVO });
            }
            let d = if n > 0.0 {
                soma * (1.6 / n).min(1.0)
            } else {
                Vec3::ZERO
            };
            (fora_dos_colisores(sim, x + d, r), pior)
        };
        let novas: Vec<(Vec3, f32)> = ids.par_iter().with_min_len(64).map(passo).collect();
        let mut pior = 0.0f32;
        for (&i, (x, aperto)) in ids.iter().zip(novas) {
            let k = i as usize;
            pior = pior.max(aperto);
            no_lugar[k] &= sim.particles.pos[k] == x;
            sim.particles.pos[k] = x;
        }
        if pior < FOLGA {
            break;
        }
    }
    // grão amontoado fica no monte: só o líquido se abre
    let fora: Vec<u32> = (ids.iter().copied())
        .filter(|&i| !no_lugar[i as usize] && sim.particles.phase[i as usize] == Phase::Liquid)
        .collect();
    if assenta {
        assentar(sim, &fora, &perto, maior);
    }
    for &i in &ids {
        if !no_lugar[i as usize] {
            sim.particles.prev[i as usize] = sim.particles.pos[i as usize];
            sim.wake(i);
        }
    }
}

/// Desfaz a tensão que sobra em `quem` com o próprio solver, sem peso e parando tudo a cada passo. Separadas de
/// par em par, elas ficam amontoadas ao acaso, e no mundo o monte inteiro se abriria de uma vez, com um jato. As
/// outras de `perto` ficam onde estão.
pub(crate) fn assentar(sim: &mut Sim, quem: &[u32], perto: &[u32], maior: f32) {
    if quem.is_empty() {
        return;
    }
    let mut config = sim.config.clone();
    config.gravity = Vec3::ZERO;
    config.wind = Vec3::ZERO;
    config.thermal = false;
    config.sono = false;
    config.auto_compact = false;
    config.bounds = None;
    let mut so_elas = empty_like(sim, config);
    so_elas.force_fields.clear();
    so_elas.moveis = sim.moveis.clone();
    let p = &sim.particles;
    let mut dentro = vec![false; p.len()];
    quem.iter().for_each(|&i| dentro[i as usize] = true);
    let mut grade = SpatialGrid::new(4.0 * maior);
    grade.set_planar(sim.config.dim == Dim::D2);
    grade.build(&p.pos, quem.iter().copied());
    let vizinhas = perto.iter().copied().filter(|&i| {
        let mut alguma = false;
        if !dentro[i as usize] {
            grade.for_each_near(p.pos[i as usize], |_| alguma = true);
        }
        alguma
    });
    let nova = |i: u32, flags: ParticleFlags| {
        let k = i as usize;
        ParticleDesc {
            pos: p.pos[k],
            vel: Vec3::ZERO,
            mass: 1.0 / p.inv_mass[k].max(1e-9),
            radius: p.radius[k],
            material: p.material[k],
            temperature: p.temperature[k],
            moisture: p.moisture[k],
            fuel: 0.0,
            phase: p.phase[k],
            body: BodyId::NONE,
            flags,
        }
    };
    for &i in quem {
        so_elas.spawn_particle(nova(i, ParticleFlags::NONE));
    }
    for i in vizinhas {
        so_elas.spawn_particle(nova(i, ParticleFlags::KINEMATIC));
    }
    for _ in 0..ASSENTAR {
        so_elas.step();
        let q = &mut so_elas.particles;
        let mut maior_v = 0.0f32;
        for k in 0..quem.len() {
            maior_v = maior_v.max(q.vel[k].length());
            q.vel[k] = Vec3::ZERO;
            q.prev[k] = q.pos[k];
        }
        if maior_v < ASSENTADO {
            break;
        }
    }
    for (k, &i) in quem.iter().enumerate() {
        if so_elas.particles.is_alive(k as u32) && so_elas.particles.pos[k].is_finite() {
            sim.particles.pos[i as usize] = so_elas.particles.pos[k];
        }
    }
}

/// Para onde vai cada uma de um par no mesmo ponto: oposto para as duas, e sempre o mesmo.
fn rumo_do_par(i: u32, j: u32, plano: bool) -> Vec3 {
    let (a, b) = (i.min(j), i.max(j));
    let h = a.wrapping_mul(0x9E37_79B9) ^ b.wrapping_mul(0x85EB_CA6B);
    let c = |s: u32| ((h >> s) & 0xFF) as f32 / 127.5 - 1.0;
    let v = Vec3::new(c(0), c(8), if plano { 0.0 } else { c(16) }).normalize_or(Vec3::Y);
    if i == a { v } else { -v }
}

fn fora_dos_colisores(sim: &Sim, mut x: Vec3, r: f32) -> Vec3 {
    for c in &sim.colliders {
        if c.shape.out_of_reach(x) {
            continue;
        }
        let (d, n) = c.shape.signed_distance(x);
        if d < r {
            x += n * (r - d);
        }
    }
    fora_dos_moveis(sim, x, r, r)
}

/// Tira de dentro dos colisores móveis a que está a menos de `limite` da superfície deles.
fn fora_dos_moveis(sim: &Sim, mut x: Vec3, r: f32, limite: f32) -> Vec3 {
    for m in &sim.moveis {
        let (d, n) = match &m.campo {
            Some(c) => c.signed_distance(x),
            None if m.shape.out_of_reach(x) => continue,
            None => m.shape.signed_distance(x),
        };
        if d < limite {
            x += n * (r - d);
        }
    }
    x
}
