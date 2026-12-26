//! Estados passageiros, fôlego, defesa, esquiva, turbo e coletáveis.

use super::GameRuntime;
use super::InteractionOutcome;
use super::combate::Ferimento;
use super::exec::Ctx;
use super::fisica::capsula;
use crate::error::GameError;
use crate::regiao;
use crate::rules::{Combatente, GameRules};
use glam::Vec3;
use sim_core::Dim;
use world::{InputEvent, Value, ValueMap, World, WorldEvent};

/// Por onde um pedido de interação chegou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Via {
    /// Ação do personagem (tecla, IA, partida gravada); `da_tela` = com o alvo que a interface mostrava.
    Tecla {
        /// Veio com o alvo mostrado na tela.
        da_tela: bool,
    },
    /// Comando `jogo.interagir` (tela, script, API).
    Comando,
}

impl GameRuntime {
    // ---- estados -----------------------------------------------------------------------------

    /// Põe um estado (ou recomeça a contagem dele).
    pub(crate) fn aplicar_estado(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        estado: &str,
        segundos: Option<f32>,
        onde: &str,
    ) {
        let Some(d) = w.game.estado(estado).cloned() else {
            self.erro(w, onde, format!("estado '{estado}' não existe"));
            return;
        };
        if !w.entity(id).is_some_and(|e| e.vivo) {
            return;
        }
        let s = segundos.unwrap_or(d.duracao_s).max(0.0);
        let fim = w.sim.time + f64::from(s);
        let novo = self
            .jog
            .estados
            .entry(id.to_string())
            .or_default()
            .insert(estado.to_string(), fim)
            .is_none();
        if novo {
            self.marcar_estado(w, id, estado, true);
            w.emit(
                WorldEvent::new("status.start", id, "")
                    .with("estado", estado)
                    .with("segundos", s),
            );
            let c = Ctx::de(format!("estado:{estado}")).com_ator(Some(id.to_string()));
            self.executar(w, &d.ao_comecar, &c);
            self.repassar_velocidade(w, id);
        }
    }

    /// Tira um estado antes da hora.
    pub(crate) fn tirar_estado(&mut self, w: &mut World<GameRules>, id: &str, estado: &str) {
        let tinha = self
            .jog
            .estados
            .get_mut(id)
            .is_some_and(|m| m.remove(estado).is_some());
        if !tinha {
            return;
        }
        self.marcar_estado(w, id, estado, false);
        w.emit(WorldEvent::new("status.end", id, "").with("estado", estado));
        if let Some(d) = w.game.estado(estado).cloned() {
            let c = Ctx::de(format!("estado:{estado}")).com_ator(Some(id.to_string()));
            self.executar(w, &d.ao_terminar, &c);
        }
        self.repassar_velocidade(w, id);
    }

    /// As condições leem o estado como propriedade: `prop('guarda', 'estado_queimando')`.
    fn marcar_estado(&self, w: &mut World<GameRules>, id: &str, estado: &str, tem: bool) {
        if let Some(e) = w.entity_mut(id) {
            e.props.insert(format!("estado_{estado}"), Value::Bool(tem));
        }
    }

    /// Estados ativos de uma entidade, com o tempo que resta, s.
    pub fn status_of(&self, w: &World<GameRules>, id: &str) -> Vec<(String, f32)> {
        self.jog.estados.get(id).map_or_else(Vec::new, |m| {
            m.iter()
                .map(|(e, fim)| (e.clone(), (fim - w.sim.time).max(0.0) as f32))
                .collect()
        })
    }

    fn produto(
        &self,
        w: &World<GameRules>,
        id: &str,
        f: impl Fn(&crate::rules::EstadoDef) -> f32,
    ) -> f32 {
        self.jog.estados.get(id).map_or(1.0, |m| {
            m.keys().filter_map(|e| w.game.estado(e)).map(f).product()
        })
    }

    /// Multiplicador de velocidade dos estados ativos.
    pub(crate) fn fator_de_velocidade(&self, w: &World<GameRules>, id: &str) -> f32 {
        self.produto(w, id, |d| d.velocidade).max(0.0)
    }

