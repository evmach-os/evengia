//! Validação da seção de jogo: ids repetidos, condições com erro de sintaxe (com coluna),
//! referências quebradas (objetivos, diálogos, roteiros, máquinas, gatilhos, spawns, entidades),
//! máquinas e diálogos inconsistentes, volumes e números inválidos.

use super::{Effect, GameRules, ModoArma, RefKind, TipoElemento};
use crate::cond::{self, ParamKind};
use std::collections::{BTreeMap, BTreeSet};

/// Problema encontrado numa regra.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProblemaRegra {
    /// Onde (`gatilhos[0] 'chegada'.condicao`).
    pub local: String,
    /// Mensagem.
    pub mensagem: String,
    /// Coluna dentro da condição, quando o problema é numa condição.
    pub coluna: Option<u32>,
}

/// Ids declarados por tipo.
pub(crate) fn declarados(r: &GameRules) -> BTreeMap<TipoElemento, Vec<String>> {
    let mut m: BTreeMap<TipoElemento, Vec<String>> = BTreeMap::new();
    let mut add = |t: TipoElemento, ids: Vec<String>| m.entry(t).or_default().extend(ids);
    add(
        TipoElemento::Gatilho,
        r.gatilhos.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Spawn,
        r.spawns.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Checkpoint,
        r.checkpoints.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Objetivo,
        r.objetivos.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Vitoria,
        r.vitoria.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Derrota,
        r.derrota.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Roteiro,
        r.roteiros.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Maquina,
        r.maquinas.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Interacao,
        r.interacoes.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Dialogo,
        r.dialogos.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Regra,
        r.regras.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::Item,
        r.itens.iter().map(|x| x.id.clone()).collect(),
    );
    add(
        TipoElemento::AcaoExtra,
        r.acoes_extras.iter().map(|x| x.nome.clone()).collect(),
    );
    macro_rules! ids {
        ($($t:ident $lista:ident $id:ident;)*) => {
            $(add(
                TipoElemento::$t,
                r.$lista.iter().map(|x| x.$id.clone()).collect(),
            );)*
        };
    }
    ids! {
        Som sons id;
        Arma armas id;
        Projetil projeteis id;
        Combatente combatentes id;
        Inimigo inimigos id;
        Uso usos item;
        Receita receitas id;
        Loja lojas id;
        Construcao construcoes id;
        Necessidade necessidades id;
        Corrida corridas id;
        Sensor sensores id;
        Estado estados id;
        Coletavel coletaveis id;
        Troca trocas_calor id;
    }
    m
}

fn tipo_da_ref(k: RefKind) -> Option<TipoElemento> {
    Some(match k {
        RefKind::Objetivo => TipoElemento::Objetivo,
        RefKind::Dialogo => TipoElemento::Dialogo,
        RefKind::Roteiro => TipoElemento::Roteiro,
        RefKind::Maquina => TipoElemento::Maquina,
        RefKind::Gatilho => TipoElemento::Gatilho,
        RefKind::Spawn => TipoElemento::Spawn,
        RefKind::Interacao => TipoElemento::Interacao,
        RefKind::Arma => TipoElemento::Arma,
        RefKind::Projetil => TipoElemento::Projetil,
        RefKind::Necessidade => TipoElemento::Necessidade,
        RefKind::Corrida => TipoElemento::Corrida,
        RefKind::EstadoPassageiro => TipoElemento::Estado,
        _ => return None,
    })
}

/// Nome sem a barra de "global".
pub(crate) fn nome_limpo(s: &str) -> &str {
    s.strip_prefix('/').unwrap_or(s)
}

/// Ids de entidade conhecidos: os de topo da cena e, quando o validador expandiu os prefabs e
/// as regiões, os de dentro das instâncias (`casa1/porta`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ids<'a> {
    pub topo: &'a BTreeSet<String>,
    pub aninhados: Option<&'a BTreeSet<String>>,
}

