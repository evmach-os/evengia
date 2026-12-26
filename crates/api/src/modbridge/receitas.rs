//! Receitas, comida e itens do chão para o ModBridge, tirados das regras do jogo:
//!
//! - **receita** = `GameRules::receitas` (a bancada é uma entidade viva com a etiqueta `estacao`) ou,
//!   nos jogos que as escrevem assim, uma interação que tira itens de `@ator` e lhe dá outros (a
//!   bancada é o alvo dela);
//! - **comida** = `GameRules::usos` que curam `@ator` ou repõem uma necessidade, ou uma interação que
//!   tira itens de `@ator` e o cura;
//! - **item do chão** = alvo de uma interação `Pegar` que só dá itens, ou entidade com a etiqueta
//!   `item` e a propriedade `item` (com `quantidade` opcional).

use crate::engine::{Engine, EntityView};
use crate::error::{ApiError, ApiResult};
use game::rules::effect::Effect;
use game::{Interacao, Pilha, Receita, TipoInteracao, UsoItem};
use glam::Vec3;
use std::collections::BTreeMap;
use world::scene::EntityKind;
use world::{InputEvent, SceneEntity, Value, ValueMap};

/// Etiqueta dos itens soltos.
pub(crate) const TAG_ITEM: &str = "item";
/// Alcance da estação de uma receita do jogo, m (o do `game`).
const ALCANCE_ESTACAO: f32 = 3.0;
/// Distância em que se pega um item solto, m.
pub(crate) const ALCANCE_PEGAR: f32 = 1.6;

/// O que uma interação faz com o inventário e a vida do ator.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Saldo {
    pub(crate) tira: BTreeMap<String, u32>,
    pub(crate) da: BTreeMap<String, u32>,
    /// Cura ou repõe uma necessidade.
    pub(crate) cura: bool,
}

fn somar(efeitos: &[Effect], s: &mut Saldo) {
    for ef in efeitos {
        match ef {
            Effect::DarItem {
                entidade,
                item,
                quantidade,
            } if entidade == "@ator" => *s.da.entry(item.clone()).or_default() += quantidade,
            Effect::TirarItem {
                entidade,
                item,
                quantidade,
            } if entidade == "@ator" => *s.tira.entry(item.clone()).or_default() += quantidade,
            Effect::Curar { entidade, .. } if entidade == "@ator" => s.cura = true,
            Effect::Repor { quantidade, .. } if *quantidade > 0.0 => s.cura = true,
            Effect::Se { entao, .. } => somar(entao, s),
            _ => {}
        }
    }
}

/// Saldo de uma interação.
pub(crate) fn saldo(i: &Interacao) -> Saldo {
    let mut s = Saldo::default();
    somar(&i.efeitos, &mut s);
    s
}

/// Saldo de uma receita do jogo.
fn saldo_da_receita(r: &Receita) -> Saldo {
    let somar = |v: &[Pilha]| {
        let mut m: BTreeMap<String, u32> = BTreeMap::new();
        for p in v {
            *m.entry(p.item.clone()).or_default() += p.quantidade;
        }
        m
    };
    Saldo {
        tira: somar(&r.gasta),
        da: somar(&r.produz),
        cura: false,
    }
}

/// Saldo de usar um item (um que não se gasta também precisa estar no inventário).
fn saldo_do_uso(u: &UsoItem) -> Saldo {
    let mut s = Saldo::default();
    somar(&u.efeitos, &mut s);
    *s.tira.entry(u.item.clone()).or_default() += 1;
    s
}

/// O item serve de comida (tem um uso que cura ou repõe uma necessidade).
pub(crate) fn e_comida(e: &Engine, item: &str) -> bool {
    e.world()
        .game
        .uso(item)
        .is_some_and(|u| saldo_do_uso(u).cura)
}

/// O que se quer de uma receita.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Busca {
    /// Fabricar este item.
    Produzir(String),
    /// Transformar este item em outro (fornalha).
    Consumir(String),
    /// Comer (vazio = a primeira comida que carrega).
    Comer(String),
}

