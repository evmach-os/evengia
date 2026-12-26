//! Execução de efeitos e utilidades do runtime: avaliação de condições com relato de erro,
//! nomes de contexto, inventário, mortes, entidades (criar, remover, esconder, mostrar),
//! câmera, falas, animação, checkpoints e comandos vindos da `api`.

use super::{CheckpointSalvo, GameRuntime, Restauracao, nome_checkpoint};
use crate::cond::{EvalCtx, resolver_nome};
use crate::error::GameError;
use crate::regiao;
use crate::rules::{Effect, GameRules, Modelo, Pilha, duracao_fala};
use glam::{Quat, Vec3};
use sim_core::Dim;
use std::collections::BTreeMap;
use world::{
    CameraTransition, EntityKind, InputEvent, SceneEntity, SceneOp, Value, ValueMap, World,
    WorldEvent,
};

/// Limite de efeitos aninhados (efeito que inicia diálogo que roda efeito...).
const MAX_PROFUNDIDADE: u32 = 32;

/// Contexto de um disparo: quem causou, o alvo e a origem (para eventos e erros).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Ctx {
    pub ator: Option<String>,
    pub alvo: Option<String>,
    pub origem: String,
}

impl Ctx {
    pub fn de(origem: impl Into<String>) -> Self {
        Self {
            ator: None,
            alvo: None,
            origem: origem.into(),
        }
    }

    pub fn com_ator(mut self, ator: Option<String>) -> Self {
        self.ator = ator.filter(|a| !a.is_empty());
        self
    }

    pub fn com_alvo(mut self, alvo: Option<String>) -> Self {
        self.alvo = alvo.filter(|a| !a.is_empty());
        self
    }
}

/// Tipo de evento com a família `game.` quando não tem ponto.
pub(crate) fn tipo_evento(t: &str) -> String {
    if t.contains('.') {
        t.to_string()
    } else {
        format!("game.{t}")
    }
}

fn nome_transicao(t: &CameraTransition) -> (&'static str, f32) {
    match t {
        CameraTransition::Cut => ("corte", 0.0),
        CameraTransition::Smooth { duration_s } => ("suave", *duration_s),
    }
}

impl GameRuntime {
    /// Nome de entidade resolvido no contexto.
    pub(crate) fn nome(&self, w: &World<GameRules>, n: &str, c: &Ctx) -> String {
        resolver_nome(n, c.ator.as_deref(), c.alvo.as_deref(), || {
            regiao::jogador_id(w)
        })
    }

    /// Avalia sem efeito colateral (sorteios não avançam, erros não são relatados).
    pub(crate) fn avaliar_puro(
        &self,
        w: &World<GameRules>,
        texto: &str,
        c: &Ctx,
    ) -> Result<bool, crate::cond::CondError> {
        let cond = self.condicao(texto)?;
        let ctx = EvalCtx::new(w)
            .with_game(Some(self))
            .with_events(&self.eventos_passo)
            .with_actor(c.ator.as_deref(), c.alvo.as_deref())
            .with_rng(self.estado.rng.clone())
            .with_cache(&self.cache_regioes);
        cond.eval_bool(&ctx)
    }

    /// Avalia uma condição; erro vira `game.error` (uma vez por mensagem) e conta como falso.
    pub(crate) fn avaliar(&mut self, w: &mut World<GameRules>, texto: &str, c: &Ctx) -> bool {
        let cond = match self.condicao(texto) {
            Ok(x) => x,
            Err(e) => {
                self.reportar(w, &c.origem, &e);
                return false;
            }
        };
        let (res, rng) = {
            let ctx = EvalCtx::new(w)
                .with_game(Some(&*self))
                .with_events(&self.eventos_passo)
                .with_actor(c.ator.as_deref(), c.alvo.as_deref())
                .with_rng(self.estado.rng.clone())
                .with_cache(&self.cache_regioes);
            let r = cond.eval_bool(&ctx);
            (r, ctx.into_rng())
        };
        self.estado.rng = rng;
        match res {
            Ok(v) => v,
            Err(e) => {
                self.reportar(w, &c.origem, &e);
                false
            }
        }
    }

    /// Avalia uma condição opcional (ausente = verdadeira).
    pub(crate) fn avaliar_opt(
        &mut self,
        w: &mut World<GameRules>,
        texto: Option<&String>,
        c: &Ctx,
    ) -> bool {
        match texto {
            Some(t) => self.avaliar(w, t, c),
            None => true,
        }
    }

    pub(crate) fn reportar(
        &mut self,
        w: &mut World<GameRules>,
        onde: &str,
        e: &crate::cond::CondError,
    ) {
        let chave = format!("{onde}: {} [{}]", e, e.expressao);
        if self.estado.erros.insert(chave) {
            tracing::warn!("condição em '{onde}': {} — {}", e.expressao, e);
            w.emit(
                WorldEvent::new("game.error", onde, "")
                    .with("expressao", e.expressao.as_str())
                    .with("mensagem", e.mensagem.as_str())
                    .with("coluna", e.coluna as i64),
            );
        }
    }

