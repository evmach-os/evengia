//! Para onde o jogador olha, na convenção da ação `olhar`: `yaw` 0 = +Z, crescendo para a direita;
//! `pitch` positivo = para baixo; em graus.

use glam::{Quat, Vec3};

/// Menor giro que vale mandar para a engine, graus.
const MIN: f32 = 0.05;

/// Direção de `yaw` e `pitch`.
pub fn direcao(yaw: f32, pitch: f32) -> Vec3 {
    Quat::from_rotation_y(-yaw.to_radians()) * Quat::from_rotation_x(pitch.to_radians()) * Vec3::Z
}

/// `yaw` e `pitch` de uma direção.
pub fn angulos(d: Vec3) -> (f32, f32) {
    (
        (-d.x).atan2(d.z).to_degrees(),
        (-d.y).clamp(-1.0, 1.0).asin().to_degrees(),
    )
}

/// Ângulo em -180..180.
pub fn volta(g: f32) -> f32 {
    (g + 180.0).rem_euclid(360.0) - 180.0
}

/// Mudou o bastante para mandar de novo.
pub fn mudou(de: Option<(f32, f32)>, para: (f32, f32)) -> bool {
    de.is_none_or(|d| volta(para.0 - d.0).abs() > MIN || (para.1 - d.1).abs() > MIN)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn angulos_e_direcao_sao_inversos() {
        for (y, p) in [(0.0, 0.0), (90.0, 30.0), (-135.0, -60.0)] {
            let (a, b) = angulos(direcao(y, p));
            assert!(volta(a - y).abs() < 1e-3 && (b - p).abs() < 1e-3, "{y} {p}");
        }
        assert!(!mudou(Some((179.99, 0.0)), (-179.99, 0.0)));
        assert!(mudou(None, (0.0, 0.0)));
    }
}