impl Busca {
    fn serve(&self, s: &Saldo) -> bool {
        let igual = |x: &String, pedido: &String| {
            x == pedido || pedido.rsplit(':').next() == Some(x.as_str())
        };
        match self {
            Busca::Produzir(item) => !s.tira.is_empty() && s.da.keys().any(|x| igual(x, item)),
            Busca::Consumir(item) => !s.da.is_empty() && s.tira.keys().any(|x| igual(x, item)),
            Busca::Comer(item) => {
                s.cura
                    && !s.tira.is_empty()
                    && (item.is_empty() || s.tira.keys().any(|x| igual(x, item)))
            }
        }
    }
}

/// Por que não há receita para usar.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Recusa {
    /// O jogo não tem essa receita (ou comida).
    SemReceita,
    /// Tem, mas não a estação pedida (ou nenhuma) no mundo.
    SemEstacao,
    /// Outro motivo.
    Outra(String),
}

impl Recusa {
    /// `reason` do protocolo.
    pub(crate) fn motivo(&self) -> String {
        match self {
            Recusa::SemReceita => "unknown_recipe".into(),
            Recusa::SemEstacao => "no_station".into(),
            Recusa::Outra(m) => m.clone(),
        }
    }
}

/// Tipo de estação do protocolo para uma entidade que serve de bancada: o tipo do marcador ou uma
/// etiqueta, traduzidos quando têm nome no protocolo.
pub(crate) fn estacao(e: &Engine, id: &str) -> String {
    let nomes = nomes_de(e, id);
    nomes
        .iter()
        .find_map(|n| nome_de_estacao(n))
        .map(str::to_string)
        .or_else(|| nomes.into_iter().next())
        .unwrap_or_else(|| "workbench".into())
}

fn nome_de_estacao(n: &str) -> Option<&'static str> {
    Some(match n {
        "bancada" | "workbench" | "mesa_de_trabalho" | "crafting_table" => "workbench",
        "forja" | "forge" => "forge",
        "fornalha" | "forno" | "furnace" => "furnace",
        "fundicao" | "smelter" => "smelter",
        "bigorna" | "anvil" => "anvil",
        "fogueira" | "fogao" | "cozinha" | "cooking" => "cooking",
        "alquimia" | "alchemy" => "alchemy",
        "encantamento" | "enchanting" => "enchanting",
        "curtume" | "tanning" => "tanning",
        "rebolo" | "grindstone" => "grindstone",
        _ => return None,
    })
}

/// Tipo do marcador e etiquetas da entidade, normalizados.
pub(crate) fn nomes_de(e: &Engine, id: &str) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(EntityKind::Marcador { tipo, .. }) = e.world().defs.get(id).map(|d| &d.kind) {
        v.push(game::input::normalizar(tipo));
    }
    if let Some(x) = e.world().entity(id) {
        v.extend(x.tags.iter().map(|t| game::input::normalizar(t)));
    }
    v
}

fn serve_estacao(e: &Engine, id: &str, pedida: &str) -> bool {
    let p = game::input::normalizar(pedida);
    let canonica = nome_de_estacao(&p).unwrap_or(&p);
    id == pedida || estacao(e, id) == canonica || nomes_de(e, id).contains(&p)
}

/// `id xN`, o formato de itens dos eventos.
pub(crate) fn texto_item(item: &str, n: u32) -> String {
    format!("{item} x{n}")
}

/// Lista de `id xN`.
pub(crate) fn lista_itens(m: &BTreeMap<String, u32>) -> Value {
    Value::List(
        m.iter()
            .map(|(i, n)| Value::Text(texto_item(i, *n)))
            .collect(),
    )
}

/// Quanto cada item do inventário cresceu.
pub(crate) fn ganhos(antes: &[Pilha], depois: &[Pilha]) -> BTreeMap<String, u32> {
    let somar = |v: &[Pilha]| {
        let mut m: BTreeMap<String, u32> = BTreeMap::new();
        for p in v {
            *m.entry(p.item.clone()).or_default() += p.quantidade;
        }
        m
    };
    let a = somar(antes);
    somar(depois)
        .into_iter()
        .filter_map(|(k, n)| {
            let g = n.saturating_sub(a.get(&k).copied().unwrap_or(0));
            (g > 0).then_some((k, g))
        })
        .collect()
}

