//! API de jogo sobre o mundo, para a `api` (gRPC), o editor e os scripts. As consultas leem o
//! estado do runtime; as ações viram entradas `InputEvent::Jogo { tipo: "jogo.*" }` aplicadas
//! pelo mundo (assim entram no replay e passam pelo runtime com o mundo inteiro na mão).

use super::{
    DialogView, GameRuntime, InteractionOutcome, InteractionView, ObjectiveStatus, Outcome,
    StatusObjetivo,
};
use crate::cond::{self, CondError};
use crate::error::GameError;
use crate::rules::{GameRules, Pilha};
use world::{InputEvent, Value, ValueMap, World};

/// Entradas de comando de jogo (para gravar no replay e aplicar com `World::apply_input`).
pub mod comandos {
    use world::{InputEvent, Value, ValueMap};

    fn jogo(tipo: &str, origem: &str, alvo: &str, dados: ValueMap) -> InputEvent {
        InputEvent::Jogo {
            tipo: tipo.to_string(),
            origem: origem.to_string(),
            alvo: alvo.to_string(),
            dados,
        }
    }

    /// Executa uma interação do ator (alvo opcional quando a interação é por etiqueta).
    pub fn interagir(ator: &str, interacao: &str, alvo: Option<&str>) -> InputEvent {
        let mut d = ValueMap::new();
        d.insert("interacao".into(), Value::Text(interacao.to_string()));
        if let Some(a) = alvo {
            d.insert("alvo".into(), Value::Text(a.to_string()));
        }
        jogo("jogo.interagir", ator, interacao, d)
    }

    /// Escolhe uma opção do diálogo ativo.
    pub fn escolher(opcao: usize) -> InputEvent {
        let mut d = ValueMap::new();
        d.insert("opcao".into(), Value::Int(opcao as i64));
        jogo("jogo.escolher", "", "", d)
    }

    /// Pula a fala atual.
    pub fn avancar_dialogo() -> InputEvent {
        jogo("jogo.avancar_dialogo", "", "", ValueMap::new())
    }

    /// Volta ao último checkpoint (ou ao ponto de nascimento).
    pub fn respawn() -> InputEvent {
        jogo("jogo.respawn", "", "", ValueMap::new())
    }

    /// Inicia um diálogo com o ator dado.
    pub fn iniciar_dialogo(id: &str, ator: &str) -> InputEvent {
        jogo("jogo.dialogo", ator, id, ValueMap::new())
    }

    /// Toca um roteiro.
    pub fn iniciar_roteiro(id: &str) -> InputEvent {
        jogo("jogo.roteiro", "", id, ValueMap::new())
    }

    /// Pula (para) um roteiro.
    pub fn pular_roteiro(id: &str) -> InputEvent {
        jogo("jogo.parar_roteiro", "", id, ValueMap::new())
    }

    /// Conclui (ou falha, com `falhou`) um objetivo.
    pub fn objetivo(id: &str, falhou: bool) -> InputEvent {
        let mut d = ValueMap::new();
        d.insert(
            "status".into(),
            Value::Text(if falhou { "failed" } else { "done" }.into()),
        );
        jogo("jogo.objetivo", "", id, d)
    }

    /// Grava um checkpoint com o id dado.
    pub fn checkpoint(id: &str) -> InputEvent {
        jogo("jogo.checkpoint", "", id, ValueMap::new())
    }

    /// Dá (ou tira, com quantidade negativa) itens a uma entidade.
    pub fn dar_item(entidade: &str, item: &str, quantidade: i64) -> InputEvent {
        let mut d = ValueMap::new();
        d.insert("item".into(), Value::Text(item.to_string()));
        d.insert("quantidade".into(), Value::Int(quantidade));
        jogo("jogo.dar_item", "", entidade, d)
    }

