//! Objetos do mundo para `World.GetObjects` e as ações `interact` (companheiro) e `activate`
//! (jogador): as entidades com que se pode fazer algo, em vocabulário neutro. Só entra o que a engine
//! sabe: alvo de uma interação do jogo, item no chão, luz ou corpo sem vida.

use super::conv::{self, Papel};
use super::proto as mb;
use super::receitas;
use crate::engine::{Engine, EntityView};
use crate::error::{ApiError, ApiResult};
use game::TipoInteracao;
use glam::Vec3;
use std::collections::BTreeMap;
use world::{Value, ValueMap};

/// Raio padrão e máximo, m.
pub(crate) const RAIO_PADRAO: f64 = 16.0;
pub(crate) const RAIO_MAX: f64 = 64.0;
/// Objetos por resposta: padrão e máximo.
pub(crate) const LIMITE_PADRAO: i32 = 64;
pub(crate) const LIMITE_MAX: i32 = 256;
/// Kinds que a engine informa.
pub(crate) const KINDS: &[&str] = &[
    "door",
    "container",
    "corpse",
    "station",
    "light",
    "lever",
    "button",
    "bed",
    "item",
    "other",
];

/// Kind pelo tipo do marcador e pelas etiquetas.
fn kind_pelo_nome(nomes: &[String]) -> Option<&'static str> {
    nomes.iter().find_map(|n| {
        Some(match n.as_str() {
            "porta" | "portao" | "alcapao" | "door" => "door",
            "bau" | "recipiente" | "armario" | "container" | "chest" => "container",
            "alavanca" | "lever" => "lever",
            "botao" | "button" => "button",
            "cama" | "bed" => "bed",
            "luz" | "lampada" | "lamparina" | "poste" | "tocha" | "light" => "light",
            "item" => "item",
            _ => return None,
        })
    })
}

/// O que uma entidade é para o protocolo (`None` = não é um objeto que se usa).
pub(crate) fn kind(e: &Engine, v: &EntityView) -> Option<&'static str> {
    if !v.vivo
        && (v.tipo_mundo == "corpo"
            || conv::papel(v) != Papel::Outro
            || e.world().e_personagem(&v.id))
    {
        return Some("corpse");
    }
    if !v.vivo || conv::papel(v) != Papel::Outro {
        return None;
    }
    if v.tipo_mundo == "luz" {
        return Some("light");
    }
    let estacao = e
        .world()
        .game
        .receitas
        .iter()
        .filter_map(|r| r.estacao.as_ref())
        .any(|t| v.tags.contains(t));
    if estacao {
        return Some("station");
    }
    let mut achado: Option<&'static str> = None;
    for i in &e.world().game.interacoes {
        let alvo = i
            .entidade
            .as_deref()
            .map(|x| x.strip_prefix('/').unwrap_or(x));
        if alvo != Some(v.id.as_str()) && !i.tag.as_ref().is_some_and(|t| v.tags.contains(t)) {
            continue;
        }
        let s = receitas::saldo(i);
        let k = if !s.tira.is_empty() && !s.da.is_empty() {
            "station"
        } else if i.tipo == TipoInteracao::Pegar {
            "item"
        } else {
            "other"
        };
        if achado.is_none_or(|a| a == "other") {
            achado = Some(k);
        }
    }
    let pelo_nome = kind_pelo_nome(&receitas::nomes_de(e, &v.id));
    match (achado, pelo_nome) {
        (Some("other") | None, Some(k)) => Some(k),
        (a, _) => a,
    }
}

/// Estado do objeto, quando o jogo o guarda numa propriedade (`aberta`/`aberto`, `ligada`/`ligado`).
pub(crate) fn estado(v: &EntityView) -> &'static str {
    let logico = |nomes: &[&str]| {
        nomes
            .iter()
            .find_map(|n| v.props.get(*n))
            .map(Value::truthy)
    };
    if let Some(aberto) = logico(&["aberta", "aberto", "open"]) {
        if aberto { "open" } else { "closed" }
    } else if let Some(ligado) = logico(&["ligada", "ligado", "on"]) {
        if ligado { "on" } else { "off" }
    } else {
        ""
    }
}

fn trancado(v: &EntityView) -> bool {
    ["trancada", "trancado", "locked"]
        .iter()
        .any(|n| v.props.get(*n).is_some_and(Value::truthy))
}

