//! O que há debaixo de um pé ou de uma roda, para quem desenha o respingo: vai nos dados de
//! `personagem.pisou` e em `veiculo.rodou`. Só lê o mundo.

use super::Estado;
use crate::scene::SceneGame;
use crate::world::{World, WorldEvent};
use glam::Vec3;
use materials::TipoRespingo;
use rigid::CorpoId;

/// Trechos de 0,3 m em que se procura a superfície da água, do pé para cima.
const COLUNA: u32 = 4;
/// Intervalo entre avisos do mesmo carro, s.
const RODA_S: f32 = 0.1;
/// Roda mais lenta que isto não levanta nada, m/s.
const RODA_MIN: f32 = 2.5;

/// O chão num ponto.
pub(super) struct Chao {
    /// Material.
    pub material: String,
    /// É de partículas soltas ou de líquido, e não um piso.
    solto: bool,
    /// Altura da superfície, m: na água, a dela, e não a do fundo.
    topo: f32,
    /// Umidade da partícula, 0..1.
    umidade: f32,
}

impl Chao {
    /// Acrescenta o chão aos dados de um aviso.
    pub(super) fn em(self, e: WorldEvent) -> WorldEvent {
        e.with("material", self.material)
            .with("solto", self.solto)
            .with("topo", self.topo)
            .with("umidade", self.umidade)
    }
}

/// Partícula em que se pisa em `p`, e a altura dela: a de cima da coluna de líquido, ou o grão encostado. O raio não
/// serve: o próprio pé está no caminho.
fn particula<G: SceneGame>(w: &World<G>, p: Vec3) -> Option<(usize, f32)> {
    let q = &w.sim.particles;
    let mut achada: Option<(usize, f32)> = None;
    for k in 0..COLUNA {
        let c = p + Vec3::Y * (0.1 + 0.3 * k as f32);
        let antes = achada;
        for i in w.sim.neighbors_within(c, 0.3) {
            let (i, x) = (i as usize, q.pos[i as usize]);
            let topo = x.y + q.radius[i];
            let conta = q.escoa(i as u32) || topo < p.y + 0.12;
            if conta
                && (x - p).with_y(0.0).length() < 0.2 + q.radius[i]
                && achada.is_none_or(|a| topo > a.1)
            {
                achada = Some((i, topo));
            }
        }
        if achada == antes && (k > 0 || achada.is_none()) {
            break;
        }
    }
    // o pé que passa por cima de um vão não pisa no que está no fundo
    achada.filter(|a| a.1 > p.y - 0.15)
}

/// O chão em `p`. `apoio` = o corpo rígido em que o pé ou a roda se apoia.
pub(super) fn chao<G: SceneGame>(
    est: &Estado,
    w: &World<G>,
    p: Vec3,
    apoio: Option<CorpoId>,
) -> Chao {
    if let Some((k, topo)) = particula(w, p) {
        let q = &w.sim.particles;
        return Chao {
            material: w.materiais.name(q.material[k]).to_string(),
            solto: true,
            topo,
            umidade: q.moisture[k],
        };
    }
    Chao {
        material: apoio.map_or_else(String::new, |c| est.material_do_corpo(w, c, p)),
        solto: false,
        topo: p.y,
        umidade: 0.0,
    }
}

fn chove_em<G: SceneGame>(w: &World<G>, p: Vec3) -> bool {
    w.climate.sample(p).precipitacao > 0.05
}

