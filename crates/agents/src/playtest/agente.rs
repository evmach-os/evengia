//! Jogador automático por objetivos.
//!
//! A cada decisão (algumas vezes por segundo de jogo) o agente:
//!
//! 1. responde ao diálogo ativo (escolhe a opção que produz o que falta; o curioso prefere as
//!    que ainda não tentou, o aleatório sorteia);
//! 2. lê os objetivos ativos e, pelo [`Conhecimento`], transforma o que falta em metas
//!    concretas: ir até uma região ou entidade, interagir com um alvo (pegar item, abrir,
//!    falar), recursivamente para as pré-condições (para abrir a porta, antes pegar a chave);
//! 3. escolhe uma meta conforme a [`Estrategia`] e anda até ela por um caminho do `nav` (perfil
//!    do teste), mandando as ações nomeadas `andar` (eixo 2D), `pular` e `interagir` — as
//!    mesmas do jogador humano, gravadas no replay;
//! 4. sem metas (ou com todas inalcançáveis), explora pontos alcançáveis ainda não visitados;
//!    o direto, o curioso e o aleatório também tentam ir em linha reta até um alvo sem caminho
//!    (é assim que se descobre uma água funda que mata), o cauteloso não, e evita os volumes
//!    perigosos; o imprudente vai de propósito aos volumes perigosos (prova as derrotas por
//!    perigo e por mortes) e o passivo não faz nada (prova a derrota por tempo).
//!
//! Tudo que é sorteado sai de um `DetRng` com a semente da partida: a mesma semente dá a mesma
//! partida.

use super::Estrategia;
use super::conhecimento::{Fato, Fonte};
use super::estatico::amostras_regiao;
use super::mundo::{Base, pes};
use game::runtime::DialogView;
use game::{GameRules, JogoNoMundo, StatusObjetivo, comandos};
use nav::{AgentProfile, Movimento};
use sim_core::{DetRng, Dim, Vec2, Vec3};
use std::collections::{BTreeMap, BTreeSet};
use world::{InputEvent, Value, ValueMap, World, WorldEvent};

/// Distância de chegada a um ponto do caminho, m.
const CHEGADA: f32 = 0.35;
/// Tempo máximo numa meta antes de desistir dela, s.
const META_MAX_S: f64 = 40.0;
/// Falhas numa meta até descartá-la nesta partida.
const FALHAS_MAX: u32 = 3;

/// Meta do momento.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Meta {
    /// Ir até um ponto (ou entrar numa região).
    Ir {
        /// Identidade da meta (para contar falhas).
        chave: String,
        /// Destino.
        destino: Vec3,
        /// Raio de chegada (sem região).
        raio: f32,
        /// Região a entrar.
        regiao: Option<String>,
        /// Interagir com o que estiver mais perto ao chegar (dica pelo título do objetivo).
        interagir: bool,
    },
    /// Chegar ao alcance de um alvo e interagir.
    Interagir {
        /// Identidade da meta.
        chave: String,
        /// Interação.
        interacao: String,
        /// Entidade alvo.
        alvo: String,
        /// Alcance usado, m.
        raio: f32,
    },
    /// Explorar um ponto.
    Explorar {
        /// Identidade.
        chave: String,
        /// Destino.
        destino: Vec3,
    },
    /// Esperar até o instante dado.
    Esperar {
        /// Instante, s.
        ate: f64,
    },
}

impl Meta {
    fn chave(&self) -> &str {
        match self {
            Meta::Ir { chave, .. }
            | Meta::Interagir { chave, .. }
            | Meta::Explorar { chave, .. } => chave,
            Meta::Esperar { .. } => "esperar",
        }
    }
}

/// Meta candidata com prioridade (menor = antes) e destino.
#[derive(Clone, Debug)]
struct Candidato {
    meta: Meta,
    prioridade: u32,
    destino: Vec3,
}

/// Agente de uma partida.
pub(crate) struct Agente<'a> {
    base: &'a Base,
    estrategia: Estrategia,
    rng: DetRng,
    perfil: AgentProfile,
    periodo_s: f64,
    meta: Option<Meta>,
    meta_desde: f64,
    caminho: Vec<Vec3>,
    movimentos: Vec<Movimento>,
    k: usize,
    falhas: BTreeMap<String, u32>,
    descartadas: BTreeSet<String>,
    visitados: BTreeSet<(i32, i32)>,
    opcoes: BTreeMap<String, u32>,
    dialogos_vistos: BTreeSet<String>,
    eventos_vistos: BTreeSet<String>,
    status: BTreeMap<String, StatusObjetivo>,
    ref_pos: Vec3,
    ref_t: f64,
    travado_s: f64,
    deslocamento_y: f32,
    ultimo_eixo: Vec2,
    pulando: bool,
    proximo_plano: f64,
    diretas: u32,
    rumo: Vec3,
}

