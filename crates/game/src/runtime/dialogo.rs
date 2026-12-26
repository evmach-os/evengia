//! Diálogos (árvore de falas com opções) e interações (ações entre ator e alvo).

use super::exec::Ctx;
use super::{
    DialogView, DialogoAtivo, GameRuntime, InteractionOutcome, InteractionView, OpcaoView,
};
use crate::error::GameError;
use crate::regiao;
use crate::rules::{GameRules, TipoInteracao, duracao_fala};
use world::{Value, World, WorldEvent};

/// Saltos máximos entre nós sem fala (nós com condição falsa).
const MAX_SALTOS: usize = 64;

impl GameRuntime {
    // ---- diálogos ----------------------------------------------------------------------------

    /// Inicia um diálogo (encerra o que estiver ativo).
    pub(crate) fn iniciar_dialogo(&mut self, w: &mut World<GameRules>, id: &str, c: &Ctx) {
        let id = id.strip_prefix('/').unwrap_or(id).to_string();
        let Some(def) = w.game.dialogo(&id).cloned() else {
            self.erro(w, &c.origem, format!("diálogo '{id}' não existe"));
            return;
        };
        if self.estado.dialogo.is_some() {
            self.encerrar_dialogo(w, "interrompido");
        }
        let Some(inicio) = def.no_inicial().map(str::to_string) else {
            self.erro(w, &c.origem, format!("diálogo '{id}' sem nós"));
            return;
        };
        self.estado.serial += 1;
        let serial = self.estado.serial;
        let ator = c.ator.clone().or_else(|| regiao::jogador_id(w));
        w.emit(
            WorldEvent::new("dialog.start", &id, ator.as_deref().unwrap_or(""))
                .with("dialogo", id.as_str()),
        );
        self.entrar_no(w, &id, &inicio, ator, c.alvo.clone(), serial);
    }

    fn entrar_no(
        &mut self,
        w: &mut World<GameRules>,
        dialogo: &str,
        no: &str,
        ator: Option<String>,
        alvo: Option<String>,
        serial: u64,
    ) {
        let Some(def) = w.game.dialogo(dialogo).cloned() else {
            self.encerrar_dialogo(w, "diálogo removido");
            return;
        };
        let c = Ctx::de(format!("dialogo:{dialogo}"))
            .com_ator(ator.clone())
            .com_alvo(alvo.clone());
        let mut atual = no.to_string();
        for _ in 0..MAX_SALTOS {
            let Some(n) = def.no(&atual).cloned() else {
                self.erro(w, &c.origem, format!("nó '{atual}' não existe"));
                self.estado.dialogo = None;
                w.emit(
                    WorldEvent::new("dialog.end", dialogo, "")
                        .with("dialogo", dialogo)
                        .with("motivo", "nó inexistente"),
                );
                return;
            };
            if let Some(cond) = &n.condicao
                && !self.avaliar(w, cond, &c)
            {
                match &n.proximo {
                    Some(p) => {
                        atual = p.clone();
                        continue;
                    }
                    None => {
                        self.estado.dialogo = Some(self.ativo_vazio(dialogo, &atual, &c, serial));
                        self.encerrar_dialogo(w, "fim");
                        return;
                    }
                }
            }
            let falante = if n.falante.is_empty() {
                c.alvo.clone().unwrap_or_default()
            } else {
                self.nome(w, &n.falante, &c)
            };
            let ouvinte = if n.ouvinte.is_empty() {
                c.ator.clone().unwrap_or_default()
            } else {
                self.nome(w, &n.ouvinte, &c)
            };
            let dur = duracao_fala(n.duracao_s, &n.texto) as f64;
            let mut visiveis = Vec::new();
            for (i, o) in n.opcoes.iter().enumerate() {
                if self.avaliar_opt(w, o.condicao.as_ref(), &c) {
                    visiveis.push(i);
                }
            }
            let agora = w.sim.time;
            let visao = DialogView {
                dialogo: dialogo.to_string(),
                no: n.id.clone(),
                falante: falante.clone(),
                ouvinte: ouvinte.clone(),
                texto: n.texto.clone(),
                audio: n.audio.clone(),
                opcoes: visiveis
                    .iter()
                    .enumerate()
                    .map(|(k, &i)| OpcaoView {
                        indice: k,
                        texto: n.opcoes[i].texto.clone(),
                    })
                    .collect(),
                aguardando_escolha: !visiveis.is_empty(),
                restante_s: dur,
            };
            let textos: Vec<Value> = visao
                .opcoes
                .iter()
                .map(|o| Value::Text(o.texto.clone()))
                .collect();
            self.estado.dialogo = Some(DialogoAtivo {
                id: dialogo.to_string(),
                no: n.id.clone(),
                ator: c.ator.clone(),
                alvo: c.alvo.clone(),
                desde: agora,
                fim_linha: agora + dur,
                opcoes: visiveis,
                serial,
                visao,
            });
            let mut extra = world::ValueMap::new();
            extra.insert("dialogo".into(), Value::Text(dialogo.to_string()));
            extra.insert("no".into(), Value::Text(n.id.clone()));
            extra.insert("opcoes".into(), Value::List(textos));
            self.falar(
                w,
                &falante,
                &ouvinte,
                &n.texto,
                dur as f32,
                n.audio.as_deref(),
                &c.origem,
                Some(extra),
            );
            if let Some(x) = &n.expressao {
                w.emit(
                    WorldEvent::new("face.expression", &falante, "")
                        .with("expressao", x.as_str())
                        .with("intensidade", 1.0)
                        .with("duracao_s", dur as f32),
                );
            }
            if let Some(a) = &n.animacao {
                self.animar(w, &falante, a, 1.0, 1.0, false);
            }
            self.executar(w, &n.efeitos, &c);
            return;
        }
        self.erro(
            w,
            &c.origem,
            "saltos demais entre nós (ciclo de condições?)",
        );
        self.estado.dialogo = Some(self.ativo_vazio(dialogo, &atual, &c, serial));
        self.encerrar_dialogo(w, "ciclo");
    }

