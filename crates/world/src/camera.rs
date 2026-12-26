//! Câmeras como dados de cena. A avaliação (pose a cada quadro) fica no `render::camera`.

use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Centro de uma câmera em órbita.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OrbitCenter {
    /// Ponto fixo.
    Point(Vec3),
    /// Entidade (id).
    Entity(String),
}

/// Para onde olha a câmera em trilho.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RailLook {
    /// Na direção do trilho.
    Forward,
    /// Para uma entidade.
    Entity(String),
    /// Para um ponto.
    Point(Vec3),
}

/// Modo de câmera (tabela "Câmeras" do plano).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CameraMode {
    /// Presa ao osso da cabeça, na posição dos olhos; o corpo simulado move a visão.
    Head {
        /// Entidade (corpo).
        entity: String,
    },
    /// Segue o personagem com braço de mola e colisão com o cenário.
    ThirdPerson {
        /// Alvo.
        target: String,
        /// Distância desejada, m.
        distance: f32,
        /// Altura acima do alvo, m.
        height: f32,
        /// Distância mínima (colisão), m.
        min_distance: f32,
        /// Rigidez da mola (1/s).
        spring: f32,
        /// Guinada orbital, graus.
        yaw: f32,
        /// Arfagem, graus.
        pitch: f32,
    },
    /// Posição parada, girando para acompanhar uma entidade.
    FixedLookAt {
        /// Posição.
        position: Vec3,
        /// Alvo.
        target: String,
    },
    /// Posição e direção travadas.
    Fixed {
        /// Posição.
        position: Vec3,
        /// Rotação.
        rotation: Quat,
    },
    /// Gira em torno de um ponto ou entidade.
    Orbit {
        /// Centro.
        center: OrbitCenter,
        /// Raio, m.
        radius: f32,
        /// Altura sobre o centro, m.
        height: f32,
        /// Velocidade angular, graus/s.
        speed_deg_s: f32,
    },
    /// Percorre uma curva (Catmull-Rom) para cenas e cinemáticas.
    Rail {
        /// Pontos de controle.
        points: Vec<Vec3>,
        /// Para onde olha.
        look: RailLook,
        /// Duração do percurso, s.
        duration_s: f32,
        /// Repete.
        looped: bool,
    },
    /// Voo livre (editor, espectador).
    Free {
        /// Posição.
        position: Vec3,
        /// Guinada, graus.
        yaw: f32,
        /// Arfagem, graus.
        pitch: f32,
    },
    /// 2D lateral (ortográfica no plano XY), seguindo um alvo dentro de limites.
    Side2D {
        /// Alvo.
        target: String,
        /// Meia altura visível, m.
        half_height: f32,
        /// Limites (min, max) do centro da câmera.
        bounds: Option<(Vec2, Vec2)>,
    },
    /// 2D superior (ortográfica olhando para baixo, plano XZ).
    Top2D {
        /// Alvo.
        target: String,
        /// Meia altura visível, m.
        half_height: f32,
        /// Limites (min, max) do centro da câmera.
        bounds: Option<(Vec2, Vec2)>,
    },
}

/// Câmera de cena.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraDef {
    /// Id único na cena.
    pub id: String,
    /// Nome para exibir.
    pub name: String,
    /// Modo.
    pub mode: CameraMode,
    /// Campo de visão vertical, graus (perspectiva).
    pub fov_deg: f32,
    /// Plano próximo, m.
    pub near: f32,
    /// Plano distante, m.
    pub far: f32,
}

impl CameraDef {
    /// Câmera livre padrão.
    pub fn free(id: &str, position: Vec3) -> Self {
        Self {
            id: id.into(),
            name: id.into(),
            mode: CameraMode::Free {
                position,
                yaw: 0.0,
                pitch: -15.0,
            },
            fov_deg: 60.0,
            near: 0.05,
            far: 2000.0,
        }
    }
}

/// Transição entre câmeras.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum CameraTransition {
    /// Corte seco.
    #[default]
    Cut,
    /// Interpolação suave de pose e FOV.
    Smooth {
        /// Duração, s.
        duration_s: f32,
    },
}
