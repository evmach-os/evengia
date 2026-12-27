//! Calor da chama a distância: radiação e coluna de gases quentes.
//!
//! A combustão (`Burn`) reparte parte do calor com as vizinhas encostadas (`share_fraction`) e,
//! com `radiant_fraction` e `plume_fraction`, manda parte longe. É isso que pré-aquece e seca a
//! vegetação à frente de um fogo de capim e a copa das árvores em cima dele, sem nada específico
//! de cada cena:
//!
//! 1. As partículas que queimaram no passo são juntadas numa grade grossa (células de
//!    [`CELULA`] m). Cada célula vira uma chama com a potência somada `Q`, altura de chama
//!    `L = ALTURA_K · Q^(2/5)` (`Q` em kW, a forma da correlação de Heskestad, entre
//!    [`ALTURA_MIN`] e o alcance) inclinada pelo vento local: os gases sobem a [`SUBIDA`] m/s e o
//!    vento os deita (tangente da inclinação = vento horizontal / subida). O coeficiente é menor
//!    que o de Heskestad (0,235) porque uma partícula de capim de 10 cm é bem mais densa que
//!    capim de verdade e solta dezenas de vezes mais calor por área: calibrado para um fogo de
//!    capim dar chamas de ~0,5–1 m.
//! 2. Radiação: a chama é uma fonte no meio da sua altura (já deitada pelo vento). Cada partícula
//!    combustível que não está queimando, dentro do alcance, intercepta
//!    `absortividade · π r² / (4π d²)` da potência irradiada (com `d` suavizado pelo tamanho da
//!    célula), menos o que ela mesma devolve (`1 − T⁴/T_chama⁴`). Por isso o capim a favor do vento
//!    e morro acima (mais perto da chama deitada ou de pé) esquenta mais que o de trás.
//! 3. Convecção: a coluna sobe pelo eixo inclinado levando a potência da coluna; a meia largura
//!    abre com a subida (`B0 + ABERTURA · s`) e o fluxo cai em gaussiana fora do eixo. Uma
//!    partícula de raio `r` atravessada pela coluna pega `CAPTURA · r²/b² · gaussiana` da potência
//!    (a parte da seção da coluna que ela ocupa), enquanto estiver mais fria que o gás em volta: no
//!    eixo o gás fica na temperatura da chama até a ponta (`L`) e esfria com `(L/s)^(5/3)` acima
//!    dela (pluma de McCaffrey/Heskestad). Nada abaixo da base da chama recebe. Com o vento a
//!    coluna deita sobre o combustível à frente; sem vento sobe e aquece o que está em cima.
//!
//! Só a superfície exposta recebe: uma partícula cercada de vizinhas (o miolo de um tronco ou
//! de um galho grosso) fica na sombra delas. A exposição sai de quantas vizinhas sólidas encostam
//! nela ([`VIZINHAS_CHEIO`] = cercada de todo lado numa retícula, nenhuma exposição;
//! [`VIZINHAS_FACE`] ou menos = superfície plana ou galho fino, exposição inteira). O miolo
//! esquenta pela condução e pelo calor das vizinhas que queimam, devagar.
//!
//! E nenhuma partícula de madeira recebe mais que [`FLUXO_MAX`] sobre a sua superfície (`4π r²`),
//! o fluxo de calor de quem está dentro de uma chama (radiação da chama mais convecção,
//! ~100–200 kW/m²): sem isso uma partícula de capim de 10 cm, que solta muito mais calor que capim
//! de verdade, acenderia um galho em menos de um segundo. O mesmo teto vale para o calor que a
//! combustão reparte com as vizinhas encostadas (`Burn.share_*`). O teto é por material
//! (`Ignite.flame_flux_max` da regra que acende o material; o padrão é [`FLUXO_MAX`]): capim e
//! folha não têm teto (`inf`), porque uma partícula deles representa muitas lâminas finas, com
//! muito mais superfície que a esfera, e é tão densa em calor quanto a chama que a aquece.
//!
//! O `r` das duas contas é o da esfera, menos no material que diz a área das suas folhas
//! ([`crate::QueimaDef::area_por_kg`]): uma partícula de 3 cm de raio é um tufo de 45 g, com 0,45 m² de
//! folha de cada lado, e pega o calor de um disco de 27 cm. Sem isso a copa não passa o fogo adiante.
//!
//! O que as partículas recebem de uma célula nunca passa do que a chama dela soltou (escala por
//! célula) nem leva ninguém acima da temperatura da chama; a sobra vai para o ar
//! (`TransitionStats::heat_to_air_j`). Determinístico: células em ordem de coordenada,
//! receptoras pela ordem fixa da grade, somas em ordem fixa.