    fn ativo_vazio(&self, dialogo: &str, no: &str, c: &Ctx, serial: u64) -> DialogoAtivo {
        DialogoAtivo {
            id: dialogo.to_string(),
            no: no.to_string(),
            ator: c.ator.clone(),
            alvo: c.alvo.clone(),
            desde: 0.0,
            fim_linha: 0.0,
            opcoes: Vec::new(),
            serial,
            visao: DialogView {
                dialogo: dialogo.to_string(),
                no: no.to_string(),
                falante: String::new(),
                ouvinte: String::new(),
                texto: String::new(),
                audio: None,
                opcoes: Vec::new(),
                aguardando_escolha: false,
                restante_s: 0.0,
            },
        }
    }

    /// Encerra o diálogo ativo (`dialog.end` e efeitos `ao_terminar`).
    pub(crate) fn encerrar_dialogo(&mut self, w: &mut World<GameRules>, motivo: &str) {
        let Some(d) = self.estado.dialogo.take() else {
            return;
        };
        w.emit(
            WorldEvent::new("dialog.end", &d.id, d.ator.as_deref().unwrap_or(""))
                .with("dialogo", d.id.as_str())
                .with("motivo", motivo),
        );
        if let Some(def) = w.game.dialogo(&d.id).cloned() {
            let c = Ctx::de(format!("dialogo:{}", d.id))
                .com_ator(d.ator.clone())
                .com_alvo(d.alvo.clone());
            self.executar(w, &def.ao_terminar, &c);
        }
    }

    fn seguir(&mut self, w: &mut World<GameRules>, d: &DialogoAtivo, proximo: Option<String>) {
        match proximo {
            Some(p) => self.entrar_no(w, &d.id, &p, d.ator.clone(), d.alvo.clone(), d.serial),
            None => self.encerrar_dialogo(w, "fim"),
        }
    }

