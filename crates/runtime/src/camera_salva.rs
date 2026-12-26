//! A câmera do jogador no save: para onde ele olhava, e de que distância, agora e no último checkpoint.
//!
//! É só apresentação: a simulação não a conhece, e um bloco ilegível não vale como progresso perdido.

use render::CameraTurn;
use serde::{Deserialize, Serialize};

/// Nome do bloco no save.
pub const BLOCO: &str = "camera_do_jogador";
const VERSAO: u32 = 1;

/// Para onde a câmera olhava.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Vista {
    /// Primeira pessoa: a mira do jogador, graus (convenção da ação `olhar`).
    Cabeca {
        /// Guinada.
        guinada: f32,
        /// Arfagem.
        arfagem: f32,
    },
    /// Em volta de um alvo: o giro próprio da câmera ([`CameraTurn`]).
    EmVolta {
        /// Guinada, rad.
        guinada: f32,
        /// Arfagem, rad.
        arfagem: f32,
        /// Escala da distância.
        zoom: f32,
    },
}

impl From<CameraTurn> for Vista {
    fn from(t: CameraTurn) -> Self {
        Self::EmVolta {
            guinada: t.yaw,
            arfagem: t.pitch,
            zoom: t.zoom,
        }
    }
}

/// Uma câmera da cena e a vista dela.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraSalva {
    /// Id da câmera na cena.
    pub camera: String,
    /// A vista.
    pub vista: Vista,
}

/// O conteúdo do bloco.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cameras {
    /// Na hora do save (`None` = a cena ainda não tinha mostrado uma câmera do jogador).
    pub atual: Option<CameraSalva>,
    /// No último checkpoint: id dele e a câmera.
    pub checkpoint: Option<(String, CameraSalva)>,
}

#[derive(Serialize, Deserialize)]
struct Bloco<T> {
    versao: u32,
    cameras: T,
}

/// O bloco pronto para o arquivo.
pub fn gravar(cameras: &Cameras) -> Vec<u8> {
    let b = Bloco {
        versao: VERSAO,
        cameras,
    };
    serde_json::to_vec(&b).unwrap_or_default()
}

/// Lê o bloco de um save.
pub fn ler(bytes: &[u8]) -> Result<Cameras, String> {
    let b: Bloco<serde_json::Value> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if b.versao != VERSAO {
        return Err(format!("versão {} (esta lê a {VERSAO})", b.versao));
    }
    serde_json::from_value(b.cameras).map_err(|e| e.to_string())
}

#[cfg(test)]
pub(crate) mod testes {
    use super::*;

    pub(crate) fn exemplo() -> Cameras {
        let em_volta = CameraTurn {
            yaw: -2.25,
            pitch: 0.4,
            zoom: 1.75,
        };
        Cameras {
            atual: Some(CameraSalva {
                camera: "terceira".into(),
                vista: em_volta.into(),
            }),
            checkpoint: Some((
                "ponte".into(),
                CameraSalva {
                    camera: "olhos".into(),
                    vista: Vista::Cabeca {
                        guinada: 133.5,
                        arfagem: -12.0,
                    },
                },
            )),
        }
    }

    #[test]
    fn vai_e_volta_e_recusa_o_que_nao_le() {
        for c in [exemplo(), Cameras::default()] {
            assert_eq!(ler(&gravar(&c)), Ok(c));
        }
        let texto = String::from_utf8(gravar(&exemplo())).expect("json");
        let futuro = texto.replace("\"versao\":1", "\"versao\":9");
        assert!(ler(futuro.as_bytes()).unwrap_err().contains("versão 9"));
        assert!(ler(b"").is_err() && ler(b"{}").is_err());
        assert!(ler(texto.replace("1.75", "null").as_bytes()).is_err());
    }
}