    pub(crate) fn erro(&mut self, w: &mut World<GameRules>, onde: &str, msg: impl Into<String>) {
        let msg = msg.into();
        let chave = format!("{onde}: {msg}");
        if self.estado.erros.insert(chave) {
            tracing::warn!("{onde}: {msg}");
            w.emit(WorldEvent::new("game.error", onde, "").with("mensagem", msg.as_str()));
        }
    }

    /// Executa efeitos em ordem.
    pub(crate) fn executar(&mut self, w: &mut World<GameRules>, efeitos: &[Effect], c: &Ctx) {
        if efeitos.is_empty() {
            return;
        }
        if self.profundidade >= MAX_PROFUNDIDADE {
            self.erro(w, &c.origem, "efeitos aninhados demais (ciclo de efeitos?)");
            return;
        }
        self.profundidade += 1;
        for e in efeitos {
            self.executar_um(w, e, c);
        }
        self.profundidade -= 1;
    }

    fn executar_um(&mut self, w: &mut World<GameRules>, e: &Effect, c: &Ctx) {
        match e {
            Effect::DefinirVar { nome, valor } => {
                w.set_var(nome, Some(valor.clone()));
            }
            Effect::SomarVar { nome, delta } => {
                let novo = match w.vars.get(nome) {
                    Some(Value::Int(i)) if delta.fract() == 0.0 => Value::Int(i + *delta as i64),
                    Some(v) => Value::Float(v.as_f64().unwrap_or(0.0) + delta),
                    None if delta.fract() == 0.0 => Value::Int(*delta as i64),
                    None => Value::Float(*delta),
                };
                w.set_var(nome, Some(novo));
            }
            Effect::ApagarVar { nome } => {
                w.set_var(nome, None);
            }
            Effect::DarItem {
                entidade,
                item,
                quantidade,
            } => {
                let id = self.nome(w, entidade, c);
                if id.is_empty() {
                    self.erro(
                        w,
                        &c.origem,
                        format!("DarItem: entidade '{entidade}' vazia"),
                    );
                } else {
                    self.guardar_item(w, &id, item, *quantidade, true);
                }
            }
            Effect::TirarItem {
                entidade,
                item,
                quantidade,
            } => {
                let id = self.nome(w, entidade, c);
                self.tirar_item(w, &id, item, *quantidade);
            }
            Effect::Evento {
                tipo,
                origem,
                alvo,
                dados,
            } => {
                let o = if origem.is_empty() {
                    c.origem.clone()
                } else {
                    self.nome(w, origem, c)
                };
                let a = self.nome(w, alvo, c);
                let mut ev = WorldEvent::new(&tipo_evento(tipo), &o, &a);
                ev.dados = dados.clone();
                w.emit(ev);
            }
            Effect::IniciarDialogo { id } => self.iniciar_dialogo(w, id, c),
            Effect::EncerrarDialogo => self.encerrar_dialogo(w, "efeito"),
            Effect::IniciarRoteiro { id } => self.iniciar_roteiro(w, id),
            Effect::PararRoteiro { id } => self.parar_roteiro(w, id, "parado"),
            Effect::Camera { id, transicao } => {
                let id = self.nome(w, id, c);
                self.trocar_camera(w, &id, *transicao, &c.origem);
            }
            Effect::Cena { op } => {
                if let Err(err) = w.apply_scene_op(op) {
                    self.erro(w, &c.origem, format!("operação de cena: {err}"));
                }
                self.cache_regioes.borrow_mut().clear();
            }
            Effect::Spawnar { spawn } => {
                let id = spawn.strip_prefix('/').unwrap_or(spawn).to_string();
                self.spawnar_leva(w, &id);
            }
            Effect::Criar {
                id,
                modelo,
                ponto,
                tags,
            } => {
                let base = self.nome(w, id, c).replace(world::scene::ID_SEPARATOR, "_");
                if let Some(novo) = self.criar_entidade(w, &base, modelo, *ponto, 0.0, tags) {
                    w.emit(
                        WorldEvent::new("entity.spawned", &novo, "")
                            .with("origem", c.origem.as_str()),
                    );
                }
            }
            Effect::Remover { entidade } => {
                let id = self.nome(w, entidade, c);
                self.remover_entidade(w, &id);
            }
            Effect::Esconder { entidade } => {
                let id = self.nome(w, entidade, c);
                self.esconder(w, &id);
            }
            Effect::Mostrar { entidade } => {
                let id = self.nome(w, entidade, c);
                self.mostrar(w, &id);
            }
            Effect::Mover { entidade, ponto } => {
                let id = self.nome(w, entidade, c);
                self.mover_para(w, &id, *ponto, &c.origem);
            }
            Effect::Matar { entidade } => {
                let id = self.nome(w, entidade, c);
                self.matar(w, &id, &c.origem);
            }
            Effect::Dano {
                entidade,
                quantidade,
            } => {
                let id = self.nome(w, entidade, c);
                self.dano(w, &id, *quantidade, &c.origem);
            }
            Effect::Curar {
                entidade,
                quantidade,
            } => {
                let id = self.nome(w, entidade, c);
                self.dano(w, &id, -*quantidade, &c.origem);
            }
            Effect::MostrarTela { tela, dados } => {
                let mut ev = WorldEvent::new("ui.show", &c.origem, "").with("tela", tela.as_str());
                for (k, v) in dados {
                    ev.dados.insert(k.clone(), v.clone());
                }
                w.emit(ev);
            }
            Effect::EsconderTela { tela } => {
                w.emit(WorldEvent::new("ui.hide", &c.origem, "").with("tela", tela.as_str()));
            }
            Effect::Checkpoint { id } => {
                let id = id.strip_prefix('/').unwrap_or(id).to_string();
                self.salvar_checkpoint(w, &id);
            }
            Effect::Vencer { motivo, saida } => {
                let m = if motivo.is_empty() {
                    "vitória"
                } else {
                    motivo
                };
                self.terminar(w, true, "efeito", m, saida);
            }
            Effect::Perder { motivo, saida } => {
                let m = if motivo.is_empty() { "derrota" } else { motivo };
                self.terminar(w, false, "efeito", m, saida);
            }
            Effect::Falar {
                falante,
                texto,
                ouvinte,
                duracao_s,
                audio,
            } => {
                let f = self.nome(w, falante, c);
                let o = self.nome(w, ouvinte, c);
                self.falar(
                    w,
                    &f,
                    &o,
                    texto,
                    *duracao_s,
                    audio.as_deref(),
                    &c.origem,
                    None,
                );
            }
            Effect::Animar {
                entidade,
                clipe,
                peso,
                velocidade,
                repetir,
            } => {
                let id = self.nome(w, entidade, c);
                self.animar(w, &id, clipe, *peso, *velocidade, *repetir);
            }
            Effect::Expressao {
                entidade,
                expressao,
                intensidade,
                duracao_s,
            } => {
                let id = self.nome(w, entidade, c);
                w.emit(
                    WorldEvent::new("face.expression", &id, "")
                        .with("expressao", expressao.as_str())
                        .with("intensidade", *intensidade)
                        .with("duracao_s", *duracao_s),
                );
            }
            Effect::Musica { estado } => {
                self.estado.musica.forcado = estado.clone();
            }
            Effect::ConcluirObjetivo { id } => {
                let id = id.strip_prefix('/').unwrap_or(id).to_string();
                self.concluir_por_efeito(w, &id, &c.origem);
            }
            Effect::FalharObjetivo { id } => {
                let id = id.strip_prefix('/').unwrap_or(id).to_string();
                self.falhar_por_efeito(w, &id, &c.origem);
            }
            Effect::AtivarGatilho { id, ativo } => {
                let id = id.strip_prefix('/').unwrap_or(id).to_string();
                let st = self.estado.gatilhos.entry(id).or_default();
                st.ativo = Some(*ativo);
                if *ativo {
                    st.esgotado = false;
                }
            }
            Effect::IrPara { maquina, estado } => {
                let m = maquina.strip_prefix('/').unwrap_or(maquina).to_string();
                self.ir_para(w, &m, estado);
            }
            Effect::Acao {
                entidade,
                acao,
                valor,
            } => {
                let id = self.nome(w, entidade, c);
                if let Err(err) = w.apply_input(&InputEvent::action(&id, acao, *valor)) {
                    self.erro(w, &c.origem, format!("ação '{acao}': {err}"));
                }
            }
            Effect::Se {
                condicao,
                entao,
                senao,
            } => {
                if self.avaliar(w, condicao, c) {
                    self.executar(w, entao, c);
                } else {
                    self.executar(w, senao, c);
                }
            }
            outro => self.efeito_jogabilidade(w, outro, c),
        }
    }

