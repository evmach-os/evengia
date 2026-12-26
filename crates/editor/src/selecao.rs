//! O que está sob um clique e a física não vê: modelos e sprites sem corpo rígido, pela caixa ou
//! pelo retângulo publicados no quadro. O resto sai do raio do mundo (`api::Engine::raio`).

use glam::{Mat4, Quat, Vec3};
use sim_core::Aabb;
use world::quadro::QuadroMundo;

/// Forma pronta, para o modelo que ainda não carregou: 1 m de lado.
const UM_METRO: Aabb = Aabb {
    min: Vec3::splat(-0.5),
    max: Vec3::splat(0.5),
};

/// Distância até a caixa posta em `mundo`. De dentro dela, vale a saída: a caixa de um cenário em
/// volta da câmera não cobre o que há nele.
fn na_caixa(o: Vec3, d: Vec3, mundo: Mat4, b: &Aabb) -> Option<f32> {
    let inv = mundo.inverse();
    if !inv.is_finite() {
        return None;
    }
    // a direção leva a escala: o parâmetro continua sendo a distância no mundo
    let (o, r) = (inv.transform_point3(o), inv.transform_vector3(d).recip());
    let (a, c) = ((b.min - o) * r, (b.max - o) * r);
    let (perto, longe) = (a.min(c).max_element(), a.max(c).min_element());
    if perto > longe || longe < 0.0 {
        None
    } else if perto >= 0.0 {
        Some(perto)
    } else {
        Some(longe)
    }
}

/// O mais perto entre modelos e sprites sem física: distância e id. `d` é unitária e `camera`, a
/// rotação de quem olha (os sprites voltados acompanham).
pub fn sem_fisica(q: &QuadroMundo, o: Vec3, d: Vec3, camera: Quat) -> Option<(f32, String)> {
    let modelos = q
        .modelos
        .iter()
        .filter(|m| m.visivel)
        .filter(|m| m.def.fisica.is_none() && m.def.personagem.is_none() && m.def.veiculo.is_none())
        .filter_map(|m| {
            let limites = m.modelo.as_ref().map_or(UM_METRO, |x| x.limites);
            Some((na_caixa(o, d, m.pose.matrix(), &limites)?, m.entidade))
        });
    let sprites = q
        .sprites
        .iter()
        .filter(|s| s.visivel && s.def.fisica.is_none() && s.def.personagem.is_none())
        .filter_map(|s| {
            let giro = if s.def.voltado {
                camera
            } else {
                s.pose.rotation
            };
            let meia = (s.def.tamanho * 0.5).extend(0.005);
            let mundo =
                Mat4::from_scale_rotation_translation(s.pose.scale, giro, s.pose.translation);
            let limites = Aabb {
                min: -meia,
                max: meia,
            };
            Some((na_caixa(o, d, mundo, &limites)?, s.entidade))
        });
    let (t, k) = modelos.chain(sprites).min_by(|a, b| a.0.total_cmp(&b.0))?;
    Some((t, q.entidades.lista.get(k as usize)?.id.clone()))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn caixa_com_escala_e_de_dentro() {
        let m =
            Mat4::from_scale_rotation_translation(Vec3::splat(2.0), Quat::IDENTITY, Vec3::X * 5.0);
        let t = na_caixa(Vec3::ZERO, Vec3::X, m, &UM_METRO).unwrap();
        assert!((t - 4.0).abs() < 1e-5, "{t}");
        assert!(na_caixa(Vec3::ZERO, Vec3::NEG_X, m, &UM_METRO).is_none());
        assert!(na_caixa(Vec3::Y * 1.5, Vec3::X, m, &UM_METRO).is_none());
        // de dentro, a distância é a da saída
        let t = na_caixa(Vec3::X * 5.0, Vec3::X, m, &UM_METRO).unwrap();
        assert!((t - 1.0).abs() < 1e-5, "{t}");
    }
}
