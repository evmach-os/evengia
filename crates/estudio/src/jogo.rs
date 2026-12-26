//! O robô do teste automático ([`agents::playtest::real`]) jogando pelas ferramentas `jogo_*`.

use crate::ferramentas::{Ferramentas, Saida};
use agents::playtest::real::{Aperto, ConfigRobo, JogoReal, SituacaoReal};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::runtime::Handle;

/// Opções do robô a partir dos argumentos da ferramenta.
pub(crate) fn config_do_robo(a: &Value) -> ConfigRobo {
    let padrao = ConfigRobo::default();
    let n = |k: &str, max: u64, p: u32| a[k].as_u64().map_or(p, |v| v.clamp(1, max) as u32);
    ConfigRobo {
        partidas: n("partidas", 10, padrao.partidas),
        rodadas: n("rodadas", 300, padrao.rodadas),
        semente: a["semente"].as_u64().unwrap_or(padrao.semente),
    }
}

/// Comanda o jogo pelas ferramentas. Use de uma thread que possa bloquear, fora do runtime.
pub struct JogoPelasFerramentas {
    ferramentas: Arc<dyn Ferramentas>,
    runtime: Handle,
}

impl JogoPelasFerramentas {
    /// `runtime` executa as chamadas.
    pub fn novo(ferramentas: Arc<dyn Ferramentas>, runtime: Handle) -> Self {
        Self {
            ferramentas,
            runtime,
        }
    }

    fn chamar(&self, nome: &str, args: Value) -> Result<Saida, String> {
        let ignorar = |_| {};
        let s = self
            .runtime
            .block_on(self.ferramentas.chamar(nome, args, &ignorar));
        if s.erro { Err(s.texto) } else { Ok(s) }
    }
}

impl JogoReal for JogoPelasFerramentas {
    fn abrir(&mut self) -> Result<(), String> {
        self.chamar("jogo_abrir", json!({})).map(|_| ())
    }

    fn fechar(&mut self) {
        if let Err(e) = self.chamar("jogo_fechar", json!({})) {
            tracing::warn!("o jogo não fechou: {e}");
        }
    }

    fn apertar(&mut self, passos: &[Aperto]) -> Result<SituacaoReal, String> {
        let passos: Vec<Value> = passos
            .iter()
            .map(|a| {
                let mut v = json!({
                    "teclas": a.teclas, "mouse_botoes": a.mouse_botoes, "quadros": a.quadros,
                });
                if let Some(m) = a.mouse {
                    v["mouse"] = json!(m);
                }
                v
            })
            .collect();
        let s = self.chamar("jogo_entrada", json!({ "passos": passos }))?;
        serde_json::from_value(s.dados).map_err(|e| format!("resposta inesperada do jogo: {e}"))
    }

    fn menu(&mut self, acao: &str) -> Result<(), String> {
        self.chamar("jogo_entrada", json!({ "menu": acao }))
            .map(|_| ())
    }

    fn erros(&mut self) -> Result<Vec<String>, String> {
        let s = self.chamar("jogo_erros", json!({}))?;
        let detalhes = s.dados["detalhes"].as_array();
        Ok(s.dados["erros"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(i, _)| {
                detalhes
                    .and_then(|d| d.get(*i))
                    .is_none_or(|d| d["severidade"] != "warning")
            })
            .filter_map(|(_, t)| t.as_str().map(str::to_string))
            .collect())
    }
}
