//! Sons de regra: resolve o som citado (declarado, arquivo ou receita de síntese) e emite
//! `audio.play` / `audio.stop`, que o crate `audio` toca a partir do quadro publicado. Os sorteios
//! (arquivo e tom) saem do gerador do jogo, então o replay toca igual.

use super::GameRuntime;
use crate::rules::{CanalSom, GameRules, SomDef};
use glam::Vec3;
use world::{Value, World, WorldEvent};

/// Chave de um som que repete: a mesma para tocar e parar.
fn chave(origem: &str, som: &str) -> String {
    format!("{origem}|{som}")
}

impl GameRuntime {
    /// Definição de um som citado: a declarada, ou uma feita na hora de um caminho (`/` no
    /// texto) ou de uma receita de síntese.
    pub(crate) fn som_def(w: &World<GameRules>, som: &str) -> SomDef {
        w.game.som(som).cloned().unwrap_or_else(|| {
            let mut d = SomDef {
                id: som.to_string(),
                ..SomDef::default()
            };
            if som.contains('/') {
                d.arquivos.push(som.to_string());
            } else {
                d.sintese = som.to_string();
            }
            d
        })
    }

    /// Toca um som de `origem` (entidade ou regra), com posição opcional.
    pub(crate) fn tocar_som(
        &mut self,
        w: &mut World<GameRules>,
        som: &str,
        origem: &str,
        pos: Option<Vec3>,
        volume: f32,
        tom: f32,
    ) {
        if som.is_empty() {
            return;
        }
        let d = Self::som_def(w, som);
        let arquivo = if d.arquivos.is_empty() {
            String::new()
        } else {
            let i = self.estado.rng.below(d.arquivos.len() as u32) as usize;
            d.arquivos[i].clone()
        };
        let sorteio = self.estado.rng.next_f32() * 2.0 - 1.0;
        let tom = (tom * (1.0 + d.variacao_tom * sorteio)).clamp(0.1, 8.0);
        let canal = match d.canal {
            CanalSom::Efeitos => "efeitos",
            CanalSom::Interface => "interface",
            CanalSom::Vozes => "vozes",
        };
        let mut ev = WorldEvent::new("audio.play", origem, "")
            .with("som", som)
            .with("arquivo", arquivo.as_str())
            .with("sintese", d.sintese.as_str())
            .with("volume", d.volume * volume)
            .with("tom", tom)
            .with("canal", canal)
            .with("repetir", d.repetir)
            .with("alcance", d.alcance)
            .with("chave", chave(origem, som).as_str());
        if let Some(p) = pos {
            ev.dados.insert("pos".into(), Value::Vec3(p));
        }
        w.emit(ev);
    }

    /// Para um som que repete.
    pub(crate) fn parar_som(w: &mut World<GameRules>, som: &str, origem: &str) {
        w.emit(
            WorldEvent::new("audio.stop", origem, "").with("chave", chave(origem, som).as_str()),
        );
    }
}
