//! Quem escreve em `deitado`, `prensado` e `pisoteio`: pés, pneus, corpos que passam, explosões e jatos de ar.
//!
//! Duas regras são destas três camadas, e não da memória: só marcam terreno que cria vegetação, e só o que passa a até
//! [`ALCANCE`] metros do chão. Outra camada escreve onde quiser.

use super::{BLOCO, CELULA, D, Memoria, P, T, de_rumo};
use crate::ext::rigidos::RigidosExtension;
use crate::grama::{chao_desenhado, cobertura_do_material, degrau, no_triangulo};
use crate::scene::SceneGame;
use crate::value::Value;
use crate::world::{World, WorldEvent};
use glam::{Vec2, Vec3};
use sim_core::{Collider, ForceField, Heightfield, ParticleFlags as F, Phase};
use std::sync::Arc;

/// Altura até a qual um corpo ainda encosta no que cresce no chão, m.
const ALCANCE: f32 = 0.35;
/// Mais perto do chão que isto, o corpo se apoia nele, m.
const APOIO: f32 = 0.04;
/// Pisoteio de uma pisada e de uma passada de roda, de 255.
pub(super) const PISADA: f32 = 16.0;
/// Sola: meia largura e meio comprimento, m. A folha que o sapato empurra leva junto a do lado.
const SOLA: (f32, f32) = (0.085, 0.06);
/// Altura do pé que avança: até a primeira prensa tudo, da segunda em diante só roça, m.
const PASSA: (f32, f32) = (0.14, 0.24);
/// Uma partícula em cada tantas é olhada por passo.
const RODIZIO: usize = 4;
/// Vento de um campo local que começa a deitar e que deita de vez, m/s.
const VENTO_DEITA: (f32, f32) = (4.0, 16.0);
/// Blocos que um campo de vento ou uma explosão alcança, no máximo, para cada lado.
const ALCANCE_DO_AR: i32 = 6;

/// Um contato com o chão, visto de cima: o trecho de `a` a `b` com `raio` metros para cada lado.
#[derive(Clone, Copy, Debug)]
pub(super) struct Contato {
    pub a: Vec2,
    pub b: Vec2,
    pub raio: f32,
    /// Para onde empurra (comprimento 0 = para fora do centro).
    pub rumo: Vec2,
    /// Quanto deita o que cresce ali, 0..1.
    pub deita: f32,
    /// Quanto disso não levanta depois, 0..1.
    pub prensa: f32,
    /// Desgaste, de 255.
    pub pisoteio: f32,
}

/// Quanto um contato prensa, pela pressão em Pa: caixa leve quase nada, pé perto da metade, pneu bem mais.
fn prensa_da_pressao(pa: f32) -> f32 {
    (0.2 + 0.25 * (pa.max(1.0) / 2000.0).log10()).clamp(0.02, 1.0)
}

/// Terrenos que criam vegetação.
fn terrenos<G: SceneGame>(w: &World<G>) -> Vec<&Heightfield> {
    (w.sim.colliders.iter())
        .filter_map(|c| match &c.shape {
            Collider::Heightfield(h) if h.nz > 1 => {
                let cria = cobertura_do_material(w.materiais.name(c.material)) > 0.0;
                cria.then_some(h)
            }
            _ => None,
        })
        .collect()
}

/// Quanto `p` está acima do terreno que cria vegetação, m. Vale também na clareira sem folhas: um arbusto dela sente
/// quem passa. Vale a mais próxima das duas superfícies: o corpo rígido
/// se apoia nos triângulos do terreno; as partículas, na conta bilinear.
fn acima(mapas: &[&Heightfield], p: Vec3) -> Option<f32> {
    let h = mapas.iter().find(|h| h.covers(p.x, p.z))?;
    let (liso, _) = chao_desenhado(h, &no_triangulo(h, plano(p)));
    let (a, b) = (p.y - liso, p.y - h.height_at(p.x, p.z));
    let alto = if a.abs() < b.abs() { a } else { b };
    (alto > -0.3 && alto < ALCANCE).then_some(alto)
}