/// A entidade existe (ou pode existir). Com os ids aninhados, `instancia/x` precisa existir
/// de verdade; sem eles, basta a instância existir.
pub(crate) fn entidade_conhecida(nome: &str, ids: Ids<'_>, dinamicos: &BTreeSet<String>) -> bool {
    let n = nome_limpo(nome);
    if n.is_empty() || n.starts_with('@') {
        return true;
    }
    if ids.topo.contains(n) || ids.aninhados.is_some_and(|a| a.contains(n)) {
        return true;
    }
    let raiz = n.split(world::scene::ID_SEPARATOR).next().unwrap_or(n);
    if raiz != n && ids.topo.contains(raiz) {
        let pref = format!("{raiz}{}", world::scene::ID_SEPARATOR);
        let expandida = ids.aninhados.is_some_and(|a| {
            a.range(pref.clone()..)
                .next()
                .is_some_and(|x| x.starts_with(&pref))
        });
        if !expandida {
            return true;
        }
    }
    dinamicos.iter().any(|d| {
        n == d
            || n.strip_prefix(d.as_str())
                .is_some_and(|resto| resto.starts_with('_'))
    })
}

/// Valida as regras. Com `entidades`, confere também as referências a entidades (ids de topo
/// da cena; ids dentro de instâncias de prefab são aceitos pela raiz).
pub fn validate_rules(r: &GameRules, entidades: Option<&BTreeSet<String>>) -> Vec<ProblemaRegra> {
    validate(r, entidades, None)
}

/// Como [`validate_rules`], com os ids de dentro das instâncias de prefab e das regiões
/// (`casa1/porta`): referências a elas precisam existir exatamente.
pub fn validate_rules_nested(
    r: &GameRules,
    entidades: &BTreeSet<String>,
    aninhados: &BTreeSet<String>,
) -> Vec<ProblemaRegra> {
    validate(r, Some(entidades), Some(aninhados))
}

