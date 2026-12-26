//! Análise estática combinada: a análise lógica do `game` (`analyze_world`: objetivos
//! bloqueados, ciclos, vitória/derrota inalcançáveis, referências quebradas) mais a
//! **navegação**: cada região, entidade e interação de que um objetivo precisa é conferida
//! contra o campo de navegação a partir do início do jogador (campo de fluxo do `nav` com o
//! perfil do teste). Quando algo é inalcançável, aponta onde o jogador chega no máximo e o que
//! há entre esse ponto e o alvo (água funda, obstáculo, fogo, encosta, vão baixo, fora do chão).

use super::conhecimento::{Conhecimento, Fato, Fonte};
use super::mundo::pes;
use game::GameRules;
use game::regiao::Regiao;
use nav::{AgentProfile, FlowField, NavWorld};
use serde::{Deserialize, Serialize};
use sim_core::{Dim, Vec3};
use std::collections::{BTreeMap, BTreeSet};
use world::World;

/// De onde vem um bloqueio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OrigemBloqueio {
    /// As regras não deixam concluir (análise lógica do `game`).
    Logica,
    /// O que o objetivo pede não é alcançável pela navegação.
    Navegacao,
    /// Depende de um objetivo bloqueado.
    Dependencia,
    /// Nenhuma partida conseguiu (só aparece quando a análise estática não explica).
    Partidas,
}

impl OrigemBloqueio {
    /// Nome em português.
    pub fn nome(self) -> &'static str {
        match self {
            OrigemBloqueio::Logica => "regras",
            OrigemBloqueio::Navegacao => "navegação",
            OrigemBloqueio::Dependencia => "dependência",
            OrigemBloqueio::Partidas => "partidas",
        }
    }
}

/// Objetivo que não pode (ou não conseguiu) ser concluído, com o porquê e onde.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bloqueio {
    /// Objetivo (ou `vitoria:<id>`).
    pub objetivo: String,
    /// De onde vem.
    pub origem: OrigemBloqueio,
    /// Motivo legível.
    pub motivo: String,
    /// Onde (o ponto mais próximo que o jogador alcança, ou o alvo).
    pub onde: Option<Vec3>,
}

/// Alvo espacial conferido na navegação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlvoNavegacao {
    /// O que é (`gatilho 'saida'`, `interação 'pegar_chave' em 'chave'`).
    pub descricao: String,
    /// Posição do alvo.
    pub posicao: Vec3,
    /// Alcançável a partir do início do jogador.
    pub alcancavel: bool,
    /// Ponto alcançável mais próximo (quando não é alcançável).
    pub mais_perto: Option<Vec3>,
    /// O que impede (quando não é alcançável).
    pub motivo: Option<String>,
}

/// Resultado da análise estática combinada.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnaliseEstatica {
    /// A análise lógica não achou erros.
    pub logica_ok: bool,
    /// Alguma vitória é alcançável pelas regras.
    pub vitoria_logica: bool,
    /// Alguma derrota é alcançável pelas regras.
    pub derrota_logica: bool,
    /// Alguma vitória é alcançável pelas regras e pela navegação.
    pub vitoria_alcancavel: bool,
    /// Alguma derrota é alcançável pelas regras e pela navegação.
    pub derrota_alcancavel: bool,
    /// Vitórias alcançáveis (regras e navegação).
    pub vitorias: Vec<String>,
    /// Derrotas alcançáveis (regras e navegação).
    pub derrotas: Vec<String>,
    /// Ordem lógica dos objetivos.
    pub ordem_objetivos: Vec<String>,
    /// Objetivos bloqueados, com o motivo e onde.
    pub bloqueios: Vec<Bloqueio>,
    /// Problemas da análise lógica (texto do `game::Problema`).
    pub problemas: Vec<String>,
    /// Alvos conferidos na navegação.
    pub alvos: Vec<AlvoNavegacao>,
}

/// Pontos de amostra dentro de uma região (o centro primeiro).
pub(crate) fn amostras_regiao(r: &Regiao, dim: Dim) -> Vec<Vec3> {
    let b = r.aabb(dim);
    let c = r.centro();
    let mut v = vec![c];
    let n = 6;
    let (z0, z1) = if dim == Dim::D3 {
        (b.min.z, b.max.z)
    } else {
        (c.z, c.z)
    };
    for i in 0..=n {
        for k in 0..=n {
            let fx = i as f32 / n as f32;
            let fz = k as f32 / n as f32;
            let p = Vec3::new(
                b.min.x + (b.max.x - b.min.x) * fx,
                c.y.clamp(b.min.y, b.max.y),
                z0 + (z1 - z0) * fz,
            );
            if r.contains(p, dim) {
                v.push(p);
            }
            if dim == Dim::D2 {
                break;
            }
        }
    }
    v
}

