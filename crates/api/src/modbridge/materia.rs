//! Matéria do mundo vista em blocos de 1 m, para as primitivas do ModBridge que quebram e colocam
//! blocos (`break_block`, `mine_block`, `place`). A engine não tem blocos: um bloco aqui é uma célula
//! de 1 m com partículas sólidas, e o material dele é o que ocupa mais volume. Colisores estáticos (o
//! chão `plano`, `mapa_alturas`, `caixa_estatica`) não têm partículas, então não são blocos.
//!
//! `World.GetBlocks` fica de fora: a matéria é contínua (rampas, paredes finas, pilhas, terreno em
//! alturas quebradas) e o host planejaria caminhos sobre células que não são nem cheias nem livres.

use super::conv::{self, Papel};
use crate::engine::Engine;
use crate::error::{ApiError, ApiResult};
use glam::Vec3;
use sim_core::{Aabb, BodyId, MaterialId, Phase};
use std::collections::{BTreeMap, BTreeSet};
use world::Value;

/// Célula de 1 m (piso das coordenadas).
pub(crate) type Celula = [i32; 3];

/// Volume mínimo de um material para a célula contar como bloco, m³.
pub(crate) const VOLUME_MIN: f32 = 0.1;
/// Alcance do braço, m (dos olhos ao centro da célula).
pub(crate) const ALCANCE: f32 = 4.5;

/// Célula de um ponto.
pub(crate) fn celula_de(p: Vec3) -> Celula {
    [p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32]
}

/// Centro de uma célula.
pub(crate) fn centro(c: Celula) -> Vec3 {
    Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32) + Vec3::splat(0.5)
}

/// Caixa de 1 m em volta de um ponto (a mesma que `Engine::set_block` esvazia).
fn cubo(p: Vec3) -> Aabb {
    Aabb::new(p - Vec3::splat(0.5), p + Vec3::splat(0.5))
}

/// Tira prefixos de outros jogos (`#minecraft:iron_ores` → `iron_ores`).
fn sem_prefixo(t: &str) -> String {
    let t = t.trim().trim_start_matches('#').to_lowercase();
    t.rsplit(':').next().unwrap_or("").to_string()
}

/// Material da Evengia a partir do id de bloco do ModBridge.
pub(crate) fn material_de(bloco: &str) -> String {
    match sem_prefixo(bloco).as_str() {
        "air" | "ar" | "" => "ar",
        "stone" | "cobblestone" => "pedra",
        "granite" => "granito",
        "dirt" | "grass_block" | "coarse_dirt" => "terra",
        "sand" => "areia",
        "water" => "agua",
        "ice" => "gelo",
        "snow" | "snow_block" => "neve",
        "glass" => "vidro",
        "clay" => "argila",
        "bricks" | "brick" => "tijolo",
        "iron" | "iron_ore" | "iron_ores" | "iron_block" => "ferro",
        "oak_planks" | "oak_log" | "planks" | "wood" | "log" | "logs" => "madeira",
        "mud" => "lama",
        outro => outro,
    }
    .to_string()
}

/// Corpos que nunca são matéria de mineração: jogadores, companheiros, NPCs e corpos articulados.
fn corpos_protegidos(e: &Engine) -> BTreeSet<BodyId> {
    e.entities("", "")
        .into_iter()
        .filter(|v| v.tipo_mundo == "corpo" || conv::papel(v) != Papel::Outro)
        .filter_map(|v| e.world().entity(&v.id).map(|x| x.corpo))
        .filter(|c| c.is_some())
        .collect()
}

/// Partículas sólidas da célula que não são de ninguém: material → volume, m³ (o da rede em que a
/// partícula foi criada, de espaçamento 2r).
fn volumes(e: &Engine, c: Celula) -> BTreeMap<MaterialId, f32> {
    let protegidos = corpos_protegidos(e);
    let s = &e.world().sim;
    let mut v = BTreeMap::new();
    for i in s.particles_in(&cubo(centro(c))) {
        let k = i as usize;
        if s.particles.phase[k] == Phase::Solid && !protegidos.contains(&s.particles.body[k]) {
            *v.entry(s.particles.material[k]).or_default() += (2.0 * s.particles.radius[k]).powi(3);
        }
    }
    v
}

/// O material que mais ocupa, se a célula tiver volume para contar como bloco.
fn dominante(v: &BTreeMap<MaterialId, f32>) -> Option<MaterialId> {
    if v.values().sum::<f32>() < VOLUME_MIN {
        return None;
    }
    v.iter()
        .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)))
        .map(|(m, _)| *m)
}