fn dist_plano(a: Vec3, b: Vec3, dim: Dim) -> f32 {
    if dim == Dim::D3 {
        Vec2::new(a.x - b.x, a.z - b.z).length()
    } else {
        Vec2::new(a.x - b.x, a.y - b.y).length()
    }
}

/// Ação `interagir` com interação e alvo explícitos (sem eles, a mais próxima disponível).
pub(crate) fn acao_interagir(jogador: &str, interacao: Option<(&str, &str)>) -> InputEvent {
    let mut params = ValueMap::new();
    if let Some((i, a)) = interacao {
        params.insert("interacao".into(), Value::Text(i.to_string()));
        params.insert("alvo".into(), Value::Text(a.to_string()));
    }
    InputEvent::Acao {
        entidade: jogador.to_string(),
        acao: "interagir".into(),
        valor: 1.0,
        eixo: Vec2::ZERO,
        params,
    }
}

impl<'a> Agente<'a> {
    /// Agente novo para uma partida.
    pub(crate) fn new(base: &'a Base, estrategia: Estrategia, seed: u64, periodo_s: f64) -> Self {
        let mut perfil = base.perfil.clone();
        if estrategia == Estrategia::Cauteloso {
            perfil.profundidade_vau *= 0.5;
            perfil.tolerancia_calor *= 0.5;
            perfil.nome = format!("{} (cauteloso)", perfil.nome);
        }
        let deslocamento_y = base.inicio.y - pes(&base.nav, base.inicio).y;
        Self {
            base,
            estrategia,
            rng: DetRng::new(seed),
            perfil,
            periodo_s,
            meta: None,
            meta_desde: 0.0,
            caminho: Vec::new(),
            movimentos: Vec::new(),
            k: 0,
            falhas: BTreeMap::new(),
            descartadas: BTreeSet::new(),
            visitados: BTreeSet::new(),
            opcoes: BTreeMap::new(),
            dialogos_vistos: BTreeSet::new(),
            eventos_vistos: BTreeSet::new(),
            status: BTreeMap::new(),
            ref_pos: base.inicio,
            ref_t: 0.0,
            travado_s: 0.0,
            deslocamento_y,
            ultimo_eixo: Vec2::ZERO,
            pulando: false,
            proximo_plano: 0.0,
            diretas: 0,
            rumo: Vec3::NEG_Z,
        }
    }

    /// Meta atual em texto (para depuração e relatórios).
    pub(crate) fn meta_atual(&self) -> Option<String> {
        self.meta.as_ref().map(|m| m.chave().to_string())
    }

    /// Recebe os eventos do passo.
    pub(crate) fn observar(&mut self, eventos: &[WorldEvent]) {
        for e in eventos {
            if e.tipo.starts_with("physics.") || e.tipo.starts_with("climate.") {
                continue;
            }
            if e.tipo == "dialog.start" {
                let d = e
                    .dados
                    .get("dialogo")
                    .and_then(Value::as_str)
                    .unwrap_or(&e.origem)
                    .to_string();
                self.dialogos_vistos.insert(d);
            }
            if !self.eventos_vistos.contains(&e.tipo) {
                self.eventos_vistos.insert(e.tipo.clone());
            }
        }
    }

    /// O jogador morreu: a meta atual conta como perigosa.
    pub(crate) fn morreu(&mut self) {
        if let Some(m) = self.meta.take()
            && self.estrategia != Estrategia::Imprudente
        {
            let c = m.chave().to_string();
            self.falhar(&c);
            self.falhar(&c);
        }
        self.caminho.clear();
        self.ultimo_eixo = Vec2::ONE; // força o "parar" na próxima decisão
    }

    fn falhar(&mut self, chave: &str) {
        let n = self.falhas.entry(chave.to_string()).or_default();
        *n += 1;
        if *n >= FALHAS_MAX {
            self.descartadas.insert(chave.to_string());
        }
    }

    fn celula_visita(&self, p: Vec3) -> (i32, i32) {
        let v = if self.base.dim == Dim::D3 { p.z } else { p.y };
        ((p.x / 2.0).floor() as i32, (v / 2.0).floor() as i32)
    }

    fn andar(&mut self, eixo: Vec2) -> Vec<InputEvent> {
        if (eixo - self.ultimo_eixo).length() < 0.04 {
            return Vec::new();
        }
        self.ultimo_eixo = eixo;
        vec![InputEvent::Acao {
            entidade: self.base.jogador.clone(),
            acao: "andar".into(),
            valor: eixo.length().min(1.0),
            eixo,
            params: ValueMap::new(),
        }]
    }