    /// Multiplicador do dano recebido pelos estados ativos.
    pub(crate) fn fator_de_dano(&self, w: &World<GameRules>, id: &str) -> f32 {
        self.produto(w, id, |d| d.recebe).max(0.0)
    }

    /// Quem está encharcado leva metade do dano de fogo.
    pub(crate) fn fator_molhado(w: &World<GameRules>, id: &str, tipo: &str) -> f32 {
        if tipo == "fogo" && w.molhado(id).is_some_and(|m| m > 0.5) {
            0.5
        } else {
            1.0
        }
    }

    /// A ação de andar só chega quando muda: ao mudar a velocidade, manda a última de novo.
    fn repassar_velocidade(&mut self, w: &mut World<GameRules>, id: &str) {
        let Some(a) = w.acoes.get(id).and_then(|m| m.get("andar")).cloned() else {
            return;
        };
        if a.eixo.length() > 0.05 {
            self.andar(w, id, a.valor, a.eixo);
        }
    }

    pub(crate) fn processar_estados(&mut self, w: &mut World<GameRules>) {
        let agora = w.sim.time;
        let dt = w.sim.config.dt;
        for (id, ativos) in self.jog.estados.clone() {
            if !w.entity(&id).is_some_and(|e| e.vivo) {
                self.jog.estados.remove(&id);
                continue;
            }
            for (estado, fim) in ativos {
                let Some(d) = w.game.estado(&estado).cloned() else {
                    self.tirar_estado(w, &id, &estado);
                    continue;
                };
                if d.dano != 0.0 {
                    let r = self
                        .combatente(w, &id)
                        .and_then(|c| c.resistencias.get(&d.tipo_dano).copied())
                        .unwrap_or(1.0);
                    let q = if d.dano > 0.0 { d.dano * r } else { d.dano };
                    let q = q * Self::fator_molhado(w, &id, &d.tipo_dano);
                    self.dano(w, &id, q * dt, &d.id);
                }
                if agora + 1e-9 >= fim {
                    self.tirar_estado(w, &id, &estado);
                }
            }
        }
        self.jog.estados.retain(|_, m| !m.is_empty());
        for (id, (acel, fim)) in self.jog.turbos.clone() {
            if agora >= fim || !w.entities.contains_key(&id) {
                self.jog.turbos.remove(&id);
                continue;
            }
            let frente = w.entity(&id).map_or(Vec3::ZERO, |e| {
                if w.scene.dim == Dim::D2 {
                    Vec3::X
                } else {
                    e.transform.rotation * Vec3::NEG_Z
                }
            });
            self.empurrar(w, &id, frente * acel * dt);
        }
    }

    // ---- fôlego, defesa e esquiva ------------------------------------------------------------

    /// Fôlego atual (`None` = não cansa).
    pub(crate) fn folego(&self, w: &World<GameRules>, id: &str) -> Option<(f32, f32)> {
        let d = self.combatente(w, id)?.folego.as_ref()?;
        let v = w.entity(id)?.props.get("folego").and_then(Value::as_f32);
        Some((v.unwrap_or(d.maximo), d.maximo))
    }

    /// Gasta fôlego. `false` = não tinha o bastante (e nada foi gasto).
    pub(crate) fn gastar_folego(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        quanto: f32,
    ) -> bool {
        if quanto <= 0.0 {
            return true;
        }
        let Some((v, _)) = self.folego(w, id) else {
            return true;
        };
        if v < quanto {
            return false;
        }
        let agora = w.sim.time;
        if let Some(e) = w.entity_mut(id) {
            e.props
                .insert("folego".into(), Value::Float(f64::from(v - quanto)));
        }
        self.jog.lutas.entry(id.to_string()).or_default().cansou_em = Some(agora);
        true
    }