    // ---- inventário ------------------------------------------------------------------------

    /// Guarda itens (empilha até o limite do item).
    pub(crate) fn guardar_item(
        &mut self,
        w: &mut World<GameRules>,
        ent: &str,
        item: &str,
        quantidade: u32,
        evento: bool,
    ) {
        if quantidade == 0 {
            return;
        }
        let empilha = w.game.item(item).map_or(u32::MAX, |d| d.empilha.max(1));
        let inv = self.estado.inventarios.entry(ent.to_string()).or_default();
        let mut resto = quantidade;
        for p in inv.iter_mut().filter(|p| p.item == item) {
            let cabe = empilha.saturating_sub(p.quantidade);
            let n = cabe.min(resto);
            p.quantidade += n;
            resto -= n;
            if resto == 0 {
                break;
            }
        }
        while resto > 0 {
            let n = resto.min(empilha);
            inv.push(Pilha {
                item: item.to_string(),
                quantidade: n,
            });
            resto -= n;
        }
        if evento {
            let total = self.item_count(ent, item);
            w.emit(
                WorldEvent::new("inventory.changed", ent, "")
                    .with("item", item)
                    .with("delta", quantidade as i64)
                    .with("total", total as i64),
            );
        }
    }

    /// Tira itens (das últimas pilhas); devolve quantos saíram.
    pub(crate) fn tirar_item(
        &mut self,
        w: &mut World<GameRules>,
        ent: &str,
        item: &str,
        quantidade: u32,
    ) -> u32 {
        let Some(inv) = self.estado.inventarios.get_mut(ent) else {
            return 0;
        };
        let mut resto = quantidade;
        for p in inv.iter_mut().rev().filter(|p| p.item == item) {
            let n = p.quantidade.min(resto);
            p.quantidade -= n;
            resto -= n;
            if resto == 0 {
                break;
            }
        }
        inv.retain(|p| p.quantidade > 0);
        let tirados = quantidade - resto;
        if tirados > 0 {
            let total = self.item_count(ent, item);
            w.emit(
                WorldEvent::new("inventory.changed", ent, "")
                    .with("item", item)
                    .with("delta", -(tirados as i64))
                    .with("total", total as i64),
            );
        }
        tirados
    }

