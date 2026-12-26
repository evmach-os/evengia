//! Jogo: variáveis, objetivos, resultado, condições, eventos de jogo, interações, diálogo,
//! inventário e renascimento. As ações viram entradas gravadas no replay.

use super::Engine;
use crate::error::{ApiError, ApiResult};
use crate::events::TIPO_TICK;
use crate::ext::PREFIXO_COMANDO;
use game::{
    AnaliseFase, DialogView, GameError, InteractionOutcome, InteractionView, JogoNoMundo,
    ObjectiveStatus, Outcome, Pilha, comandos,
};
use world::{InputEvent, Value, ValueMap};

impl Engine {
    /// Valor de uma variável de jogo.
    pub fn var(&self, nome: &str) -> Option<Value> {
        self.world.vars.get(nome).cloned()
    }

    /// Todas as variáveis de jogo.
    pub fn vars(&self) -> ValueMap {
        self.world.vars.as_map().clone()
    }

    /// Define (ou apaga, com `None`) uma variável de jogo.
    pub fn set_var(&mut self, nome: &str, valor: Option<Value>) -> ApiResult<()> {
        if nome.trim().is_empty() {
            return Err(ApiError::invalid("variável sem nome"));
        }
        self.apply_input(InputEvent::Variavel {
            nome: nome.to_string(),
            valor,
        })
    }

    /// Objetivos com a situação e o resultado da partida.
    pub fn objectives(&self) -> (Vec<ObjectiveStatus>, Outcome) {
        (self.world.objectives(), self.world.outcome())
    }

    /// Resultado da partida.
    pub fn outcome(&self) -> Outcome {
        self.world.outcome()
    }

    /// Avalia uma expressão da linguagem de condições (docs/CONTRACTS.md §9). Erro = a
    /// mensagem com o trecho apontado.
    pub fn evaluate(&self, expressao: &str) -> Result<Value, String> {
        self.world.evaluate(expressao).map_err(|e| e.to_string())
    }

    /// Avalia uma condição como verdadeiro/falso.
    pub fn evaluate_bool(&self, expressao: &str) -> Result<bool, String> {
        self.evaluate(expressao).map(|v| v.truthy())
    }

    /// Dispara um evento de jogo (`porta_aberta` vira `game.porta_aberta`; `dialog.line` fica
    /// como está). `tick` e `api.*` são reservados.
    pub fn fire_event(
        &mut self,
        tipo: &str,
        origem: &str,
        alvo: &str,
        dados: ValueMap,
    ) -> ApiResult<()> {
        let tipo = tipo.trim();
        if tipo.is_empty() {
            return Err(ApiError::invalid("evento sem tipo"));
        }
        if tipo == TIPO_TICK || tipo.starts_with(PREFIXO_COMANDO) {
            return Err(ApiError::invalid(format!(
                "\"{tipo}\" é reservado ao núcleo"
            )));
        }
        self.apply_input(InputEvent::Jogo {
            tipo: tipo.to_string(),
            origem: origem.to_string(),
            alvo: alvo.to_string(),
            dados,
        })
    }

    /// Executa um comando de jogo (`game::comandos`) pela API de jogo do mundo e grava a
    /// entrada (o mundo a aplica dentro de `f`).
    fn game_command<T>(
        &mut self,
        entrada: InputEvent,
        f: impl FnOnce(&mut world::World<game::GameRules>) -> Result<T, GameError>,
    ) -> ApiResult<T> {
        let passo = self.world.sim.step_index;
        let r = f(&mut self.world);
        let aplicada = !matches!(r, Err(GameError::SemRuntime) | Err(GameError::Mundo(_)));
        if aplicada {
            self.revisao += 1;
            self.record_input(passo, entrada);
        }
        r.map_err(ApiError::from)
    }

    /// Interações ao alcance do ator.
    pub fn interactions_for(&self, ator: &str) -> Vec<InteractionView> {
        self.world.interactions_for(ator)
    }

    /// Executa uma interação (alvo opcional quando é por etiqueta).
    pub fn interact(
        &mut self,
        ator: &str,
        interacao: &str,
        alvo: Option<&str>,
    ) -> ApiResult<InteractionOutcome> {
        let entrada = comandos::interagir(ator, interacao, alvo);
        self.game_command(entrada, |w| w.interact(ator, interacao, alvo))
    }

    /// Diálogo ativo.
    pub fn dialog(&self) -> Option<DialogView> {
        self.world.dialog()
    }

    /// Escolhe uma opção do diálogo ativo.
    pub fn choose(&mut self, opcao: usize) -> ApiResult<()> {
        self.game_command(comandos::escolher(opcao), |w| w.choose(opcao))
    }

    /// Pula a fala atual.
    pub fn advance_dialog(&mut self) -> ApiResult<()> {
        self.game_command(comandos::avancar_dialogo(), |w| w.advance_dialog())
    }

    /// Volta ao último checkpoint (ou ao nascimento); devolve o checkpoint usado.
    pub fn respawn(&mut self) -> ApiResult<String> {
        self.game_command(comandos::respawn(), |w| w.respawn())
    }

    /// Inventário de uma entidade.
    pub fn inventory(&self, entidade: &str) -> Vec<Pilha> {
        self.world.inventory(entidade)
    }

    /// Estado da música.
    pub fn music_state(&self) -> String {
        self.world.music_state()
    }

    /// Aplica um comando de jogo pronto (`game::comandos::*`: dar item, concluir objetivo,
    /// checkpoint, roteiro, diálogo) e devolve o resultado do runtime.
    pub fn game_input(&mut self, entrada: InputEvent) -> ApiResult<()> {
        match &entrada {
            InputEvent::Jogo { tipo, .. } if tipo.starts_with("jogo.") => self.apply_input(entrada),
            _ => Err(ApiError::invalid(
                "comando de jogo precisa ser InputEvent::Jogo com tipo 'jogo.*'",
            )),
        }
    }

    /// Executa um comando `jogo.*` e devolve a resposta das regras: o resultado, ou por que
    /// recusaram (sem munição, sem dinheiro, comando desconhecido). `Err` de fora = nem chegou às
    /// regras. A entrada é gravada também quando recusada: a reprodução recusa igual.
    pub fn comando_de_jogo(&mut self, entrada: InputEvent) -> ApiResult<Result<Value, GameError>> {
        if !matches!(&entrada, InputEvent::Jogo { tipo, .. } if tipo.starts_with("jogo.")) {
            return Err(ApiError::invalid(
                "comando de jogo precisa ser InputEvent::Jogo com tipo 'jogo.*'",
            ));
        }
        let copia = entrada.clone();
        let mut resposta = None;
        self.game_command(entrada, |w| match game::comando(w, copia) {
            // sem regras ou sem mundo: não entrou, não grava
            Err(e @ (GameError::SemRuntime | GameError::Mundo(_))) => Err(e),
            r => {
                resposta = Some(r);
                Ok(())
            }
        })?;
        resposta.ok_or_else(|| ApiError::internal("o jogo não respondeu ao comando"))
    }

    /// Análise estática da fase (objetivos bloqueados, ciclos, vitória/derrota inalcançáveis,
    /// referências quebradas) sobre o mundo vivo.
    pub fn analyze_game(&self) -> AnaliseFase {
        game::analyze_world(&self.world)
    }
}