    fn parar(&mut self) -> Vec<InputEvent> {
        let mut v = self.andar(Vec2::ZERO);
        if self.pulando {
            self.pulando = false;
            v.push(InputEvent::action(&self.base.jogador, "pular", 0.0));
        }
        v
    }

    /// Decide as entradas deste momento.
    pub(crate) fn decidir(&mut self, w: &World<GameRules>, t: f64) -> Vec<InputEvent> {
        let j = self.base.jogador.clone();
        let vivo = w.entities.get(&j).is_some_and(|e| e.vivo);
        let Some(pos) = w.entity_position(&j) else {
            return self.parar();
        };
        if !vivo {
            self.meta = None;
            return self.parar();
        }
        let cel = self.celula_visita(pos);
        self.visitados.insert(cel);
        if let Some(d) = w.dialog() {
            let mut v = self.parar();
            if d.aguardando_escolha && !d.opcoes.is_empty() {
                self.status = w
                    .objectives()
                    .into_iter()
                    .map(|o| (o.id, o.status))
                    .collect();
                let i = self.escolher_opcao(w, &d);
                v.push(comandos::escolher(i));
                self.meta = None;
            }
            return v;
        }
        if self.estrategia == Estrategia::Passivo {
            return self.parar();
        }
        self.status = w
            .objectives()
            .into_iter()
            .map(|o| (o.id, o.status))
            .collect();
        self.checar_progresso(pos, t);
        if let Some(m) = self.meta.clone() {
            if t - self.meta_desde > META_MAX_S {
                self.falhar(m.chave());
                self.meta = None;
            } else if let Some(mut v) = self.cumprida(&m, w, pos, t) {
                self.meta = None;
                if !v.is_empty() {
                    let mut p = self.parar();
                    p.append(&mut v);
                    return p;
                }
            }
        }
        if self.meta.is_none() || t >= self.proximo_plano {
            self.planejar(w, pos, t);
        }
        match self.meta.clone() {
            None | Some(Meta::Esperar { .. }) => self.parar(),
            Some(Meta::Interagir {
                chave,
                interacao,
                alvo,
                raio,
            }) => match w.entity_position(&alvo) {
                None => {
                    self.falhar(&chave);
                    self.meta = None;
                    self.parar()
                }
                Some(pa) if dist_plano(pos, pa, self.base.dim) <= raio => {
                    let mut v = self.parar();
                    v.push(acao_interagir(&j, Some((&interacao, &alvo))));
                    self.falhar(&chave);
                    self.meta = Some(Meta::Esperar { ate: t + 0.3 });
                    self.meta_desde = t;
                    v
                }
                Some(pa) => self.mover(w, pos, pa),
            },
            Some(Meta::Ir { destino, .. }) | Some(Meta::Explorar { destino, .. }) => {
                self.mover(w, pos, destino)
            }
        }
    }

    /// Meta cumprida? Devolve as entradas a mandar ao cumprir (vazio = nada).
    fn cumprida(
        &mut self,
        m: &Meta,
        w: &World<GameRules>,
        pos: Vec3,
        t: f64,
    ) -> Option<Vec<InputEvent>> {
        let dim = self.base.dim;
        match m {
            Meta::Esperar { ate } => (t >= *ate).then(Vec::new),
            Meta::Explorar { destino, .. } => {
                (dist_plano(pos, *destino, dim) <= 0.8).then(Vec::new)
            }
            Meta::Ir {
                destino,
                raio,
                regiao,
                interagir,
                chave,
            } => {
                let chegou = match regiao {
                    Some(r) => w
                        .evaluate(&format!("inside(\"{}\", \"{r}\")", self.base.jogador))
                        .map(|v| v.truthy())
                        .unwrap_or(false),
                    None => dist_plano(pos, *destino, dim) <= *raio,
                };
                if !chegou {
                    return None;
                }
                if *interagir {
                    let c = chave.clone();
                    self.falhar(&c);
                    return Some(vec![acao_interagir(&self.base.jogador, None)]);
                }
                Some(Vec::new())
            }
            Meta::Interagir { .. } => None,
        }
    }

    fn checar_progresso(&mut self, pos: Vec3, t: f64) {
        if t - self.ref_t < 1.0 {
            return;
        }
        let movido = dist_plano(pos, self.ref_pos, self.base.dim);
        let tentando = matches!(
            self.meta,
            Some(Meta::Ir { .. } | Meta::Interagir { .. } | Meta::Explorar { .. })
        ) && self.ultimo_eixo != Vec2::ZERO;
        if tentando && movido < 0.25 {
            self.travado_s += t - self.ref_t;
        } else {
            self.travado_s = 0.0;
        }
        self.ref_pos = pos;
        self.ref_t = t;
        if self.travado_s >= 2.0 {
            if let Some(m) = self.meta.take() {
                let c = m.chave().to_string();
                self.falhar(&c);
            }
            self.travado_s = 0.0;
        }
    }