    /// Recupera (ou gasta correndo) o fôlego de um combatente.
    pub(crate) fn respirar(&mut self, w: &mut World<GameRules>, id: &str, r: &Combatente) {
        let Some(d) = &r.folego else {
            return;
        };
        let (dt, agora) = (w.sim.config.dt, w.sim.time);
        let Some((v, max)) = self.folego(w, id) else {
            return;
        };
        let ligada = |a: &str| {
            w.acoes
                .get(id)
                .and_then(|m| m.get(a))
                .is_some_and(|x| x.valor >= 0.5)
        };
        let andando = w
            .acoes
            .get(id)
            .and_then(|m| m.get("andar").or_else(|| m.get("mover")))
            .is_some_and(|x| x.valor.abs() > 0.05 || x.eixo.length() > 0.05);
        let correndo = d.correr > 0.0 && ligada("correr") && andando;
        let l = self.jog.lutas.entry(id.to_string()).or_default();
        let novo = if correndo {
            l.cansou_em = Some(agora);
            v - d.correr * dt
        } else if l
            .cansou_em
            .is_none_or(|t| agora - t >= f64::from(d.espera_s))
        {
            v + d.volta * dt
        } else {
            v
        };
        if let Some(e) = w.entity_mut(id) {
            e.props.insert(
                "folego".into(),
                Value::Float(f64::from(novo.clamp(0.0, max))),
            );
        }
        // a tela do jogo mostra `var.folego`, de 0 a 100
        if regiao::jogador_id(w).as_deref() == Some(id) {
            let pct = f64::from(novo.clamp(0.0, max) / max.max(1e-6)) * 100.0;
            w.vars.set("folego", Value::Float(pct));
        }
        // sem fôlego, para de correr
        if correndo
            && novo <= 0.0
            && let Err(e) = w.apply_input(&InputEvent::action(id, "correr", 0.0))
        {
            self.erro(w, id, format!("correr: {e}"));
        }
    }

    /// O que a defesa faz com um golpe: `None` = nada; `Some(0)` = aparou; `Some(x)` = passa `x` do dano.
    pub(crate) fn defender(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        f: &Ferimento<'_>,
    ) -> Option<f32> {
        let d = self.combatente(w, id)?.defesa.clone()?;
        let desde = self.jog.lutas.get(id)?.defende_desde?;
        let eu = capsula(w, id, self.combatente(w, id))?;
        let origem = capsula(w, f.autor, self.combatente(w, f.autor)).map(|c| c.centro());
        let de = origem.unwrap_or(f.ponto) - eu.centro();
        let de = Vec3::new(de.x, 0.0, de.z).try_normalize()?;
        let o = self.olhar_de(w, id);
        let frente = Vec3::new(o.x, 0.0, o.z).normalize_or(de);
        if frente.dot(de) < (d.arco_graus.clamp(0.0, 360.0) * 0.5).to_radians().cos() {
            return None;
        }
        let agora = w.sim.time;
        let pos = Some(f.ponto);
        if agora - desde <= f64::from(d.aparar_s) + 1e-9 {
            w.emit(WorldEvent::new("combat.parry", id, f.autor).with("dano", f.quantidade));
            if let Some(s) = &d.som_aparar {
                self.tocar_som(w, s, id, pos, 1.0, 1.0);
            }
            let l = self.jog.lutas.entry(f.autor.to_string()).or_default();
            l.golpe = None;
            l.pronto_em = l.pronto_em.max(agora + f64::from(d.abre_s));
            self.animar(w, f.autor, "ferido", 1.0, 1.0, false);
            return Some(0.0);
        }
        // sem fôlego, a guarda abre
        if !self.gastar_folego(w, id, d.folego) {
            return None;
        }
        let corta = d.corta.clamp(0.0, 1.0);
        w.emit(WorldEvent::new("combat.guard", id, f.autor).with("dano", f.quantidade * corta));
        if let Some(s) = &d.som {
            self.tocar_som(w, s, id, pos, 1.0, 1.0);
        }
        Some(1.0 - corta)
    }