/// Confere os limites do pedido: (raio, limite).
fn limites(r: &mb::GetObjectsRequest) -> ApiResult<(f32, usize)> {
    if !r.radius_m.is_finite() || !(0.0..=RAIO_MAX).contains(&r.radius_m) {
        return Err(ApiError::invalid(format!(
            "radius_m {} fora de 0 a {RAIO_MAX}",
            r.radius_m
        )));
    }
    if !(0..=LIMITE_MAX).contains(&r.limit) {
        return Err(ApiError::invalid(format!(
            "limit {} fora de 0 a {LIMITE_MAX}",
            r.limit
        )));
    }
    if r.kinds.iter().any(|k| k.trim().is_empty()) {
        return Err(ApiError::invalid("kinds com texto vazio"));
    }
    let raio = if r.radius_m == 0.0 {
        RAIO_PADRAO
    } else {
        r.radius_m
    };
    let limite = if r.limit == 0 { LIMITE_PADRAO } else { r.limit };
    Ok((raio as f32, limite as usize))
}

/// `World.GetObjects`.
pub(crate) fn listar(e: &Engine, r: &mb::GetObjectsRequest) -> ApiResult<mb::ObjectsResponse> {
    let (raio, limite) = limites(r)?;
    let cena = e.scene_path().to_string();
    if !r.world.is_empty() && r.world != cena {
        return Err(ApiError::not_found(format!(
            "mundo '{}' não existe (o aberto é '{cena}')",
            r.world
        )));
    }
    let meio = match &r.center {
        Some(c) => conv::vec3_de(Some(c)),
        None => {
            let j = conv::jogadores(e).into_iter().next().ok_or_else(|| {
                ApiError::not_found("a cena não tem jogador: informe o centro da busca")
            })?;
            super::materia::posicao(e, &j)?
        }
    };
    if !meio.is_finite() {
        return Err(ApiError::invalid("center com valores não finitos"));
    }
    let mut v: Vec<mb::WorldObject> = e
        .entities("", "")
        .into_iter()
        .filter_map(|x| {
            let d = x.transform.translation.distance(meio);
            if d > raio {
                return None;
            }
            let k = kind(e, &x)?;
            (r.kinds.is_empty() || r.kinds.iter().any(|p| p == k)).then(|| objeto(e, &x, k, d))
        })
        .collect();
    v.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m).then(a.id.cmp(&b.id)));
    let truncated = v.len() > limite;
    v.truncate(limite);
    Ok(mb::ObjectsResponse {
        world: cena,
        objects: v,
        truncated,
    })
}

fn objeto(e: &Engine, x: &EntityView, k: &str, d: f32) -> mb::WorldObject {
    let mut extra = ValueMap::new();
    match k {
        "station" => {
            extra.insert("station".into(), Value::Text(receitas::estacao(e, &x.id)));
        }
        "item" => {
            if let Some((item, n)) = item_no_chao(e, x) {
                extra.insert("item".into(), Value::Text(receitas::texto_item(&item, n)));
            }
        }
        _ => {}
    }
    mb::WorldObject {
        id: x.id.clone(),
        kind: k.to_string(),
        name: if x.nome.is_empty() {
            x.id.clone()
        } else {
            x.nome.clone()
        },
        position: Some(conv::vec3(x.transform.translation)),
        state: match (k, estado(x)) {
            ("light", "on") => "lit",
            ("light", "off") => "unlit",
            (_, s) => s,
        }
        .into(),
        locked: trancado(x),
        lock_level: String::new(),
        base: conv::tipo(e, x),
        distance_m: d as f64,
        extra: conv::mapa(&extra),
    }
}

/// O que sai ao pegar a entidade.
fn item_no_chao(e: &Engine, x: &EntityView) -> Option<(String, u32)> {
    if let Some((item, n)) = receitas::item_solto(x) {
        return Some((item, n));
    }
    e.world()
        .game
        .interacoes
        .iter()
        .filter(|i| {
            i.tipo == TipoInteracao::Pegar
                && (i.entidade.as_deref() == Some(x.id.as_str())
                    || i.tag.as_ref().is_some_and(|t| x.tags.contains(t)))
        })
        .find_map(|i| receitas::saldo(i).da.into_iter().next())
}

/// Alvo de `interact`/`activate`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Uso {
    /// Entidade.
    pub(crate) id: String,
    /// Kind neutro.
    pub(crate) kind: &'static str,
    /// Posição.
    pub(crate) pos: Vec3,
    /// Alcance da interação (ou do item solto), m.
    pub(crate) alcance: f32,
}