/// Material do bloco da célula (`None` = não há bloco).
pub(crate) fn bloco_em(e: &Engine, c: Celula) -> Option<MaterialId> {
    dominante(&volumes(e, c))
}

/// Há matéria de um corpo protegido (alguém) dentro do cubo.
pub(crate) fn ocupado_por_alguem(e: &Engine, p: Vec3) -> bool {
    let protegidos = corpos_protegidos(e);
    let w = e.world();
    w.sim
        .particles_in(&cubo(p))
        .iter()
        .any(|i| protegidos.contains(&w.sim.particles.body[*i as usize]))
}

/// Volume sólido dentro do cubo, m³.
pub(crate) fn volume_solido(e: &Engine, p: Vec3) -> f32 {
    let s = &e.world().sim;
    s.particles_in(&cubo(p))
        .iter()
        .map(|i| *i as usize)
        .filter(|k| s.particles.phase[*k] == Phase::Solid)
        .map(|k| (2.0 * s.particles.radius[k]).powi(3))
        .sum()
}

/// Tempo para quebrar um bloco à mão, s: cresce com a densidade do material (areia ~1 s, pedra
/// ~1,7 s, ferro ~5 s). A engine não tem ferramentas, então nada o encurta.
pub(crate) fn tempo_de_quebra(e: &Engine, m: MaterialId) -> f64 {
    (e.world().materiais.get(m).physics.density as f64 / 1600.0).clamp(0.3, 6.0)
}

/// Chão perto de um ponto (de 2 m acima a 6 m abaixo dele): terreno, partículas ou corpo rígido. Um
/// personagem no caminho do raio não é chão.
pub(crate) fn chao(e: &Engine, p: Vec3) -> Option<f32> {
    let gente: Vec<String> = e
        .entities("", "")
        .into_iter()
        .filter(|v| conv::papel(v) != Papel::Outro || e.world().e_personagem(&v.id))
        .map(|v| v.id)
        .collect();
    let ignorar: Vec<&str> = gente.iter().map(String::as_str).collect();
    e.world()
        .raio(p + Vec3::Y * 2.0, Vec3::NEG_Y, 8.0, &ignorar)
        .map(|h| h.ponto.y)
        // a fresta entre partículas deixa passar um raio fino
        .or_else(|| {
            e.world()
                .ground_height(p.x, p.z)
                .filter(|y| (p.y - 6.0..=p.y + 2.0).contains(y))
        })
}

/// A linha dos olhos da entidade até o ponto está livre (o que o raio atinge fica a menos de
/// `folga` do ponto).
pub(crate) fn a_vista(e: &Engine, id: &str, ponto: Vec3, folga: f32) -> bool {
    let Some((olho, _)) = conv::olhos(e, id) else {
        return false;
    };
    let d = ponto - olho;
    let dist = d.length();
    if dist <= folga {
        return true;
    }
    e.world()
        .raio(olho, d / dist, dist, &[id])
        .is_none_or(|h| h.distancia >= dist - folga)
}

/// A célula está ao alcance do braço e à vista.
pub(crate) fn ao_alcance(e: &Engine, id: &str, c: Celula) -> bool {
    let p = centro(c);
    conv::olhos(e, id).is_some_and(|(olho, _)| olho.distance(p) <= ALCANCE)
        && a_vista(e, id, p, 0.95)
}

/// Posição da entidade.
pub(crate) fn posicao(e: &Engine, id: &str) -> ApiResult<Vec3> {
    e.world()
        .entity_position(id)
        .ok_or_else(|| ApiError::not_found(format!("'{id}' sem posição no mundo")))
}

/// Quebra o bloco: tira as partículas da célula e devolve quantas saíram.
pub(crate) fn quebrar(e: &mut Engine, c: Celula) -> ApiResult<i64> {
    let v = e.set_block(centro(c), "")?;
    Ok(match v {
        Value::Int(n) => n,
        _ => 0,
    })
}