/// Há alguma receita (`comida` = alguma comida) que quem tem estas etiquetas possa usar.
pub(crate) fn existe(e: &Engine, tags: &[&str], comida: bool) -> bool {
    let tags: Vec<String> = tags.iter().map(|t| t.to_string()).collect();
    let g = &e.world().game;
    let do_jogo = if comida {
        g.usos.iter().any(|u| saldo_do_uso(u).cura)
    } else {
        !g.receitas.is_empty()
    };
    do_jogo
        || g.interacoes.iter().any(|i| {
            let s = saldo(i);
            i.ator.aceita("", &tags, None)
                && !s.tira.is_empty()
                && if comida { s.cura } else { !s.da.is_empty() }
        })
}

/// Há no jogo algo que quem tem estas etiquetas possa usar (qualquer interação).
pub(crate) fn usa_algo(e: &Engine, tags: &[&str]) -> bool {
    let tags: Vec<String> = tags.iter().map(|t| t.to_string()).collect();
    let g = &e.world().game;
    g.interacoes.iter().any(|i| i.ator.aceita("", &tags, None))
}

/// Quantos do item a entidade carrega.
pub(crate) fn carrega(e: &Engine, id: &str, item: &str) -> u32 {
    e.inventory(id)
        .iter()
        .filter(|p| p.item == item)
        .map(|p| p.quantidade)
        .sum()
}

/// Como a receita roda no jogo.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Via {
    /// Interação do ator com a bancada.
    Interacao(String),
    /// Receita do jogo e o tempo dela, s.
    Receita(String, f64),
    /// Uso de um item do inventário.
    Uso(String),
}

impl Via {
    fn id(&self) -> &str {
        match self {
            Via::Interacao(x) | Via::Receita(x, _) | Via::Uso(x) => x,
        }
    }
}

/// Receita escolhida para um ator.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Escolha {
    /// Como roda.
    pub(crate) via: Via,
    /// Bancada (o próprio ator = não precisa de uma).
    pub(crate) alvo: String,
    /// Posição da bancada.
    pub(crate) pos: Vec3,
    /// Alcance, m.
    pub(crate) alcance: f32,
    /// O que ela tira e dá.
    pub(crate) saldo: Saldo,
    /// O que falta no inventário para uma vez.
    pub(crate) falta: BTreeMap<String, u32>,
}

/// Alvos vivos de uma interação para o ator, com a posição.
pub(crate) fn alvos(e: &Engine, i: &Interacao, ator: &str) -> Vec<(String, Vec3)> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(x) = &i.entidade {
        let x = x.strip_prefix('/').unwrap_or(x);
        match x {
            "@ator" => ids.push(ator.to_string()),
            "@jogador" => ids.extend(game::runtime::player_id(e.world())),
            _ => ids.push(x.to_string()),
        }
    }
    if let Some(t) = &i.tag {
        ids.extend(
            e.world()
                .entities
                .values()
                .filter(|x| x.tags.contains(t) && x.id != ator)
                .map(|x| x.id.clone()),
        );
    }
    ids.into_iter()
        .filter(|id| e.world().entity(id).is_some_and(|x| x.vivo))
        .filter_map(|id| e.world().entity_position(&id).map(|p| (id, p)))
        .collect()
}

/// Entidades vivas com a etiqueta.
fn com_tag(e: &Engine, tag: &str) -> Vec<(String, Vec3)> {
    let w = e.world();
    w.entities
        .values()
        .filter(|x| x.vivo && x.tags.iter().any(|t| t == tag))
        .filter_map(|x| w.entity_position(&x.id).map(|p| (x.id.clone(), p)))
        .collect()
}

pub(crate) fn aceita_ator(e: &Engine, i: &Interacao, ator: &str) -> bool {
    let jogador = game::runtime::player_id(e.world());
    e.world()
        .entity(ator)
        .is_some_and(|x| i.ator.aceita(ator, &x.tags, jogador.as_deref()))
}