/// Pontos de amostra em volta de um alvo, até `raio` (o próprio alvo primeiro).
pub(crate) fn amostras_alvo(p: Vec3, raio: f32, dim: Dim) -> Vec<Vec3> {
    let mut v = vec![p];
    for &f in &[0.5f32, 0.9] {
        let r = raio * f;
        let n = if dim == Dim::D3 { 8 } else { 2 };
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            let d = if dim == Dim::D3 {
                Vec3::new(a.cos() * r, 0.0, a.sin() * r)
            } else {
                Vec3::new(if k == 0 { r } else { -r }, 0.0, 0.0)
            };
            v.push(p + d);
        }
    }
    v
}

/// Checa alcançabilidade e diagnostica bloqueios sobre um campo de fluxo.
struct Alcance<'a> {
    nav: &'a NavWorld,
    fluxo: Option<&'a FlowField>,
    perfil: &'a AgentProfile,
    dim: Dim,
}

impl Alcance<'_> {
    fn ok(&self, p: Vec3) -> bool {
        self.fluxo
            .is_some_and(|f| f.custo(self.nav, pes(self.nav, p)).is_some())
    }

    /// Ponto alcançável mais próximo de `p` (busca em quadrado crescente até 30 m).
    fn mais_perto(&self, p: Vec3) -> Option<Vec3> {
        let f = self.fluxo?;
        let passo = self.nav.celula();
        let max = (30.0 / passo).ceil() as i32;
        for anel in 1..=max {
            let mut melhor: Option<(f32, Vec3)> = None;
            let kz = if self.dim == Dim::D3 { anel } else { 0 };
            for dz in -kz..=kz {
                for dx in -anel..=anel {
                    if dx.abs() != anel && dz.abs() != anel {
                        continue;
                    }
                    let q = Vec3::new(p.x + dx as f32 * passo, p.y, p.z + dz as f32 * passo);
                    if f.custo(self.nav, pes(self.nav, q)).is_some() {
                        let d = (q - p).length();
                        if melhor.is_none_or(|(bd, _)| d < bd) {
                            melhor = Some((d, q));
                        }
                    }
                }
            }
            if let Some((_, q)) = melhor {
                return Some(q);
            }
        }
        None
    }

    /// O que impede de ir de `de` a `para` em linha reta (a primeira célula ruim).
    fn obstaculo(&self, de: Vec3, para: Vec3) -> (String, Vec3) {
        // Percorre a linha inteira e junta o que impede (a água funda vem primeiro: a beira de
        // um fosso também aparece como encosta íngreme, mas o motivo é a água).
        let d = para - de;
        let passos = ((d.length() / (self.nav.celula() * 0.5)).ceil() as usize).max(1);
        let mut achados: Vec<(u8, String, Vec3)> = Vec::new();
        let mut agua_max = 0.0f32;
        let mut onde_agua = None;
        let anotar = |prio: u8, m: String, q: Vec3, achados: &mut Vec<(u8, String, Vec3)>| {
            if !achados.iter().any(|(p, _, _)| *p == prio) {
                achados.push((prio, m, q));
            }
        };
        for i in 0..=passos {
            let q = de + d * (i as f32 / passos as f32);
            let Some(c) = self.nav.celula_em(q) else {
                anotar(
                    4,
                    "fora do chão navegável (buraco ou fim do terreno)".into(),
                    q,
                    &mut achados,
                );
                continue;
            };
            if c.agua > self.perfil.profundidade_vau && !self.perfil.nada {
                if c.agua > agua_max {
                    agua_max = c.agua;
                }
                onde_agua.get_or_insert(q);
                continue;
            }
            if self.nav.custo_celula(&c, self.perfil).is_none() {
                let (prio, motivo) = if c.em_chamas() {
                    (1, "fogo".to_string())
                } else if c.vao() < self.perfil.altura {
                    (3, format!("vão baixo ({:.1} m)", c.vao()))
                } else if c.inclinacao > self.perfil.inclinacao_max {
                    (
                        5,
                        format!("encosta íngreme ({:.0}°)", c.inclinacao.to_degrees()),
                    )
                } else {
                    (2, "material intransponível ou líquido perigoso".to_string())
                };
                anotar(prio, motivo, q, &mut achados);
                continue;
            }
            if self.nav.custo_em(q, self.perfil).is_none() {
                anotar(
                    6,
                    format!(
                        "obstáculo (sem folga para o raio de {:.1} m do perfil)",
                        self.perfil.raio
                    ),
                    q,
                    &mut achados,
                );
            }
        }
        if let Some(q) = onde_agua {
            achados.push((
                0,
                format!(
                    "água funda (até {agua_max:.1} m; o perfil '{}' só atravessa até {:.1} m e não nada)",
                    self.perfil.nome, self.perfil.profundidade_vau
                ),
                q,
            ));
        }
        achados.sort_by_key(|(p, _, _)| *p);
        match achados.first() {
            Some((_, m, q)) => {
                let outros: Vec<&str> = achados[1..].iter().map(|(_, m, _)| m.as_str()).collect();
                let m = if outros.is_empty() {
                    m.clone()
                } else {
                    format!("{m}; também {}", outros.join(", "))
                };
                (m, *q)
            }
            None => (
                "desnível maior que o degrau/queda do perfil, ou passagem cercada".into(),
                para,
            ),
        }
    }

    /// Diagnóstico de um alvo inalcançável: (motivo, ponto mais próximo alcançável).
    fn diagnosticar(&self, alvo: Vec3) -> (String, Option<Vec3>) {
        if self.fluxo.is_none() {
            return (
                "o início do jogador está fora do campo de navegação".into(),
                None,
            );
        }
        match self.mais_perto(alvo) {
            Some(q) => {
                let (m, onde) = self.obstaculo(q, alvo);
                let dist = (alvo - q).length();
                (
                    format!(
                        "o jogador chega no máximo a ({:.1}, {:.1}, {:.1}), a {dist:.1} m; no caminho: {m} em ({:.1}, {:.1}, {:.1})",
                        q.x, q.y, q.z, onde.x, onde.y, onde.z
                    ),
                    Some(q),
                )
            }
            None => (
                "nenhum ponto alcançável a menos de 30 m do alvo".into(),
                None,
            ),
        }
    }
}

