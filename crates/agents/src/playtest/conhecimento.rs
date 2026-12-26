//! O que o jogador automático sabe da fase sem jogar: lido das regras combinadas do mundo
//! (cena + prefabs + regiões). Liga **fatos** (objetivo concluído, item no inventário, variável
//! mexida, estar dentro de uma região, perto de uma entidade, diálogo iniciado, entidade
//! visível, evento) às **fontes** que os produzem (interações, gatilhos, opções de diálogo,
//! objetivos que ao concluir produzem outros fatos e regras simples), e lista os **perigos**
//! (volumes que ferem, matam ou fazem perder).
//!
//! As condições são lidas pela árvore da linguagem de condições (`game::cond`), não por texto:
//! `inside("player", "saida")` vira o fato "dentro de `saida`", `has("player", "chave")` vira
//! "ter `chave`" e assim por diante. Trechos negados (`not ...`) não viram metas.

use game::Volume;
use game::cond::{Expr, ExprKind, Func};
use game::rules::{Effect, GameRules};
use std::collections::{BTreeMap, BTreeSet};
use world::{Value, World};

/// Fato que o jogador pode fazer acontecer.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Fato {
    /// Objetivo concluído.
    Objetivo(String),
    /// Item no inventário do jogador.
    Item(String),
    /// Variável de jogo alterada.
    Var(String),
    /// Jogador dentro de uma região (gatilho, checkpoint ou entidade com volume).
    Dentro(String),
    /// Jogador perto de uma entidade.
    Perto(String),
    /// Diálogo iniciado.
    Dialogo(String),
    /// Entidade visível (mostrada por efeito).
    Visivel(String),
    /// Evento de jogo emitido.
    Evento(String),
}

/// Onde o jogador age para produzir fatos.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Fonte {
    /// Interação com uma entidade (por id) ou com entidades de uma etiqueta.
    Interacao {
        /// Id da interação.
        id: String,
        /// Alvo por id.
        entidade: Option<String>,
        /// Alvo por etiqueta.
        tag: Option<String>,
        /// Alcance, m.
        alcance: f32,
        /// Pré-condição (com `@ator`).
        condicao: Option<String>,
    },
    /// Entrar num gatilho.
    Gatilho {
        /// Id.
        id: String,
        /// Guarda dos efeitos.
        condicao: Option<String>,
    },
    /// Escolher uma opção de diálogo.
    Opcao {
        /// Diálogo.
        dialogo: String,
        /// Nó.
        no: String,
        /// Texto da opção (casa com a opção visível).
        texto: String,
        /// Condição da opção.
        condicao: Option<String>,
    },
    /// Concluir um objetivo (os efeitos `ao_concluir` dele).
    ViaObjetivo {
        /// Id.
        id: String,
    },
    /// Regra simples (dispara quando a condição fica verdadeira).
    Regra {
        /// Id.
        id: String,
        /// Fatos que a condição pede.
        requisitos: Vec<Fato>,
    },
}

impl Fonte {
    /// Pré-condição em texto, se houver.
    pub(crate) fn condicao(&self) -> Option<&str> {
        match self {
            Fonte::Interacao { condicao, .. }
            | Fonte::Gatilho { condicao, .. }
            | Fonte::Opcao { condicao, .. } => condicao.as_deref(),
            Fonte::ViaObjetivo { .. } | Fonte::Regra { .. } => None,
        }
    }
}

/// Volume perigoso (fere, mata ou faz perder quem entra).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Perigo {
    /// Gatilho de origem.
    pub id: String,
    /// Volume.
    pub volume: Volume,
    /// Por que é perigoso.
    pub motivo: String,
}

/// Objetivo lido das regras.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InfoObjetivo {
    /// Id.
    pub id: String,
    /// Título.
    pub titulo: String,
    /// Opcional.
    pub opcional: bool,
    /// Fatos que a condição de conclusão pede.
    pub fatos: Vec<Fato>,
    /// Tem condição de conclusão.
    pub tem_condicao: bool,
}

/// Condição de vitória ou derrota lida das regras.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct InfoFinal {
    /// Id.
    pub id: String,
    /// Título.
    pub titulo: String,
    /// Fatos das condições.
    pub fatos: Vec<Fato>,
}

/// Conhecimento da fase (ver o módulo).
#[derive(Clone, Debug, Default)]
pub(crate) struct Conhecimento {
    /// Id do jogador.
    pub jogador: String,
    /// Fontes e o que cada uma produz, em ordem estável.
    pub fontes: Vec<(Fonte, Vec<Fato>)>,
    /// Perigos.
    pub perigos: Vec<Perigo>,
    /// Objetivos, na ordem da cena.
    pub objetivos: Vec<InfoObjetivo>,
    /// Vitórias.
    pub vitorias: Vec<InfoFinal>,
    /// Derrotas.
    pub derrotas: Vec<InfoFinal>,
    /// Entidades citadas no título de cada objetivo (dica quando nada o conclui).
    pub dicas_titulo: BTreeMap<String, Vec<String>>,
}