    /// Esquiva na direção em que anda, ou para trás.
    pub(crate) fn esquivar(&mut self, w: &mut World<GameRules>, id: &str) -> bool {
        let agora = w.sim.time;
        let Some(d) = self.combatente(w, id).and_then(|c| c.esquiva.clone()) else {
            return false;
        };
        if !w.entity(id).is_some_and(|e| e.vivo)
            || self
                .jog
                .lutas
                .get(id)
                .is_some_and(|l| agora + 1e-9 < l.esquiva_pronta)
            || !self.gastar_folego(w, id, d.folego)
        {
            return false;
        }
        let eixo = w
            .acoes
            .get(id)
            .and_then(|m| m.get("andar"))
            .map_or(glam::Vec2::ZERO, |a| a.eixo);
        let d2 = w.scene.dim == Dim::D2;
        let andando = Vec3::new(eixo.x, 0.0, if d2 { 0.0 } else { -eixo.y });
        let o = self.olhar_de(w, id);
        let dir = andando
            .try_normalize()
            .unwrap_or(-Vec3::new(o.x, 0.0, if d2 { 0.0 } else { o.z }).normalize_or(Vec3::NEG_Z));
        let l = self.jog.lutas.entry(id.to_string()).or_default();
        l.golpe = None;
        l.esquiva_dir = dir * d.velocidade;
        l.esquiva_ate = agora + f64::from(d.duracao_s);
        l.esquiva_pronta = l.esquiva_ate + f64::from(d.espera_s);
        l.invulneravel_ate = l.invulneravel_ate.max(agora + f64::from(d.invulneravel_s));
        w.emit(WorldEvent::new("combat.dodge", id, "").with("direcao", dir));
        if !d.clipe.is_empty() {
            self.animar(w, id, &d.clipe, 1.0, 1.0, false);
        }
        if let Some(s) = &d.som {
            let p = w.entity_position(id);
            self.tocar_som(w, s, id, p, 1.0, 1.0);
        }
        true
    }

    /// Mantém o embalo da esquiva enquanto ela dura.
    pub(crate) fn embalar_esquiva(&mut self, w: &mut World<GameRules>, id: &str) {
        let Some(l) = self.jog.lutas.get(id) else {
            return;
        };
        let (v, ate) = (l.esquiva_dir, l.esquiva_ate);
        if w.sim.time > ate || v == Vec3::ZERO {
            return;
        }
        match w.velocidade(id) {
            Some(atual) => {
                w.definir_velocidade(id, Vec3::new(v.x, atual.y, v.z));
            }
            None => {
                let dt = w.sim.config.dt;
                self.deslocar(w, id, v * dt);
            }
        }
    }

    // ---- interação ---------------------------------------------------------------------------

    /// Interage, ou repete a resposta se este mesmo pedido já chegou pelo outro caminho neste passo. Sem
    /// `interacao`, é a mais próxima: aí basta ser o mesmo ator, porque a primeira pode ter tirado o alvo.
    pub(crate) fn interagir_uma_vez(
        &mut self,
        w: &mut World<GameRules>,
        ator: &str,
        interacao: Option<&str>,
        alvo: Option<&str>,
        via: Via,
    ) -> Result<InteractionOutcome, GameError> {
        let passo = w.sim.step_index;
        let comando = matches!(via, Via::Comando);
        if let Some((p, id, a, por_comando)) = self.jog.interagiu.get(ator).cloned()
            && p == passo
            && por_comando != comando
            && interacao.is_none_or(|i| i == id)
            && alvo.is_none_or(|x| x == a)
        {
            // só a primeira repetição é eco; outro aperto depois dela é de verdade
            self.jog.interagiu.remove(ator);
            self.erro(
                w,
                "interagir",
                format!("'{id}' de '{ator}' chegou por dois caminhos no mesmo passo: valeu uma"),
            );
            return Ok(InteractionOutcome {
                interacao: id,
                alvo: a,
            });
        }
        let o = match interacao {
            Some(id) => {
                let r = self.interact(w, ator, id, alvo);
                // a tela mostra um passo que já passou: num segundo aperto rápido, a alavanca que ela dizia
                // "ligar" já está ligada. Vale o que o mesmo alvo oferece agora
                match (r, alvo) {
                    (Err(GameError::Indisponivel(m)), Some(a))
                        if via == (Via::Tecla { da_tela: true }) =>
                    {
                        let outra = self
                            .interactions_for(w, ator)
                            .into_iter()
                            .find(|v| v.disponivel && v.alvo == a);
                        match outra {
                            Some(v) => self.interact(w, ator, &v.id, Some(a)),
                            None => {
                                tracing::debug!("interagir com '{a}' não fez nada: {m}");
                                Err(GameError::Indisponivel(m))
                            }
                        }
                    }
                    (r, _) => r,
                }
            }
            None => self.interact_nearest(w, ator),
        }?;
        self.jog.interagiu.insert(
            ator.to_string(),
            (passo, o.interacao.clone(), o.alvo.clone(), comando),
        );
        Ok(o)
    }

