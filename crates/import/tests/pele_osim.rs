//! A pele do MakeHuman no esqueleto do OpenSim, que nasce de frente para +X e não para +Z.

use bodies::skin::{SkinOptions, SkinSource, osso_equivalente, rumo};
use glam::Vec3;
use std::path::Path;

#[test]
fn pele_vira_para_a_frente_do_esqueleto() {
    let osim = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples/humano_corpo.osim");
    let def = import::load_osim(&osim)
        .and_then(|m| m.to_body_def(&import::OsimOptions::default()))
        .expect("esqueleto");
    let frente = rumo(&def).expect("pernas") * Vec3::Z;
    assert!((frente - Vec3::X).length() < 1e-3, "frente {frente}");

    let pele = bodies::skin_for_def(&def, &SkinOptions::default());
    assert_eq!(pele.source, SkinSource::MakeHuman);
    // média dos vértices presos quase só a um osso
    let meio = |nome: &str| {
        let b = osso_equivalente(&def, nome).expect(nome) as u16;
        let v: Vec<Vec3> = (pele.weights.iter().zip(&pele.positions))
            .filter(|(w, _)| (0..4).any(|k| w.bones[k] == b && w.weights[k] > 0.9))
            .map(|(_, p)| *p)
            .collect();
        assert!(v.len() > 20, "{nome}: {} vértices", v.len());
        v.iter().sum::<Vec3>() / v.len() as f32
    };
    // a direita do OpenSim é +Z, e os dedos do pé apontam para a frente
    for (nome, lado) in [("calf_l", -1.0), ("calf_r", 1.0)] {
        let m = meio(nome);
        assert!(m.z * lado > 0.03 && m.x.abs() < 0.08, "{nome}: {m}");
    }
    assert!(meio("foot_l").x > meio("calf_l").x + 0.02);
}