/// Melhor receita para o ator: primeiro as que ele já pode pagar, depois a bancada mais perto.
pub(crate) fn escolher(
    e: &Engine,
    ator: &str,
    busca: &Busca,
    estacao: &str,
) -> Result<Escolha, Recusa> {
    let eu = super::materia::posicao(e, ator).map_err(|x| Recusa::Outra(x.detail()))?;
    let mut opcoes: Vec<(u32, f32, Escolha)> = Vec::new();
    let (mut existe, mut permitida) = (false, false);
    let mut juntar = |via: Via, saldo: Saldo, alcance: f32, alvos: Vec<(String, Vec3)>| {
        let falta: BTreeMap<String, u32> = saldo
            .tira
            .iter()
            .filter_map(|(item, n)| {
                let f = n.saturating_sub(carrega(e, ator, item));
                (f > 0).then(|| (item.clone(), f))
            })
            .collect();
        for (alvo, pos) in alvos {
            if !estacao.is_empty() && !serve_estacao(e, &alvo, estacao) {
                continue;
            }
            opcoes.push((
                falta.values().sum(),
                pos.distance(eu),
                Escolha {
                    via: via.clone(),
                    alvo,
                    pos,
                    alcance,
                    saldo: saldo.clone(),
                    falta: falta.clone(),
                },
            ));
        }
    };
    let g = &e.world().game;
    // as receitas e os usos valem para qualquer entidade viva; a condição, quem confere é o jogo
    for r in &g.receitas {
        let s = saldo_da_receita(r);
        if busca.serve(&s) {
            (existe, permitida) = (true, true);
            let alvos = match &r.estacao {
                Some(tag) => com_tag(e, tag),
                None => vec![(ator.to_string(), eu)],
            };
            let via = Via::Receita(r.id.clone(), f64::from(r.tempo_s.max(0.0)));
            juntar(via, s, ALCANCE_ESTACAO, alvos);
        }
    }
    for u in &g.usos {
        let s = saldo_do_uso(u);
        if matches!(busca, Busca::Comer(_)) && busca.serve(&s) {
            (existe, permitida) = (true, true);
            let eu = vec![(ator.to_string(), eu)];
            juntar(Via::Uso(u.item.clone()), s, ALCANCE_ESTACAO, eu);
        }
    }
    for i in &g.interacoes {
        let s = saldo(i);
        if busca.serve(&s) {
            existe = true;
            if aceita_ator(e, i, ator) {
                permitida = true;
                let via = Via::Interacao(i.id.clone());
                juntar(via, s, i.alcance, alvos(e, i, ator));
            }
        }
    }
    opcoes.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.total_cmp(&b.1))
            .then(a.2.via.id().cmp(b.2.via.id()))
    });
    opcoes.into_iter().next().map(|o| o.2).ok_or({
        if permitida {
            Recusa::SemEstacao
        } else if existe {
            Recusa::Outra(format!(
                "not_allowed: as regras do jogo não deixam '{ator}' fazer isso"
            ))
        } else {
            Recusa::SemReceita
        }
    })
}

/// Aplica um comando de jogo; a recusa das regras também é erro.
fn comandar(e: &mut Engine, entrada: InputEvent) -> ApiResult<Value> {
    e.comando_de_jogo(entrada)?.map_err(ApiError::from)
}

/// Usa um item do inventário (come, bebe, empunha), pelas regras do jogo.
pub(crate) fn usar_item(e: &mut Engine, ator: &str, item: &str) -> ApiResult<()> {
    comandar(e, game::comandos::usar_item(ator, item)).map(|_| ())
}

/// Começa uma rodada da receita. Devolve o tempo dela, s (0 = já terminou).
pub(crate) fn rodar(e: &mut Engine, ator: &str, r: &Escolha) -> Result<f64, String> {
    // os efeitos tiram "até o que houver": confere antes para não fabricar de graça
    if r.saldo.tira.iter().any(|(i, n)| carrega(e, ator, i) < *n) {
        return Err("missing_materials".into());
    }
    match &r.via {
        Via::Interacao(i) => e
            .interact(ator, i, Some(&r.alvo))
            .map(|_| 0.0)
            .map_err(|x| x.detail()),
        Via::Receita(i, tempo) => comandar(e, game::comandos::fabricar(ator, i))
            .map(|_| *tempo)
            .map_err(|x| x.detail()),
        Via::Uso(item) => usar_item(e, ator, item)
            .map(|()| 0.0)
            .map_err(|x| x.detail()),
    }
}

