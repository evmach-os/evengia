//! Mudanças só no mundo vivo (sem tocar na cena autoral, como o jogo faz): teletransporte,
//! hora do dia, tempo, blocos de material, propriedades e nome de entidades e criação de
//! entidades. Todas viram comandos `api.*` gravados no replay.

use super::Engine;
use crate::error::{ApiError, ApiResult};
use crate::ext::{
    comando_bloco, comando_clima, comando_criar, comando_hora, comando_mover, comando_nome,
    comando_props,
};
use crate::navegacao::{ACAO_OLHAR, NavExtension};
use glam::{Quat, Vec2, Vec3};
use world::{InputEvent, SceneEntity, Value, ValueMap};

impl Engine {
    /// Teletransporta uma entidade do mundo vivo (com yaw opcional, graus).
    pub fn teleport(&mut self, id: &str, pos: Vec3, yaw: Option<f32>) -> ApiResult<()> {
        if !pos.is_finite() {
            return Err(ApiError::invalid("posição com valores não finitos"));
        }
        let e = self
            .world
            .entity(id)
            .ok_or_else(|| ApiError::not_found(format!("entidade '{id}' não existe")))?;
        let mut t = e.transform;
        // a posição pedida vale para o ponto que a API mostra (centro das partículas, se houver)
        let atual = self.world.entity_position(id).unwrap_or(t.translation);
        t.translation += pos - atual;
        if let Some(y) = yaw.filter(|y| y.is_finite()) {
            t.rotation = Quat::from_rotation_y(-y.to_radians());
        }
        self.api_command(comando_mover(id, &t))?;
        if let Some(y) = yaw.filter(|y| y.is_finite())
            && self.world.extension::<NavExtension>().is_some()
        {
            let mut p = ValueMap::new();
            p.insert("yaw".into(), Value::Float(y as f64));
            p.insert("pitch".into(), Value::Float(self.look_angles(id).1 as f64));
            self.apply_input(InputEvent::Acao {
                entidade: id.to_string(),
                acao: ACAO_OLHAR.into(),
                valor: 1.0,
                eixo: Vec2::ZERO,
                params: p,
            })?;
        }
        Ok(())
    }

    /// Hora do dia (0..24): o relógio anda para a frente até ela.
    pub fn set_time_of_day(&mut self, hora: f64) -> ApiResult<()> {
        if !hora.is_finite() {
            return Err(ApiError::invalid("hora não finita"));
        }
        self.api_command(comando_hora(hora)).map(|_| ())
    }

    /// Tempo: `clear` (as nuvens secam), `rain` ou `thunder` (nuvem carregada sobre `centro`).
    pub fn set_weather(&mut self, estado: &str, centro: Vec3) -> ApiResult<()> {
        self.api_command(comando_clima(estado, centro)).map(|_| ())
    }

    /// Tempo agora: `thunder` (chuva forte), `rain` ou `clear`.
    pub fn weather(&self) -> &'static str {
        let chovendo: Vec<f32> = self
            .world
            .climate
            .nuvens
            .iter()
            .filter(|c| c.chovendo)
            .map(|c| c.taxa)
            .collect();
        if chovendo.iter().any(|t| *t >= 30.0) {
            "thunder"
        } else if !chovendo.is_empty() {
            "rain"
        } else {
            "clear"
        }
    }

    /// Bloco de 1 m de um material num ponto (material vazio ou `ar` = tira as partículas do
    /// cubo). Devolve o id da entidade criada (ou a quantidade de partículas tiradas).
    pub fn set_block(&mut self, ponto: Vec3, material: &str) -> ApiResult<Value> {
        if !ponto.is_finite() {
            return Err(ApiError::invalid("ponto não finito"));
        }
        self.api_command(comando_bloco(ponto, material))
    }

    /// Propriedades de jogo de uma entidade viva (somadas às que já tem).
    pub fn set_entity_props(&mut self, id: &str, props: ValueMap) -> ApiResult<()> {
        self.api_command(comando_props(id, props)).map(|_| ())
    }

    /// Nome para exibir de uma entidade viva.
    pub fn rename_live(&mut self, id: &str, nome: &str) -> ApiResult<()> {
        self.api_command(comando_nome(id, nome)).map(|_| ())
    }

    /// Cria uma entidade só no mundo vivo (como um spawn do jogo); o id vira único se já
    /// existir. Devolve o id.
    pub fn spawn_live(&mut self, entidade: &SceneEntity) -> ApiResult<String> {
        let v = self.api_command(comando_criar(entidade))?;
        Ok(v.as_str().unwrap_or_default().to_string())
    }
}