use crate::def::QueimaDef;
use crate::transitions::{TransitionStats, thermal_mass};
use sim_core::grid::{SpatialGrid, cell_coord};
use sim_core::{ForceField, ParticleFlags, Phase, Sim, Vec3};
use std::collections::BTreeMap;

/// Lado da célula da grade grossa das chamas e das receptoras, m.
pub const CELULA: f32 = 0.5;
/// Altura mínima da chama, m.
pub const ALTURA_MIN: f32 = 0.1;
/// Coeficiente da altura de chama, m/kW^(2/5) (forma de Heskestad, calibrado; ver acima).
pub const ALTURA_K: f32 = 0.03;
/// Velocidade de subida dos gases quentes, m/s (inclinação da chama = vento / subida).
pub const SUBIDA: f32 = 2.0;
/// Tangente máxima da inclinação da chama pelo vento.
pub const INCLINACAO_MAX: f32 = 2.5;
/// Absortividade da vegetação e da madeira à radiação da chama.
pub const ABSORTIVIDADE: f32 = 0.9;
/// Meia largura da coluna na base, m.
pub const B0: f32 = 0.2;
/// Quanto a meia largura da coluna abre por metro de subida.
pub const ABERTURA: f32 = 0.2;
/// Fração do calor dos gases que atravessam a seção de uma partícula que ela captura.
pub const CAPTURA: f32 = 0.5;
/// Fluxo de calor máximo padrão sobre a superfície de uma partícula dentro de uma chama, W/m²
/// (o teto de cada material é o `Ignite.flame_flux_max` da regra que o acende; este é o padrão).
pub const FLUXO_MAX: f32 = 150_000.0;

/// Calor máximo (J) que uma partícula de raio `r` recebe de chamas em `dt` segundos com o fluxo
/// máximo `fluxo_max` (W/m²; infinito = sem teto).
pub fn teto_fluxo(fluxo_max: f32, r: f32, dt: f32) -> f32 {
    fluxo_max * 4.0 * std::f32::consts::PI * r * r * dt
}

/// Quadrado do raio com que uma partícula recebe calor de chama, m². Folhas viradas para todo lado mostram, em
/// média, um quarto da área das duas faces.
pub fn raio2_que_recebe(r: f32, massa: f32, area_por_kg: f32) -> f32 {
    (area_por_kg * massa / (4.0 * std::f32::consts::PI)).max(r * r)
}

/// Quantas vezes o tufo que uma partícula de massa `inteira` representa pesa mais que ela. A chama é a do tufo
/// inteiro, e cada partícula fica com a sua parte do calor que ele recebe.
pub fn escala_do_tufo(q: &QueimaDef, inteira: f32) -> f32 {
    if q.massa_do_tufo > 0.0 && inteira > 0.0 {
        q.massa_do_tufo / inteira
    } else {
        1.0
    }
}

/// Lado da célula da grade fina usada para contar as vizinhas que fazem sombra, m.
pub const CELULA_SOMBRA: f32 = 0.06;
/// Vizinhas encostadas (centros a menos de 1,5 × a soma dos raios: face e aresta numa retícula
/// cúbica) de uma partícula cercada de todo lado: sem exposição.
pub const VIZINHAS_CHEIO: f32 = 18.0;
/// Vizinhas de uma partícula na face de um bloco: exposição inteira daí para baixo.
pub const VIZINHAS_FACE: f32 = 12.0;
/// 0 °C em kelvin.
const KELVIN: f32 = 273.15;