/// Vezes que a receita precisa rodar para `quantidade` do item pedido (0 = 1).
pub(crate) fn vezes(busca: &Busca, r: &Escolha, quantidade: i32) -> u32 {
    let q = quantidade.clamp(1, 999) as u32;
    let por_vez = |m: &BTreeMap<String, u32>, item: &str| {
        m.iter()
            .find(|(x, _)| *x == item || item.rsplit(':').next() == Some(x.as_str()))
            .map_or(1, |(_, n)| *n)
            .max(1)
    };
    match busca {
        Busca::Produzir(i) => q.div_ceil(por_vez(&r.saldo.da, i)),
        Busca::Consumir(i) => (q / por_vez(&r.saldo.tira, i)).max(1),
        Busca::Comer(_) => 1,
    }
}

/// Item no chão.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Solto {
    /// Entidade.
    pub(crate) id: String,
    /// Item.
    pub(crate) item: String,
    /// Quantidade.
    pub(crate) quantidade: u32,
    /// Interação que o pega (`None` = item solto do adaptador).
    pub(crate) interacao: Option<String>,
    /// Alcance, m.
    pub(crate) alcance: f32,
    /// Posição.
    pub(crate) pos: Vec3,
}

/// Item e quantidade de uma entidade `item` (etiqueta `item` e propriedade `item`).
pub(crate) fn item_solto(x: &EntityView) -> Option<(String, u32)> {
    if !x.tags.iter().any(|t| t == TAG_ITEM) {
        return None;
    }
    let item = x.props.get("item").and_then(Value::as_str)?;
    let n = x
        .props
        .get("quantidade")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .clamp(1, 9999) as u32;
    (!item.is_empty()).then(|| (item.to_string(), n))
}

/// Itens que o ator pode pegar até `raio` de `meio` (do mais perto ao mais longe).
pub(crate) fn soltos(e: &Engine, ator: &str, meio: Vec3, raio: f32) -> Vec<Solto> {
    let mut v: BTreeMap<String, Solto> = BTreeMap::new();
    for i in &e.world().game.interacoes {
        let s = saldo(i);
        if i.tipo != TipoInteracao::Pegar || !s.tira.is_empty() || !aceita_ator(e, i, ator) {
            continue;
        }
        let Some((item, n)) = s.da.iter().next() else {
            continue;
        };
        for (id, pos) in alvos(e, i, ator) {
            if id != ator {
                v.entry(id.clone()).or_insert_with(|| Solto {
                    id,
                    item: item.clone(),
                    quantidade: *n,
                    interacao: Some(i.id.clone()),
                    alcance: i.alcance,
                    pos,
                });
            }
        }
    }
    for x in e.entities("", TAG_ITEM) {
        let Some((item, n)) = item_solto(&x).filter(|_| x.vivo && !v.contains_key(&x.id)) else {
            continue;
        };
        v.insert(
            x.id.clone(),
            Solto {
                item,
                quantidade: n,
                interacao: None,
                alcance: ALCANCE_PEGAR,
                pos: x.transform.translation,
                id: x.id,
            },
        );
    }
    let mut v: Vec<Solto> = v
        .into_values()
        .filter(|s| s.pos.distance(meio) <= raio)
        .collect();
    v.sort_by(|a, b| {
        a.pos
            .distance(meio)
            .total_cmp(&b.pos.distance(meio))
            .then(a.id.cmp(&b.id))
    });
    v
}

/// Pega um item do chão (o ator precisa estar perto).
pub(crate) fn pegar(e: &mut Engine, ator: &str, s: &Solto) -> ApiResult<()> {
    match &s.interacao {
        Some(i) => e.interact(ator, i, Some(&s.id)).map(|_| ()),
        None => {
            e.despawn(&s.id)?;
            e.game_input(game::comandos::dar_item(ator, &s.item, s.quantidade as i64))
        }
    }
}

