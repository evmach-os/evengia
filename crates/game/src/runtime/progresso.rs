//! Objetivos (grafo com dependências) e fim de fase (vitória, derrota e interação de saída).

use super::exec::Ctx;
use super::{FimDeFase, GameRuntime, Outcome, StatusObjetivo};
use crate::regiao;
use crate::rules::{GameRules, Objetivo, Saida};
use world::{Value, World, WorldEvent};

impl GameRuntime {
    fn status(&self, id: &str) -> StatusObjetivo {
        self.objective_status(id)
    }

    fn mudar_objetivo(
        &mut self,
        w: &mut World<GameRules>,
        o: &Objetivo,
        novo: StatusObjetivo,
        motivo: &str,
    ) {
        let agora = w.sim.time;
        self.estado.objetivos.insert(o.id.clone(), (novo, agora));
        let (tipo, efeitos) = match novo {
            StatusObjetivo::Active => ("objective.activated", &o.ao_ativar),
            StatusObjetivo::Done => ("objective.done", &o.ao_concluir),
            StatusObjetivo::Failed => ("objective.failed", &o.ao_falhar),
            StatusObjetivo::Locked => return,
        };
        let mut ev = WorldEvent::new(tipo, &o.id, "")
            .with("id", o.id.as_str())
            .with("titulo", o.titulo.as_str())
            .with("opcional", o.opcional);
        if !motivo.is_empty() {
            ev.dados.insert("motivo".into(), Value::Text(motivo.into()));
        }
        w.emit(ev);
        let c = Ctx::de(format!("objetivo:{}", o.id)).com_ator(regiao::jogador_id(w));
        let efeitos = efeitos.clone();
        self.executar(w, &efeitos, &c);
    }

    /// Ativa, conclui e falha objetivos até estabilizar no passo.
    pub(crate) fn atualizar_objetivos(&mut self, w: &mut World<GameRules>) {
        let objs = w.game.objetivos.clone();
        for _ in 0..=objs.len() {
            let mut mudou = false;
            for o in &objs {
                match self.status(&o.id) {
                    StatusObjetivo::Locked => {
                        let deps: Vec<(String, Option<StatusObjetivo>)> = o
                            .depende_de
                            .iter()
                            .map(|d| {
                                let d = d.strip_prefix('/').unwrap_or(d).to_string();
                                let st = w.game.objetivo(&d).map(|_| self.status(&d));
                                (d, st)
                            })
                            .collect();
                        if let Some((d, _)) = deps
                            .iter()
                            .find(|(_, s)| *s == Some(StatusObjetivo::Failed))
                        {
                            let m = format!("dependência '{d}' falhou");
                            self.mudar_objetivo(w, o, StatusObjetivo::Failed, &m);
                            mudou = true;
                        } else if deps.iter().all(|(_, s)| *s == Some(StatusObjetivo::Done)) {
                            self.mudar_objetivo(w, o, StatusObjetivo::Active, "");
                            mudou = true;
                        }
                    }
                    StatusObjetivo::Active => {
                        let c =
                            Ctx::de(format!("objetivo:{}", o.id)).com_ator(regiao::jogador_id(w));
                        if self.estado.antecipados.remove(&o.id) {
                            self.mudar_objetivo(w, o, StatusObjetivo::Done, "antecipado");
                            mudou = true;
                        } else if o.falhar.as_ref().is_some_and(|f| self.avaliar(w, f, &c)) {
                            self.mudar_objetivo(w, o, StatusObjetivo::Failed, "condição de falha");
                            mudou = true;
                        } else if o.concluir.as_ref().is_some_and(|f| self.avaliar(w, f, &c)) {
                            self.mudar_objetivo(w, o, StatusObjetivo::Done, "");
                            mudou = true;
                        }
                    }
                    StatusObjetivo::Done | StatusObjetivo::Failed => {}
                }
            }
            if !mudou {
                break;
            }
        }
    }

    /// `ConcluirObjetivo`: ativo conclui agora; bloqueado conclui assim que ativar.
    pub(crate) fn concluir_por_efeito(&mut self, w: &mut World<GameRules>, id: &str, onde: &str) {
        let Some(o) = w.game.objetivo(id).cloned() else {
            self.erro(w, onde, format!("objetivo '{id}' não existe"));
            return;
        };
        match self.status(id) {
            StatusObjetivo::Active => self.mudar_objetivo(w, &o, StatusObjetivo::Done, onde),
            StatusObjetivo::Locked => {
                self.estado.antecipados.insert(id.to_string());
            }
            _ => {}
        }
    }

