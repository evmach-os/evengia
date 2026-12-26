//! Entidades: listar, obter, mover, tirar do mundo, corpos (inspeção, ações nomeadas,
//! músculos) e percepção.

use super::{Engine, EntityView};
use crate::error::{ApiError, ApiResult};
use crate::ext::{comando_despawn, comando_mover};
use glam::Vec2;
use sim_core::Transform;
use world::scene::EntityKind;
use world::{
    Author, BodyInfo, InputEvent, LiveEntity, Perception, PerceptionConfig, SceneOp, Value,
    ValueMap,
};

/// Entrada de ação nomeada (o `ActionRequest` do proto).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionInput {
    /// Entidade que recebe a ação.
    pub entidade: String,
    /// Ação nomeada (`andar`, `pular`, `interagir`, `animar`...).
    pub acao: String,
    /// Botão (0/1) ou eixo (-1..1).
    pub valor: f32,
    /// Eixo 2D (ex.: `andar`).
    pub eixo: Vec2,
    /// Parâmetros extras.
    pub params: ValueMap,
}

impl Engine {
    /// Tipo da entidade no contrato do proto.
    fn kind_name(&self, e: &LiveEntity, jogador: Option<&str>) -> String {
        if jogador == Some(e.id.as_str()) {
            return "player".into();
        }
        let def = self.world.defs.get(&e.id);
        match e.tipo.as_str() {
            "corpo" => match def.map(|d| &d.kind) {
                Some(EntityKind::Corpo {
                    controlador: Some(c),
                    ..
                }) if c == "jogador" => "player".into(),
                Some(EntityKind::Corpo {
                    controlador: Some(c),
                    ..
                }) if c.starts_with("ia") || c.starts_with("npc") || c == "roteiro" => "npc".into(),
                _ => "body".into(),
            },
            "gerador" => "generator".into(),
            "fonte" => "source".into(),
            "luz" => "light".into(),
            "pintura" => "paint".into(),
            "regiao" => "region".into(),
            "marcador" => match def.map(|d| &d.kind) {
                Some(EntityKind::Marcador { tipo, .. }) if tipo == "spawn" => "spawn".into(),
                Some(EntityKind::Marcador { tipo, .. })
                    if tipo == "gatilho" || tipo == "trigger" =>
                {
                    "trigger".into()
                }
                _ => "marker".into(),
            },
            outro => outro.to_string(),
        }
    }