/// Avaliador recursivo de alcançabilidade dos fatos.
struct Avaliador<'a> {
    w: &'a World<GameRules>,
    k: &'a Conhecimento,
    a: Alcance<'a>,
    cache: BTreeMap<Fato, Result<(), (String, Option<Vec3>)>>,
    pilha: BTreeSet<Fato>,
    alvos: Vec<AlvoNavegacao>,
    vistos: BTreeSet<String>,
}

impl Avaliador<'_> {
    fn registrar(
        &mut self,
        descricao: String,
        pos: Vec3,
        ok: bool,
        diag: Option<(String, Option<Vec3>)>,
    ) {
        if !self.vistos.insert(descricao.clone()) {
            return;
        }
        let (motivo, mais_perto) = match diag {
            Some((m, q)) => (Some(m), q),
            None => (None, None),
        };
        self.alvos.push(AlvoNavegacao {
            descricao,
            posicao: pos,
            alcancavel: ok,
            mais_perto,
            motivo,
        });
    }

    fn regiao(&mut self, nome: &str) -> Result<(), (String, Option<Vec3>)> {
        let Some(r) = game::regiao::resolver_regiao(self.w, nome) else {
            // Região que não existe é problema lógico (referência quebrada), não espacial.
            return Ok(());
        };
        let pts = amostras_regiao(&r, self.a.dim);
        let ok = pts.iter().any(|p| self.a.ok(*p));
        let c = r.centro();
        if ok {
            self.registrar(format!("região '{nome}'"), c, true, None);
            Ok(())
        } else {
            let (m, q) = self.a.diagnosticar(c);
            let motivo = format!("região '{nome}' inalcançável: {m}");
            self.registrar(format!("região '{nome}'"), c, false, Some((m.clone(), q)));
            Err((motivo, q.or(Some(c))))
        }
    }

    fn entidade(
        &mut self,
        id: &str,
        raio: f32,
        rotulo: &str,
    ) -> Result<(), (String, Option<Vec3>)> {
        let Some(p) = self.w.entity_position(id).or_else(|| {
            // Escondida ao abrir: a posição está na definição.
            self.w.defs.get(id).map(|d| d.transform.translation)
        }) else {
            return Ok(());
        };
        let ok = amostras_alvo(p, raio, self.a.dim)
            .into_iter()
            .any(|q| self.a.ok(q));
        if ok {
            self.registrar(rotulo.to_string(), p, true, None);
            Ok(())
        } else {
            let (m, q) = self.a.diagnosticar(p);
            self.registrar(rotulo.to_string(), p, false, Some((m.clone(), q)));
            Err((format!("{rotulo} inalcançável: {m}"), q.or(Some(p))))
        }
    }

    fn fonte(&mut self, f: &Fonte) -> Result<(), (String, Option<Vec3>)> {
        for r in self.k.requisitos(f) {
            self.fato(&r)?;
        }
        match f {
            Fonte::Interacao {
                id,
                entidade,
                tag,
                alcance,
                ..
            } => {
                let mut alvos: Vec<String> = entidade.iter().cloned().collect();
                if let Some(t) = tag {
                    alvos.extend(
                        self.w
                            .entities
                            .values()
                            .filter(|e| e.tags.contains(t))
                            .map(|e| e.id.clone()),
                    );
                }
                if alvos.is_empty() {
                    return Ok(());
                }
                let mut erro = None;
                for a in alvos {
                    match self.entidade(&a, *alcance, &format!("interação '{id}' em '{a}'")) {
                        Ok(()) => return Ok(()),
                        Err(e) => {
                            if erro.is_none() {
                                erro = Some(e);
                            }
                        }
                    }
                }
                Err(erro.unwrap_or_else(|| (format!("interação '{id}' sem alvo"), None)))
            }
            Fonte::Gatilho { id, .. } => self.regiao(id),
            Fonte::Opcao { .. } | Fonte::ViaObjetivo { .. } | Fonte::Regra { .. } => Ok(()),
        }
    }

    fn fato(&mut self, f: &Fato) -> Result<(), (String, Option<Vec3>)> {
        if let Some(r) = self.cache.get(f) {
            return r.clone();
        }
        if !self.pilha.insert(f.clone()) {
            // Ciclo: quem decide é a análise lógica.
            return Ok(());
        }
        let r = match f {
            Fato::Dentro(r) => self.regiao(r),
            Fato::Perto(e) => self.entidade(e, 2.0, &format!("entidade '{e}'")),
            outro => {
                let mut res: Result<(), (String, Option<Vec3>)> = Ok(());
                // Um objetivo com condição própria: os fatos dela precisam ser alcançáveis
                // (ou algum efeito o conclui).
                let mut alternativas: Vec<Result<(), (String, Option<Vec3>)>> = Vec::new();
                if let Fato::Objetivo(id) = outro
                    && let Some(o) = self.k.objetivo(id).cloned()
                    && !o.fatos.is_empty()
                {
                    let mut r1 = Ok(());
                    for x in &o.fatos {
                        if let Err(e) = self.fato(x) {
                            r1 = Err(e);
                            break;
                        }
                    }
                    alternativas.push(r1);
                }
                let fontes: Vec<Fonte> = self.k.fontes_de(outro).into_iter().cloned().collect();
                for fo in &fontes {
                    alternativas.push(self.fonte(fo));
                }
                if !alternativas.is_empty() && alternativas.iter().all(Result::is_err) {
                    res = alternativas
                        .into_iter()
                        .find(Result::is_err)
                        .unwrap_or(Ok(()));
                }
                res
            }
        };
        self.pilha.remove(f);
        self.cache.insert(f.clone(), r.clone());
        r
    }
}