    // ---- vida e morte ------------------------------------------------------------------------

    /// Registra a morte (evento, contagem do jogador, renascimento agendado).
    pub(crate) fn registrar_morte(&mut self, w: &mut World<GameRules>, id: &str, causa: &str) {
        if !self.estado.mortos.insert(id.to_string()) {
            return;
        }
        w.emit(WorldEvent::new("entity.died", id, "").with("causa", causa));
        self.morte_de_combatente(w, id);
        if regiao::jogador_id(w).as_deref() == Some(id) {
            self.persistente.mortes += 1;
            let m = self.persistente.mortes as i64;
            w.set_var("mortes", Some(Value::Int(m)));
            if w.game.respawn.ativo && self.estado.outcome.jogando() {
                self.persistente.respawn_em = Some(w.sim.time + w.game.respawn.atraso_s as f64);
            }
        }
    }

    pub(crate) fn matar(&mut self, w: &mut World<GameRules>, id: &str, causa: &str) {
        let Some(e) = w.entity_mut(id) else {
            return;
        };
        if !e.vivo {
            return;
        }
        e.vivo = false;
        self.registrar_morte(w, id, causa);
    }

    pub(crate) fn dano(&mut self, w: &mut World<GameRules>, id: &str, q: f32, causa: &str) {
        let vida_padrao = w.game.respawn.vida as f64;
        let Some(e) = w.entity_mut(id) else {
            return;
        };
        if !e.vivo {
            return;
        }
        let atual = e
            .props
            .get("vida")
            .and_then(Value::as_f64)
            .unwrap_or(vida_padrao);
        let mut nova = atual - q as f64;
        if let Some(max) = e.props.get("vida_max").and_then(Value::as_f64) {
            nova = nova.min(max);
        }
        e.props.insert("vida".into(), Value::Float(nova.max(0.0)));
        if nova <= 0.0 {
            e.vivo = false;
            self.registrar_morte(w, id, causa);
        }
    }

    // ---- entidades ---------------------------------------------------------------------------

    pub(super) fn id_livre(w: &World<GameRules>, base: &str) -> String {
        let base = base.replace(world::scene::ID_SEPARATOR, "_");
        let mut cand = base.clone();
        let mut n = 2;
        while w.scene.entity(&cand).is_some() || w.entities.contains_key(&cand) {
            cand = format!("{base}_{n}");
            n += 1;
        }
        cand
    }