    // ---------------------------------------------------------------------------------------
    // Fatos
    // ---------------------------------------------------------------------------------------

    fn satisfeito(&self, w: &World<GameRules>, f: &Fato) -> bool {
        let j = &self.base.jogador;
        match f {
            Fato::Objetivo(id) => self.status.get(id) == Some(&StatusObjetivo::Done),
            Fato::Item(i) => w
                .inventory(j)
                .iter()
                .any(|p| p.item == *i && p.quantidade > 0),
            Fato::Var(n) => w.vars.get(n) != self.base.vars_iniciais.get(n),
            Fato::Dentro(r) => w
                .evaluate(&format!("inside(\"{j}\", \"{r}\")"))
                .map(|v| v.truthy())
                .unwrap_or(false),
            Fato::Perto(e) => match (w.entity_position(j), w.entity_position(e)) {
                (Some(a), Some(b)) => dist_plano(a, b, self.base.dim) < 2.0,
                _ => false,
            },
            Fato::Dialogo(d) => self.dialogos_vistos.contains(d),
            Fato::Visivel(e) => w.entities.contains_key(e),
            Fato::Evento(t) => self.eventos_vistos.contains(t),
        }
    }

    /// O que falta, em ordem de prioridade (objetivos obrigatórios ativos primeiro).
    fn necessidades(&self, w: &World<GameRules>) -> Vec<(u32, String, Vec<Fato>)> {
        let k = &self.base.conhecimento;
        let mut obrig = Vec::new();
        let mut opc = Vec::new();
        for o in &k.objetivos {
            if self.status.get(&o.id) != Some(&StatusObjetivo::Active) {
                continue;
            }
            if o.opcional {
                opc.push(o.id.clone());
            } else {
                obrig.push(o.id.clone());
            }
        }
        // O curioso faz os opcionais antes (cobre os caminhos laterais); os outros só quando
        // não sobra obrigatório.
        let ordem: Vec<String> = if self.estrategia == Estrategia::Curioso {
            opc.iter().chain(obrig.iter()).cloned().collect()
        } else if obrig.is_empty() {
            opc
        } else {
            obrig.clone()
        };
        let mut out = Vec::new();
        for (i, id) in ordem.iter().enumerate() {
            let mut fatos: Vec<Fato> = k
                .fatos_do_objetivo(id)
                .into_iter()
                .filter(|f| !self.satisfeito(w, f))
                .collect();
            if fatos.is_empty() {
                fatos.push(Fato::Objetivo(id.clone()));
            }
            out.push((i as u32 * 10, id.clone(), fatos));
        }
        if obrig.is_empty() {
            for v in &k.vitorias {
                let fatos: Vec<Fato> = v
                    .fatos
                    .iter()
                    .filter(|f| !self.satisfeito(w, f))
                    .cloned()
                    .collect();
                if !fatos.is_empty() {
                    out.push((500, format!("vitoria:{}", v.id), fatos));
                }
            }
        }
        out
    }

    fn ponto_regiao(&self, w: &World<GameRules>, r: &str) -> Option<Vec3> {
        let reg = game::regiao::resolver_regiao(w, r)?;
        let pts = amostras_regiao(&reg, self.base.dim);
        Some(
            pts.iter()
                .copied()
                .find(|p| self.base.alcancavel(*p))
                .unwrap_or_else(|| reg.centro()),
        )
    }

