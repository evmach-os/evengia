//! Roteiros (linhas do tempo com faixas) e máquinas de estados de missão.

use super::exec::Ctx;
use super::{EstadoMaquina, GameRuntime, RoteiroAtivo};
use crate::cond::tipo_casa;
use crate::regiao;
use crate::rules::{AcaoRoteiro, Effect, GameRules, Maquina, Roteiro};
use world::{World, WorldEvent};

/// Chaves de um roteiro em ordem (instante, faixa, chave).
fn chaves_ordenadas(r: &Roteiro) -> Vec<(f32, usize, usize)> {
    let mut v: Vec<(f32, usize, usize)> = r
        .faixas
        .iter()
        .enumerate()
        .flat_map(|(fi, f)| {
            f.chaves
                .iter()
                .enumerate()
                .map(move |(ci, c)| (c.t, fi, ci))
        })
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    v
}

impl GameRuntime {
    // ---- máquinas ----------------------------------------------------------------------------

    /// Entra num estado (evento `fsm.state` e efeitos `ao_entrar`).
    pub(crate) fn entrar_estado(
        &mut self,
        w: &mut World<GameRules>,
        m: &Maquina,
        para: &str,
        de: Option<&str>,
    ) {
        self.estado.maquinas.insert(
            m.id.clone(),
            EstadoMaquina {
                estado: para.to_string(),
                desde: w.sim.time,
            },
        );
        w.emit(
            WorldEvent::new("fsm.state", &m.id, "")
                .with("maquina", m.id.as_str())
                .with("de", de.unwrap_or(""))
                .with("para", para),
        );
        let Some(e) = m.estados.iter().find(|e| e.id == para) else {
            self.erro(
                w,
                &format!("maquina:{}", m.id),
                format!("estado '{para}' não existe"),
            );
            return;
        };
        let efeitos = e.ao_entrar.clone();
        let c = Ctx::de(format!("maquina:{}", m.id)).com_ator(regiao::jogador_id(w));
        self.executar(w, &efeitos, &c);
    }

    fn sair_estado(&mut self, w: &mut World<GameRules>, m: &Maquina, de: &str) {
        if let Some(e) = m.estados.iter().find(|e| e.id == de) {
            let efeitos = e.ao_sair.clone();
            let c = Ctx::de(format!("maquina:{}", m.id)).com_ator(regiao::jogador_id(w));
            self.executar(w, &efeitos, &c);
        }
    }

    /// Leva a máquina a um estado (efeito `IrPara`).
    pub(crate) fn ir_para(&mut self, w: &mut World<GameRules>, maquina: &str, estado: &str) {
        let Some(m) = w.game.maquina(maquina).cloned() else {
            self.erro(w, "IrPara", format!("máquina '{maquina}' não existe"));
            return;
        };
        let de = self.estado.maquinas.get(maquina).map(|s| s.estado.clone());
        if let Some(d) = &de {
            self.sair_estado(w, &m, d);
        }
        self.entrar_estado(w, &m, estado, de.as_deref());
    }

    /// Avalia as transições (uma por máquina por passo).
    pub(crate) fn processar_maquinas(&mut self, w: &mut World<GameRules>) {
        let agora = w.sim.time;
        for m in w.game.maquinas.clone() {
            let Some(st) = self.estado.maquinas.get(&m.id).cloned() else {
                self.entrar_estado(w, &m, &m.inicial, None);
                continue;
            };
            let Some(estado) = m.estados.iter().find(|e| e.id == st.estado) else {
                continue;
            };
            for t in &estado.transicoes {
                if t.condicao.is_none() && t.evento.is_none() && t.apos_s.is_none() {
                    continue;
                }
                let mut ator = regiao::jogador_id(w);
                if let Some(ev) = &t.evento {
                    let de = t.de.as_ref().map(|d| d.strip_prefix('/').unwrap_or(d));
                    match self
                        .eventos_passo
                        .iter()
                        .find(|e| tipo_casa(ev, &e.tipo) && de.is_none_or(|d| e.origem == d))
                    {
                        Some(e) => ator = Some(e.origem.clone()),
                        None => continue,
                    }
                }
                if let Some(s) = t.apos_s
                    && agora - st.desde + 1e-9 < s as f64
                {
                    continue;
                }
                let c = Ctx::de(format!("maquina:{}", m.id)).com_ator(ator);
                if !self.avaliar_opt(w, t.condicao.as_ref(), &c) {
                    continue;
                }
                self.sair_estado(w, &m, &st.estado);
                self.executar(w, &t.efeitos, &c);
                self.entrar_estado(w, &m, &t.para, Some(&st.estado));
                break;
            }
        }
    }