    /// Cria uma entidade de topo a partir de um modelo (operação de cena `AdicionarEntidade`).
    pub(crate) fn criar_entidade(
        &mut self,
        w: &mut World<GameRules>,
        base: &str,
        modelo: &Modelo,
        ponto: Vec3,
        guinada_graus: f32,
        tags: &[String],
    ) -> Option<String> {
        let mut ent = match modelo {
            Modelo::Prefab { caminho, params } => SceneEntity::new(
                "_",
                EntityKind::Prefab {
                    caminho: caminho.clone(),
                    params: params.clone(),
                    overrides: BTreeMap::new(),
                },
            ),
            Modelo::Entidade { id } => {
                let id = id.strip_prefix('/').unwrap_or(id);
                let def = w
                    .scene
                    .entity(id)
                    .cloned()
                    .or_else(|| {
                        self.estado
                            .escondidas
                            .get(id)
                            .and_then(|t| world::format::from_ron_str(t, "escondida").ok())
                    })
                    .or_else(|| w.defs.get(id).cloned());
                match def {
                    Some(d) => d,
                    None => {
                        self.erro(w, "spawn", format!("entidade-modelo '{id}' não existe"));
                        return None;
                    }
                }
            }
        };
        let id = Self::id_livre(w, base);
        ent.id = id.clone();
        let mut p = ponto;
        if w.scene.dim == Dim::D2 {
            p.z = w.scene.sim.plane_z;
        }
        ent.transform.translation = p;
        if w.scene.dim == Dim::D3 {
            ent.transform.rotation = Quat::from_rotation_y(guinada_graus.to_radians());
        }
        for t in tags {
            if !ent.tags.contains(t) {
                ent.tags.push(t.clone());
            }
        }
        ent.quando = None;
        ent.chance = None;
        match w.apply_scene_op(&SceneOp::AdicionarEntidade {
            entidade: ent,
            indice: None,
        }) {
            Ok(_) => {
                self.estado.mortos.remove(&id);
                self.cache_regioes.borrow_mut().clear();
                Some(id)
            }
            Err(e) => {
                self.erro(w, "spawn", format!("não deu para criar '{id}': {e}"));
                None
            }
        }
    }

    /// Tira uma entidade do mundo (de topo: operação de cena; de dentro de prefab: direto).
    pub(crate) fn remover_entidade(&mut self, w: &mut World<GameRules>, id: &str) {
        if w.scene.entity(id).is_some() {
            if let Err(e) = w.apply_scene_op(&SceneOp::RemoverEntidade { id: id.to_string() }) {
                self.erro(w, "remover", format!("'{id}': {e}"));
            }
        } else if w.entities.contains_key(id) {
            w.despawn_entity(id);
        }
        self.cache_regioes.borrow_mut().clear();
    }

    /// Esconde (guarda a definição com a posição atual para mostrar depois).
    pub(crate) fn esconder(&mut self, w: &mut World<GameRules>, id: &str) {
        let def = w
            .scene
            .entity(id)
            .cloned()
            .or_else(|| w.defs.get(id).cloned());
        let Some(mut def) = def else {
            return;
        };
        if let Some(viva) = w.entity(id) {
            def.transform = viva.transform;
        }
        match world::format::to_ron_pretty(&def) {
            Ok(t) => {
                self.estado.escondidas.insert(id.to_string(), t);
            }
            Err(e) => {
                self.erro(w, "esconder", format!("'{id}': {e}"));
                return;
            }
        }
        self.remover_entidade(w, id);
    }

    /// Devolve ao mundo uma entidade escondida.
    pub(crate) fn mostrar(&mut self, w: &mut World<GameRules>, id: &str) {
        let Some(texto) = self.estado.escondidas.get(id).cloned() else {
            self.erro(w, "mostrar", format!("'{id}' não está escondida"));
            return;
        };
        if id.contains(world::scene::ID_SEPARATOR) {
            self.erro(
                w,
                "mostrar",
                format!("'{id}' é de dentro de um prefab e não volta sozinha"),
            );
            return;
        }
        let def: SceneEntity = match world::format::from_ron_str(&texto, "escondida") {
            Ok(d) => d,
            Err(e) => {
                self.erro(w, "mostrar", format!("'{id}': {e}"));
                return;
            }
        };
        match w.apply_scene_op(&SceneOp::AdicionarEntidade {
            entidade: def,
            indice: None,
        }) {
            Ok(_) => {
                self.estado.escondidas.remove(id);
                self.estado.mortos.remove(id);
            }
            Err(e) => self.erro(w, "mostrar", format!("'{id}': {e}")),
        }
        self.cache_regioes.borrow_mut().clear();
    }

    pub(crate) fn mover_para(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        ponto: Vec3,
        onde: &str,
    ) {
        let Some(e) = w.entity(id) else {
            self.erro(w, onde, format!("Mover: entidade '{id}' não existe"));
            return;
        };
        let mut t = e.transform;
        t.translation = ponto;
        if w.scene.dim == Dim::D2 {
            t.translation.z = w.scene.sim.plane_z;
        }
        if let Err(err) = w.move_entity(id, t) {
            self.erro(w, onde, format!("Mover '{id}': {err}"));
        }
        self.cache_regioes.borrow_mut().clear();
    }

    // ---- câmera, fala, animação --------------------------------------------------------------