/// `veiculo.rodou`: uma vez a cada [`RODA_S`] por roda que anda em algo que se levanta, ou que derrapa.
pub(super) fn rodas<G: SceneGame>(est: &Estado, w: &World<G>, emitir: &mut Vec<WorldEvent>) {
    let espera = (RODA_S / w.sim.config.dt).round().max(1.0) as u64;
    for (k, (id, e)) in est.entes.iter().enumerate() {
        // cada carro na sua vez
        if e.suspenso || !(w.sim.step_index + k as u64).is_multiple_of(espera) {
            continue;
        }
        let Some(v) = &e.veiculo else {
            continue;
        };
        let rapidez = e.velocidade.length();
        let mut chove = None;
        for (n, r) in v.rodas.iter().enumerate().filter(|(_, r)| r.no_chao) {
            if rapidez < RODA_MIN && !r.derrapando {
                continue;
            }
            let c = chao(est, w, r.contato, r.apoio);
            let tipo = (w.materiais.try_id(&c.material)).map_or(TipoRespingo::Nenhum, |m| {
                w.materiais.get(m).tipo_do_respingo()
            });
            // piso firme só interessa a quem derrapa ou anda na chuva
            use TipoRespingo as T;
            let firme = matches!(tipo, T::Po | T::Lascas | T::Faiscas | T::Cacos);
            let calha =
                r.derrapando || *chove.get_or_insert_with(|| chove_em(w, e.pose.translation));
            if tipo == T::Nenhum || firme && !calha {
                continue;
            }
            emitir.push(
                c.em(WorldEvent::new("veiculo.rodou", id, "")
                    .with("roda", n as i64)
                    .with("pos", r.contato)
                    .with("normal", r.normal)
                    .with("rumo", e.velocidade.normalize_or_zero())
                    .with("velocidade", rapidez)
                    .with("derrapando", r.derrapando)),
            );
        }
    }
}

#[cfg(test)]
mod testes {
    use super::super::testes::{agir, chao, encher, heroi, mundo, rodar};
    use super::*;
    use crate::value::ValueMap;
    use glam::Vec2;
    use sim_core::Dim;

    fn dado<'a>(e: &'a WorldEvent, k: &str) -> &'a crate::Value {
        e.dados.get(k).unwrap_or_else(|| panic!("sem {k}: {e:?}"))
    }

    /// Na água quem respinga é a água, na altura dela; ao lado, a pedra do piso.
    #[test]
    fn a_pisada_diz_em_que_chao_foi() {
        let mut w = mundo(Dim::D3, vec![chao(), heroi(Vec3::new(-2.0, 0.0, 0.0))]);
        let canto = Vec3::new(0.0, 0.05, -0.6);
        encher(&mut w, "agua", canto, [24, 2, 12], 0.05);
        rodar(&mut w, 60);
        agir(&mut w, "mover", 1.0, Vec2::X, ValueMap::new());
        let (mut agua, mut pedra) = (0, 0);
        for e in rodar(&mut w, 150) {
            if e.tipo != "personagem.pisou" {
                continue;
            }
            let topo = dado(&e, "topo").as_f32().expect("topo");
            match dado(&e, "material").as_str().expect("material") {
                "agua" => {
                    agua += 1;
                    assert_eq!(dado(&e, "solto").as_bool(), Some(true));
                    assert!((0.02..0.35).contains(&topo), "superfície a {topo} m");
                }
                "pedra" => {
                    pedra += 1;
                    assert_eq!(dado(&e, "solto").as_bool(), Some(false));
                    assert!(topo.abs() < 0.02, "piso a {topo} m");
                }
                m => panic!("pisou em {m}"),
            }
        }
        assert!(agua >= 1 && pedra >= 1, "{agua} na água, {pedra} na pedra");
    }

    /// Na terra o pneu avisa dez vezes por segundo; na pedra seca, sem derrapar, nunca.
    #[test]
    fn a_roda_so_avisa_no_que_se_levanta() {
        for (material, avisa) in [("terra", true), ("pedra", false)] {
            let mut piso = chao();
            let crate::scene::EntityKind::Modelo(d) = &mut piso.kind else {
                panic!("{piso:?}");
            };
            d.material = material.into();
            let mut w = mundo(Dim::D3, vec![piso, super::super::testes::carro_de_teste()]);
            rodar(&mut w, 60);
            agir(&mut w, "acelerar", 0.5, Vec2::ZERO, ValueMap::new());
            rodar(&mut w, 90);
            let v: Vec<_> = (rodar(&mut w, 60).into_iter())
                .filter(|e| e.tipo == "veiculo.rodou")
                .collect();
            if avisa {
                assert!((30..=44).contains(&v.len()), "{} avisos", v.len());
                assert_eq!(dado(&v[0], "material").as_str(), Some("terra"));
            } else {
                let seco = v
                    .iter()
                    .filter(|e| dado(e, "derrapando").as_bool() == Some(false));
                assert_eq!(seco.count(), 0);
            }
        }
    }
}