    // ---- roteiros ----------------------------------------------------------------------------

    /// Toca um roteiro (reinicia se já estiver tocando).
    pub(crate) fn iniciar_roteiro(&mut self, w: &mut World<GameRules>, id: &str) {
        let id = id.strip_prefix('/').unwrap_or(id).to_string();
        let Some(r) = w.game.roteiro(&id).cloned() else {
            self.erro(w, "IniciarRoteiro", format!("roteiro '{id}' não existe"));
            return;
        };
        if self.estado.roteiros.iter().any(|a| a.id == id) {
            self.estado.roteiros.retain(|a| a.id != id);
        }
        self.estado.serial += 1;
        self.estado.roteiros.push(RoteiroAtivo {
            id: id.clone(),
            t: 0.0,
            proxima: 0,
            esperando_desde: None,
            serial: self.estado.serial,
        });
        self.estado.roteiros_iniciados.insert(id.clone());
        w.emit(
            WorldEvent::new("script.start", &id, "")
                .with("roteiro", id.as_str())
                .with("cinematica", r.cinematica)
                .with("duracao_s", r.duracao()),
        );
    }

    /// Para um roteiro (sem os efeitos de fim).
    pub(crate) fn parar_roteiro(&mut self, w: &mut World<GameRules>, id: &str, motivo: &str) {
        let id = id.strip_prefix('/').unwrap_or(id);
        let antes = self.estado.roteiros.len();
        self.estado.roteiros.retain(|a| a.id != id);
        if self.estado.roteiros.len() != antes {
            w.emit(
                WorldEvent::new("script.end", id, "")
                    .with("roteiro", id)
                    .with("motivo", motivo),
            );
        }
    }

    fn executar_chave(&mut self, w: &mut World<GameRules>, r: &str, acao: &AcaoRoteiro) {
        let c = Ctx::de(format!("roteiro:{r}")).com_ator(regiao::jogador_id(w));
        match acao {
            AcaoRoteiro::Camera { camera, transicao } => {
                let id = self.nome(w, camera, &c);
                self.trocar_camera(w, &id, *transicao, &c.origem);
            }
            AcaoRoteiro::Fala {
                falante,
                texto,
                duracao_s,
                audio,
                ouvinte,
            } => {
                let f = self.nome(w, falante, &c);
                let o = self.nome(w, ouvinte, &c);
                let mut extra = world::ValueMap::new();
                extra.insert("roteiro".into(), world::Value::Text(r.to_string()));
                self.falar(
                    w,
                    &f,
                    &o,
                    texto,
                    *duracao_s,
                    audio.as_deref(),
                    &c.origem,
                    Some(extra),
                );
            }
            AcaoRoteiro::Animacao {
                entidade,
                clipe,
                peso,
                velocidade,
                repetir,
            } => {
                let id = self.nome(w, entidade, &c);
                self.animar(w, &id, clipe, *peso, *velocidade, *repetir);
            }
            AcaoRoteiro::Expressao {
                entidade,
                expressao,
                intensidade,
                duracao_s,
            } => {
                self.executar(
                    w,
                    &[Effect::Expressao {
                        entidade: entidade.clone(),
                        expressao: expressao.clone(),
                        intensidade: *intensidade,
                        duracao_s: *duracao_s,
                    }],
                    &c,
                );
            }
            AcaoRoteiro::Evento { tipo, alvo, dados } => {
                self.executar(
                    w,
                    &[Effect::Evento {
                        tipo: tipo.clone(),
                        origem: String::new(),
                        alvo: alvo.clone(),
                        dados: dados.clone(),
                    }],
                    &c,
                );
            }
            AcaoRoteiro::Variavel { nome, valor } => {
                w.set_var(nome, Some(valor.clone()));
            }
            AcaoRoteiro::Esperar { .. } => {}
            AcaoRoteiro::Efeitos { efeitos } => self.executar(w, efeitos, &c),
        }
    }