    pub(crate) fn trocar_camera(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        transicao: CameraTransition,
        onde: &str,
    ) {
        match w.set_active_camera(Some(id), transicao) {
            Ok(()) => {
                let (nome, dur) = nome_transicao(&transicao);
                w.emit(
                    WorldEvent::new("camera.switch", id, "")
                        .with("camera", id)
                        .with("transicao", nome)
                        .with("duracao_s", dur),
                );
            }
            Err(e) => self.erro(w, onde, format!("câmera: {e}")),
        }
    }

    /// Fala (`dialog.line`, mesmos dados do `Say` do SDK: `text`, `duration_s`).
    pub(crate) fn falar(
        &mut self,
        w: &mut World<GameRules>,
        falante: &str,
        ouvinte: &str,
        texto: &str,
        duracao_s: f32,
        audio: Option<&str>,
        origem: &str,
        extra: Option<ValueMap>,
    ) {
        let mut ev = WorldEvent::new("dialog.line", falante, ouvinte)
            .with("text", texto)
            .with("duration_s", duracao_fala(duracao_s, texto))
            .with("origem", origem);
        if let Some(a) = audio {
            ev.dados.insert("audio".into(), Value::Text(a.to_string()));
        }
        if let Some(x) = extra {
            ev.dados.extend(x);
        }
        w.emit(ev);
    }

    /// Animação: `anim.play` e a ação nomeada `animar` (a mesma do SDK: `clip`, `speed`,
    /// `loop`, mais `weight`), que o controlador do corpo segue.
    pub(crate) fn animar(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        clipe: &str,
        peso: f32,
        velocidade: f32,
        repetir: bool,
    ) {
        w.emit(
            WorldEvent::new("anim.play", id, "")
                .with("clipe", clipe)
                .with("peso", peso)
                .with("velocidade", velocidade)
                .with("repetir", repetir),
        );
        if w.entities.contains_key(id) {
            let mut params = ValueMap::new();
            params.insert("clip".into(), Value::Text(clipe.to_string()));
            params.insert("speed".into(), Value::Float(velocidade as f64));
            params.insert("loop".into(), Value::Bool(repetir));
            params.insert("weight".into(), Value::Float(peso as f64));
            let _ = w.apply_input(&InputEvent::Acao {
                entidade: id.to_string(),
                acao: "animar".into(),
                valor: peso,
                eixo: glam::Vec2::ZERO,
                params,
            });
        }
    }

    // ---- checkpoints -------------------------------------------------------------------------

    /// Grava um checkpoint: pede ao mundo um snapshot completo nomeado (todas as extensões:
    /// corpos, níveis de detalhe, materiais e o estado do jogo), tirado no fim do passo.
    pub(crate) fn salvar_checkpoint(&mut self, w: &mut World<GameRules>, id: &str) {
        let nome = nome_checkpoint(id);
        w.request_snapshot(&nome);
        let passo = w.sim.step_index;
        let jogador = regiao::jogador_id(w).unwrap_or_default();
        self.persistente.checkpoints.retain(|x| x.id != id);
        self.persistente.checkpoints.push(CheckpointSalvo {
            id: id.to_string(),
            passo,
            tempo_s: w.sim.time,
        });
        self.persistente.ultimo_checkpoint = Some(id.to_string());
        w.emit(
            WorldEvent::new("checkpoint", id, &jogador)
                .with("id", id)
                .with("snapshot", nome.as_str())
                .with("passo", passo as i64),
        );
    }

    /// Ponto de nascimento do jogador sem checkpoint.
    pub(crate) fn ponto_nascimento(&self, w: &World<GameRules>) -> Option<Vec3> {
        w.game
            .spawns
            .iter()
            .find(|s| s.tipo == crate::rules::TipoSpawn::Jogador)
            .map(|s| s.ponto)
            .or_else(|| regiao::spawn_de_marcador(w))
    }