fn sem_barra(s: &str) -> &str {
    s.strip_prefix('/').unwrap_or(s)
}

/// O nome se refere ao jogador (id, `@jogador`, `@ator`).
pub(crate) fn eh_jogador(nome: &str, jogador: &str) -> bool {
    let n = sem_barra(nome);
    n == jogador || n == "@jogador" || n == "@ator"
}

fn texto_lit(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Lit(Value::Text(t)) => Some(t.as_str()),
        _ => None,
    }
}

/// Fatos pedidos por uma condição (vazio se não compila ou não pede nada que o jogador faça).
pub(crate) fn fatos_da_condicao(texto: &str, jogador: &str, objetivos: &[String]) -> Vec<Fato> {
    let Ok(c) = game::compile(texto) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    coletar(&c.expr, jogador, objetivos, &mut out);
    let mut vistos = BTreeSet::new();
    out.retain(|f| vistos.insert(f.clone()));
    out
}

fn coletar(e: &Expr, jogador: &str, objetivos: &[String], out: &mut Vec<Fato>) {
    match &e.kind {
        ExprKind::Lit(_) => {}
        ExprKind::Campo { base, .. } => coletar(base, jogador, objetivos, out),
        ExprKind::Unario { op, arg } => {
            // Trechos negados não viram metas (o jogador não precisa "fazer" uma negação).
            if !matches!(op, game::cond::OpUnario::Not) {
                coletar(arg, jogador, objetivos, out);
            }
        }
        ExprKind::Binario { a, b, .. } => {
            coletar(a, jogador, objetivos, out);
            coletar(b, jogador, objetivos, out);
        }
        ExprKind::Chamada { func, args } => {
            let a0 = args.first().and_then(texto_lit);
            let a1 = args.get(1).and_then(texto_lit);
            match func {
                Func::Inside => {
                    if let (Some(ent), Some(reg)) = (a0, a1)
                        && eh_jogador(ent, jogador)
                    {
                        out.push(Fato::Dentro(sem_barra(reg).to_string()));
                    }
                }
                Func::Has | Func::Quantity => {
                    if let (Some(ent), Some(item)) = (a0, a1)
                        && eh_jogador(ent, jogador)
                    {
                        out.push(Fato::Item(item.to_string()));
                    }
                }
                Func::Distance => {
                    if let (Some(x), Some(y)) = (a0, a1) {
                        if eh_jogador(x, jogador) && !eh_jogador(y, jogador) {
                            out.push(Fato::Perto(sem_barra(y).to_string()));
                        } else if eh_jogador(y, jogador) && !eh_jogador(x, jogador) {
                            out.push(Fato::Perto(sem_barra(x).to_string()));
                        }
                    }
                }
                Func::Var => {
                    if let Some(n) = a0 {
                        out.push(Fato::Var(n.to_string()));
                    }
                }
                Func::Objective => {
                    if let Some(n) = a0 {
                        out.push(Fato::Objetivo(sem_barra(n).to_string()));
                    }
                }
                Func::ObjectivesDone => {
                    out.extend(objetivos.iter().map(|o| Fato::Objetivo(o.clone())));
                }
                Func::Event => {
                    if let Some(n) = a0 {
                        out.push(Fato::Evento(n.to_string()));
                    }
                }
                _ => {
                    for a in args {
                        coletar(a, jogador, objetivos, out);
                    }
                }
            }
        }
    }
}

/// Fatos produzidos por uma lista de efeitos (inclusive aninhados).
pub(crate) fn fatos_dos_efeitos(efeitos: &[Effect], jogador: &str) -> Vec<Fato> {
    let mut out = Vec::new();
    for e in efeitos {
        e.walk(&mut |x| match x {
            Effect::DarItem { entidade, item, .. } if eh_jogador(entidade, jogador) => {
                out.push(Fato::Item(item.clone()));
            }
            Effect::DefinirVar { nome, .. } | Effect::SomarVar { nome, .. } => {
                out.push(Fato::Var(nome.clone()));
            }
            Effect::ConcluirObjetivo { id } => out.push(Fato::Objetivo(sem_barra(id).into())),
            Effect::IniciarDialogo { id } => out.push(Fato::Dialogo(sem_barra(id).into())),
            Effect::Mostrar { entidade } => out.push(Fato::Visivel(sem_barra(entidade).into())),
            Effect::Evento { tipo, .. } => {
                out.push(Fato::Evento(tipo.clone()));
                if !tipo.contains('.') {
                    out.push(Fato::Evento(format!("game.{tipo}")));
                }
            }
            _ => {}
        });
    }
    let mut vistos = BTreeSet::new();
    out.retain(|f| vistos.insert(f.clone()));
    out
}

