//! Locomoção e navegação: andar até um ponto ou entidade pelo caminho calculado, seguir,
//! parar, movimento contínuo relativo ao olhar, olhar, pulo, alvo de ataque, mãos e prévia de
//! caminho. Tudo vira ação nomeada (`InputEvent::Acao`) tratada pela extensão `nav`
//! ([`crate::navegacao`]), gravada no replay.

use super::Engine;
use crate::error::{ApiError, ApiResult};
use crate::navegacao::{
    ACAO_ANDAR_ATE, ACAO_ATACAR, ACAO_MOVER, ACAO_OLHAR, ACAO_PULAR, ACAO_SELECIONAR_SLOT,
    ACAO_TROCAR_MAOS, Agente, NavExtension, NavMetrics, PathPreview, yaw_pitch_of,
};
use glam::{Vec2, Vec3};
use world::{InputEvent, Value, ValueMap};

/// Opções de [`Engine::move_to`].
#[derive(Clone, Debug, PartialEq)]
pub struct MoveOptions {
    /// Multiplicador da velocidade normal (1 = normal).
    pub velocidade: f32,
    /// Distância do destino em que considera chegado, m (0 = padrão: 0,4 sem corpo, 0,8 com).
    pub distancia: f32,
    /// Perfil de navegação (`humano`, `nadador`, `bombeiro`, `animal_pequeno`, `plataforma`).
    pub perfil: String,
}

impl Default for MoveOptions {
    fn default() -> Self {
        Self {
            velocidade: 1.0,
            distancia: 0.0,
            perfil: "humano".into(),
        }
    }
}

/// Opções de [`Engine::follow`].
#[derive(Clone, Debug, PartialEq)]
pub struct FollowOptions {
    /// Distância em que para, m.
    pub min: f32,
    /// Distância a partir da qual volta a andar, m.
    pub max: f32,
    /// Multiplicador da velocidade normal.
    pub velocidade: f32,
    /// Perfil de navegação.
    pub perfil: String,
}

impl Default for FollowOptions {
    fn default() -> Self {
        Self {
            min: 2.0,
            max: 4.0,
            velocidade: 1.0,
            perfil: "humano".into(),
        }
    }
}

/// Para onde olhar.
#[derive(Clone, Debug, PartialEq)]
pub enum LookTarget {
    /// Ângulos absolutos, graus (yaw 0 = +Z, horário visto de cima; pitch + = para baixo).
    Angulos {
        /// Guinada.
        yaw: f32,
        /// Arfagem.
        pitch: f32,
    },
    /// Soma aos ângulos atuais, graus.
    Delta {
        /// Guinada.
        yaw: f32,
        /// Arfagem.
        pitch: f32,
    },
    /// Um ponto.
    Ponto(Vec3),
    /// Uma entidade (o olhar acompanha).
    Entidade(String),
}

fn finito(v: Vec3) -> ApiResult<Vec3> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(ApiError::invalid("ponto com valores não finitos"))
    }
}

impl Engine {
    fn existe(&self, id: &str) -> ApiResult<()> {
        if self.world.entities.contains_key(id) {
            Ok(())
        } else {
            Err(ApiError::not_found(format!("entidade '{id}' não existe")))
        }
    }

    fn acao(
        &mut self,
        id: &str,
        acao: &str,
        valor: f32,
        eixo: Vec2,
        params: ValueMap,
    ) -> ApiResult<()> {
        self.existe(id)?;
        self.apply_input(InputEvent::Acao {
            entidade: id.to_string(),
            acao: acao.to_string(),
            valor,
            eixo,
            params,
        })
    }

    /// Anda até um ponto pelo caminho calculado (ação `andar_ate`). O fim vem nos eventos
    /// `nav.arrived` ou `nav.failed`.
    pub fn move_to(&mut self, id: &str, destino: Vec3, o: &MoveOptions) -> ApiResult<()> {
        let mut p = ValueMap::new();
        p.insert("destino".into(), Value::Vec3(finito(destino)?));
        p.insert("velocidade".into(), Value::Float(o.velocidade as f64));
        if o.distancia > 0.0 {
            p.insert("distancia".into(), Value::Float(o.distancia as f64));
        }
        p.insert("perfil".into(), Value::Text(o.perfil.clone()));
        self.acao(id, ACAO_ANDAR_ATE, 1.0, Vec2::ZERO, p)
    }

    /// Anda até onde a entidade `alvo` está agora.
    pub fn move_to_entity(&mut self, id: &str, alvo: &str, o: &MoveOptions) -> ApiResult<()> {
        self.existe(alvo)?;
        let mut p = ValueMap::new();
        p.insert("alvo".into(), Value::Text(alvo.to_string()));
        p.insert("velocidade".into(), Value::Float(o.velocidade as f64));
        if o.distancia > 0.0 {
            p.insert("distancia".into(), Value::Float(o.distancia as f64));
        }
        p.insert("perfil".into(), Value::Text(o.perfil.clone()));
        self.acao(id, ACAO_ANDAR_ATE, 1.0, Vec2::ZERO, p)
    }

    /// Segue a entidade `alvo` mantendo a distância entre `min` e `max`.
    pub fn follow(&mut self, id: &str, alvo: &str, o: &FollowOptions) -> ApiResult<()> {
        self.existe(alvo)?;
        if id == alvo {
            return Err(ApiError::invalid("uma entidade não segue a si mesma"));
        }
        let mut p = ValueMap::new();
        p.insert("alvo".into(), Value::Text(alvo.to_string()));
        p.insert("seguir".into(), Value::Bool(true));
        p.insert("distancia".into(), Value::Float(o.min.max(0.3) as f64));
        p.insert(
            "max_distancia".into(),
            Value::Float(o.max.max(o.min + 0.5) as f64),
        );
        p.insert("velocidade".into(), Value::Float(o.velocidade as f64));
        p.insert("perfil".into(), Value::Text(o.perfil.clone()));
        self.acao(id, ACAO_ANDAR_ATE, 1.0, Vec2::ZERO, p)
    }

