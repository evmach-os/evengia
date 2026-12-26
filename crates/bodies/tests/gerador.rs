//! O gerador de corpos (Fase 10): determinístico pela semente e com músculos que seguram a pose
//! de repouso (o caminho de repouso cabe no alvo com a ativação de repouso).

use bodies::generate::{REST_ACTIVATION, REST_CONTRACTION};
use bodies::{BodyDef, BodyParams, Species, generate};

fn caminho(m: &bodies::MuscleDef) -> f32 {
    let mut pts = vec![m.origin.pos];
    pts.extend(m.via.iter().map(|p| p.pos));
    pts.push(m.insertion.pos);
    pts.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

fn especies() -> Vec<BodyDef> {
    [Species::Humanoid, Species::Quadruped, Species::Critter]
        .into_iter()
        .map(|species| {
            generate(
                &BodyParams {
                    species,
                    ..BodyParams::default()
                },
                7,
            )
        })
        .collect()
}

#[test]
fn mesma_semente_mesmo_corpo() {
    let p = BodyParams::default();
    assert_eq!(generate(&p, 3), generate(&p, 3));
    assert_ne!(
        generate(&p, 3),
        generate(&p, 4),
        "semente diferente, corpo diferente"
    );
}

#[test]
fn musculos_seguram_o_repouso() {
    for def in especies() {
        assert!(!def.muscles.is_empty(), "{} sem músculos", def.name);
        assert!(!def.bones.is_empty() && !def.joints.is_empty());
        for m in &def.muscles {
            let repouso = caminho(m);
            let alvo = m.optimal_fiber_length * (1.0 - REST_ACTIVATION * REST_CONTRACTION)
                + m.tendon_slack_length;
            assert!(
                (alvo - repouso).abs() <= repouso * 0.02 + 1e-4,
                "{}: músculo {} com repouso {repouso:.3} m e alvo {alvo:.3} m",
                def.name,
                m.name
            );
            assert!(m.max_isometric_force > 0.0);
        }
    }
}
