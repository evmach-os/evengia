//! Estado da música por regra, com prioridade e histerese (o crate `audio` faz a transição).

use super::GameRuntime;
use super::exec::Ctx;
use crate::rules::GameRules;
use world::{World, WorldEvent};

impl GameRuntime {
    /// Decide o estado de música do passo e emite `music.state` quando muda.
    pub(crate) fn processar_musica(&mut self, w: &mut World<GameRules>) {
        let m = w.game.musica.clone();
        let agora = w.sim.time;
        for r in &m.regras {
            let c = Ctx::de(format!("musica:{}", r.chave()));
            let v = self.avaliar(w, &r.condicao, &c);
            let e = self
                .estado
                .musica
                .regras
                .entry(r.chave().to_string())
                .or_insert((None, None));
            if v {
                if e.0.is_none() {
                    e.0 = Some(agora);
                }
                e.1 = None;
            } else {
                e.0 = None;
                if e.1.is_none() {
                    e.1 = Some(agora);
                }
            }
        }
        let chaves: Vec<&str> = m.regras.iter().map(|r| r.chave()).collect();
        self.estado
            .musica
            .regras
            .retain(|k, _| chaves.contains(&k.as_str()));
        let mut escolhida: Option<&crate::rules::RegraMusica> = None;
        for r in &m.regras {
            let (vd, fd) = self
                .estado
                .musica
                .regras
                .get(r.chave())
                .copied()
                .unwrap_or((None, None));
            let entrou = vd.is_some_and(|t| agora - t + 1e-9 >= r.entrar_apos_s as f64);
            let mantem = self.estado.musica.regra_atual.as_deref() == Some(r.chave())
                && fd.is_some_and(|t| agora - t < r.sair_apos_s as f64);
            if (entrou || mantem) && escolhida.is_none_or(|e| r.prioridade > e.prioridade) {
                escolhida = Some(r);
            }
        }
        self.estado.musica.regra_atual = escolhida.map(|r| r.chave().to_string());
        let novo = self
            .estado
            .musica
            .forcado
            .clone()
            .or_else(|| escolhida.map(|r| r.estado.clone()))
            .unwrap_or_else(|| m.padrao.clone());
        if novo != self.estado.musica.atual {
            let anterior = std::mem::replace(&mut self.estado.musica.atual, novo.clone());
            let origem = if self.estado.musica.forcado.is_some() {
                "efeito".to_string()
            } else {
                escolhida.map_or("padrao".to_string(), |r| r.chave().to_string())
            };
            w.emit(
                WorldEvent::new("music.state", &origem, "")
                    .with("estado", novo.as_str())
                    .with("anterior", anterior.as_str())
                    .with("transicao_s", m.transicao_s),
            );
        }
    }
}