/// Deixa um item no chão (entidade `item` só no mundo vivo). Devolve o id.
pub(crate) fn soltar(e: &mut Engine, item: &str, quantidade: u32, p: Vec3) -> ApiResult<String> {
    let mut props = ValueMap::new();
    props.insert("item".into(), Value::Text(item.to_string()));
    props.insert("quantidade".into(), Value::Int(quantidade as i64));
    let mut ent = SceneEntity::new(
        &format!("item_{item}"),
        EntityKind::Marcador {
            tipo: TAG_ITEM.into(),
            props,
        },
    );
    ent.nome = item.to_string();
    ent.tags = vec![TAG_ITEM.into()];
    ent.transform.translation = p;
    e.spawn_live(&ent)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn regras(texto: &str) -> game::GameRules {
        game::GameRules::from_ron_str(texto).expect("regras válidas")
    }

    const REGRAS: &str = r#"(interacoes: [
        (id: "tabuas", entidade: Some("bancada"), efeitos: [
            TirarItem(item: "madeira"), DarItem(item: "tabua", quantidade: 4)]),
        (id: "comer_pao", entidade: Some("@ator"), efeitos: [
            TirarItem(item: "pao"), Curar(quantidade: 10.0)]),
        (id: "pagar", entidade: Some("loja"), efeitos: [
            Se(condicao: "has('@ator', 'ouro')", entao: [TirarItem(item: "ouro"), DarItem(item: "tocha")])]),
        (id: "chave", tipo: Pegar, entidade: Some("chave"), efeitos: [DarItem(item: "chave")]),
    ])"#;

    #[test]
    fn interacoes_viram_receitas_e_comida() {
        let r = regras(REGRAS);
        let s: Vec<Saldo> = r.interacoes.iter().map(saldo).collect();
        assert!(Busca::Produzir("tabua".into()).serve(&s[0]));
        assert!(Busca::Produzir("minecraft:tabua".into()).serve(&s[0]));
        assert!(Busca::Consumir("madeira".into()).serve(&s[0]));
        assert!(!Busca::Comer(String::new()).serve(&s[0]));
        assert!(Busca::Comer("pao".into()).serve(&s[1]));
        assert!(Busca::Produzir("tocha".into()).serve(&s[2]));
        // pegar uma chave não é fabricar
        assert!(!Busca::Produzir("chave".into()).serve(&s[3]));
    }

    #[test]
    fn receitas_e_usos_do_jogo() {
        let r = regras(
            r#"(
                receitas: [(id: "r", gasta: [(item: "fibra", quantidade: 2)],
                            produz: [(item: "corda", quantidade: 3)], tempo_s: 1.0)],
                usos: [(item: "fruta", efeitos: [Repor(necessidade: "fome", quantidade: 5.0)]),
                       (item: "sino", efeitos: [Evento(tipo: "sino")])],
            )"#,
        );
        let s = saldo_da_receita(&r.receitas[0]);
        assert!(Busca::Produzir("corda".into()).serve(&s));
        assert!(Busca::Consumir("fibra".into()).serve(&s));
        assert!(!Busca::Comer(String::new()).serve(&s));
        assert!(Busca::Comer("fruta".into()).serve(&saldo_do_uso(&r.usos[0])));
        assert!(!Busca::Comer(String::new()).serve(&saldo_do_uso(&r.usos[1])));
    }

    #[test]
    fn ganhos_ignoram_o_que_diminuiu() {
        let p = |item: &str, quantidade| Pilha {
            item: item.into(),
            quantidade,
        };
        let g = ganhos(
            &[p("madeira", 3), p("ouro", 1)],
            &[p("madeira", 1), p("ouro", 2), p("tabua", 4)],
        );
        assert_eq!(g, BTreeMap::from([("ouro".into(), 1), ("tabua".into(), 4)]));
        assert_eq!(texto_item("tabua", 4), "tabua x4");
    }

    #[test]
    fn repete_a_receita_ate_a_quantidade() {
        let r = regras(REGRAS);
        let e = Escolha {
            via: Via::Interacao("tabuas".into()),
            alvo: "bancada".into(),
            pos: Vec3::ZERO,
            alcance: 2.0,
            saldo: saldo(&r.interacoes[0]),
            falta: BTreeMap::new(),
        };
        let b = Busca::Produzir("tabua".into());
        assert_eq!(vezes(&b, &e, 0), 1);
        assert_eq!(vezes(&b, &e, 4), 1);
        assert_eq!(vezes(&b, &e, 5), 2);
        assert_eq!(vezes(&Busca::Consumir("madeira".into()), &e, 3), 3);
    }
}