    /// `FalharObjetivo`.
    pub(crate) fn falhar_por_efeito(&mut self, w: &mut World<GameRules>, id: &str, onde: &str) {
        let Some(o) = w.game.objetivo(id).cloned() else {
            self.erro(w, onde, format!("objetivo '{id}' não existe"));
            return;
        };
        if matches!(
            self.status(id),
            StatusObjetivo::Active | StatusObjetivo::Locked
        ) {
            self.mudar_objetivo(w, &o, StatusObjetivo::Failed, onde);
        }
    }

    /// Condições de derrota e depois de vitória.
    pub(crate) fn verificar_finais(&mut self, w: &mut World<GameRules>) {
        for (venceu, lista) in [
            (false, w.game.derrota.clone()),
            (true, w.game.vitoria.clone()),
        ] {
            for f in lista {
                if f.condicoes.is_empty() {
                    continue;
                }
                let c = Ctx::de(format!(
                    "{}:{}",
                    if venceu { "vitoria" } else { "derrota" },
                    f.id
                ))
                .com_ator(regiao::jogador_id(w));
                let ok = if f.qualquer {
                    f.condicoes.iter().any(|x| self.avaliar(w, x, &c))
                } else {
                    f.condicoes.iter().all(|x| self.avaliar(w, x, &c))
                };
                if ok {
                    let motivo = if f.titulo.is_empty() {
                        f.id.clone()
                    } else {
                        f.titulo.clone()
                    };
                    self.terminar(w, venceu, &f.id, &motivo, &f.saida);
                    return;
                }
            }
        }
    }

    /// Encerra a fase e executa a interação de saída.
    pub(crate) fn terminar(
        &mut self,
        w: &mut World<GameRules>,
        venceu: bool,
        id: &str,
        motivo: &str,
        saida: &Saida,
    ) {
        if !self.estado.outcome.jogando() {
            return;
        }
        let fim = FimDeFase {
            id: id.to_string(),
            motivo: motivo.to_string(),
            passo: w.sim.step_index,
            tempo_s: w.sim.time,
            tela: saida.tela.clone(),
            proxima: saida.proxima.clone(),
        };
        self.estado.outcome = if venceu {
            Outcome::Venceu(fim)
        } else {
            Outcome::Perdeu(fim)
        };
        self.persistente.respawn_em = None;
        let tipo = if venceu { "game.won" } else { "game.lost" };
        let mut ev = WorldEvent::new(tipo, id, "")
            .with("final", id)
            .with("motivo", motivo)
            .with("mortes", self.persistente.mortes as i64);
        for (k, v) in [
            ("tela", &saida.tela),
            ("proxima", &saida.proxima),
            ("camera", &saida.camera),
            ("dialogo", &saida.dialogo),
            ("roteiro", &saida.roteiro),
        ] {
            if let Some(x) = v {
                ev.dados.insert(k.into(), Value::Text(x.clone()));
            }
        }
        w.emit(ev);
        let c = Ctx::de(format!(
            "{}:{id}",
            if venceu { "vitoria" } else { "derrota" }
        ))
        .com_ator(regiao::jogador_id(w));
        if let Some(cam) = &saida.camera {
            let cam = self.nome(w, cam, &c);
            self.trocar_camera(w, &cam, saida.transicao, &c.origem);
        }
        if let Some(m) = &saida.musica {
            self.estado.musica.forcado = Some(m.clone());
        }
        if let Some(t) = &saida.tela {
            w.emit(
                WorldEvent::new("ui.show", &c.origem, "")
                    .with("tela", t.as_str())
                    .with("resultado", if venceu { "won" } else { "lost" })
                    .with("motivo", motivo),
            );
        }
        if let Some(d) = &saida.dialogo {
            self.iniciar_dialogo(w, d, &c);
        }
        if let Some(r) = &saida.roteiro {
            self.iniciar_roteiro(w, r);
        }
        self.executar(w, &saida.efeitos, &c);
        if let Some(p) = &saida.proxima {
            w.emit(WorldEvent::new("scene.load", id, "").with("cena", p.as_str()));
        }
    }
}