    fn view(&self, e: &LiveEntity, jogador: Option<&str>) -> EntityView {
        let mut t = e.transform;
        if let Some(p) = self.world.entity_position(&e.id) {
            t.translation = p;
        }
        let mut props = e.props.clone();
        if let Some(def) = self.world.defs.get(&e.id)
            && let EntityKind::Marcador { props: p, .. } = &def.kind
        {
            for (k, v) in p {
                props.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        props
            .entry("origem".into())
            .or_insert(Value::Vec3(e.transform.translation));
        let vida = props
            .get("vida")
            .and_then(Value::as_f64)
            .unwrap_or(if e.vivo { 100.0 } else { 0.0 });
        EntityView {
            id: e.id.clone(),
            nome: e.nome.clone(),
            tipo: self.kind_name(e, jogador),
            tipo_mundo: e.tipo.clone(),
            transform: t,
            vivo: e.vivo,
            vida,
            tags: e.tags.clone(),
            props,
            grupo: e.grupo.clone(),
            autoral: self.editor.scene().entity(&e.id).is_some(),
        }
    }

    /// Entidades do mundo vivo, filtradas por tipo (do contrato ou do `world`; vazio = todos)
    /// e etiqueta (vazio = todas), em ordem de id.
    pub fn entities(&self, tipo: &str, tag: &str) -> Vec<EntityView> {
        let jogador = game::runtime::player_id(&self.world);
        self.world
            .entities
            .values()
            .filter(|e| tag.is_empty() || e.tags.iter().any(|t| t == tag))
            .map(|e| self.view(e, jogador.as_deref()))
            .filter(|v| tipo.is_empty() || v.tipo == tipo || v.tipo_mundo == tipo)
            .collect()
    }

    /// Entidade pelo id.
    pub fn entity(&self, id: &str) -> ApiResult<EntityView> {
        let jogador = game::runtime::player_id(&self.world);
        self.world
            .entity(id)
            .map(|e| self.view(e, jogador.as_deref()))
            .ok_or_else(|| ApiError::not_found(format!("entidade '{id}' não existe")))
    }

    /// Move uma entidade. De topo na cena autoral: operação de cena `Transformar` (com
    /// desfazer, autor dado); dentro de prefab ou criada em jogo: só no mundo vivo (comando
    /// `api.mover`, gravado no replay).
    pub fn move_entity(&mut self, id: &str, t: Transform, autor: Author) -> ApiResult<EntityView> {
        if !self.world.entities.contains_key(id) {
            return Err(ApiError::not_found(format!(
                "entidade '{id}' não existe no mundo vivo (para mexer só na cena autoral, use a operação Transformar)"
            )));
        }
        if self.editor.scene().entity(id).is_some() {
            self.apply_ops(
                vec![SceneOp::Transformar {
                    id: id.to_string(),
                    transform: t,
                }],
                autor,
                true,
            )?;
        } else {
            self.api_command(comando_mover(id, &t))?;
        }
        self.entity(id)
    }

    /// Tira uma entidade (e os filhos) do mundo vivo, sem mexer na cena autoral (como uma morte
    /// no jogo; a cena autoral volta com [`Engine::load_scene`] vazio).
    pub fn despawn(&mut self, id: &str) -> ApiResult<()> {
        if !self.world.entities.contains_key(id) {
            return Err(ApiError::not_found(format!("entidade '{id}' não existe")));
        }
        self.api_command(comando_despawn(id))?;
        Ok(())
    }

    /// Inspeção do corpo articulado (ossos, músculos, ativações, tensões, ângulos, centro de
    /// massa, dor, temperatura, apoio).
    pub fn inspect_body(&self, id: &str) -> ApiResult<BodyInfo> {
        if self.world.entity(id).is_none() {
            return Err(ApiError::not_found(format!("entidade '{id}' não existe")));
        }
        world::body_info(&self.world, id)
            .ok_or_else(|| ApiError::precondition(format!("'{id}' não tem corpo articulado")))
    }

    /// Ação nomeada para uma entidade (a mesma do mapeamento de controles).
    pub fn send_action(&mut self, a: ActionInput) -> ApiResult<()> {
        if a.acao.trim().is_empty() {
            return Err(ApiError::invalid("ação sem nome"));
        }
        if !self.world.entities.contains_key(&a.entidade) {
            return Err(ApiError::not_found(format!(
                "entidade '{}' não existe",
                a.entidade
            )));
        }
        if !(a.valor.is_finite() && a.eixo.is_finite()) {
            return Err(ApiError::invalid("valor de ação não finito"));
        }
        if a.acao == crate::navegacao::ACAO_ANDAR_ATE {
            let tem = |k: &str| a.params.contains_key(k);
            if !(tem("destino") || tem("alvo") || tem("parar")) {
                return Err(ApiError::invalid(
                    "'andar_ate' precisa do parâmetro 'destino' (vec3) ou 'alvo' (entidade); 'parar' = true para",
                ));
            }
            if let Some(alvo) = a.params.get("alvo").and_then(Value::as_str)
                && !self.world.entities.contains_key(alvo)
            {
                return Err(ApiError::not_found(format!("entidade '{alvo}' não existe")));
            }
        }
        self.apply_input(InputEvent::Acao {
            entidade: a.entidade,
            acao: a.acao,
            valor: a.valor,
            eixo: a.eixo,
            params: a.params,
        })
    }

    /// Ativações (0..1) de todos os músculos, na ordem de [`BodyInfo::musculos`].
    pub fn set_muscles(&mut self, id: &str, ativacoes: Vec<f32>) -> ApiResult<()> {
        let info = self.inspect_body(id)?;
        if ativacoes.len() > info.musculos.len() {
            return Err(ApiError::invalid(format!(
                "{} ativações para {} músculos",
                ativacoes.len(),
                info.musculos.len()
            )));
        }
        if ativacoes.iter().any(|a| !a.is_finite()) {
            return Err(ApiError::invalid("ativação não finita"));
        }
        self.apply_input(InputEvent::Musculos {
            entidade: id.to_string(),
            ativacoes: ativacoes.into_iter().map(|a| a.clamp(0.0, 1.0)).collect(),
        })
    }

    /// Percepção de uma entidade com corpo (o que ela vê e ouve; para agentes de IA).
    pub fn perceive(&self, id: &str, cfg: &PerceptionConfig) -> ApiResult<Perception> {
        if self.world.entity(id).is_none() {
            return Err(ApiError::not_found(format!("entidade '{id}' não existe")));
        }
        world::senses::perceive(&self.world, id, cfg).ok_or_else(|| {
            ApiError::precondition(format!("'{id}' não tem cabeça (corpo articulado)"))
        })
    }
}