    /// Para a rota (andar até / seguir) e o movimento contínuo.
    pub fn stop_moving(&mut self, id: &str) -> ApiResult<()> {
        let mut p = ValueMap::new();
        p.insert("parar".into(), Value::Bool(true));
        self.acao(id, ACAO_ANDAR_ATE, 0.0, Vec2::ZERO, p)?;
        self.acao(id, ACAO_MOVER, 0.0, Vec2::ZERO, ValueMap::new())
    }

    /// Movimento contínuo relativo ao olhar: `frente` e `lado` (+ = direita) em −1..1;
    /// `duracao_s` 0 = até o próximo comando; tudo zero = para.
    pub fn set_movement(
        &mut self,
        id: &str,
        frente: f32,
        lado: f32,
        correr: bool,
        agachar: bool,
        duracao_s: f32,
    ) -> ApiResult<()> {
        if !(frente.is_finite() && lado.is_finite() && duracao_s.is_finite()) {
            return Err(ApiError::invalid("movimento com valores não finitos"));
        }
        let mut p = ValueMap::new();
        p.insert("correr".into(), Value::Bool(correr));
        p.insert("agachar".into(), Value::Bool(agachar));
        if duracao_s > 0.0 {
            p.insert("duracao_s".into(), Value::Float(duracao_s as f64));
        }
        let eixo = Vec2::new(lado.clamp(-1.0, 1.0), frente.clamp(-1.0, 1.0));
        let valor = if eixo == Vec2::ZERO { 0.0 } else { 1.0 };
        self.acao(id, ACAO_MOVER, valor, eixo, p)
    }

    /// Direção do olhar.
    pub fn look(&mut self, id: &str, alvo: LookTarget) -> ApiResult<()> {
        let mut p = ValueMap::new();
        match alvo {
            LookTarget::Angulos { yaw, pitch } => {
                p.insert("yaw".into(), Value::Float(yaw as f64));
                p.insert("pitch".into(), Value::Float(pitch as f64));
            }
            LookTarget::Delta { yaw, pitch } => {
                p.insert("delta_yaw".into(), Value::Float(yaw as f64));
                p.insert("delta_pitch".into(), Value::Float(pitch as f64));
            }
            LookTarget::Ponto(v) => {
                p.insert("ponto".into(), Value::Vec3(finito(v)?));
            }
            LookTarget::Entidade(e) => {
                self.existe(&e)?;
                p.insert("alvo".into(), Value::Text(e));
            }
        }
        self.acao(id, ACAO_OLHAR, 1.0, Vec2::ZERO, p)
    }

    /// Um pulo.
    pub fn jump(&mut self, id: &str) -> ApiResult<()> {
        self.acao(id, ACAO_PULAR, 1.0, Vec2::ZERO, ValueMap::new())
    }

    /// Alvo de ataque (`None` = limpa).
    pub fn set_attack_target(&mut self, id: &str, alvo: Option<&str>) -> ApiResult<()> {
        let mut p = ValueMap::new();
        if let Some(a) = alvo.filter(|a| !a.is_empty()) {
            self.existe(a)?;
            p.insert("alvo".into(), Value::Text(a.to_string()));
        }
        self.acao(id, ACAO_ATACAR, 1.0, Vec2::ZERO, p)
    }

    /// Seleciona o slot da mão principal.
    pub fn select_slot(&mut self, id: &str, slot: i32) -> ApiResult<()> {
        if slot < 0 {
            return Err(ApiError::invalid(format!("slot {slot} inválido")));
        }
        self.acao(
            id,
            ACAO_SELECIONAR_SLOT,
            slot as f32,
            Vec2::ZERO,
            ValueMap::new(),
        )
    }

    /// Troca os slots das duas mãos.
    pub fn swap_hands(&mut self, id: &str) -> ApiResult<()> {
        self.acao(id, ACAO_TROCAR_MAOS, 1.0, Vec2::ZERO, ValueMap::new())
    }

    /// Estado de locomoção de uma entidade (rota, movimento, olhar, mãos).
    pub fn locomotion(&self, id: &str) -> Option<Agente> {
        self.world
            .extension::<NavExtension>()
            .and_then(|n| n.agent(id).cloned())
    }

    /// Ângulos do olhar (yaw, pitch), graus: os da locomoção, os da cabeça do corpo ou os da
    /// rotação da entidade.
    pub fn look_angles(&self, id: &str) -> (f32, f32) {
        if let Some(a) = self.locomotion(id) {
            return (a.yaw, a.pitch);
        }
        match world::head_eye_pose(&self.world, id) {
            Some((_, rot)) => yaw_pitch_of(rot * Vec3::Z),
            None => (0.0, 0.0),
        }
    }

    /// Caminho de `de` a `para` com o campo de navegação atual (prévia; não move nada).
    pub fn path_preview(&self, de: Vec3, para: Vec3, perfil: &str) -> ApiResult<PathPreview> {
        let n = self
            .world
            .extension::<NavExtension>()
            .ok_or_else(|| ApiError::precondition("navegação desligada nesta sessão"))?;
        n.preview(finito(de)?, finito(para)?, perfil)
            .ok_or_else(|| ApiError::not_found("sem caminho entre os pontos"))
    }

    /// Métricas da navegação.
    pub fn nav_metrics(&self) -> Option<NavMetrics> {
        self.world
            .extension::<NavExtension>()
            .map(NavExtension::metrics)
    }
}