/// Motivo de perigo de uma lista de efeitos (dano, morte ou derrota em quem entra).
fn perigo_dos_efeitos(efeitos: &[Effect]) -> Option<String> {
    let mut motivo = None;
    for e in efeitos {
        e.walk(&mut |x| {
            let m = match x {
                Effect::Matar { entidade } if entidade.starts_with('@') => Some("mata".to_string()),
                Effect::Dano {
                    entidade,
                    quantidade,
                } if entidade.starts_with('@') => Some(format!("fere ({quantidade})")),
                Effect::Perder { motivo, .. } => Some(format!("derrota ({motivo})")),
                _ => None,
            };
            if motivo.is_none() {
                motivo = m;
            }
        });
    }
    motivo
}

fn palavras(t: &str) -> Vec<String> {
    t.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_string)
        .collect()
}

impl Conhecimento {
    /// Lê as regras combinadas do mundo.
    pub(crate) fn do_mundo(w: &World<GameRules>, jogador: &str) -> Self {
        let regras = &w.game;
        let obrigatorios: Vec<String> = regras
            .objetivos
            .iter()
            .filter(|o| !o.opcional)
            .map(|o| o.id.clone())
            .collect();
        let mut fontes: Vec<(Fonte, Vec<Fato>)> = Vec::new();
        for i in &regras.interacoes {
            fontes.push((
                Fonte::Interacao {
                    id: i.id.clone(),
                    entidade: i.entidade.as_deref().map(|e| sem_barra(e).to_string()),
                    tag: i.tag.clone(),
                    alcance: i.alcance.max(0.3),
                    condicao: i.condicao.clone(),
                },
                fatos_dos_efeitos(&i.efeitos, jogador),
            ));
        }
        let mut perigos = Vec::new();
        for g in game::regiao::todos_gatilhos(w) {
            let mut efeitos = g.ao_entrar.clone();
            if let Some(p) = &g.ao_permanecer {
                efeitos.extend(p.efeitos.iter().cloned());
            }
            efeitos.extend(g.ao_condicao.iter().cloned());
            if let Some(m) = perigo_dos_efeitos(&efeitos)
                && let Some(v) = game::regiao::volume_atual(w, &g)
            {
                perigos.push(Perigo {
                    id: g.id.clone(),
                    volume: v,
                    motivo: m,
                });
            }
            let mut fatos = fatos_dos_efeitos(&efeitos, jogador);
            fatos.insert(0, Fato::Dentro(g.id.clone()));
            fontes.push((
                Fonte::Gatilho {
                    id: g.id.clone(),
                    condicao: g.se.clone(),
                },
                fatos,
            ));
        }
        for d in &regras.dialogos {
            for no in &d.nos {
                for o in &no.opcoes {
                    let mut efeitos = o.efeitos.clone();
                    if let Some(p) = o.proximo.as_deref().and_then(|p| d.no(p)) {
                        efeitos.extend(p.efeitos.iter().cloned());
                    }
                    efeitos.extend(d.ao_terminar.iter().cloned());
                    fontes.push((
                        Fonte::Opcao {
                            dialogo: d.id.clone(),
                            no: no.id.clone(),
                            texto: o.texto.clone(),
                            condicao: o.condicao.clone(),
                        },
                        fatos_dos_efeitos(&efeitos, jogador),
                    ));
                }
            }
        }
        for o in &regras.objetivos {
            let fatos = fatos_dos_efeitos(&o.ao_concluir, jogador);
            if !fatos.is_empty() {
                fontes.push((Fonte::ViaObjetivo { id: o.id.clone() }, fatos));
            }
        }
        for r in &regras.regras {
            let requisitos = r
                .quando
                .as_deref()
                .map(|q| fatos_da_condicao(q, jogador, &obrigatorios))
                .unwrap_or_default();
            let fatos = fatos_dos_efeitos(&r.efeitos, jogador);
            if !fatos.is_empty() {
                fontes.push((
                    Fonte::Regra {
                        id: r.id.clone(),
                        requisitos,
                    },
                    fatos,
                ));
            }
        }
        let objetivos = regras
            .objetivos
            .iter()
            .map(|o| InfoObjetivo {
                id: o.id.clone(),
                titulo: o.titulo.clone(),
                opcional: o.opcional,
                fatos: o
                    .concluir
                    .as_deref()
                    .map(|c| fatos_da_condicao(c, jogador, &obrigatorios))
                    .unwrap_or_default(),
                tem_condicao: o.concluir.is_some(),
            })
            .collect();
        let finais = |lista: &[game::Final]| -> Vec<InfoFinal> {
            lista
                .iter()
                .map(|f| {
                    let mut fatos = Vec::new();
                    for c in &f.condicoes {
                        for x in fatos_da_condicao(c, jogador, &obrigatorios) {
                            if !fatos.contains(&x) {
                                fatos.push(x);
                            }
                        }
                    }
                    InfoFinal {
                        id: f.id.clone(),
                        titulo: f.titulo.clone(),
                        fatos,
                    }
                })
                .collect()
        };
        let vitorias = finais(&regras.vitoria);
        let derrotas = finais(&regras.derrota);
        // Derrotas que pedem estar numa região também são perigos.
        for d in &derrotas {
            for f in &d.fatos {
                if let Fato::Dentro(r) = f
                    && let Some(game::regiao::Regiao::Volume(v)) =
                        game::regiao::resolver_regiao(w, r)
                    && !perigos.iter().any(|p| p.id == *r)
                {
                    perigos.push(Perigo {
                        id: r.clone(),
                        volume: v,
                        motivo: format!("derrota '{}'", d.id),
                    });
                }
            }
        }
        // Dicas pelo título: entidades cujo id ou nome aparece no título do objetivo.
        let mut dicas_titulo = BTreeMap::new();
        for o in &regras.objetivos {
            let ws = palavras(&format!("{} {}", o.titulo, o.descricao));
            let candidatas: Vec<&world::LiveEntity> = w
                .entities
                .values()
                .filter(|e| e.id != jogador && (e.tipo == "marcador" || e.tipo == "corpo"))
                .collect();
            // Pelo id primeiro ("Abra a porta" → `porta`); pelo nome só se nenhum id casar.
            let mut ents: Vec<String> = candidatas
                .iter()
                .filter(|e| {
                    let id = e.id.rsplit('/').next().unwrap_or(&e.id).to_lowercase();
                    ws.contains(&id)
                })
                .map(|e| e.id.clone())
                .collect();
            if ents.is_empty() {
                ents = candidatas
                    .iter()
                    .filter(|e| palavras(&e.nome).iter().any(|n| ws.contains(n)))
                    .map(|e| e.id.clone())
                    .collect();
            }
            ents.sort();
            if !ents.is_empty() {
                dicas_titulo.insert(o.id.clone(), ents);
            }
        }
        Self {
            jogador: jogador.to_string(),
            fontes,
            perigos,
            objetivos,
            vitorias,
            derrotas,
            dicas_titulo,
        }
    }

