//! A câmera do jogador que vai no save e no checkpoint, e a volta dela. As câmeras que a cena comanda (fixa, trilho,
//! 2D) não entram: quem as põe é a cena.

use super::App;
use crate::camera_salva::{self, CameraSalva, Cameras, Vista};
use crate::saves::{Aberto, NaTela};
use render::CameraTurn;
use world::camera::CameraMode;

/// É a câmera que o jogador gira: os olhos dele, a que o segue (quem dirige um veículo é o próprio veículo) ou uma
/// órbita parada. A que segue outro numa cena, ou gira sozinha, é da cena.
fn do_jogador(m: &CameraMode, jogador: Option<&str>) -> bool {
    match m {
        CameraMode::Head { entity: alvo } | CameraMode::ThirdPerson { target: alvo, .. } => {
            Some(alvo.as_str()) == jogador
        }
        CameraMode::Orbit { speed_deg_s, .. } => *speed_deg_s == 0.0,
        _ => false,
    }
}

impl App {
    /// O que só a tela sabe, para o save.
    pub(super) fn na_tela(&self) -> NaTela {
        let cameras = Cameras {
            atual: self.camera_do_jogador(),
            checkpoint: self.camera_checkpoint.clone(),
        };
        NaTela {
            partida: self.mundo_na_tela.0,
            cena: self.mundo_na_tela.1.clone(),
            tempo_s: self.publicado.par.atual.tempo_s,
            blocos: vec![
                (camera_salva::BLOCO, camera_salva::gravar(&cameras)),
                (
                    crate::combate::BLOCO_MARCAS,
                    self.extrator.marcas_para_o_save(),
                ),
            ],
        }
    }

    /// A câmera do jogador agora ou, com uma câmera de cena na tela, a última que ele teve.
    pub(super) fn camera_do_jogador(&self) -> Option<CameraSalva> {
        let def = self.publicado.par.atual.camera_ativa();
        let jogador = self.jogo.jogador.as_deref();
        def.filter(|d| do_jogador(&d.mode, jogador))
            .and_then(|d| {
                let vista = match &d.mode {
                    CameraMode::Head { .. } => {
                        let (guinada, arfagem) = self.mira?;
                        Vista::Cabeca { guinada, arfagem }
                    }
                    _ => self.extrator.giro(&d.id)?.into(),
                };
                Some(CameraSalva {
                    camera: d.id.clone(),
                    vista,
                })
            })
            .or_else(|| self.camera_lembrada.clone())
    }

    /// Põe esta câmera de volta quando a tela chegar ao tempo simulado `quando`.
    pub(super) fn retomar_camera(&mut self, c: CameraSalva, quando: f64) {
        match c.vista {
            Vista::Cabeca { guinada, arfagem } => {
                self.mira_salva = Some(((guinada, arfagem.clamp(-89.0, 89.0)), quando));
            }
            Vista::EmVolta {
                guinada,
                arfagem,
                zoom,
            } => {
                let giro = CameraTurn {
                    yaw: guinada,
                    pitch: arfagem,
                    zoom,
                };
                self.extrator.retomar_giro(c.camera, giro, quando);
            }
        }
    }

    /// As câmeras do save que abriu (nenhuma numa fase nova ou num save antigo).
    pub(super) fn cameras_do_save(&mut self, aberto: &Aberto) {
        let cameras = match aberto.blocos.get(camera_salva::BLOCO) {
            Some(b) => camera_salva::ler(b).unwrap_or_else(|e| {
                // é só apresentação: o resto do save vale inteiro
                tracing::warn!("câmera do save: {e}; ela nasce atrás do jogador");
                Cameras::default()
            }),
            None => Cameras::default(),
        };
        self.mira_salva = None;
        self.camera_checkpoint = cameras.checkpoint;
        self.camera_lembrada = cameras.atual.clone();
        if let Some(c) = cameras.atual {
            self.retomar_camera(c, 0.0);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use world::camera::OrbitCenter;

    #[test]
    fn camera_de_cena_nao_conta_como_do_jogador() {
        let segue = |quem: &str| CameraMode::ThirdPerson {
            target: quem.into(),
            distance: 4.0,
            height: 1.5,
            min_distance: 0.5,
            spring: 10.0,
            yaw: 0.0,
            pitch: 0.0,
        };
        let orbita = |speed_deg_s| CameraMode::Orbit {
            center: OrbitCenter::Entity("ana".into()),
            radius: 5.0,
            height: 2.0,
            speed_deg_s,
        };
        let olhos = |quem: &str| CameraMode::Head {
            entity: quem.into(),
        };
        let eu = Some("ana");
        for m in [segue("ana"), olhos("ana"), orbita(0.0)] {
            assert!(do_jogador(&m, eu), "{m:?}");
        }
        for m in [segue("chefe"), olhos("chefe"), orbita(12.0)] {
            assert!(!do_jogador(&m, eu), "{m:?}");
        }
        assert!(!do_jogador(&segue("ana"), None));
    }
}
