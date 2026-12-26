//! Itens de uso, fabricação, lojas, construção, necessidades e ciclo de dia.

use super::GameRuntime;
use super::exec::Ctx;
use super::jog::Fabricando;
use super::visoes::{LojaView, NecessidadeView, OfertaView, ReceitaView};
use crate::error::GameError;
use crate::rules::{GameRules, Loja, Oferta, Pilha, Receita};
use glam::Vec3;
use sim_core::Dim;
use world::{Value, World, WorldEvent};

/// Distância para usar uma bancada ou falar com um vendedor, m.
const ALCANCE_ESTACAO: f32 = 3.0;

fn nome_ou<'a>(nome: &'a str, id: &'a str) -> &'a str {
    if nome.is_empty() { id } else { nome }
}

impl GameRuntime {
    fn nome_item(w: &World<GameRules>, item: &str) -> String {
        w.game
            .item(item)
            .map_or(item, |i| nome_ou(&i.nome, item))
            .to_string()
    }

    /// O que falta de uma lista de itens (`None` = tem tudo).
    fn falta(&self, w: &World<GameRules>, id: &str, gasta: &[Pilha]) -> Option<String> {
        gasta.iter().find_map(|p| {
            let tem = self.item_count(id, &p.item);
            (tem < p.quantidade).then(|| {
                format!(
                    "faltam {} de {}",
                    p.quantidade - tem,
                    Self::nome_item(w, &p.item)
                )
            })
        })
    }

    fn vivo(w: &World<GameRules>, id: &str) -> Result<(), GameError> {
        match w.entity(id) {
            None => Err(GameError::NaoExiste("entidade", id.to_string())),
            Some(e) if !e.vivo => Err(GameError::Indisponivel(format!("'{id}' está morta"))),
            Some(_) => Ok(()),
        }
    }

    // ---- itens de uso ------------------------------------------------------------------------

    /// Usa um item do inventário.
    pub(crate) fn usar_item(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        item: &str,
    ) -> Result<(), GameError> {
        Self::vivo(w, id)?;
        if self.item_count(id, item) == 0 {
            return Err(GameError::Indisponivel(format!("'{id}' não tem '{item}'")));
        }
        let c = Ctx::de(format!("uso:{item}")).com_ator(Some(id.to_string()));
        let Some(u) = w.game.uso(item).cloned() else {
            // item de arma: usar é empunhar
            let arma = w
                .game
                .armas
                .iter()
                .find(|a| a.item.as_deref() == Some(item))
                .map(|a| a.id.clone())
                .ok_or_else(|| GameError::Indisponivel(format!("'{item}' não tem uso")))?;
            return self.equipar(w, id, &arma, true);
        };
        if !self.avaliar_opt(w, u.condicao.as_ref(), &c) {
            return Err(GameError::Indisponivel(format!("'{item}' não serve agora")));
        }
        if u.gasta {
            self.tirar_item(w, id, item, 1);
        }
        w.emit(WorldEvent::new("item.used", id, "").with("item", item));
        self.executar(w, &u.efeitos, &c);
        Ok(())
    }

    // ---- fabricação --------------------------------------------------------------------------

    fn impedimento_receita(&self, w: &World<GameRules>, id: &str, r: &Receita) -> Option<String> {
        if let Some(m) = self.falta(w, id, &r.gasta) {
            return Some(m);
        }
        if let Some(tag) = &r.estacao {
            let eu = w.entity_position(id)?;
            let perto = w.entities.values().any(|e| {
                e.vivo
                    && e.tags.contains(tag)
                    && w.entity_position(&e.id)
                        .is_some_and(|p| p.distance(eu) <= ALCANCE_ESTACAO)
            });
            if !perto {
                return Some(format!("precisa estar perto de '{tag}'"));
            }
        }
        let c = Ctx::de(format!("receita:{}", r.id)).com_ator(Some(id.to_string()));
        match &r.condicao {
            Some(t) if !matches!(self.avaliar_puro(w, t, &c), Ok(true)) => {
                Some("ainda não disponível".into())
            }
            _ => None,
        }
    }

    /// Receitas com a situação para uma entidade.
    pub fn recipes_view(&self, w: &World<GameRules>, id: &str) -> Vec<ReceitaView> {
        w.game
            .receitas
            .iter()
            .map(|r| {
                let motivo = self.impedimento_receita(w, id, r);
                ReceitaView {
                    id: r.id.clone(),
                    nome: nome_ou(&r.nome, &r.id).to_string(),
                    disponivel: motivo.is_none(),
                    motivo,
                }
            })
            .collect()
    }