/// Análise estática combinada (ver o módulo).
pub(crate) fn analisar(
    w: &World<GameRules>,
    nav: &NavWorld,
    fluxo: Option<&FlowField>,
    k: &Conhecimento,
    perfil: &AgentProfile,
    inicio: Vec3,
) -> AnaliseEstatica {
    let logica = game::analyze_world(w);
    let mut out = AnaliseEstatica {
        logica_ok: logica.ok(),
        vitoria_logica: logica.vitoria_alcancavel,
        derrota_logica: logica.derrota_alcancavel,
        ordem_objetivos: logica.ordem_objetivos.clone(),
        problemas: logica.problemas.iter().map(|p| p.to_string()).collect(),
        ..Default::default()
    };
    let mut bloqueados: BTreeMap<String, Bloqueio> = BTreeMap::new();
    for (id, motivo) in &logica.objetivos_bloqueados {
        bloqueados.insert(
            id.clone(),
            Bloqueio {
                objetivo: id.clone(),
                origem: OrigemBloqueio::Logica,
                motivo: motivo.clone(),
                onde: k
                    .dicas_titulo
                    .get(id)
                    .and_then(|es| es.first())
                    .and_then(|e| w.entity_position(e)),
            },
        );
    }
    let mut av = Avaliador {
        w,
        k,
        a: Alcance {
            nav,
            fluxo,
            perfil,
            dim: w.scene.dim,
        },
        cache: BTreeMap::new(),
        pilha: BTreeSet::new(),
        alvos: Vec::new(),
        vistos: BTreeSet::new(),
    };
    if fluxo.is_none() {
        out.bloqueios.push(Bloqueio {
            objetivo: "*".into(),
            origem: OrigemBloqueio::Navegacao,
            motivo: format!(
                "o jogador começa fora do chão navegável em ({:.1}, {:.1}, {:.1})",
                inicio.x, inicio.y, inicio.z
            ),
            onde: Some(inicio),
        });
    }
    // Navegação: objetivo por objetivo, na ordem da cena.
    for o in &k.objetivos {
        if bloqueados.contains_key(&o.id) {
            continue;
        }
        let mut erro = None;
        for f in k.fatos_do_objetivo(&o.id) {
            if let Err(e) = av.fato(&f) {
                erro = Some(e);
                break;
            }
        }
        // Sem condição: o que o conclui precisa ser alcançável.
        if erro.is_none()
            && !o.tem_condicao
            && let Err(e) = av.fato(&Fato::Objetivo(o.id.clone()))
        {
            erro = Some(e);
        }
        if let Some((motivo, onde)) = erro {
            bloqueados.insert(
                o.id.clone(),
                Bloqueio {
                    objetivo: o.id.clone(),
                    origem: OrigemBloqueio::Navegacao,
                    motivo,
                    onde,
                },
            );
        }
    }
    // Dependências: quem depende de um bloqueado também fica bloqueado.
    loop {
        let mut novo = false;
        for ob in &w.game.objetivos {
            if bloqueados.contains_key(&ob.id) {
                continue;
            }
            if let Some(dep) = ob.depende_de.iter().find(|d| bloqueados.contains_key(*d)) {
                let onde = bloqueados.get(dep).and_then(|b| b.onde);
                bloqueados.insert(
                    ob.id.clone(),
                    Bloqueio {
                        objetivo: ob.id.clone(),
                        origem: OrigemBloqueio::Dependencia,
                        motivo: format!("depende de '{dep}', que está bloqueado"),
                        onde,
                    },
                );
                novo = true;
            }
        }
        if !novo {
            break;
        }
    }
    // Finais: alcançáveis se a lógica deixa e se os fatos deles não esbarram num bloqueio.
    let bloqueia_final = |av: &mut Avaliador, fatos: &[Fato]| -> Option<(String, Option<Vec3>)> {
        for f in fatos {
            if let Fato::Objetivo(o) = f
                && let Some(b) = bloqueados.get(o)
            {
                let ob = k.objetivo(o);
                if ob.is_some_and(|x| x.opcional) {
                    continue;
                }
                return Some((format!("precisa do objetivo '{o}': {}", b.motivo), b.onde));
            }
            if let Err(e) = av.fato(f) {
                return Some(e);
            }
        }
        None
    };
    for v in &k.vitorias {
        if !logica.vitorias.contains(&v.id) {
            continue;
        }
        match bloqueia_final(&mut av, &v.fatos) {
            None => out.vitorias.push(v.id.clone()),
            Some((m, onde)) => out.bloqueios.push(Bloqueio {
                objetivo: format!("vitoria:{}", v.id),
                origem: OrigemBloqueio::Navegacao,
                motivo: m,
                onde,
            }),
        }
    }
    for d in &k.derrotas {
        if !logica.derrotas.contains(&d.id) {
            continue;
        }
        if bloqueia_final(&mut av, &d.fatos).is_none() {
            out.derrotas.push(d.id.clone());
        }
    }
    out.vitoria_alcancavel = !out.vitorias.is_empty();
    out.derrota_alcancavel = !out.derrotas.is_empty();
    let mut lista: Vec<Bloqueio> = bloqueados.into_values().collect();
    // Na ordem dos objetivos da cena.
    let ordem: BTreeMap<&str, usize> = w
        .game
        .objetivos
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id.as_str(), i))
        .collect();
    lista.sort_by_key(|b| {
        ordem
            .get(b.objetivo.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });
    lista.extend(std::mem::take(&mut out.bloqueios));
    out.bloqueios = lista;
    out.alvos = std::mem::take(&mut av.alvos);
    out
}