    /// Objetivo pelo id.
    pub(crate) fn objetivo(&self, id: &str) -> Option<&InfoObjetivo> {
        self.objetivos.iter().find(|o| o.id == id)
    }

    /// Fontes que produzem o fato, em ordem estável.
    pub(crate) fn fontes_de(&self, f: &Fato) -> Vec<&Fonte> {
        self.fontes
            .iter()
            .filter(|(_, fs)| fs.contains(f))
            .map(|(x, _)| x)
            .collect()
    }

    /// Fatos que uma fonte produz.
    pub(crate) fn produz(&self, fonte: &Fonte) -> &[Fato] {
        self.fontes
            .iter()
            .find(|(x, _)| x == fonte)
            .map(|(_, f)| f.as_slice())
            .unwrap_or(&[])
    }

    /// Fatos que a pré-condição de uma fonte pede.
    pub(crate) fn requisitos(&self, fonte: &Fonte) -> Vec<Fato> {
        let obrigatorios: Vec<String> = self
            .objetivos
            .iter()
            .filter(|o| !o.opcional)
            .map(|o| o.id.clone())
            .collect();
        match fonte {
            Fonte::Regra { requisitos, .. } => requisitos.clone(),
            Fonte::ViaObjetivo { id } => vec![Fato::Objetivo(id.clone())],
            Fonte::Opcao {
                dialogo, condicao, ..
            } => {
                let mut v = vec![Fato::Dialogo(dialogo.clone())];
                if let Some(c) = condicao {
                    v.extend(fatos_da_condicao(c, &self.jogador, &obrigatorios));
                }
                v
            }
            _ => fonte
                .condicao()
                .map(|c| fatos_da_condicao(c, &self.jogador, &obrigatorios))
                .unwrap_or_default(),
        }
    }

    /// Fatos que um objetivo pede (a condição dele, ou "concluir o objetivo" quando só um
    /// efeito o conclui).
    pub(crate) fn fatos_do_objetivo(&self, id: &str) -> Vec<Fato> {
        match self.objetivo(id) {
            Some(o) if !o.fatos.is_empty() => o.fatos.clone(),
            _ => vec![Fato::Objetivo(id.to_string())],
        }
    }
}