    /// Começa uma fabricação (sem tempo, termina na hora). Os itens saem no começo.
    pub(crate) fn fabricar(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        receita: &str,
    ) -> Result<(), GameError> {
        Self::vivo(w, id)?;
        let r = w
            .game
            .receita(receita)
            .cloned()
            .ok_or_else(|| GameError::NaoExiste("receita", receita.to_string()))?;
        if self.jog.fabricando.contains_key(id) {
            return Err(GameError::Indisponivel("já está fabricando".into()));
        }
        if let Some(m) = self.impedimento_receita(w, id, &r) {
            return Err(GameError::Indisponivel(m));
        }
        for p in &r.gasta {
            self.tirar_item(w, id, &p.item, p.quantidade);
        }
        w.emit(WorldEvent::new("craft.start", id, "").with("receita", receita));
        if r.tempo_s > 0.0 {
            self.jog.fabricando.insert(
                id.to_string(),
                Fabricando {
                    receita: receita.to_string(),
                    fim: w.sim.time + r.tempo_s as f64,
                },
            );
        } else {
            self.entregar(w, id, &r);
        }
        Ok(())
    }

    fn entregar(&mut self, w: &mut World<GameRules>, id: &str, r: &Receita) {
        for p in &r.produz {
            self.guardar_item(w, id, &p.item, p.quantidade, true);
        }
        w.emit(WorldEvent::new("craft.done", id, "").with("receita", r.id.as_str()));
    }

    // ---- loja --------------------------------------------------------------------------------

    fn estoque(&self, loja: &str, o: &Oferta) -> Option<u32> {
        let inicial = o.estoque?;
        Some(
            self.jog
                .estoques
                .get(&format!("{loja}|{}", o.item))
                .copied()
                .unwrap_or(inicial),
        )
    }

    /// Loja com preços, estoque e saldo do comprador.
    pub fn shop_view(&self, w: &World<GameRules>, loja: &str, id: &str) -> Option<LojaView> {
        let l = w.game.loja(loja)?;
        Some(LojaView {
            id: l.id.clone(),
            nome: nome_ou(&l.nome, &l.id).to_string(),
            saldo: self.item_count(id, &l.moeda),
            ofertas: l
                .ofertas
                .iter()
                .map(|o| OfertaView {
                    item: o.item.clone(),
                    nome: Self::nome_item(w, &o.item),
                    compra: o.compra,
                    venda: o.venda,
                    estoque: self.estoque(&l.id, o),
                })
                .collect(),
        })
    }

    fn balcao(
        w: &World<GameRules>,
        loja: &str,
        item: &str,
        id: &str,
    ) -> Result<(Loja, Oferta), GameError> {
        Self::vivo(w, id)?;
        let l = w
            .game
            .loja(loja)
            .cloned()
            .ok_or_else(|| GameError::NaoExiste("loja", loja.to_string()))?;
        let o = l
            .ofertas
            .iter()
            .find(|o| o.item == item)
            .cloned()
            .ok_or_else(|| GameError::NaoExiste("oferta", item.to_string()))?;
        if let Some(v) = &l.entidade {
            let v = v.strip_prefix('/').unwrap_or(v);
            let perto = w.entity(v).is_some_and(|e| e.vivo)
                && matches!(
                    (w.entity_position(v), w.entity_position(id)),
                    (Some(a), Some(b)) if a.distance(b) <= ALCANCE_ESTACAO
                );
            if !perto {
                return Err(GameError::Indisponivel("o vendedor está longe".into()));
            }
        }
        Ok((l, o))
    }

    /// Compra da loja.
    pub(crate) fn comprar(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        loja: &str,
        item: &str,
        quantidade: u32,
    ) -> Result<(), GameError> {
        let (l, o) = Self::balcao(w, loja, item, id)?;
        let n = quantidade.max(1);
        let preco = o
            .compra
            .ok_or_else(|| GameError::Indisponivel(format!("'{item}' não está à venda")))?
            .checked_mul(n)
            .ok_or_else(|| GameError::Indisponivel("quantidade alta demais".into()))?;
        let estoque = self.estoque(loja, &o);
        if estoque.is_some_and(|e| e < n) {
            return Err(GameError::Indisponivel("sem estoque".into()));
        }
        if self.item_count(id, &l.moeda) < preco {
            return Err(GameError::Indisponivel("dinheiro insuficiente".into()));
        }
        self.tirar_item(w, id, &l.moeda, preco);
        self.guardar_item(w, id, item, n, true);
        if let Some(e) = estoque {
            self.jog.estoques.insert(format!("{loja}|{item}"), e - n);
        }
        w.emit(
            WorldEvent::new("shop.trade", id, loja)
                .with("item", item)
                .with("quantidade", n as i64)
                .with("preco", preco as i64),
        );
        Ok(())
    }