    // ---- coletáveis --------------------------------------------------------------------------

    pub(crate) fn processar_coletaveis(&mut self, w: &mut World<GameRules>) {
        let agora = w.sim.time;
        for (id, quando) in self.jog.voltam.clone() {
            if agora + 1e-9 >= quando {
                self.jog.voltam.remove(&id);
                self.mostrar(w, &id);
            }
        }
        if w.game.coletaveis.is_empty() {
            return;
        }
        let jogador = regiao::jogador_id(w);
        for r in w.game.coletaveis.clone() {
            let coisas: Vec<(String, Vec3)> = w
                .entities
                .values()
                .filter(|e| e.tags.contains(&r.tag))
                .filter_map(|e| w.entity_position(&e.id).map(|p| (e.id.clone(), p)))
                .collect();
            if coisas.is_empty() {
                continue;
            }
            let quem: Vec<(String, super::fisica::Capsula)> = w
                .entities
                .values()
                .filter(|e| e.vivo && r.quem.aceita(&e.id, &e.tags, jogador.as_deref()))
                .filter_map(|e| {
                    capsula(w, &e.id, self.combatente(w, &e.id)).map(|c| (e.id.clone(), c))
                })
                .collect();
            for (coisa, p) in coisas {
                let Some((ator, _)) = quem
                    .iter()
                    .find(|(id, c)| *id != coisa && c.distancia(p) <= r.raio)
                else {
                    continue;
                };
                let c = Ctx::de(format!("coletavel:{}", r.id))
                    .com_ator(Some(ator.clone()))
                    .com_alvo(Some(coisa.clone()));
                if !self.avaliar_opt(w, r.condicao.as_ref(), &c) {
                    continue;
                }
                w.emit(WorldEvent::new("pickup", ator, &coisa).with("regra", r.id.as_str()));
                for i in &r.da {
                    self.guardar_item(w, ator, &i.item, i.quantidade, true);
                }
                if let Some(s) = &r.som {
                    self.tocar_som(w, s, ator, Some(p), 1.0, 1.0);
                }
                self.executar(w, &r.efeitos, &c);
                // some: escondida quando volta, retirada quando não
                if r.volta_s > 0.0 && !coisa.contains(world::scene::ID_SEPARATOR) {
                    self.esconder(w, &coisa);
                    self.jog.voltam.insert(coisa, agora + f64::from(r.volta_s));
                } else {
                    self.remover_entidade(w, &coisa);
                }
            }
        }
    }

    /// Manda andar (eixo do mundo: x e -z), com os estados e a mira de quem anda.
    pub(crate) fn andar(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        valor: f32,
        eixo: glam::Vec2,
    ) {
        let d2 = w.scene.dim == Dim::D2;
        let dir = if d2 {
            Vec3::X * eixo.x
        } else {
            Vec3::new(eixo.x, 0.0, -eixo.y)
        };
        let mirando = w.acoes.get(id).is_some_and(|a| a.contains_key("olhar"));
        let hibrido = super::fisica::movida_pelo_rigido(w, id);
        if !mirando && (d2 || !hibrido) && dir.length() > 0.1 {
            self.jog.olhares.insert(id.to_string(), dir.normalize());
        }
        // personagem híbrido anda pelo mundo rígido
        if hibrido {
            let mut params = ValueMap::new();
            params.insert(
                "direcao".into(),
                Value::Vec3(dir * self.fator_de_velocidade(w, id)),
            );
            let mover = InputEvent::Acao {
                entidade: id.to_string(),
                acao: "mover".into(),
                valor,
                eixo,
                params,
            };
            if let Err(e) = w.apply_input(&mover) {
                self.erro(w, id, format!("mover: {e}"));
            }
        }
    }
}