    /// Inícios automáticos e avanço das linhas do tempo.
    pub(crate) fn processar_roteiros(&mut self, w: &mut World<GameRules>) {
        if self.estado.outcome.jogando() {
            for r in w.game.roteiros.clone() {
                let Some(q) = &r.iniciar_quando else {
                    continue;
                };
                if self.estado.roteiros_iniciados.contains(&r.id) {
                    continue;
                }
                let c = Ctx::de(format!("roteiro:{}", r.id)).com_ator(regiao::jogador_id(w));
                if self.avaliar(w, q, &c) {
                    self.iniciar_roteiro(w, &r.id);
                }
            }
        }
        let dt = w.sim.config.dt as f64;
        let ativos: Vec<(String, u64)> = self
            .estado
            .roteiros
            .iter()
            .map(|a| (a.id.clone(), a.serial))
            .collect();
        for (id, serial) in ativos {
            self.avancar_roteiro(w, &id, serial, dt);
        }
    }

    fn ativo(&self, id: &str, serial: u64) -> Option<RoteiroAtivo> {
        self.estado
            .roteiros
            .iter()
            .find(|a| a.id == id && a.serial == serial)
            .cloned()
    }

    fn guardar_ativo(&mut self, a: &RoteiroAtivo) {
        if let Some(x) = self
            .estado
            .roteiros
            .iter_mut()
            .find(|x| x.id == a.id && x.serial == a.serial)
        {
            *x = a.clone();
        }
    }

    fn avancar_roteiro(&mut self, w: &mut World<GameRules>, id: &str, serial: u64, dt: f64) {
        let Some(def) = w.game.roteiro(id).cloned() else {
            self.estado.roteiros.retain(|a| a.id != id);
            return;
        };
        let Some(mut a) = self.ativo(id, serial) else {
            return;
        };
        let chaves = chaves_ordenadas(&def);
        let agora = w.sim.time;
        let alvo = a.t + dt;
        let mut parado = false;
        while a.proxima < chaves.len() {
            let (tk, fi, ci) = chaves[a.proxima];
            if tk as f64 > alvo + 1e-9 {
                break;
            }
            let acao = def.faixas[fi].chaves[ci].acao.clone();
            if let AcaoRoteiro::Esperar { condicao, limite_s } = &acao {
                let desde = *a.esperando_desde.get_or_insert(agora);
                self.guardar_ativo(&a);
                let c = Ctx::de(format!("roteiro:{id}")).com_ator(regiao::jogador_id(w));
                let ok = self.avaliar(w, condicao, &c)
                    || limite_s.is_some_and(|l| agora - desde + 1e-9 >= l as f64);
                if !ok {
                    a.t = tk as f64;
                    parado = true;
                    break;
                }
                a.esperando_desde = None;
                a.proxima += 1;
                continue;
            }
            a.proxima += 1;
            a.t = a.t.max(tk as f64);
            self.guardar_ativo(&a);
            self.executar_chave(w, id, &acao);
            match self.ativo(id, serial) {
                Some(x) => a = x,
                None => return,
            }
        }
        if !parado {
            a.t = alvo;
        }
        if a.proxima >= chaves.len() && a.t + 1e-9 >= def.duracao() as f64 {
            self.estado
                .roteiros
                .retain(|x| !(x.id == a.id && x.serial == a.serial));
            w.emit(
                WorldEvent::new("script.end", id, "")
                    .with("roteiro", id)
                    .with("motivo", "fim"),
            );
            let c = Ctx::de(format!("roteiro:{id}")).com_ator(regiao::jogador_id(w));
            self.executar(w, &def.ao_terminar, &c);
            if def.repetir {
                self.iniciar_roteiro(w, id);
            }
        } else {
            self.guardar_ativo(&a);
        }
    }
}