    /// Vende para a loja.
    pub(crate) fn vender(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        loja: &str,
        item: &str,
        quantidade: u32,
    ) -> Result<(), GameError> {
        let (l, o) = Self::balcao(w, loja, item, id)?;
        let n = quantidade.max(1);
        let preco = o
            .venda
            .ok_or_else(|| GameError::Indisponivel(format!("a loja não compra '{item}'")))?
            .checked_mul(n)
            .ok_or_else(|| GameError::Indisponivel("quantidade alta demais".into()))?;
        if self.item_count(id, item) < n {
            return Err(GameError::Indisponivel(format!(
                "'{id}' não tem {n} de '{item}'"
            )));
        }
        self.tirar_item(w, id, item, n);
        self.guardar_item(w, id, &l.moeda, preco, true);
        if let Some(e) = self.estoque(loja, &o) {
            self.jog
                .estoques
                .insert(format!("{loja}|{item}"), e.saturating_add(n));
        }
        w.emit(
            WorldEvent::new("shop.trade", id, loja)
                .with("item", item)
                .with("quantidade", n as i64)
                .with("preco", -(preco as i64)),
        );
        Ok(())
    }

    // ---- construção --------------------------------------------------------------------------

    /// Constrói num ponto (`None` = à frente). Devolve o id da construção.
    pub(crate) fn construir(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        construcao: &str,
        ponto: Option<Vec3>,
        guinada_graus: f32,
    ) -> Result<String, GameError> {
        Self::vivo(w, id)?;
        let d = w
            .game
            .construcao(construcao)
            .cloned()
            .ok_or_else(|| GameError::NaoExiste("construção", construcao.to_string()))?;
        let eu = w
            .entity_position(id)
            .ok_or_else(|| GameError::Indisponivel(format!("'{id}' sem posição")))?;
        let d2 = w.scene.dim == Dim::D2;
        let mut p = ponto.filter(|p| p.is_finite()).unwrap_or_else(|| {
            let o = self.olhar_de(w, id);
            eu + Vec3::new(o.x, 0.0, o.z).normalize_or(Vec3::X) * (d.espaco + 1.0).min(d.alcance)
        });
        if d.grade > 0.0 {
            p.x = (p.x / d.grade).round() * d.grade;
            if !d2 {
                p.z = (p.z / d.grade).round() * d.grade;
            }
        }
        if d2 {
            p.z = w.scene.sim.plane_z;
        }
        if p.distance(eu) > d.alcance + 0.01 {
            return Err(GameError::Indisponivel("longe demais".into()));
        }
        if let Some(h) = w.ground_height(p.x, p.z).filter(|h| (h - p.y).abs() < 2.5) {
            p.y = h;
        }
        let ocupado = w.entities.values().any(|e| {
            e.tags.iter().any(|t| t == "construcao")
                && w.entity_position(&e.id)
                    .is_some_and(|q| q.distance(p) < d.espaco)
        });
        if ocupado {
            return Err(GameError::Indisponivel("lugar ocupado".into()));
        }
        if let Some(m) = self.falta(w, id, &d.gasta) {
            return Err(GameError::Indisponivel(m));
        }
        let mut tags = d.tags.clone();
        tags.push("construcao".into());
        let nova = self
            .criar_entidade(w, &d.id, &d.modelo, p, guinada_graus, &tags)
            .ok_or_else(|| GameError::Outro(format!("não deu para criar '{construcao}'")))?;
        for x in &d.gasta {
            self.tirar_item(w, id, &x.item, x.quantidade);
        }
        w.emit(
            WorldEvent::new("build.done", id, &nova)
                .with("construcao", construcao)
                .with("ponto", p),
        );
        let c = Ctx::de(format!("construcao:{construcao}"))
            .com_ator(Some(id.to_string()))
            .com_alvo(Some(nova.clone()));
        self.executar(w, &d.ao_construir, &c);
        Ok(nova)
    }

    // ---- necessidades e dia ------------------------------------------------------------------