pub(crate) fn validate(
    r: &GameRules,
    entidades: Option<&BTreeSet<String>>,
    aninhados: Option<&BTreeSet<String>>,
) -> Vec<ProblemaRegra> {
    let entidades = entidades.map(|topo| Ids { topo, aninhados });
    let mut out = Vec::new();
    let mut p = |local: String, mensagem: String, coluna: Option<u32>| {
        out.push(ProblemaRegra {
            local,
            mensagem,
            coluna,
        })
    };
    let decl = declarados(r);
    for (tipo, ids) in &decl {
        let mut vistos = BTreeSet::new();
        for id in ids {
            if id.trim().is_empty() && *tipo != TipoElemento::Regra {
                p(
                    format!("{}s", tipo.nome()),
                    format!("{} com id vazio", tipo.nome()),
                    None,
                );
            } else if !vistos.insert(id.clone()) {
                p(
                    format!("{}s", tipo.nome()),
                    format!("{} '{id}' declarado mais de uma vez", tipo.nome()),
                    None,
                );
            }
        }
    }
    let existe = |t: TipoElemento, id: &str| {
        decl.get(&t)
            .is_some_and(|v| v.iter().any(|x| x == nome_limpo(id)))
    };
    let dinamicos = r.dynamic_entity_prefixes();
    let regioes: BTreeSet<String> = r
        .gatilhos
        .iter()
        .map(|g| g.id.clone())
        .chain(r.checkpoints.iter().map(|c| c.id.clone()))
        .chain(r.sensores.iter().map(|c| c.id.clone()))
        .collect();

    let mut copia = r.clone();
    let mut refs: Vec<(String, RefKind, String)> = Vec::new();
    copia.visit_refs(&mut |local, kind, s| refs.push((local.to_string(), kind, s.clone())));
    for (local, kind, s) in &refs {
        match kind {
            RefKind::Condicao => match cond::compile(s) {
                Err(e) => p(local.clone(), e.to_string(), Some(e.coluna)),
                Ok(c) => {
                    c.expr.visit_names(&mut |pk, nome, span| {
                        let n = nome_limpo(nome);
                        if n.starts_with('@') {
                            return;
                        }
                        let erro = match pk {
                            ParamKind::Objetivo if !existe(TipoElemento::Objetivo, n) => {
                                Some(format!("objetivo '{n}' não existe"))
                            }
                            ParamKind::Maquina if !existe(TipoElemento::Maquina, n) => {
                                Some(format!("máquina '{n}' não existe"))
                            }
                            ParamKind::Gatilho if !existe(TipoElemento::Gatilho, n) => {
                                Some(format!("gatilho '{n}' não existe"))
                            }
                            ParamKind::Corrida if !existe(TipoElemento::Corrida, n) => {
                                Some(format!("corrida '{n}' não existe"))
                            }
                            ParamKind::Regiao => {
                                let ok = regioes.contains(n)
                                    || entidades
                                        .is_none_or(|ids| entidade_conhecida(n, ids, &dinamicos));
                                (!ok).then(|| {
                                    format!(
                                        "região '{n}' não existe (nem gatilho, nem checkpoint, nem entidade)"
                                    )
                                })
                            }
                            ParamKind::Entidade | ParamKind::EntidadeOuVetor => {
                                let ok = entidades
                                    .is_none_or(|ids| entidade_conhecida(n, ids, &dinamicos));
                                (!ok).then(|| format!("entidade '{n}' não existe"))
                            }
                            _ => None,
                        };
                        if let Some(m) = erro {
                            p(
                                local.clone(),
                                format!("coluna {}: {m}", span.inicio),
                                Some(span.inicio),
                            );
                        }
                    });
                }
            },
            RefKind::Entidade | RefKind::Camera => {
                if let Some(ids) = entidades
                    && !entidade_conhecida(s, ids, &dinamicos)
                {
                    let o_que = if *kind == RefKind::Camera {
                        "câmera"
                    } else {
                        "entidade"
                    };
                    p(
                        local.clone(),
                        format!("{o_que} '{}' não existe", nome_limpo(s)),
                        None,
                    );
                }
            }
            k => {
                if let Some(t) = tipo_da_ref(*k)
                    && !s.is_empty()
                    && !existe(t, s)
                {
                    p(
                        local.clone(),
                        format!("{} '{}' não existe", t.nome(), nome_limpo(s)),
                        None,
                    );
                }
            }
        }
    }

    for (i, g) in r.gatilhos.iter().enumerate() {
        if let Err(e) = g.volume.check() {
            p(format!("gatilhos[{i}] '{}'.volume", g.id), e, None);
        }
        if let Some(pm) = &g.ao_permanecer
            && (pm.segundos.is_nan() || pm.segundos <= 0.0)
        {
            p(
                format!("gatilhos[{i}] '{}'.ao_permanecer", g.id),
                "segundos precisa ser positivo".into(),
                None,
            );
        }
        if !g.ao_condicao.is_empty() && g.condicao.is_none() {
            p(
                format!("gatilhos[{i}] '{}'.ao_condicao", g.id),
                "há efeitos 'ao_condicao' mas não há 'condicao'".into(),
                None,
            );
        }
    }
    for (i, c) in r.checkpoints.iter().enumerate() {
        if let Err(e) = c.volume.check() {
            p(format!("checkpoints[{i}] '{}'.volume", c.id), e, None);
        }
    }
    for (i, s) in r.spawns.iter().enumerate() {
        if s.quantidade == 0 {
            p(
                format!("spawns[{i}] '{}'.quantidade", s.id),
                "quantidade precisa ser ao menos 1".into(),
                None,
            );
        }
        if let Some(o) = &s.ondas
            && (o.quantidade == 0 || o.intervalo_s < 0.0)
        {
            p(
                format!("spawns[{i}] '{}'.ondas", s.id),
                "ondas precisam de quantidade ≥ 1 e intervalo ≥ 0".into(),
                None,
            );
        }
    }
    for (campo, lista) in [("vitoria", &r.vitoria), ("derrota", &r.derrota)] {
        for (i, f) in lista.iter().enumerate() {
            if f.condicoes.is_empty() {
                p(
                    format!("{campo}[{i}] '{}'.condicoes", f.id),
                    "sem condições: nunca dispara".into(),
                    None,
                );
            }
        }
    }
    for (i, o) in r.objetivos.iter().enumerate() {
        if o.depende_de.iter().any(|d| nome_limpo(d) == o.id) {
            p(
                format!("objetivos[{i}] '{}'.depende_de", o.id),
                "o objetivo depende de si mesmo".into(),
                None,
            );
        }
    }
    for (i, ro) in r.roteiros.iter().enumerate() {
        for (fi, f) in ro.faixas.iter().enumerate() {
            for (ci, c) in f.chaves.iter().enumerate() {
                if !c.t.is_finite() || c.t < 0.0 {
                    p(
                        format!("roteiros[{i}] '{}'.faixas[{fi}].chaves[{ci}].t", ro.id),
                        "instante precisa ser ≥ 0".into(),
                        None,
                    );
                }
            }
        }
    }
    let mut estados_por_maquina: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (i, m) in r.maquinas.iter().enumerate() {
        let local = format!("maquinas[{i}] '{}'", m.id);
        let ids: BTreeSet<String> = m.estados.iter().map(|e| e.id.clone()).collect();
        if ids.len() != m.estados.len() {
            p(local.clone(), "estados com id repetido".into(), None);
        }
        if !ids.contains(&m.inicial) {
            p(
                format!("{local}.inicial"),
                format!("estado inicial '{}' não existe", m.inicial),
                None,
            );
        }
        for (ei, e) in m.estados.iter().enumerate() {
            for (ti, t) in e.transicoes.iter().enumerate() {
                let lt = format!("{local}.estados[{ei}] '{}'.transicoes[{ti}]", e.id);
                if !ids.contains(&t.para) {
                    p(
                        format!("{lt}.para"),
                        format!("estado '{}' não existe", t.para),
                        None,
                    );
                }
                if t.condicao.is_none() && t.evento.is_none() && t.apos_s.is_none() {
                    p(
                        lt,
                        "transição sem condição, evento nem tempo: nunca acontece".into(),
                        None,
                    );
                }
            }
        }
        estados_por_maquina.insert(m.id.clone(), ids);
    }
    let mut efeitos = Vec::new();
    super::refs::colher_efeitos(r, &mut efeitos);
    for e in &efeitos {
        e.walk(&mut |x| {
            if let Effect::IrPara { maquina, estado } = x
                && let Some(est) = estados_por_maquina.get(nome_limpo(maquina))
                && !est.contains(estado)
            {
                p(
                    format!("efeito IrPara '{maquina}'"),
                    format!("estado '{estado}' não existe na máquina '{maquina}'"),
                    None,
                );
            }
        });
    }
    for (i, d) in r.dialogos.iter().enumerate() {
        let local = format!("dialogos[{i}] '{}'", d.id);
        if d.nos.is_empty() {
            p(local.clone(), "diálogo sem nós".into(), None);
            continue;
        }
        let ids: BTreeSet<&str> = d.nos.iter().map(|n| n.id.as_str()).collect();
        if ids.len() != d.nos.len() {
            p(local.clone(), "nós com id repetido".into(), None);
        }
        if !d.inicio.is_empty() && !ids.contains(d.inicio.as_str()) {
            p(
                format!("{local}.inicio"),
                format!("nó '{}' não existe", d.inicio),
                None,
            );
        }
        for (ni, n) in d.nos.iter().enumerate() {
            let ln = format!("{local}.nos[{ni}] '{}'", n.id);
            if let Some(px) = &n.proximo
                && !ids.contains(px.as_str())
            {
                p(
                    format!("{ln}.proximo"),
                    format!("nó '{px}' não existe"),
                    None,
                );
            }
            for (oi, o) in n.opcoes.iter().enumerate() {
                if let Some(px) = &o.proximo
                    && !ids.contains(px.as_str())
                {
                    p(
                        format!("{ln}.opcoes[{oi}].proximo"),
                        format!("nó '{px}' não existe"),
                        None,
                    );
                }
            }
        }
    }
    for (i, a) in r.acoes_extras.iter().enumerate() {
        if a.nome.trim().is_empty() {
            p(format!("acoes_extras[{i}]"), "ação sem nome".into(), None);
        }
    }
    validar_jogabilidade(r, &mut |l, m| p(l, m, None));
    for (i, m) in r.musica.regras.iter().enumerate() {
        if m.estado.trim().is_empty() {
            p(
                format!("musica.regras[{i}]"),
                "regra de música sem estado".into(),
                None,
            );
        }
    }
    if let Some(ids) = entidades {
        for ent in r.inventarios.keys() {
            if !entidade_conhecida(ent, ids, &dinamicos) {
                p(
                    format!("inventarios['{ent}']"),
                    format!("entidade '{ent}' não existe"),
                    None,
                );
            }
        }
    }
    out
}