    /// Volta ao último checkpoint (ou ao ponto de nascimento). Devolve o checkpoint usado
    /// (`"spawn"` sem checkpoint).
    ///
    /// Com checkpoint, pede ao mundo a restauração do snapshot nomeado, que acontece no fim do
    /// passo corrente (ou do próximo, se pedida entre passos) com todas as extensões; o evento
    /// `respawn` sai no passo seguinte. O mundo (simulação, corpos, entidades, variáveis, cena,
    /// estado de jogo, hora do dia) volta ao checkpoint; o passo, o tempo de simulação, as mortes e
    /// os checkpoints gravados continuam (replays indexados por passo, `time()` mede a partida
    /// inteira). Sem checkpoint, o jogador volta na hora ao ponto de nascimento.
    pub fn respawn(&mut self, w: &mut World<GameRules>) -> Result<String, GameError> {
        if let Some(cp) = self.persistente.ultimo_checkpoint.clone()
            && self.persistente.checkpoints.iter().any(|c| c.id == cp)
        {
            let mut persistente = self.persistente.clone();
            persistente.respawn_em = None;
            persistente.respawns += 1;
            self.restauracao = Some(Restauracao {
                checkpoint: cp.clone(),
                persistente,
                passo: w.sim.step_index,
                tempo: w.sim.time,
                visto: false,
            });
            w.request_restore(&nome_checkpoint(&cp));
            return Ok(cp);
        }
        let ponto = self.ponto_nascimento(w).ok_or(GameError::SemRespawn)?;
        match regiao::jogador_id(w).filter(|j| w.entities.contains_key(j)) {
            Some(j) => {
                self.mover_para(w, &j, ponto, "respawn");
                let vida = w.game.respawn.vida as f64;
                if let Some(e) = w.entity_mut(&j) {
                    e.vivo = true;
                    e.props.insert("vida".into(), Value::Float(vida));
                }
                self.estado.mortos.remove(&j);
                self.jog.lutas.remove(&j);
                self.jog.empurroes.remove(&j);
            }
            None => {
                let spawn = w
                    .game
                    .spawns
                    .iter()
                    .find(|s| s.tipo == crate::rules::TipoSpawn::Jogador)
                    .cloned()
                    .ok_or(GameError::SemRespawn)?;
                let base = w.game.jogador.clone().unwrap_or_else(|| "jogador".into());
                let mut tags = spawn.tags.clone();
                tags.push("jogador".into());
                self.criar_entidade(w, &base, &spawn.modelo, ponto, spawn.guinada_graus, &tags)
                    .ok_or(GameError::SemRespawn)?;
            }
        }
        self.persistente.respawn_em = None;
        self.persistente.respawns += 1;
        self.anunciar_respawn(w, "spawn");
        Ok("spawn".to_string())
    }

    /// Fim da volta ao checkpoint (chamado no `on_restore`, com o mundo já restaurado).
    pub(crate) fn concluir_respawn(&mut self, w: &mut World<GameRules>, r: Restauracao) {
        w.sim.step_index = r.passo;
        w.sim.time = r.tempo;
        self.persistente = r.persistente;
        if let Some(j) = regiao::jogador_id(w) {
            self.estado.mortos.remove(&j);
        }
        self.anunciar_respawn(w, &r.checkpoint);
    }

    /// O jogador acabou de voltar e os inimigos ainda o deixam em paz (`respawn.respiro_s`).
    pub(crate) fn em_respiro(&self, w: &World<GameRules>, id: &str) -> bool {
        self.persistente
            .respiro_ate
            .is_some_and(|t| w.sim.time + 1e-9 < t)
            && regiao::jogador_id(w).as_deref() == Some(id)
    }

    fn anunciar_respawn(&mut self, w: &mut World<GameRules>, usado: &str) {
        let mortes = self.persistente.mortes;
        w.set_var("mortes", Some(Value::Int(mortes as i64)));
        let respiro = f64::from(w.game.respawn.respiro_s);
        self.persistente.respiro_ate =
            (respiro.is_finite() && respiro > 0.0).then_some(w.sim.time + respiro);
        let j = regiao::jogador_id(w).unwrap_or_default();
        let mut ev = WorldEvent::new("respawn", &j, "")
            .with("checkpoint", usado)
            .with("mortes", mortes as i64);
        // o tempo da partida não volta: quem mostra o mundo precisa saber a que instante ele voltou
        if let Some(c) = self.persistente.checkpoints.iter().find(|c| c.id == usado) {
            ev = ev.with("tempo_do_checkpoint", c.tempo_s);
        }
        w.emit(ev);
        self.cache_regioes.borrow_mut().clear();
    }

    // ---- comandos da api ---------------------------------------------------------------------