    fn com(tipo: &str, quem: &str, alvo: &str, dados: &[(&str, Value)]) -> InputEvent {
        jogo(
            tipo,
            quem,
            alvo,
            dados
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }

    /// Ataca com a arma empunhada (alvo vazio = para onde olha).
    pub fn atacar(quem: &str, alvo: &str) -> InputEvent {
        com("jogo.atacar", quem, alvo, &[])
    }

    /// Recarrega a arma empunhada.
    pub fn recarregar(quem: &str) -> InputEvent {
        com("jogo.recarregar", quem, "", &[])
    }

    /// Empunha uma arma que a entidade tem.
    pub fn equipar(quem: &str, arma: &str) -> InputEvent {
        com(
            "jogo.equipar",
            quem,
            "",
            &[("arma", Value::Text(arma.into()))],
        )
    }

    /// Usa um item do inventário.
    pub fn usar_item(quem: &str, item: &str) -> InputEvent {
        com(
            "jogo.usar_item",
            quem,
            "",
            &[("item", Value::Text(item.into()))],
        )
    }

    /// Fabrica uma receita.
    pub fn fabricar(quem: &str, receita: &str) -> InputEvent {
        com(
            "jogo.fabricar",
            quem,
            "",
            &[("receita", Value::Text(receita.into()))],
        )
    }

    fn troca(tipo: &str, quem: &str, loja: &str, item: &str, quantidade: u32) -> InputEvent {
        com(
            tipo,
            quem,
            loja,
            &[
                ("loja", Value::Text(loja.into())),
                ("item", Value::Text(item.into())),
                ("quantidade", Value::Int(quantidade as i64)),
            ],
        )
    }

    /// Compra numa loja.
    pub fn comprar(quem: &str, loja: &str, item: &str, quantidade: u32) -> InputEvent {
        troca("jogo.comprar", quem, loja, item, quantidade)
    }

    /// Vende numa loja.
    pub fn vender(quem: &str, loja: &str, item: &str, quantidade: u32) -> InputEvent {
        troca("jogo.vender", quem, loja, item, quantidade)
    }

    /// Constrói num ponto (ausente = à frente).
    pub fn construir(
        quem: &str,
        construcao: &str,
        ponto: Option<glam::Vec3>,
        guinada_graus: f32,
    ) -> InputEvent {
        let mut d = vec![
            ("construcao", Value::Text(construcao.into())),
            ("guinada", Value::Float(guinada_graus as f64)),
        ];
        if let Some(p) = ponto {
            d.push(("ponto", Value::Vec3(p)));
        }
        com("jogo.construir", quem, "", &d)
    }

    /// Larga (ou recomeça) uma corrida.
    pub fn largar(corrida: &str) -> InputEvent {
        com("jogo.largar", "", corrida, &[])
    }

    /// Liga o piloto automático de um corredor (`None` = desliga): demonstração e testes.
    pub fn piloto(corrida: &str, quem: &str, habilidade: Option<f32>) -> InputEvent {
        let d: Vec<(&str, Value)> = habilidade
            .map(|h| ("habilidade", Value::Float(f64::from(h))))
            .into_iter()
            .collect();
        com("jogo.piloto", quem, corrida, &d)
    }

    /// Executa efeitos (`ator` e `alvo` viram `@ator` e `@alvo`).
    pub fn efeitos(
        lista: &[crate::rules::Effect],
        ator: &str,
        alvo: &str,
    ) -> Result<InputEvent, String> {
        let json = serde_json::to_string(lista).map_err(|e| e.to_string())?;
        Ok(com(
            "jogo.efeitos",
            ator,
            alvo,
            &[("json", Value::Text(json))],
        ))
    }
}

/// API de jogo implementada pelo `World<GameRules>` (com a extensão [`GameRuntime`]).
pub trait JogoNoMundo {
    /// O runtime de jogo, se estiver no mundo.
    fn game_runtime(&self) -> Option<&GameRuntime>;

    /// Objetivos com a situação atual.
    fn objectives(&self) -> Vec<ObjectiveStatus>;

    /// Resultado da partida.
    fn outcome(&self) -> Outcome;

    /// Avalia uma expressão da linguagem de condições.
    fn evaluate(&self, expr: &str) -> Result<Value, CondError>;

    /// Dispara um evento de jogo (`porta_aberta` vira `game.porta_aberta`).
    fn fire_event(
        &mut self,
        tipo: &str,
        origem: &str,
        alvo: &str,
        dados: ValueMap,
    ) -> Result<(), GameError>;

    /// Interações ao alcance do ator.
    fn interactions_for(&self, ator: &str) -> Vec<InteractionView>;

    /// Executa uma interação.
    fn interact(
        &mut self,
        ator: &str,
        interacao: &str,
        alvo: Option<&str>,
    ) -> Result<InteractionOutcome, GameError>;

    /// Diálogo ativo.
    fn dialog(&self) -> Option<DialogView>;

    /// Escolhe a opção do diálogo ativo.
    fn choose(&mut self, opcao: usize) -> Result<(), GameError>;

    /// Pula a fala atual (sem opções).
    fn advance_dialog(&mut self) -> Result<(), GameError>;

    /// Inventário da entidade.
    fn inventory(&self, entidade: &str) -> Vec<Pilha>;

    /// Estado da música.
    fn music_state(&self) -> String;