/// Tudo o que o ator pode usar, por entidade (o maior alcance das interações dela).
fn usaveis(e: &Engine, ator: &str) -> BTreeMap<String, Uso> {
    let mut v: BTreeMap<String, Uso> = BTreeMap::new();
    for i in &e.world().game.interacoes {
        if !receitas::aceita_ator(e, i, ator) {
            continue;
        }
        for (id, pos) in receitas::alvos(e, i, ator) {
            if id == ator {
                continue;
            }
            let Ok(x) = e.entity(&id) else {
                continue;
            };
            let kind = if conv::papel(&x) == Papel::Outro {
                kind(e, &x).unwrap_or("other")
            } else {
                "npc"
            };
            v.entry(id.clone())
                .and_modify(|u| u.alcance = u.alcance.max(i.alcance))
                .or_insert(Uso {
                    id,
                    kind,
                    pos,
                    alcance: i.alcance,
                });
        }
    }
    for x in e.entities("", receitas::TAG_ITEM) {
        if x.vivo && receitas::item_solto(&x).is_some() {
            v.entry(x.id.clone()).or_insert(Uso {
                kind: "item",
                pos: x.transform.translation,
                alcance: receitas::ALCANCE_PEGAR,
                id: x.id,
            });
        }
    }
    v
}

/// Acha o alvo: pelo id, pelo ponto (o mais perto, até 1,5 m) ou, sem os dois, o que está à frente
/// do ator (cone de 60°, até 6 m).
pub(crate) fn achar(e: &Engine, ator: &str, id: &str, ponto: Option<Vec3>) -> Option<Uso> {
    let mut v = usaveis(e, ator);
    if !id.is_empty() {
        return v.remove(id);
    }
    let mais_perto = |p: Vec3, max: f32, serve: &dyn Fn(&Uso) -> bool| {
        v.values()
            .filter(|u| u.pos.distance(p) <= max && serve(u))
            .min_by(|a, b| a.pos.distance(p).total_cmp(&b.pos.distance(p)))
            .cloned()
    };
    if let Some(p) = ponto {
        // o protocolo dá o canto do bloco; aqui vale o ponto ou o centro da célula
        return mais_perto(p, 1.5, &|_| true)
            .or_else(|| mais_perto(p + Vec3::splat(0.5), 1.5, &|_| true));
    }
    let (_, rot) = conv::olhos(e, ator)?;
    let frente = rot * Vec3::Z;
    let frente = Vec3::new(frente.x, 0.0, frente.z);
    let eu = e.world().entity_position(ator)?;
    mais_perto(eu, 6.0, &|u| {
        let d = Vec3::new(u.pos.x - eu.x, 0.0, u.pos.z - eu.z);
        d.length() < 0.5
            || (frente.length() > 1e-3 && frente.angle_between(d) <= 30f32.to_radians())
    })
}

/// Usa o alvo (o ator precisa estar perto): a interação disponível de maior prioridade ou, num item
/// solto, pega. Devolve os itens ganhos; o erro é o `reason`.
pub(crate) fn usar(e: &mut Engine, ator: &str, u: &Uso) -> Result<BTreeMap<String, u32>, String> {
    let antes = e.inventory(ator);
    // já vem em ordem: disponíveis primeiro, depois prioridade e distância
    let interacao = e
        .interactions_for(ator)
        .into_iter()
        .find(|i| i.alvo == u.id);
    match interacao {
        Some(i) if i.disponivel => {
            e.interact(ator, &i.id, Some(&u.id))
                .map_err(|x| x.detail())?;
        }
        Some(i) => {
            let tranca = e.entity(&u.id).is_ok_and(|x| trancado(&x));
            return Err(if tranca {
                "locked".into()
            } else {
                format!("unavailable: {}", i.motivo.unwrap_or_default())
            });
        }
        None => {
            let eu = super::materia::posicao(e, ator).map_err(|x| x.detail())?;
            let solto = receitas::soltos(e, ator, eu, u.alcance)
                .into_iter()
                .find(|s| s.id == u.id && s.interacao.is_none())
                .ok_or("not_found")?;
            receitas::pegar(e, ator, &solto).map_err(|x| x.detail())?;
        }
    }
    Ok(receitas::ganhos(&antes, &e.inventory(ator)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limites_do_protocolo() {
        let r = |radius_m, limit| mb::GetObjectsRequest {
            radius_m,
            limit,
            ..Default::default()
        };
        assert_eq!(limites(&r(0.0, 0)).unwrap(), (16.0, 64));
        assert_eq!(limites(&r(64.0, 256)).unwrap(), (64.0, 256));
        for ruim in [
            r(64.1, 0),
            r(-1.0, 0),
            r(f64::NAN, 0),
            r(1.0, 257),
            r(1.0, -1),
        ] {
            assert!(limites(&ruim).is_err());
        }
        let mut vazio = r(1.0, 1);
        vazio.kinds = vec![String::new()];
        assert!(limites(&vazio).is_err());
    }

    #[test]
    fn kinds_pelo_nome() {
        let n = |x: &str| kind_pelo_nome(&[x.to_string()]);
        assert_eq!(n("porta"), Some("door"));
        assert_eq!(n("bau"), Some("container"));
        assert_eq!(n("pedra"), None);
    }
}