/// Uma partícula queimando neste passo, vista como chama.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FonteChama {
    /// Posição, m.
    pub pos: Vec3,
    /// Potência total da combustão, W.
    pub potencia_w: f32,
    /// Potência irradiada a distância, W.
    pub radiante_w: f32,
    /// Potência levada pela coluna de gases quentes, W.
    pub coluna_w: f32,
    /// Alcance, m.
    pub alcance: f32,
    /// Altura da chama em relação à padrão ([`crate::QueimaDef::altura_da_chama`]).
    pub altura_k: f32,
    /// Quantas vezes o tufo que ela representa pesa mais que ela ([`escala_do_tufo`]).
    pub tufo: f32,
    /// Temperatura da chama, °C.
    pub t_chama: f32,
}

/// Chama de uma célula da grade grossa (soma das fontes dela).
#[derive(Clone, Copy, Debug, Default)]
struct Celula {
    potencia_w: f32,
    radiante_w: f32,
    coluna_w: f32,
    /// Soma das posições ponderadas pela potência.
    soma_pos: Vec3,
    alcance: f32,
    /// Soma da altura relativa ponderada pela potência.
    soma_altura: f32,
    t_chama: f32,
}

/// Vento num ponto: o global mais os campos de vento que contêm o ponto (mesma soma do solver).
pub fn vento_em(sim: &Sim, p: Vec3) -> Vec3 {
    let mut w = sim.config.wind;
    for f in &sim.force_fields {
        if let ForceField::Wind { region, velocity } = f
            && region.contains(p)
        {
            w += *velocity;
        }
    }
    w
}

/// Altura da chama de uma potência (W), `relativa` à padrão e limitada ao alcance.
pub fn altura_chama(potencia_w: f32, relativa: f32, alcance: f32) -> f32 {
    let q_kw = (potencia_w / 1000.0).max(0.0);
    (ALTURA_K * relativa * q_kw.powf(0.4)).clamp(ALTURA_MIN, alcance.max(ALTURA_MIN))
}