/// Coloca um bloco do material que a entidade carrega, tirando um do inventário; não anda até lá.
/// `face` é a face do bloco de apoio onde encostar (`up` = em cima do de baixo; o apoio fica em
/// `posição - face`); vazia dispensa apoio (a física decide se o bloco fica).
pub(crate) fn colocar(
    e: &mut Engine,
    id: &str,
    bloco: &str,
    ponto: Vec3,
    face: &str,
) -> ApiResult<(String, String)> {
    let item = item_de_bloco(e, id, bloco)?;
    let material = material_de(&item);
    let p = centro(celula_de(ponto));
    let olho = conv::olhos(e, id)
        .map(|(o, _)| o)
        .ok_or_else(|| ApiError::not_found(format!("'{id}' sem posição")))?;
    if olho.distance(p) > ALCANCE {
        return Err(ApiError::invalid(format!(
            "too_far: o lugar está a {:.1} m (o alcance é {ALCANCE} m)",
            olho.distance(p)
        )));
    }
    let apoio = match face.trim().to_lowercase().as_str() {
        "" => None,
        "up" => Some(Vec3::NEG_Y),
        "down" => Some(Vec3::Y),
        "north" => Some(Vec3::Z),
        "south" => Some(Vec3::NEG_Z),
        "west" => Some(Vec3::X),
        "east" => Some(Vec3::NEG_X),
        outra => {
            return Err(ApiError::invalid(format!(
                "face '{outra}' desconhecida (up, down, north, south, east, west)"
            )));
        }
    };
    if volume_solido(e, p) >= VOLUME_MIN {
        return Err(ApiError::invalid("occupied: o lugar já está ocupado"));
    }
    // corpo rígido no lugar (o encosto do vizinho não conta)
    let rigido = e
        .sobreposicao_caixa(p, Vec3::splat(0.45))?
        .iter()
        .any(|x| e.world().velocidade(x).is_some());
    let alguem = rigido
        || ocupado_por_alguem(e, p)
        || e.entities("", "").iter().any(|v| {
            let d = v.transform.translation + Vec3::Y * 0.9 - p;
            conv::papel(v) != Papel::Outro
                && v.vivo
                && d.x.abs() < 0.75
                && d.z.abs() < 0.75
                && d.y.abs() < 1.35
        });
    if alguem {
        return Err(ApiError::invalid(
            "occupied: há alguém ou alguma coisa no lugar",
        ));
    }
    if let Some(d) = apoio {
        let tem =
            volume_solido(e, p + d) >= VOLUME_MIN || e.world().raio(p, d, 0.8, &[id]).is_some();
        if !tem {
            return Err(ApiError::invalid(format!(
                "no_support: não há apoio para a face '{face}'"
            )));
        }
    }
    let v = e.set_block(p, &material)?;
    e.game_input(game::comandos::dar_item(id, &item, -1))?;
    Ok((item, v.as_str().unwrap_or("").to_string()))
}

/// Item do inventário que vira bloco: o pedido (pelo id ou pelo material) ou o da mão principal.
pub(crate) fn item_de_bloco(e: &Engine, id: &str, bloco: &str) -> ApiResult<String> {
    let inv = e.inventory(id);
    let item = if bloco.trim().is_empty() {
        let mao = e.locomotion(id).map_or(0, |a| a.slot).max(0) as usize;
        inv.get(mao)
            .map(|p| p.item.clone())
            .ok_or_else(|| ApiError::not_found("a mão está vazia"))?
    } else {
        let m = material_de(bloco);
        inv.iter()
            .find(|p| p.item == bloco.trim() || material_de(&p.item) == m)
            .map(|p| p.item.clone())
            .ok_or_else(|| ApiError::not_found(format!("'{id}' não carrega '{bloco}'")))?
    };
    let m = material_de(&item);
    let mats = &e.world().materiais;
    match mats.try_id(&m) {
        Some(x) if m != "ar" && mats.get(x).phase() == Phase::Solid => Ok(item),
        _ => Err(ApiError::invalid(format!(
            "'{item}' não é um material que se possa colocar"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn celula_e_centro_batem_nos_negativos() {
        let c = celula_de(Vec3::new(-0.2, 1.9, 3.0));
        assert_eq!(c, [-1, 1, 3]);
        assert_eq!(centro(c), Vec3::new(-0.5, 1.5, 3.5));
        assert_eq!(celula_de(centro(c)), c);
    }

    #[test]
    fn nomes_de_outros_jogos_viram_materiais() {
        assert_eq!(material_de("minecraft:stone"), "pedra");
        assert_eq!(material_de("#minecraft:iron_ores"), "ferro");
        assert_eq!(material_de("evengia:lama"), "lama");
        assert_eq!(material_de("air"), "ar");
    }

    #[test]
    fn restos_nao_contam_e_vale_o_material_que_mais_ocupa() {
        let v = |x: &[(u16, f32)]| x.iter().map(|(m, v)| (MaterialId(*m), *v)).collect();
        assert_eq!(dominante(&v(&[(1, 0.6), (2, 0.3)])), Some(MaterialId(1)));
        assert_eq!(dominante(&v(&[(2, 0.02)])), None);
        assert_eq!(dominante(&v(&[(1, 0.06), (2, 0.07)])), Some(MaterialId(2)));
    }
}