/// Números e combinações das regras de jogabilidade.
fn validar_jogabilidade(r: &GameRules, p: &mut dyn FnMut(String, String)) {
    let ruim = |x: f32| !x.is_finite() || x < 0.0;
    for (i, a) in r.armas.iter().enumerate() {
        let l = format!("armas[{i}] '{}'", a.id);
        if ruim(a.dano) || ruim(a.cadencia_s) || ruim(a.empurrao) {
            p(
                l.clone(),
                "dano, cadencia_s e empurrao precisam ser ≥ 0".into(),
            );
        }
        let alcance = match &a.modo {
            ModoArma::CorpoACorpo {
                alcance, janela_s, ..
            } => {
                if ruim(*janela_s) || *janela_s == 0.0 {
                    p(l.clone(), "janela_s precisa ser positiva".into());
                }
                *alcance
            }
            ModoArma::Raio { alcance, .. } => *alcance,
            ModoArma::Projetil { .. } => 1.0,
        };
        if ruim(alcance) || alcance == 0.0 {
            p(l.clone(), "alcance precisa ser positivo".into());
        }
        if a.municao.as_ref().is_some_and(|m| m.pente == 0) {
            p(l, "o pente precisa de ao menos 1 tiro".into());
        }
    }
    for (i, x) in r.projeteis.iter().enumerate() {
        if ruim(x.velocidade) || x.velocidade == 0.0 || ruim(x.vida_s) || x.vida_s == 0.0 {
            p(
                format!("projeteis[{i}] '{}'", x.id),
                "velocidade e vida_s precisam ser positivas".into(),
            );
        }
    }
    for (i, x) in r.combatentes.iter().enumerate() {
        let l = format!("combatentes[{i}] '{}'", x.id);
        if x.entidade.is_none() && x.tag.is_none() {
            p(
                l.clone(),
                "sem entidade nem tag: não vale para ninguém".into(),
            );
        }
        if ruim(x.vida) || x.vida == 0.0 {
            p(l, "vida precisa ser positiva".into());
        }
    }
    for (i, x) in r.inimigos.iter().enumerate() {
        let l = format!("inimigos[{i}] '{}'", x.id);
        if x.entidade.is_none() && x.tag.is_none() {
            p(
                l.clone(),
                "sem entidade nem tag: não vale para ninguém".into(),
            );
        }
        if x.fases
            .windows(2)
            .any(|f| f[1].vida_abaixo >= f[0].vida_abaixo)
        {
            p(
                l,
                "as fases vão da maior fração de vida para a menor".into(),
            );
        }
    }
    for (i, x) in r.estados.iter().enumerate() {
        if ruim(x.duracao_s) || ruim(x.velocidade) || ruim(x.recebe) || !x.dano.is_finite() {
            p(
                format!("estados[{i}] '{}'", x.id),
                "duracao_s, velocidade e recebe precisam ser ≥ 0".into(),
            );
        }
    }
    for (i, x) in r.trocas_calor.iter().enumerate() {
        if x.quentes.is_empty() || ruim(x.coeficiente) || ruim(x.alcance) {
            p(
                format!("trocas_calor[{i}] '{}'", x.id),
                "precisa de `quentes`, e de coeficiente e alcance ≥ 0".into(),
            );
        }
    }
    for (i, x) in r.coletaveis.iter().enumerate() {
        if x.tag.is_empty() || ruim(x.raio) || x.raio == 0.0 {
            p(
                format!("coletaveis[{i}] '{}'", x.id),
                "precisa de tag e de raio positivo".into(),
            );
        }
    }
    for (i, x) in r.corridas.iter().enumerate() {
        let l = format!("corridas[{i}] '{}'", x.id);
        if x.pontos.len() < 2 {
            p(l.clone(), "precisa de ao menos 2 pontos de volta".into());
        }
        if x.voltas == 0 {
            p(l.clone(), "precisa de ao menos 1 volta".into());
        }
        for v in &x.pontos {
            if let Err(e) = v.check() {
                p(l.clone(), e);
            }
        }
    }
    for (i, x) in r.sensores.iter().enumerate() {
        let l = format!("sensores[{i}] '{}'", x.id);
        if let Err(e) = x.volume.check() {
            p(l.clone(), e);
        }
        if x.minimo.is_none() && x.maximo.is_none() {
            p(l, "sem minimo nem maximo: nunca muda".into());
        }
    }
    for (i, x) in r.receitas.iter().enumerate() {
        if x.produz.is_empty() {
            p(
                format!("receitas[{i}] '{}'", x.id),
                "a receita não produz nada".into(),
            );
        }
    }
    for (i, x) in r.necessidades.iter().enumerate() {
        if ruim(x.maximo) || x.maximo == 0.0 {
            p(
                format!("necessidades[{i}] '{}'", x.id),
                "maximo precisa ser positivo".into(),
            );
        }
    }
    for (i, x) in r.sons.iter().enumerate() {
        if x.arquivos.is_empty() && x.sintese.is_empty() {
            p(
                format!("sons[{i}] '{}'", x.id),
                "sem arquivo nem síntese: não toca nada".into(),
            );
        }
    }
}
