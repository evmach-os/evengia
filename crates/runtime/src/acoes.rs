//! Quando uma ação do jogador precisa ir de novo ao jogo. Vale para o jogo e para o Play do editor.

use glam::Vec2;

/// A ação precisa ir ao jogo: mudou, ou não se sabe o que o mundo tem dela. Um mundo restaurado (save,
/// checkpoint) traz as teclas de quando foi gravado; sem o zero, o jogador anda sozinho.
pub fn mudou(enviada: Option<&(f32, Vec2)>, agora: (f32, Vec2)) -> bool {
    enviada.is_none_or(|e| (e.0 - agora.0).abs() > 1e-4 || (e.1 - agora.1).length() > 1e-4)
}

/// Ação que vale enquanto está apertada (andar, guiar); as outras são gestos, que valem no aperto.
pub fn continua(acao: &str) -> bool {
    matches!(
        acao,
        "andar" | "correr" | "agachar" | "defender" | "mirar" | "acelerar" | "virar" | "freio_mao"
    )
}

/// Depois da volta ao checkpoint, a tecla de gesto que continua apertada só vale de novo ao apertar outra vez: sem
/// isso, quem morreu atacando ou usando algo repetiria o gesto ao renascer.
pub fn segue_apertada(acao: &str, (valor, eixo): (f32, Vec2)) -> bool {
    valor.abs() > 1e-4 && eixo == Vec2::ZERO && !continua(acao)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mundo_restaurado_recebe_a_tecla_solta() {
        let solta = (0.0, Vec2::ZERO);
        let anda = (1.0, Vec2::Y);
        assert!(
            mudou(None, solta),
            "sem saber o que o save tinha, manda o zero"
        );
        assert!(!mudou(Some(&solta), solta));
        assert!(mudou(Some(&anda), solta));
        assert!(!segue_apertada("mover", anda) && !segue_apertada("acelerar", (1.0, Vec2::ZERO)));
        assert!(segue_apertada("atacar", (1.0, Vec2::ZERO)) && !segue_apertada("atacar", solta));
    }
}