/// Entrega o calor das chamas do passo às partículas combustíveis em volta (radiação e coluna).
/// `consumidas` marca as partículas que saem no fim do passo; `teto` é o fluxo máximo por
/// material (W/m², índice do material); `queima`, a de cada material; `grade` é um cache.
pub(crate) fn aplicar_chamas(
    sim: &mut Sim,
    fontes: &[FonteChama],
    consumidas: &[bool],
    teto: &[f32],
    queima: &[QueimaDef],
    grade: &mut SpatialGrid,
    sombra: &mut SpatialGrid,
    dt: f32,
    stats: &mut TransitionStats,
) {
    if fontes.is_empty() || dt.is_nan() || dt <= 0.0 {
        return;
    }
    // 1) chamas por célula
    let inv = 1.0 / CELULA;
    let mut celulas: BTreeMap<[i32; 3], Celula> = BTreeMap::new();
    let mut solto_j = 0.0f64;
    for f in fontes {
        let w = f.radiante_w + f.coluna_w;
        if w.is_nan() || w <= 0.0 || !f.pos.is_finite() {
            continue;
        }
        solto_j += (w * dt) as f64;
        let (tufo, w) = (f.tufo, w * f.tufo);
        let c = celulas.entry(cell_coord(f.pos, inv)).or_default();
        c.potencia_w += f.potencia_w * tufo;
        c.radiante_w += f.radiante_w * tufo;
        c.coluna_w += f.coluna_w * tufo;
        c.soma_pos += f.pos * w;
        c.soma_altura += f.altura_k * w;
        c.alcance = c.alcance.max(f.alcance);
        c.t_chama = c.t_chama.max(f.t_chama);
    }
    if celulas.is_empty() {
        return;
    }
    // caixa que as chamas alcançam
    let (mut lo, mut hi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let mut t_teto = f32::NEG_INFINITY;
    for c in celulas.values() {
        let centro = c.soma_pos / (c.radiante_w + c.coluna_w);
        lo = lo.min(centro - Vec3::splat(c.alcance));
        hi = hi.max(centro + Vec3::splat(c.alcance));
        t_teto = t_teto.max(c.t_chama);
    }
    // 2) receptoras: combustíveis vivas, sem fogo, não gasosas, dentro da caixa
    let n = sim.particles.len();
    let receptoras: Vec<u32> = {
        let p = &sim.particles;
        let tab = &sim.materials;
        p.alive()
            .filter(|&i| {
                let k = i as usize;
                if consumidas.get(k).copied().unwrap_or(true)
                    || p.flags[k].contains(ParticleFlags::BURNING)
                    || p.phase[k] == Phase::Gas
                    || p.temperature[k] >= t_teto
                {
                    return false;
                }
                let x = p.pos[k];
                if x.cmplt(lo).any() || x.cmpgt(hi).any() {
                    return false;
                }
                let m = tab.get(p.material[k]);
                m.ignition_point.is_finite() && m.heat_value > 0.0
            })
            .collect()
    };
    if receptoras.is_empty() {
        stats.heat_to_air_j += solto_j;
        return;
    }
    if (grade.cell - CELULA).abs() > 1e-6 {
        grade.set_cell(CELULA);
    }
    grade.build(&sim.particles.pos, receptoras.iter().copied());
    // exposição de cada receptora: as vizinhas sólidas encostadas fazem sombra
    let exposicao = {
        let p = &sim.particles;
        let mut e = vec![0.0f32; n];
        if (sombra.cell - CELULA_SOMBRA).abs() > 1e-6 {
            sombra.set_cell(CELULA_SOMBRA);
        }
        let folga = Vec3::splat(CELULA_SOMBRA);
        sombra.build(
            &p.pos,
            p.alive().filter(|&i| {
                let k = i as usize;
                let x = p.pos[k];
                !consumidas.get(k).copied().unwrap_or(true)
                    && p.phase[k] != Phase::Gas
                    && !(x.cmplt(lo - folga).any() || x.cmpgt(hi + folga).any())
            }),
        );
        for &j in &receptoras {
            let k = j as usize;
            let (xi, ri) = (p.pos[k], p.radius[k]);
            let mut viz = 0.0f32;
            sombra.for_each_near(xi, |v| {
                let m = v as usize;
                if m != k {
                    let alcance = 1.5 * (ri + p.radius[m]);
                    if (p.pos[m] - xi).length_squared() < alcance * alcance {
                        viz += 1.0;
                    }
                }
            });
            e[k] = ((VIZINHAS_CHEIO - viz) / (VIZINHAS_CHEIO - VIZINHAS_FACE)).clamp(0.0, 1.0);
        }
        e
    };
    let mut raio2 = vec![0.0f32; n];
    let mut tufo = vec![1.0f32; n];
    for &j in &receptoras {
        let k = j as usize;
        let p = &sim.particles;
        let q = queima
            .get(p.material[k].index())
            .copied()
            .unwrap_or_default();
        let m = thermal_mass(p, &sim.materials, k);
        tufo[k] = escala_do_tufo(&q, m);
        raio2[k] = raio2_que_recebe(p.radius[k], m * tufo[k], q.area_por_kg);
    }
    // 3) calor de cada chama, em ordem de célula
    let t_amb = sim.config.ambient_temperature;
    let suave2 = (0.5 * CELULA) * (0.5 * CELULA);
    let mut ganho = vec![0.0f32; n];
    let mut lista: Vec<(u32, f32, f32)> = Vec::new();
    for c in celulas.values() {
        let centro = c.soma_pos / (c.radiante_w + c.coluna_w);
        let altura = altura_chama(
            c.potencia_w,
            c.soma_altura / (c.radiante_w + c.coluna_w),
            c.alcance,
        );
        let vento = vento_em(sim, centro);
        let mut incl = Vec3::new(vento.x, 0.0, vento.z) / SUBIDA;
        let il = incl.length();
        if il > INCLINACAO_MAX {
            incl *= INCLINACAO_MAX / il;
        }
        let eixo = (incl + Vec3::Y).normalize_or(Vec3::Y);
        let origem = centro + eixo * (0.5 * altura);
        let tf = c.t_chama;
        let tfk4 = (tf + KELVIN).max(1.0).powi(4);
        let dtf = (tf - t_amb).max(0.0);
        let alc = c.alcance;
        let alc2 = alc * alc;
        let p = &sim.particles;
        lista.clear();
        let (mut soma_r, mut soma_c) = (0.0f32, 0.0f32);
        let a = cell_coord(centro - Vec3::splat(alc), inv);
        let b = cell_coord(centro + Vec3::splat(alc), inv);
        for cz in a[2]..=b[2] {
            for cy in a[1]..=b[1] {
                for cx in a[0]..=b[0] {
                    grade.for_each_in_cell([cx, cy, cz], &mut |j| {
                        let k = j as usize;
                        let x = p.pos[k];
                        let d = x - centro;
                        let d2 = d.length_squared();
                        if d2 > alc2 {
                            return;
                        }
                        let (r, r2) = (p.radius[k], raio2[k]);
                        let tj = p.temperature[k];
                        let exp = exposicao[k];
                        if tj >= tf || exp <= 0.0 {
                            return;
                        }
                        // radiação da chama (fonte no meio da altura, deitada pelo vento)
                        let mut fr = 0.0;
                        if c.radiante_w > 0.0 {
                            let o = x - origem;
                            let devolve = (tj + KELVIN).max(0.0).powi(4) / tfk4;
                            fr = ABSORTIVIDADE * r2 / (4.0 * (o.length_squared() + suave2))
                                * (1.0 - devolve).max(0.0);
                        }
                        // coluna de gases quentes (só acima da base da chama)
                        let mut pc = 0.0;
                        if c.coluna_w > 0.0 {
                            let s = d.dot(eixo);
                            if s > -r {
                                let perp2 = (d2 - s * s).max(0.0);
                                let s = s.max(0.0);
                                let b2 = (B0 + ABERTURA * s).powi(2);
                                let gauss = (-perp2 / b2).exp();
                                let no_eixo = if s <= altura {
                                    dtf
                                } else {
                                    dtf * (altura / s).powf(5.0 / 3.0)
                                };
                                let tg = t_amb + no_eixo * gauss;
                                if tg > tj {
                                    let falta = ((tg - tj) / (tg - t_amb).max(1.0)).min(1.0);
                                    pc = CAPTURA * r2 / b2 * gauss * falta;
                                }
                            }
                        }
                        fr *= exp;
                        pc *= exp;
                        if fr > 0.0 || pc > 0.0 {
                            soma_r += fr;
                            soma_c += pc;
                            lista.push((j, fr, pc));
                        }
                    });
                }
            }
        }
        // o que as receptoras pegam não passa do que a chama soltou
        let kr = if soma_r > 1.0 { 1.0 / soma_r } else { 1.0 };
        let kc = if soma_c > 1.0 { 1.0 / soma_c } else { 1.0 };
        for &(j, fr, fc) in &lista {
            ganho[j as usize] += (c.radiante_w * fr * kr + c.coluna_w * fc * kc) * dt;
        }
    }
    // 4) aplica, sem passar da temperatura da chama
    let mut entregue = 0.0f64;
    for &j in &receptoras {
        let k = j as usize;
        let fluxo_max = teto
            .get(sim.particles.material[k].index())
            .copied()
            .unwrap_or(FLUXO_MAX);
        let g = ganho[k].min(teto_fluxo(fluxo_max, raio2[k].sqrt(), dt)) / tufo[k];
        if g <= 0.0 {
            continue;
        }
        let m = thermal_mass(&sim.particles, &sim.materials, k);
        let cap = m * sim
            .materials
            .get(sim.particles.material[k])
            .specific_heat
            .max(1.0);
        let t = &mut sim.particles.temperature[k];
        let e = g.min(((t_teto - *t) * cap).max(0.0));
        *t += e / cap;
        entregue += e as f64;
    }
    stats.flame_heat_j += entregue;
    stats.heat_to_air_j += (solto_j - entregue).max(0.0);
}