fn plano(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

/// Contatos do passo, na ordem em que são aplicados.
pub(super) fn do_passo<G: SceneGame>(w: &World<G>) -> Vec<Contato> {
    let mapas = terrenos(w);
    if mapas.is_empty() {
        return Vec::new();
    }
    let dt = w.sim.config.dt;
    let mut v = Vec::new();
    let corpos = w.extension::<RigidosExtension>();
    for c in corpos.iter().flat_map(|r| r.no_chao(|id| w.defs.get(id))) {
        let baixo = if c.pontas[0].y < c.pontas[1].y {
            c.pontas[0]
        } else {
            c.pontas[1]
        };
        let Some(alto) = acima(&mapas, baixo) else {
            continue;
        };
        let anda = plano(c.velocidade) * dt;
        let leva = plano(c.leva);
        let rumo = if leva.length() > 0.1 {
            leva.normalize()
        } else {
            Vec2::ZERO
        };
        let apoiado = alto < APOIO;
        let prensa = if apoiado || c.pe {
            let inteira = prensa_da_pressao(c.massa * 9.81 / c.area.max(0.004));
            inteira * (1.0 - degrau(PASSA.0, PASSA.1, alto))
        } else {
            0.02
        };
        // o pé que avança depressa pula células: o caminho do passo é marcado aos pedaços, cada um com a forma da sola
        let pedacos = (anda.length() / (CELULA * 0.5)).ceil().clamp(1.0, 16.0);
        for u in 0..pedacos as u32 {
            let atras = anda * (u as f32 / pedacos);
            let mut novo = Contato {
                a: plano(c.pontas[0]) - atras,
                b: plano(c.pontas[1]) - atras,
                raio: c.raio.max(if c.pe { SOLA.0 } else { CELULA * 0.5 }),
                rumo,
                deita: 1.0 - degrau(0.0, ALCANCE, alto) * 0.8,
                prensa,
                pisoteio: 0.0,
            };
            if c.roda && u == 0 {
                let s = anda.length();
                novo.pisoteio = PISADA * s / (2.0 * novo.raio + s);
            }
            v.push(novo);
        }
    }
    // bicho articulado, tronco que rola, peça caída: partículas de corpo que se mexem perto do chão
    let q = &w.sim.particles;
    let fora = F::DEAD.0 | F::FIXED.0 | F::SLEEPING.0 | F::FLUIDA.0;
    for i in ((w.sim.step_index as usize % RODIZIO)..q.len()).step_by(RODIZIO) {
        if q.flags[i].0 & fora != 0
            || q.phase[i] != Phase::Solid
            || q.body[i] == sim_core::BodyId::NONE
            || q.vel[i].length_squared() < 0.04
        {
            continue;
        }
        let base = q.pos[i] - Vec3::Y * q.radius[i];
        let Some(alto) = acima(&mapas, base) else {
            continue;
        };
        let anda = plano(q.vel[i]) * dt * RODIZIO as f32;
        let area = 4.0 * q.radius[i] * q.radius[i];
        let massa = 1.0 / q.inv_mass[i].max(1e-6);
        let apoiado = alto < APOIO;
        v.push(Contato {
            a: plano(base) - anda,
            b: plano(base),
            raio: q.radius[i].max(CELULA * 0.5),
            rumo: anda.normalize_or_zero(),
            deita: 1.0 - degrau(0.0, ALCANCE, alto) * 0.8,
            prensa: if apoiado {
                prensa_da_pressao(massa * 9.81 / area.max(0.004))
            } else {
                0.02
            },
            pisoteio: 0.0,
        });
    }
    v
}

/// Explosões e jatos de ar que ainda vão valer neste passo.
fn ar(m: &mut Memoria, campos: &[ForceField], mapas: &[&Heightfield]) {
    for f in campos {
        let (centro, meia) = match f {
            ForceField::Blast { center, radius, .. } => (*center, Vec2::splat(*radius)),
            ForceField::Wind { region, velocity } if velocity.length() > VENTO_DEITA.0 => {
                (region.center(), plano(region.max - region.min) * 0.5)
            }
            ForceField::Wind { .. } => continue,
        };
        let meia = meia.min(Vec2::splat(ALCANCE_DO_AR as f32 * BLOCO));
        let meio = plano(centro);
        m.mudar(
            meio - meia,
            meio + meia,
            [D, P],
            |p, [mut deitado, mut prensado]| {
                let Some(h) = mapas.iter().find(|h| h.covers(p.x, p.y)) else {
                    return [deitado, prensado];
                };
                let no_chao = Vec3::new(p.x, h.height_at(p.x, p.y), p.y);
                let (rumo, forca, prensa) = match f {
                    ForceField::Blast {
                        center,
                        radius,
                        strength,
                    } => {
                        let d = no_chao - *center;
                        let f = 1.0 - d.length() / radius.max(1e-3);
                        (
                            plano(d).normalize_or(Vec2::X),
                            f * (strength / 8.0).min(1.0),
                            0.5 * f,
                        )
                    }
                    ForceField::Wind { region, velocity } => {
                        // o jato que bate no chão abre para os lados
                        let dentro = region.contains(no_chao + Vec3::Y * 0.1);
                        let abre =
                            plano(no_chao - centro).normalize_or_zero() * (-velocity.y).max(0.0);
                        let v = plano(*velocity) + abre;
                        let f = degrau(VENTO_DEITA.0, VENTO_DEITA.1, v.length());
                        (v.normalize_or_zero(), if dentro { f } else { 0.0 }, 0.0)
                    }
                };
                if forca > super::rumo(deitado).length() {
                    deitado = de_rumo(rumo * forca);
                }
                if prensa > 0.0 {
                    prensado[0] = prensado[0].max((prensa * 255.0) as u8);
                }
                [deitado, prensado]
            },
        );
    }
}

/// Marca o que as explosões e os jatos de ar deste passo deitam.
pub(super) fn do_ar<G: SceneGame>(m: &mut Arc<Memoria>, w: &World<G>) {
    let mapas = terrenos(w);
    if !mapas.is_empty() {
        ar(Arc::make_mut(m), &w.sim.force_fields, &mapas);
    }
}

/// As pisadas do passo.
pub(super) fn das_pisadas<G: SceneGame>(w: &World<G>, eventos: &[WorldEvent]) -> Vec<Contato> {
    let mut v = Vec::new();
    for e in eventos.iter().filter(|e| e.tipo == "personagem.pisou") {
        let vetor = |k: &str| e.dados.get(k).and_then(Value::as_vec3);
        let Some(p) = vetor("pos").filter(|p| acima(&terrenos(w), *p).is_some()) else {
            continue;
        };
        let massa = (w.extension::<RigidosExtension>())
            .and_then(|r| r.massa(&e.origem))
            .unwrap_or(70.0);
        let rumo = plano(vetor("rumo").unwrap_or(Vec3::ZERO)).normalize_or_zero();
        v.push(Contato {
            a: plano(p) - rumo * SOLA.1,
            b: plano(p) + rumo * SOLA.1,
            raio: SOLA.0,
            rumo,
            deita: 1.0,
            prensa: prensa_da_pressao(massa * 9.81 / (8.0 * SOLA.0 * SOLA.1)),
            pisoteio: PISADA,
        });
    }
    v
}

impl Memoria {
    pub(super) fn tocar(&mut self, c: &Contato) {
        let folga = Vec2::splat(c.raio + CELULA);
        let (min, max) = (c.a.min(c.b) - folga, c.a.max(c.b) + folga);
        let trecho = c.b - c.a;
        self.mudar(
            min,
            max,
            [D, P, T],
            |p, [mut deitado, mut prensado, mut pisado]| {
                let t = ((p - c.a).dot(trecho) / trecho.length_squared().max(1e-9)).clamp(0.0, 1.0);
                let fora = p - (c.a + trecho * t);
                let d = fora.length();
                let peso = 1.0 - degrau(c.raio, c.raio + CELULA, d);
                if peso > 0.0 {
                    // no meio a folha segue o movimento; na beira, abre para o lado
                    let abre = (d / c.raio.max(CELULA)).min(1.0)
                        * if c.rumo == Vec2::ZERO { 1.0 } else { 0.6 };
                    let rumo = (c.rumo + fora.normalize_or_zero() * abre).normalize_or(Vec2::X);
                    let (antes, alvo) = (super::rumo(deitado), c.deita * peso);
                    if alvo + 0.02 >= antes.length() {
                        deitado = de_rumo(antes.lerp(rumo * alvo, 0.6).normalize_or(rumo) * alvo);
                    }
                    prensado[0] = prensado[0].max((c.prensa * peso * 255.0).round() as u8);
                    pisado[0] = pisado[0].saturating_add((c.pisoteio * peso).round() as u8);
                }
                [deitado, prensado, pisado]
            },
        );
    }
}

#[cfg(test)]
mod testes {
    use super::super::DEITADO;
    use super::*;

    #[test]
    fn a_explosao_deita_para_fora() {
        let h = Heightfield {
            origin: Vec3::new(-20.0, 0.0, -20.0),
            cell: 1.0,
            nx: 41,
            nz: 41,
            heights: vec![0.0; 41 * 41],
        };
        let mut m = Memoria::default();
        let b = ForceField::Blast {
            center: Vec3::Y * 0.5,
            radius: 5.0,
            strength: 12.0,
        };
        ar(&mut m, &[b], &[&h]);
        let x = |x: f32| m.em(Vec2::new(x, 0.0), DEITADO).expect("camada").rumo().x;
        assert!(x(2.0) > 0.3 && x(-2.0) < -0.3 && x(8.0) == 0.0);
    }
}