    /// Avança falas sem opções depois do tempo de fala.
    pub(crate) fn processar_dialogo(&mut self, w: &mut World<GameRules>) {
        let Some(d) = self.estado.dialogo.clone() else {
            return;
        };
        let agora = w.sim.time;
        if let Some(a) = self.estado.dialogo.as_mut() {
            a.visao.restante_s = (a.fim_linha - agora).max(0.0);
        }
        if !d.opcoes.is_empty() || agora + 1e-9 < d.fim_linha {
            return;
        }
        let proximo = w
            .game
            .dialogo(&d.id)
            .and_then(|x| x.no(&d.no))
            .and_then(|n| n.proximo.clone());
        self.seguir(w, &d, proximo);
    }

    /// Escolhe a opção `indice` (entre as visíveis) do diálogo ativo.
    pub fn choose(&mut self, w: &mut World<GameRules>, indice: usize) -> Result<(), GameError> {
        let d = self.estado.dialogo.clone().ok_or(GameError::SemDialogo)?;
        let real = *d
            .opcoes
            .get(indice)
            .ok_or(GameError::OpcaoInvalida(indice))?;
        let op = w
            .game
            .dialogo(&d.id)
            .and_then(|x| x.no(&d.no))
            .and_then(|n| n.opcoes.get(real))
            .cloned()
            .ok_or_else(|| GameError::NaoExiste("opção de diálogo", format!("{}#{real}", d.no)))?;
        w.emit(
            WorldEvent::new("dialog.choice", d.ator.as_deref().unwrap_or(""), &d.id)
                .with("dialogo", d.id.as_str())
                .with("no", d.no.as_str())
                .with("opcao", indice as i64)
                .with("texto", op.texto.as_str()),
        );
        let c = Ctx::de(format!("dialogo:{}", d.id))
            .com_ator(d.ator.clone())
            .com_alvo(d.alvo.clone());
        self.executar(w, &op.efeitos, &c);
        let ainda = self
            .estado
            .dialogo
            .as_ref()
            .is_some_and(|x| x.serial == d.serial && x.no == d.no);
        if ainda {
            self.seguir(w, &d, op.proximo);
        }
        Ok(())
    }

    /// Pula a fala atual (nós sem opções).
    pub fn advance_dialog(&mut self, w: &mut World<GameRules>) -> Result<(), GameError> {
        let d = self.estado.dialogo.clone().ok_or(GameError::SemDialogo)?;
        if !d.opcoes.is_empty() {
            return Err(GameError::Outro(
                "a fala tem opções: escolha uma".to_string(),
            ));
        }
        let proximo = w
            .game
            .dialogo(&d.id)
            .and_then(|x| x.no(&d.no))
            .and_then(|n| n.proximo.clone());
        self.seguir(w, &d, proximo);
        Ok(())
    }

    // ---- interações --------------------------------------------------------------------------

