//! Prova da batida reta: o solver com mais passadas não a transforma em giro, e sem elas a prova reprova.

/// Só nos testes: desliga as passadas a mais, para conferir que a prova as percebe.
#[cfg(not(test))]
pub(crate) fn sem_passadas() -> bool {
    false
}

#[cfg(test)]
thread_local!(static SEM_PASSADAS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

#[cfg(test)]
pub(crate) fn sem_passadas() -> bool {
    SEM_PASSADAS.get()
}

#[cfg(test)]
mod testes {
    use super::SEM_PASSADAS;
    use crate::*;
    use glam::{Quat, Vec3};

    /// Quantas batidas a `v` m/s fogem do limite, e a primeira delas.
    fn fora_do_limite(v: f32) -> (u32, String) {
        let pisos = [
            (Forma::Semiespaco { normal: Vec3::Y }, 0.0),
            (Forma::Caixa(Vec3::new(50.0, 1.0, 50.0)), -1.0),
        ];
        let meios = [
            Vec3::splat(0.25),
            Vec3::new(0.5, 0.25, 0.25),
            Vec3::new(0.9, 0.25, 2.1),
        ];
        let (mut fora, mut primeira) = (0, String::new());
        for (piso, y) in &pisos {
            for meio in meios {
                for altura in [0.3f32, 0.45, 0.6, 5.0] {
                    let mut m = MundoRigido::novo(Dimensao::D3, Vec3::new(0.0, -9.81, 0.0), 0.0);
                    m.criar(&CorpoDesc {
                        forma: piso.clone(),
                        posicao: Vec3::Y * *y,
                        ..CorpoDesc::default()
                    })
                    .expect("piso");
                    let c = m
                        .criar(&CorpoDesc {
                            movimento: Movimento::Dinamico,
                            forma: Forma::Caixa(meio),
                            posicao: Vec3::Y * altura,
                            rotacao: Quat::IDENTITY,
                            velocidade: Vec3::NEG_Y * v,
                            massa: Some(50.0),
                            previsao: 1.0,
                            ..CorpoDesc::default()
                        })
                        .expect("corpo");
                    let (mut encostou, mut giro, mut sobe) = (false, 0.0f32, 0.0f32);
                    for _ in 0..240 {
                        m.passo(1.0 / 60.0);
                        let s = m.estado(c).expect("c");
                        encostou |= s.posicao.y < 0.27;
                        if encostou {
                            giro = giro.max(s.angular.length());
                            sobe = sobe.max(s.posicao.y - 0.25);
                        }
                    }
                    let s = m.estado(c).expect("c").posicao;
                    let lado = Vec3::new(s.x, 0.0, s.z).length();
                    let bom =
                        encostou && giro < 1.0 + 0.04 * v && sobe < 0.06 && lado < 0.1 + 0.003 * v;
                    if !bom {
                        if fora == 0 {
                            primeira = format!(
                                "{meio} de {altura} m a {v} m/s: giro {giro}, sobe {sobe}, lado {lado}"
                            );
                        }
                        fora += 1;
                    }
                }
            }
        }
        (fora, primeira)
    }

    #[test]
    fn batida_reta_nao_gira_nem_quica() {
        for v in [10.0f32, 20.0, 40.0, 60.0, 100.0] {
            let (fora, qual) = fora_do_limite(v);
            assert_eq!(fora, 0, "{qual}");
        }
    }

    /// Se este falhar, os limites da prova acima ficaram frouxos demais para perceber o defeito.
    #[test]
    fn a_prova_reprova_o_solver_sem_passadas_a_mais() {
        SEM_PASSADAS.set(true);
        for v in [10.0f32, 20.0, 40.0, 60.0, 100.0] {
            let (fora, _) = fora_do_limite(v);
            println!("sem as passadas, {v} m/s: {fora} de 24 fora do limite");
            assert!(fora > 0, "a {v} m/s o solver antigo passou na prova");
        }
        SEM_PASSADAS.set(false);
    }
}