    /// Necessidades que valem para uma entidade.
    pub fn needs_view(&self, w: &World<GameRules>, id: &str) -> Vec<NecessidadeView> {
        w.game
            .necessidades
            .iter()
            .filter(|n| self.nome(w, &n.entidade, &Ctx::default()) == id)
            .filter_map(|n| {
                let e = w.entity(id)?;
                Some(NecessidadeView {
                    id: n.id.clone(),
                    nome: nome_ou(&n.nome, &n.id).to_string(),
                    valor: e
                        .props
                        .get(&n.id)
                        .and_then(Value::as_f32)
                        .unwrap_or(n.maximo),
                    maximo: n.maximo,
                })
            })
            .collect()
    }

    /// Soma a uma necessidade, entre 0 e o máximo.
    pub(crate) fn repor(
        &mut self,
        w: &mut World<GameRules>,
        necessidade: &str,
        quanto: f32,
        onde: &str,
    ) {
        let Some(n) = w.game.necessidade(necessidade).cloned() else {
            self.erro(w, onde, format!("necessidade '{necessidade}' não existe"));
            return;
        };
        let id = self.nome(w, &n.entidade, &Ctx::default());
        if let Some(e) = w.entity_mut(&id) {
            let v = e
                .props
                .get(&n.id)
                .and_then(Value::as_f32)
                .unwrap_or(n.maximo);
            let novo = (v + quanto).clamp(0.0, n.maximo);
            e.props.insert(n.id.clone(), Value::Float(novo as f64));
        }
    }

    /// Necessidades, fabricações com tempo e ciclo de dia.
    pub(crate) fn processar_sobrevivencia(&mut self, w: &mut World<GameRules>) {
        let dt = w.sim.config.dt;
        let agora = w.sim.time;
        for n in w.game.necessidades.clone() {
            let c = Ctx::de(format!("necessidade:{}", n.id));
            let id = self.nome(w, &n.entidade, &c);
            if !w.entity(&id).is_some_and(|e| e.vivo) {
                continue;
            }
            let c = c.com_ator(Some(id.clone()));
            let cai = self.avaliar_opt(w, n.condicao.as_ref(), &c);
            let molhado = if n.molhado_gasta > 0.0 {
                w.molhado(&id).unwrap_or(0.0)
            } else {
                0.0
            };
            let taxa = if cai {
                -n.por_minuto / 60.0 * (1.0 + n.molhado_gasta * molhado)
            } else {
                n.recupera
            };
            let Some(e) = w.entity_mut(&id) else {
                continue;
            };
            let v = e
                .props
                .get(&n.id)
                .and_then(Value::as_f64)
                .unwrap_or(n.maximo as f64);
            let novo = (v + (taxa * dt) as f64).clamp(0.0, n.maximo as f64);
            e.props.insert(n.id.clone(), Value::Float(novo));
            let chave = format!("{id}|{}", n.id);
            if novo > 0.0 {
                self.jog.necessidades_zeradas.remove(&chave);
                continue;
            }
            if self.jog.necessidades_zeradas.insert(chave) {
                w.emit(WorldEvent::new("need.empty", &id, "").with("necessidade", n.id.as_str()));
                self.executar(w, &n.ao_zerar, &c);
            }
            if n.dano > 0.0 {
                self.dano(w, &id, n.dano * dt, &n.id);
            }
        }
        for (id, f) in self.jog.fabricando.clone() {
            if agora + 1e-9 < f.fim {
                continue;
            }
            self.jog.fabricando.remove(&id);
            if let Some(r) = w.game.receita(&f.receita).cloned()
                && w.entities.contains_key(&id)
            {
                self.entregar(w, &id, &r);
            }
        }
        let ciclo = w.game.ciclo.clone();
        let h = w.clock.hour_of_day() as f32;
        let dia = if ciclo.amanhecer <= ciclo.anoitecer {
            h >= ciclo.amanhecer && h < ciclo.anoitecer
        } else {
            h >= ciclo.amanhecer || h < ciclo.anoitecer
        };
        let antes = self.jog.de_dia.replace(dia);
        if antes.is_some_and(|a| a != dia) {
            let (tipo, efeitos) = if dia {
                ("day.sunrise", &ciclo.ao_amanhecer)
            } else {
                ("day.sunset", &ciclo.ao_anoitecer)
            };
            let n = w.clock.absolute_days().floor() as i64;
            w.emit(WorldEvent::new(tipo, "ciclo", "").with("dia", n));
            let c = Ctx::de("ciclo").com_ator(crate::regiao::jogador_id(w));
            self.executar(w, efeitos, &c);
        }
    }

    /// É dia, pelo ciclo da fase.
    pub(crate) fn de_dia(&self) -> bool {
        self.jog.de_dia.unwrap_or(true)
    }
}