    fn metas_fonte(&self, w: &World<GameRules>, f: &Fonte, prio: u32, out: &mut Vec<Candidato>) {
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
                        w.entities
                            .values()
                            .filter(|e| e.tags.contains(t) && e.id != self.base.jogador)
                            .map(|e| e.id.clone()),
                    );
                }
                for a in alvos {
                    let Some(p) = w.entity_position(&a) else {
                        continue;
                    };
                    if !w.entities.get(&a).is_some_and(|e| e.vivo) {
                        continue;
                    }
                    out.push(Candidato {
                        meta: Meta::Interagir {
                            chave: format!("interagir:{id}:{a}"),
                            interacao: id.clone(),
                            alvo: a.clone(),
                            raio: (alcance * 0.85).max(0.3),
                        },
                        prioridade: prio,
                        destino: p,
                    });
                }
            }
            Fonte::Gatilho { id, .. } => {
                if let Some(p) = self.ponto_regiao(w, id) {
                    out.push(Candidato {
                        meta: Meta::Ir {
                            chave: format!("dentro:{id}"),
                            destino: p,
                            raio: 0.3,
                            regiao: Some(id.clone()),
                            interagir: false,
                        },
                        prioridade: prio,
                        destino: p,
                    });
                }
            }
            Fonte::Opcao { .. } | Fonte::ViaObjetivo { .. } | Fonte::Regra { .. } => {}
        }
    }

    fn metas_para(
        &self,
        w: &World<GameRules>,
        f: &Fato,
        prio: u32,
        prof: u32,
        visit: &mut BTreeSet<Fato>,
        out: &mut Vec<Candidato>,
    ) {
        if prof > 5 || !visit.insert(f.clone()) {
            return;
        }
        if prof > 0 && self.satisfeito(w, f) {
            return;
        }
        let k = &self.base.conhecimento;
        match f {
            Fato::Dentro(r) => {
                if let Some(p) = self.ponto_regiao(w, r) {
                    out.push(Candidato {
                        meta: Meta::Ir {
                            chave: format!("dentro:{r}"),
                            destino: p,
                            raio: 0.3,
                            regiao: Some(r.clone()),
                            interagir: false,
                        },
                        prioridade: prio,
                        destino: p,
                    });
                }
            }
            Fato::Perto(e) => {
                if let Some(p) = w.entity_position(e) {
                    out.push(Candidato {
                        meta: Meta::Ir {
                            chave: format!("perto:{e}"),
                            destino: p,
                            raio: 1.5,
                            regiao: None,
                            interagir: false,
                        },
                        prioridade: prio,
                        destino: p,
                    });
                }
            }
            outro => {
                if let Fato::Objetivo(id) = outro {
                    if self.status.get(id) == Some(&StatusObjetivo::Locked)
                        && let Some(ob) = w.game.objetivo(id)
                    {
                        for d in &ob.depende_de {
                            if self.status.get(d) != Some(&StatusObjetivo::Done) {
                                self.metas_para(
                                    w,
                                    &Fato::Objetivo(d.clone()),
                                    prio,
                                    prof + 1,
                                    visit,
                                    out,
                                );
                            }
                        }
                    }
                    if let Some(o) = k.objetivo(id) {
                        for x in &o.fatos {
                            if !self.satisfeito(w, x) {
                                self.metas_para(w, x, prio, prof + 1, visit, out);
                            }
                        }
                    }
                }
                let fontes: Vec<Fonte> = k.fontes_de(outro).into_iter().cloned().collect();
                for fonte in fontes {
                    let reqs: Vec<Fato> = k
                        .requisitos(&fonte)
                        .into_iter()
                        .filter(|r| !matches!(r, Fato::Dialogo(_)) && !self.satisfeito(w, r))
                        .collect();
                    if let Fonte::Opcao { dialogo, .. } = &fonte {
                        // O diálogo precisa (re)começar: planeja quem o inicia.
                        let ativo = w.dialog().is_some_and(|d| d.dialogo == *dialogo);
                        if !ativo {
                            for s in k.fontes_de(&Fato::Dialogo(dialogo.clone())) {
                                let rs: Vec<Fato> = k
                                    .requisitos(s)
                                    .into_iter()
                                    .filter(|r| !self.satisfeito(w, r))
                                    .collect();
                                if rs.is_empty() {
                                    self.metas_fonte(w, s, prio + 1, out);
                                } else {
                                    for r in rs {
                                        self.metas_para(w, &r, prio + 1, prof + 1, visit, out);
                                    }
                                }
                            }
                        }
                        for r in reqs {
                            self.metas_para(w, &r, prio + 1, prof + 1, visit, out);
                        }
                        continue;
                    }
                    if reqs.is_empty() {
                        self.metas_fonte(w, &fonte, prio, out);
                    } else {
                        for r in reqs {
                            self.metas_para(w, &r, prio + 1, prof + 1, visit, out);
                        }
                    }
                }
            }
        }
    }

    fn candidatos(&self, w: &World<GameRules>) -> Vec<Candidato> {
        let mut out = Vec::new();
        for (prio, objetivo, fatos) in self.necessidades(w) {
            let antes = out.len();
            let mut visit = BTreeSet::new();
            for f in &fatos {
                self.metas_para(w, f, prio, 0, &mut visit, &mut out);
            }
            let validos = out[antes..]
                .iter()
                .filter(|c| !self.descartadas.contains(c.meta.chave()))
                .count();
            if validos == 0
                && let Some(es) = self.base.conhecimento.dicas_titulo.get(&objetivo)
            {
                for e in es {
                    if let Some(p) = w.entity_position(e) {
                        out.push(Candidato {
                            meta: Meta::Ir {
                                chave: format!("dica:{objetivo}:{e}"),
                                destino: p,
                                raio: 1.2,
                                regiao: None,
                                interagir: true,
                            },
                            prioridade: prio + 5,
                            destino: p,
                        });
                    }
                }
            }
        }
        out.retain(|c| !self.descartadas.contains(c.meta.chave()));
        let mut vistas = BTreeSet::new();
        out.retain(|c| vistas.insert(c.meta.chave().to_string()));
        out
    }

    // ---------------------------------------------------------------------------------------
    // Escolha e caminho
    // ---------------------------------------------------------------------------------------

    fn perigoso(&self, p: Vec3) -> bool {
        self.base.conhecimento.perigos.iter().any(|z| {
            z.volume.contains(
                Vec3::new(p.x, p.y + self.deslocamento_y.max(0.5), p.z),
                self.base.dim,
            ) || z.volume.contains(p, self.base.dim)
        })
    }

    fn rota(&self, pos: Vec3, destino: Vec3) -> Option<(Vec<Vec3>, Vec<Movimento>)> {
        let nav = &self.base.nav;
        let p = nav.find_path(pes(nav, pos), pes(nav, destino), &self.perfil)?;
        if self.estrategia == Estrategia::Cauteloso && p.pontos.iter().any(|q| self.perigoso(*q)) {
            return None;
        }
        Some((p.pontos, p.movimentos))
    }

    fn definir_meta(&mut self, m: Meta, caminho: Vec<Vec3>, movimentos: Vec<Movimento>, t: f64) {
        if self.meta.as_ref().map(Meta::chave) != Some(m.chave()) {
            self.meta_desde = t;
        }
        self.meta = Some(m);
        self.caminho = caminho;
        self.movimentos = movimentos;
        self.k = 0;
    }

    fn planejar(&mut self, w: &World<GameRules>, pos: Vec3, t: f64) {
        self.proximo_plano = t + 2.0;
        if self.estrategia == Estrategia::Imprudente && self.ir_ao_perigo(pos, t) {
            return;
        }
        let mut cands = self.candidatos(w);
        // Mantém a meta atual se ela ainda serve (o replanejamento periódico só atualiza o
        // caminho).
        if let Some(atual) = self.meta.clone()
            && !matches!(atual, Meta::Esperar { .. })
        {
            let ainda = matches!(atual, Meta::Explorar { .. }) && cands.is_empty()
                || cands.iter().any(|c| c.meta.chave() == atual.chave());
            if ainda {
                let destino = match &atual {
                    Meta::Interagir { alvo, .. } => w.entity_position(alvo),
                    Meta::Ir { destino, .. } | Meta::Explorar { destino, .. } => Some(*destino),
                    Meta::Esperar { .. } => None,
                };
                if let Some(d) = destino
                    && !self.caminho.is_empty()
                {
                    if let Some((c, m)) = self.rota(pos, d) {
                        self.caminho = c;
                        self.movimentos = m;
                        self.k = 0;
                    }
                    return;
                }
            }
        }
        let dim = self.base.dim;
        match self.estrategia {
            Estrategia::Aleatorio => {
                // Embaralha (Fisher–Yates com o sorteio da partida).
                for i in (1..cands.len()).rev() {
                    let j = self.rng.below(i as u32 + 1) as usize;
                    cands.swap(i, j);
                }
            }
            Estrategia::Curioso => {
                let tentativas =
                    |c: &Candidato| self.falhas.get(c.meta.chave()).copied().unwrap_or(0);
                cands.sort_by(|a, b| {
                    tentativas(a)
                        .cmp(&tentativas(b))
                        .then(a.prioridade.cmp(&b.prioridade))
                        .then(
                            dist_plano(pos, a.destino, dim)
                                .total_cmp(&dist_plano(pos, b.destino, dim)),
                        )
                });
            }
            _ => {
                cands.sort_by(|a, b| {
                    a.prioridade.cmp(&b.prioridade).then(
                        dist_plano(pos, a.destino, dim).total_cmp(&dist_plano(pos, b.destino, dim)),
                    )
                });
            }
        }
        // O curioso e o aleatório às vezes exploram mesmo tendo o que fazer.
        let explorar_antes = match self.estrategia {
            Estrategia::Curioso => self.rng.next_f32() < 0.15,
            Estrategia::Aleatorio => self.rng.next_f32() < 0.25,
            _ => false,
        };
        if explorar_antes && self.explorar(w, pos, t) {
            return;
        }
        let mut sem_caminho: Option<Candidato> = None;
        for c in cands.iter().take(8) {
            if let Some((cam, mov)) = self.rota(pos, c.destino) {
                self.definir_meta(c.meta.clone(), cam, mov, t);
                return;
            }
            if sem_caminho.is_none() {
                sem_caminho = Some(c.clone());
            }
        }
        if let Some(c) = sem_caminho {
            let chave = c.meta.chave().to_string();
            self.falhar(&chave);
            // Tentativa em linha reta (não para o cauteloso, que evita o desconhecido).
            let ousa = !matches!(self.estrategia, Estrategia::Cauteloso | Estrategia::Passivo);
            if ousa && self.diretas < 4 {
                self.diretas += 1;
                self.definir_meta(
                    c.meta,
                    vec![pes(&self.base.nav, c.destino)],
                    vec![Movimento::Andar],
                    t,
                );
                return;
            }
        }
        if !self.explorar(w, pos, t) {
            self.meta = Some(Meta::Esperar { ate: t + 1.0 });
            self.meta_desde = t;
            self.caminho.clear();
        }
    }

    /// Imprudente: vai em linha reta ao volume perigoso mais próximo (o ponto dele mais perto
    /// do jogador). Devolve se achou um.
    fn ir_ao_perigo(&mut self, pos: Vec3, t: f64) -> bool {
        let dim = self.base.dim;
        let mut melhor: Option<(f32, String, Vec3)> = None;
        for p in &self.base.conhecimento.perigos {
            let b = p.volume.aabb(dim);
            let c = p.volume.centro();
            // Ponto do volume mais perto do jogador, um pouco para dentro.
            let alvo = Vec3::new(
                pos.x.clamp(b.min.x, b.max.x) * 0.7 + c.x * 0.3,
                c.y,
                if dim == Dim::D3 {
                    pos.z.clamp(b.min.z, b.max.z) * 0.7 + c.z * 0.3
                } else {
                    c.z
                },
            );
            let d = dist_plano(pos, alvo, dim);
            if melhor.as_ref().is_none_or(|(bd, _, _)| d < *bd) {
                melhor = Some((d, p.id.clone(), alvo));
            }
        }
        let Some((_, id, alvo)) = melhor else {
            return false;
        };
        let m = Meta::Ir {
            chave: format!("perigo:{id}"),
            destino: alvo,
            raio: 0.2,
            regiao: None,
            interagir: false,
        };
        let mut p = alvo;
        p.y = pes(&self.base.nav, pos).y;
        self.definir_meta(m, vec![p], vec![Movimento::Andar], t);
        true
    }

    /// Escolhe um ponto alcançável para explorar (prefere áreas não visitadas).
    fn explorar(&mut self, _w: &World<GameRules>, pos: Vec3, t: f64) -> bool {
        let a = self.base.area;
        let dim = self.base.dim;
        let mut melhor: Option<(f32, Vec3)> = None;
        for _ in 0..24 {
            let x = self.rng.range_f32(a.min.x, a.max.x);
            let p = if dim == Dim::D3 {
                Vec3::new(x, pos.y, self.rng.range_f32(a.min.z, a.max.z))
            } else {
                Vec3::new(x, pos.y + self.rng.range_f32(-3.0, 3.0), pos.z)
            };
            if !self.base.alcancavel(p) {
                continue;
            }
            let novo = !self.visitados.contains(&self.celula_visita(p));
            let d = dist_plano(pos, p, dim);
            let nota = match self.estrategia {
                Estrategia::Curioso => d * if novo { 2.0 } else { 0.5 },
                Estrategia::Aleatorio => self.rng.next_f32(),
                _ => {
                    if novo {
                        10.0 - d.min(10.0)
                    } else {
                        -d
                    }
                }
            };
            if melhor.is_none_or(|(b, _)| nota > b) {
                melhor = Some((nota, p));
            }
        }
        let Some((_, p)) = melhor else {
            return false;
        };
        let Some((cam, mov)) = self.rota(pos, p) else {
            return false;
        };
        let chave = format!("explorar:{:.0}:{:.0}:{:.0}", p.x, p.y, p.z);
        self.definir_meta(Meta::Explorar { chave, destino: p }, cam, mov, t);
        true
    }

    // ---------------------------------------------------------------------------------------
    // Movimento
    // ---------------------------------------------------------------------------------------

    fn mover(&mut self, w: &World<GameRules>, pos: Vec3, destino_final: Vec3) -> Vec<InputEvent> {
        let dim = self.base.dim;
        while self.k < self.caminho.len() && dist_plano(pos, self.caminho[self.k], dim) < CHEGADA {
            self.k += 1;
        }
        let alvo = if self.k < self.caminho.len() {
            self.caminho[self.k]
        } else {
            destino_final
        };
        let mut v = Vec::new();
        let quer_pular = self.k > 0 && self.movimentos.get(self.k - 1) == Some(&Movimento::Pular)
            || self.movimentos.get(self.k) == Some(&Movimento::Pular)
                && dist_plano(pos, alvo, dim) < 1.5;
        if quer_pular && !self.pulando {
            self.pulando = true;
            v.push(InputEvent::action(&self.base.jogador, "pular", 1.0));
        } else if !quer_pular && self.pulando {
            self.pulando = false;
            v.push(InputEvent::action(&self.base.jogador, "pular", 0.0));
        }
        let eixo = self.eixo_para(w, pos, alvo);
        v.extend(self.andar(eixo));
        v
    }

    fn eixo_para(&mut self, w: &World<GameRules>, pos: Vec3, alvo: Vec3) -> Vec2 {
        let dim = self.base.dim;
        let vel = self.base.velocidade.max(0.1) as f64;
        let passo = (vel * self.periodo_s) as f32;
        if self.base.corpo {
            // Corpo articulado: eixo = (virar, frente); o rumo vem da velocidade do corpo.
            if let Some(info) = world::body_info(w, &self.base.jogador) {
                let mut h = info.velocidade;
                h.y = 0.0;
                if dim == Dim::D2 {
                    h.z = 0.0;
                }
                if h.length() > 0.3 {
                    self.rumo = h.normalize();
                }
            }
            let mut d = alvo - pos;
            d.y = 0.0;
            if dim == Dim::D2 {
                d.z = 0.0;
                let frente = if d.x.abs() < 0.05 { 0.0 } else { 1.0 };
                let virar = if d.x * self.rumo.x < 0.0 { 1.0 } else { 0.0 };
                return Vec2::new(virar, frente);
            }
            if d.length() < 0.05 {
                return Vec2::ZERO;
            }
            let d = d.normalize();
            let cruz = self.rumo.z * d.x - self.rumo.x * d.z;
            let alinhado = self.rumo.dot(d);
            let frente = if alinhado > 0.5 { 1.0 } else { 0.3 };
            return Vec2::new((-cruz * 2.0).clamp(-1.0, 1.0), frente);
        }
        if dim == Dim::D3 {
            let d = Vec2::new(alvo.x - pos.x, alvo.z - pos.z);
            let l = d.length();
            if l < 0.02 {
                return Vec2::ZERO;
            }
            let mag = (l / passo.max(1e-3)).clamp(0.25, 1.0);
            Vec2::new(d.x / l, -d.y / l) * mag
        } else {
            let d = Vec2::new(alvo.x - pos.x, alvo.y + self.deslocamento_y - pos.y);
            let l = d.length();
            if l < 0.02 {
                return Vec2::ZERO;
            }
            let mag = (l / passo.max(1e-3)).clamp(0.25, 1.0);
            d / l * mag
        }
    }

    // ---------------------------------------------------------------------------------------
    // Diálogo
    // ---------------------------------------------------------------------------------------

    fn escolher_opcao(&mut self, w: &World<GameRules>, d: &DialogView) -> usize {
        let k = &self.base.conhecimento;
        let desejados: BTreeSet<Fato> = self
            .necessidades(w)
            .into_iter()
            .flat_map(|(_, _, f)| f)
            .collect();
        let mut melhor: Option<(i64, usize)> = None;
        let sorteio = if self.estrategia == Estrategia::Aleatorio && !d.opcoes.is_empty() {
            Some(self.rng.below(d.opcoes.len() as u32) as usize)
        } else {
            None
        };
        for (pos, o) in d.opcoes.iter().enumerate() {
            let chave = format!("{}/{}/{}", d.dialogo, d.no, o.texto);
            let fonte = Fonte::Opcao {
                dialogo: d.dialogo.clone(),
                no: d.no.clone(),
                texto: o.texto.clone(),
                condicao: w
                    .game
                    .dialogo(&d.dialogo)
                    .and_then(|x| x.no(&d.no))
                    .and_then(|n| n.opcoes.iter().find(|x| x.texto == o.texto))
                    .and_then(|x| x.condicao.clone()),
            };
            let uteis = k
                .produz(&fonte)
                .iter()
                .filter(|f| desejados.contains(*f))
                .count() as i64;
            let tentadas = self.opcoes.get(&chave).copied().unwrap_or(0) as i64;
            let nota = match self.estrategia {
                Estrategia::Aleatorio => {
                    if Some(pos) == sorteio {
                        1000
                    } else {
                        0
                    }
                }
                Estrategia::Curioso => -tentadas * 100 + uteis * 10 - pos as i64,
                _ => uteis * 100 - pos as i64,
            };
            if melhor.is_none_or(|(b, _)| nota > b) {
                melhor = Some((nota, pos));
            }
        }
        let pos = melhor.map(|(_, p)| p).unwrap_or(0);
        if let Some(o) = d.opcoes.get(pos) {
            let chave = format!("{}/{}/{}", d.dialogo, d.no, o.texto);
            *self.opcoes.entry(chave).or_default() += 1;
            o.indice
        } else {
            0
        }
    }
}