    /// Comando `jogo.*` vindo por `InputEvent::Jogo` (fica no replay).
    pub(crate) fn comando(
        &mut self,
        w: &mut World<GameRules>,
        tipo: &str,
        origem: &str,
        alvo: &str,
        dados: &ValueMap,
    ) -> Result<Value, GameError> {
        let texto = |k: &str| dados.get(k).and_then(Value::as_str).map(str::to_string);
        match tipo {
            "jogo.interagir" => {
                let id = texto("interacao").unwrap_or_else(|| alvo.to_string());
                let alvo_ent = texto("alvo");
                let o = self.interagir_uma_vez(
                    w,
                    origem,
                    Some(&id),
                    alvo_ent.as_deref(),
                    super::estados::Via::Comando,
                )?;
                Ok(Value::map_from([
                    ("interacao", Value::Text(o.interacao)),
                    ("alvo", Value::Text(o.alvo)),
                ]))
            }
            "jogo.escolher" => {
                let i = dados
                    .get("opcao")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| GameError::Outro("comando sem 'opcao'".into()))?;
                self.choose(w, i.max(0) as usize)?;
                Ok(Value::Bool(true))
            }
            "jogo.avancar_dialogo" => {
                self.advance_dialog(w)?;
                Ok(Value::Bool(true))
            }
            "jogo.respawn" => Ok(Value::Text(self.respawn(w)?)),
            "jogo.dialogo" => {
                let c = Ctx::de("api").com_ator(Some(origem.to_string()));
                if w.game.dialogo(alvo).is_none() {
                    return Err(GameError::NaoExiste("diálogo", alvo.to_string()));
                }
                self.iniciar_dialogo(w, alvo, &c);
                Ok(Value::Bool(true))
            }
            "jogo.roteiro" => {
                if w.game.roteiro(alvo).is_none() {
                    return Err(GameError::NaoExiste("roteiro", alvo.to_string()));
                }
                self.iniciar_roteiro(w, alvo);
                Ok(Value::Bool(true))
            }
            "jogo.parar_roteiro" => {
                self.parar_roteiro(w, alvo, "pulado");
                Ok(Value::Bool(true))
            }
            "jogo.objetivo" => {
                if w.game.objetivo(alvo).is_none() {
                    return Err(GameError::NaoExiste("objetivo", alvo.to_string()));
                }
                match texto("status").as_deref() {
                    Some("failed") => self.falhar_por_efeito(w, alvo, "api"),
                    _ => self.concluir_por_efeito(w, alvo, "api"),
                }
                Ok(Value::Bool(true))
            }
            "jogo.checkpoint" => {
                self.salvar_checkpoint(w, alvo);
                Ok(Value::Bool(true))
            }
            "jogo.dar_item" => {
                let item = texto("item").ok_or_else(|| GameError::Outro("sem 'item'".into()))?;
                let q = dados.get("quantidade").and_then(Value::as_i64).unwrap_or(1);
                if q >= 0 {
                    self.guardar_item(w, alvo, &item, q as u32, true);
                } else {
                    self.tirar_item(w, alvo, &item, (-q) as u32);
                }
                Ok(Value::Int(self.item_count(alvo, &item) as i64))
            }
            "jogo.atacar" => {
                self.pedir_ataque(origem, dados);
                if !alvo.is_empty()
                    && let Some(p) = self
                        .jog
                        .lutas
                        .get_mut(origem)
                        .and_then(|l| l.pedido.as_mut())
                {
                    p.alvo = alvo.to_string();
                }
                Ok(Value::Bool(true))
            }
            "jogo.recarregar" => Ok(Value::Bool(self.recarregar(w, origem))),
            "jogo.equipar" => {
                self.equipar(w, origem, &Self::dado_texto(dados, "arma"), false)?;
                Ok(Value::Bool(true))
            }
            "jogo.usar_item" => {
                self.usar_item(w, origem, &Self::dado_texto(dados, "item"))?;
                Ok(Value::Bool(true))
            }
            "jogo.fabricar" => {
                self.fabricar(w, origem, &Self::dado_texto(dados, "receita"))?;
                Ok(Value::Bool(true))
            }
            "jogo.comprar" | "jogo.vender" => {
                let loja = Self::dado_texto(dados, "loja");
                let item = Self::dado_texto(dados, "item");
                let n = dados
                    .get("quantidade")
                    .and_then(Value::as_i64)
                    .unwrap_or(1)
                    .clamp(1, u32::MAX as i64) as u32;
                if tipo == "jogo.comprar" {
                    self.comprar(w, origem, &loja, &item, n)?;
                } else {
                    self.vender(w, origem, &loja, &item, n)?;
                }
                Ok(Value::Bool(true))
            }
            "jogo.construir" => {
                let ponto = dados.get("ponto").and_then(Value::as_vec3);
                let guinada = dados.get("guinada").and_then(Value::as_f32).unwrap_or(0.0);
                let qual = Self::dado_texto(dados, "construcao");
                Ok(Value::Text(
                    self.construir(w, origem, &qual, ponto, guinada)?,
                ))
            }
            "jogo.largar" => {
                let id = Self::dado_texto(dados, "corrida");
                self.largar(w, if id.is_empty() { alvo } else { &id })?;
                Ok(Value::Bool(true))
            }
            "jogo.piloto" => {
                let h = dados.get("habilidade").and_then(Value::as_f32);
                self.piloto(alvo, origem, h)?;
                Ok(Value::Bool(true))
            }
            "jogo.efeitos" => {
                let json = Self::dado_texto(dados, "json");
                let v: Vec<Effect> = serde_json::from_str(&json)
                    .map_err(|e| GameError::Outro(format!("efeitos inválidos: {e}")))?;
                let c = Ctx::de("api")
                    .com_ator(Some(origem.to_string()))
                    .com_alvo(Some(alvo.to_string()));
                self.executar(w, &v, &c);
                Ok(Value::Bool(true))
            }
            outro => Err(GameError::Outro(format!(
                "comando de jogo desconhecido '{outro}'"
            ))),
        }
    }
}