    /// Volta ao último checkpoint (ou ao ponto de nascimento); devolve o checkpoint usado. Com
    /// checkpoint, a restauração do snapshot acontece no fim do próximo `step` (igual num
    /// replay); sem checkpoint, o jogador volta na hora ao ponto de nascimento.
    fn respawn(&mut self) -> Result<String, GameError>;
}

/// Aplica um comando de jogo (os de [`comandos`], `InputEvent::Jogo` com tipo `jogo.*`) e devolve o
/// resultado dele, ou por que foi recusado. `World::apply_input` sozinho aceita a entrada e não conta o
/// que aconteceu. Quem grava replay registra a mesma entrada.
pub fn comando(w: &mut World<GameRules>, entrada: InputEvent) -> Result<Value, GameError> {
    if w.extension::<GameRuntime>().is_none() {
        return Err(GameError::SemRuntime);
    }
    if let Some(r) = w.extension_mut::<GameRuntime>() {
        r.ultimo_comando = None;
    }
    w.apply_input(&entrada)
        .map_err(|e| GameError::Mundo(e.to_string()))?;
    w.extension_mut::<GameRuntime>()
        .and_then(|r| r.ultimo_comando.take())
        .unwrap_or_else(|| {
            Err(GameError::Outro(
                "o runtime não respondeu ao comando".into(),
            ))
        })
}

impl JogoNoMundo for World<GameRules> {
    fn game_runtime(&self) -> Option<&GameRuntime> {
        self.extension::<GameRuntime>()
    }

    fn objectives(&self) -> Vec<ObjectiveStatus> {
        let rt = self.game_runtime();
        self.game
            .objetivos
            .iter()
            .map(|o| {
                let (status, desde) = match rt {
                    Some(r) => r
                        .estado
                        .objetivos
                        .get(&o.id)
                        .copied()
                        .unwrap_or((StatusObjetivo::Locked, 0.0)),
                    None => (StatusObjetivo::inicial(Some(o)), 0.0),
                };
                ObjectiveStatus {
                    id: o.id.clone(),
                    titulo: o.titulo.clone(),
                    descricao: o.descricao.clone(),
                    status,
                    opcional: o.opcional,
                    oculto: o.oculto,
                    depende_de: o.depende_de.clone(),
                    desde_s: desde,
                }
            })
            .collect()
    }

    fn outcome(&self) -> Outcome {
        self.game_runtime()
            .map(GameRuntime::outcome)
            .unwrap_or_default()
    }

    fn evaluate(&self, expr: &str) -> Result<Value, CondError> {
        match self.game_runtime() {
            Some(r) => r.evaluate(self, expr),
            None => cond::evaluate(self, expr),
        }
    }

    fn fire_event(
        &mut self,
        tipo: &str,
        origem: &str,
        alvo: &str,
        dados: ValueMap,
    ) -> Result<(), GameError> {
        self.apply_input(&InputEvent::Jogo {
            tipo: tipo.to_string(),
            origem: origem.to_string(),
            alvo: alvo.to_string(),
            dados,
        })
        .map_err(|e| GameError::Mundo(e.to_string()))
    }

    fn interactions_for(&self, ator: &str) -> Vec<InteractionView> {
        match self.game_runtime() {
            Some(r) => r.interactions_for(self, ator),
            None => GameRuntime::new().interactions_for(self, ator),
        }
    }

    fn interact(
        &mut self,
        ator: &str,
        interacao: &str,
        alvo: Option<&str>,
    ) -> Result<InteractionOutcome, GameError> {
        let v = comando(self, comandos::interagir(ator, interacao, alvo))?;
        Ok(InteractionOutcome {
            interacao: v.get_str("interacao", interacao).to_string(),
            alvo: v.get_str("alvo", "").to_string(),
        })
    }

    fn dialog(&self) -> Option<DialogView> {
        self.game_runtime().and_then(GameRuntime::dialog)
    }

    fn choose(&mut self, opcao: usize) -> Result<(), GameError> {
        comando(self, comandos::escolher(opcao)).map(|_| ())
    }

    fn advance_dialog(&mut self) -> Result<(), GameError> {
        comando(self, comandos::avancar_dialogo()).map(|_| ())
    }

    fn inventory(&self, entidade: &str) -> Vec<Pilha> {
        match self.game_runtime() {
            Some(r) => r.inventory(entidade),
            None => self
                .game
                .inventarios
                .get(entidade)
                .cloned()
                .unwrap_or_default(),
        }
    }

    fn music_state(&self) -> String {
        self.game_runtime()
            .map_or_else(|| self.game.musica.padrao.clone(), GameRuntime::music_state)
    }

    fn respawn(&mut self) -> Result<String, GameError> {
        let v = comando(self, comandos::respawn())?;
        Ok(v.as_str().unwrap_or("").to_string())
    }
}