    /// Interações ao alcance do ator (com a pré-condição avaliada), da mais prioritária e
    /// próxima para a menos.
    pub fn interactions_for(&self, w: &World<GameRules>, ator: &str) -> Vec<InteractionView> {
        let ator = ator.strip_prefix('/').unwrap_or(ator);
        let Some(a) = w.entity(ator) else {
            return Vec::new();
        };
        if !a.vivo {
            return Vec::new();
        }
        let Some(pa) = w.entity_position(ator) else {
            return Vec::new();
        };
        let jogador = regiao::jogador_id(w);
        let mut out = Vec::new();
        for it in &w.game.interacoes {
            if !it.ator.aceita(ator, &a.tags, jogador.as_deref()) {
                continue;
            }
            let mut alvos: Vec<String> = Vec::new();
            if let Some(e) = &it.entidade {
                let c = Ctx::de("").com_ator(Some(ator.to_string()));
                alvos.push(self.nome(w, e, &c));
            }
            if let Some(t) = &it.tag {
                alvos.extend(
                    w.entities
                        .values()
                        .filter(|e| e.tags.contains(t) && e.id != ator)
                        .map(|e| e.id.clone()),
                );
            }
            for alvo in alvos {
                if it.uma_vez
                    && self
                        .estado
                        .interacoes_usadas
                        .contains(&format!("{}@{alvo}", it.id))
                {
                    continue;
                }
                let Some(e) = w.entity(&alvo) else {
                    continue;
                };
                // de um corpo no chão só se pega o que ele traz; não se conversa nem se usa
                let corpo = self
                    .jog
                    .lutas
                    .get(&alvo)
                    .is_some_and(|l| l.morto_em.is_some());
                if !e.vivo && !(corpo && it.tipo == TipoInteracao::Pegar) {
                    continue;
                }
                let Some(pb) = w.entity_position(&alvo) else {
                    continue;
                };
                let d = pa.distance(pb);
                if d > it.alcance {
                    continue;
                }
                let c = Ctx::de(format!("interacao:{}", it.id))
                    .com_ator(Some(ator.to_string()))
                    .com_alvo(Some(alvo.clone()));
                let (disponivel, motivo) = match &it.condicao {
                    None => (true, None),
                    Some(cond) => match self.avaliar_puro(w, cond, &c) {
                        Ok(true) => (true, None),
                        Ok(false) => (false, Some(format!("pré-condição falsa: {cond}"))),
                        Err(e) => (false, Some(e.to_string())),
                    },
                };
                out.push(InteractionView {
                    id: it.id.clone(),
                    tipo: it.tipo.nome().to_string(),
                    rotulo: if it.rotulo.is_empty() {
                        format!("{} {alvo}", it.tipo.nome())
                    } else {
                        it.rotulo.clone()
                    },
                    alvo,
                    distancia: d,
                    disponivel,
                    motivo,
                    prioridade: it.prioridade,
                });
            }
        }
        out.sort_by(|x, y| {
            y.disponivel
                .cmp(&x.disponivel)
                .then(y.prioridade.cmp(&x.prioridade))
                .then(x.distancia.total_cmp(&y.distancia))
                .then(x.id.cmp(&y.id))
                .then(x.alvo.cmp(&y.alvo))
        });
        out
    }

    /// Executa uma interação (precisa estar ao alcance e com a pré-condição verdadeira).
    pub fn interact(
        &mut self,
        w: &mut World<GameRules>,
        ator: &str,
        interacao: &str,
        alvo: Option<&str>,
    ) -> Result<InteractionOutcome, GameError> {
        let ator = ator.strip_prefix('/').unwrap_or(ator).to_string();
        let interacao = interacao.strip_prefix('/').unwrap_or(interacao);
        let def = w
            .game
            .interacao(interacao)
            .cloned()
            .ok_or_else(|| GameError::NaoExiste("interação", interacao.to_string()))?;
        let views = self.interactions_for(w, &ator);
        let v = views
            .into_iter()
            .find(|v| v.id == interacao && alvo.is_none_or(|a| v.alvo == a))
            .ok_or_else(|| {
                GameError::Indisponivel(format!(
                    "'{interacao}' fora de alcance (ou sem alvo) para '{ator}'"
                ))
            })?;
        if !v.disponivel {
            return Err(GameError::Indisponivel(
                v.motivo.unwrap_or_else(|| interacao.to_string()),
            ));
        }
        if def.uma_vez {
            self.estado
                .interacoes_usadas
                .insert(format!("{}@{}", def.id, v.alvo));
        }
        w.emit(
            WorldEvent::new("interaction", &ator, &v.alvo)
                .with("interacao", def.id.as_str())
                .with("tipo", def.tipo.nome()),
        );
        let c = Ctx::de(format!("interacao:{}", def.id))
            .com_ator(Some(ator.clone()))
            .com_alvo(Some(v.alvo.clone()));
        self.executar(w, &def.efeitos, &c);
        Ok(InteractionOutcome {
            interacao: def.id,
            alvo: v.alvo,
        })
    }

    /// Executa a interação disponível mais prioritária e próxima (ação `interagir`).
    pub fn interact_nearest(
        &mut self,
        w: &mut World<GameRules>,
        ator: &str,
    ) -> Result<InteractionOutcome, GameError> {
        let v = self
            .interactions_for(w, ator)
            .into_iter()
            .find(|v| v.disponivel)
            .ok_or_else(|| GameError::Indisponivel(format!("nada para '{ator}' interagir")))?;
        self.interact(w, ator, &v.id, Some(&v.alvo))
    }
}
