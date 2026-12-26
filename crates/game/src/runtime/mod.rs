//! Runtime de jogo ([`GameRuntime`], extensão `jogo` do mundo): a cada passo avalia gatilhos,
//! checkpoints, regras, spawns, objetivos, vitória/derrota, máquinas de estados, roteiros,
//! diálogos e música, e executa os efeitos pela mesma API que a IA e o ModBridge usam
//! (variáveis, operações de cena, ações nomeadas, mover/criar/remover entidades).
//!
//! Ordem de um passo (gancho `on_step`, depois da física): renascimento pendente → mortes →
//! movimento simples → empurrões → peças que deslizam → sensores → sobrevivência → inimigos →
//! combate → corridas → sons de passo → gatilhos → checkpoints → regras → spawns → objetivos → vitória/derrota →
//! máquinas → roteiros → diálogo → música.
//!
//! Checkpoints e voltas ao checkpoint usam os pedidos do mundo (`World::request_snapshot` e
//! `World::request_restore`), processados no fim do passo com todas as extensões de volta: o
//! snapshot do checkpoint leva corpos, níveis de detalhe, materiais e o estado do jogo, e fica
//! no próprio mundo como snapshot nomeado `jogo:checkpoint:<id>` (vai junto em qualquer
//! snapshot do mundo e entra no hash).
//!
//! Eventos emitidos (`world::WorldEvent`):
//!
//! | Tipo | Origem | Alvo | Dados |
//! | --- | --- | --- | --- |
//! | `trigger.enter` / `trigger.exit` | gatilho | entidade | `gatilho`, `entidade`, `segundos` (exit) |
//! | `trigger.stay` | gatilho | entidade | `segundos` |
//! | `trigger.condition` | gatilho | entidade | `condicao` |
//! | `objective.activated` / `objective.done` / `objective.failed` | objetivo | | `titulo`, `motivo` |
//! | `game.won` / `game.lost` | final | | `final`, `motivo`, `tela`, `proxima`, `camera`, `dialogo` |
//! | `scene.load` | final | | `cena` (próxima fase) |
//! | `dialog.start` / `dialog.end` | diálogo | ator | `dialogo`, `motivo` |
//! | `dialog.line` | falante | ouvinte | `text`, `duration_s`, `audio`, `dialogo`, `no`, `opcoes`, `roteiro` |
//! | `dialog.choice` | ator | diálogo | `dialogo`, `no`, `opcao`, `texto` |
//! | `interaction` | ator | alvo | `interacao`, `tipo` |
//! | `script.start` / `script.end` | roteiro | | `roteiro`, `cinematica`, `duracao_s` |
//! | `fsm.state` | máquina | | `maquina`, `de`, `para` |
//! | `inventory.changed` | entidade | | `item`, `delta`, `total` |
//! | `checkpoint` | checkpoint | jogador | `id`, `snapshot`, `passo` |
//! | `respawn` | jogador | | `checkpoint`, `mortes` |
//! | `entity.died` / `entity.spawned` | entidade | | `causa` / `spawn` |
//! | `music.state` | regra | | `estado`, `anterior`, `transicao_s` |
//! | `camera.switch` | câmera | | `camera`, `transicao`, `duracao_s` |
//! | `anim.play` | entidade | | `clipe`, `peso`, `velocidade`, `repetir` |
//! | `face.expression` | entidade | | `expressao`, `intensidade`, `duracao_s` |
//! | `ui.show` / `ui.hide` | origem | | `tela` + dados |
//! | `rule.fired` | regra | ator | `regra` |
//! | `audio.play` | entidade ou regra | | `som`, `arquivo`, `sintese`, `pos`, `volume`, `tom`, `canal`, `repetir`, `alcance`, `chave` |
//! | `audio.stop` | entidade ou regra | | `chave` |
//! | `combat.attack` / `combat.dry` | quem ataca | alvo | `arma`, `pente`, `ponto`, `direcao` |
//! | `combat.hit` | quem atacou | atingido | `arma`, `dano`, `tipo`, `ponto`, `vida` |
//! | `combat.blocked` | quem atacou | atingido | `motivo` (`invulneravel`, `equipe`, `imune`) |
//! | `combat.reload` / `combat.reloaded` | quem | | `arma`, `segundos` / `pente` |
//! | `combat.equip` | quem | | `arma` |
//! | `combat.projectile` / `combat.explosion` | quem atirou | | `projetil`, `id`, `ponto` / `ponto`, `raio` |
//! | `combat.death` | quem morreu | quem matou | `direcao`, `velocidade`, `ponto`, `arma`, `tipo`, `critico` |
//! | `combat.drop` | quem morreu | a arma no chão | `arma` |
//! | `combat.guard` / `combat.parry` | quem defendeu | atacante | `dano` cortado |
//! | `combat.dodge` | quem | | |
//! | `status.start` / `status.end` | quem | | `estado`, `segundos` |
//! | `pickup` | quem pegou | a coisa | `regra` |
//! | `camera.shake` | | | `forca`, `segundos` |
//! | `enemy.state` / `enemy.alert` | inimigo | alvo | `de`, `para` / `motivo` |
//! | `enemy.phase` | chefe | | `fase` |
//! | `item.used` / `craft.done` / `build.done` | quem | item, receita ou construção | |
//! | `shop.trade` | quem | loja | `item`, `quantidade`, `preco` (negativo = venda) |
//! | `need.empty` | entidade | | `necessidade` |
//! | `day.sunrise` / `day.sunset` | ciclo | | `dia` |
//! | `race.return` (rival parado ou perdido, ou o pedido do jogador, volta ao último ponto) | corredor | | `ponto` |
//! | `race.countdown` / `race.start` / `race.point` / `race.lap` / `race.finish` | corredor | corrida | `volta`, `ponto`, `tempo_s`, `posicao` |
//! | `race.timeout` | corrida | corrida | (acabou o tempo) |
//! | `game.refused` | quem pediu | | `comando`, `motivo` (botão da interface recusado) |
//! | `sensor.on` / `sensor.off` | sensor | | `valor` |
//! | `game.error` | onde | | `expressao`, `mensagem`, `coluna` |

mod api;
mod combate;
mod corrida;
mod dialogo;
mod estados;
mod exec;
mod fisica;
mod gatilhos;
mod inimigos;
mod jog;
mod musica;
mod pecas;
mod progresso;
mod roteiro;
mod salvo;
mod sobrevivencia;
mod sons;
mod visoes;

pub use api::{JogoNoMundo, comando, comandos};
pub use salvo::conferir_estado_salvo;
pub use visoes::{
    CombateView, CorredorView, CorridaView, LojaView, NecessidadeView, OfertaView, ReceitaView,
};

use crate::cond::{CondError, Condition};
use crate::error::GameError;
use crate::regiao;
use crate::rules::{GameRules, Modelo, Objetivo, Pilha};
use estados::Via;
use serde::{Deserialize, Serialize};
use sim_core::DetRng;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use world::scene::ModeloDef;
use world::{InputEvent, Value, World, WorldEvent, WorldExtension, WorldResult};

/// Nome da extensão (chave do blob no snapshot).
pub const NOME_EXTENSAO: &str = "jogo";

/// Versão do formato do estado do runtime no snapshot. Suba a cada mudança num tipo gravado (veja `salvo.rs`).
pub const VERSAO_ESTADO: u32 = 4;

/// Situação de um objetivo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusObjetivo {
    /// Esperando dependências.
    #[default]
    Locked,
    /// Em andamento.
    Active,
    /// Concluído.
    Done,
    /// Falhou.
    Failed,
}

impl StatusObjetivo {
    /// Texto do contrato (`"locked"`, `"active"`, `"done"`, `"failed"`).
    pub fn as_str(self) -> &'static str {
        match self {
            StatusObjetivo::Locked => "locked",
            StatusObjetivo::Active => "active",
            StatusObjetivo::Done => "done",
            StatusObjetivo::Failed => "failed",
        }
    }

    /// Situação ao abrir a fase (sem runtime): `active` sem dependências, senão `locked`.
    pub fn inicial(o: Option<&Objetivo>) -> Self {
        match o {
            Some(o) if o.depende_de.is_empty() => StatusObjetivo::Active,
            _ => StatusObjetivo::Locked,
        }
    }
}

/// Objetivo com a situação (interface de missão, `Game.GetObjectives`).
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectiveStatus {
    /// Id.
    pub id: String,
    /// Título.
    pub titulo: String,
    /// Descrição.
    pub descricao: String,
    /// Situação.
    pub status: StatusObjetivo,
    /// Opcional.
    pub opcional: bool,
    /// Escondido enquanto não ativo.
    pub oculto: bool,
    /// Dependências.
    pub depende_de: Vec<String>,
    /// Desde quando está na situação atual, s.
    pub desde_s: f64,
}

/// Fim de fase registrado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FimDeFase {
    /// Id da condição de vitória/derrota (ou `efeito`).
    pub id: String,
    /// Motivo/título.
    pub motivo: String,
    /// Passo.
    pub passo: u64,
    /// Tempo, s.
    pub tempo_s: f64,
    /// Tela de resultado.
    pub tela: Option<String>,
    /// Próxima fase.
    pub proxima: Option<String>,
}

/// Resultado da partida.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Outcome {
    /// Em andamento.
    #[default]
    Jogando,
    /// Vitória.
    Venceu(FimDeFase),
    /// Derrota.
    Perdeu(FimDeFase),
}

impl Outcome {
    /// Texto do contrato (`"playing"`, `"won"`, `"lost"`).
    pub fn as_str(&self) -> &'static str {
        match self {
            Outcome::Jogando => "playing",
            Outcome::Venceu(_) => "won",
            Outcome::Perdeu(_) => "lost",
        }
    }

    /// A partida continua.
    pub fn jogando(&self) -> bool {
        matches!(self, Outcome::Jogando)
    }
}

/// Interação disponível para um ator.
#[derive(Clone, Debug, PartialEq)]
pub struct InteractionView {
    /// Id da interação.
    pub id: String,
    /// Tipo (`pegar`, `falar`, `usar`, `empurrar`, `abrir` ou o personalizado).
    pub tipo: String,
    /// Texto para a interface.
    pub rotulo: String,
    /// Entidade alvo.
    pub alvo: String,
    /// Distância até o alvo, m.
    pub distancia: f32,
    /// A pré-condição vale agora.
    pub disponivel: bool,
    /// Por que não está disponível.
    pub motivo: Option<String>,
    /// Prioridade.
    pub prioridade: i32,
}

/// Resultado de uma interação executada.
#[derive(Clone, Debug, PartialEq)]
pub struct InteractionOutcome {
    /// Interação.
    pub interacao: String,
    /// Alvo.
    pub alvo: String,
}

/// Opção visível de diálogo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpcaoView {
    /// Índice para [`GameRuntime::choose`].
    pub indice: usize,
    /// Texto.
    pub texto: String,
}

/// Diálogo ativo (para a interface).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DialogView {
    /// Diálogo.
    pub dialogo: String,
    /// Nó.
    pub no: String,
    /// Quem fala.
    pub falante: String,
    /// Para quem.
    pub ouvinte: String,
    /// Texto.
    pub texto: String,
    /// Áudio.
    pub audio: Option<String>,
    /// Opções visíveis (vazio = segue sozinho depois da fala).
    pub opcoes: Vec<OpcaoView>,
    /// Esperando o jogador escolher.
    pub aguardando_escolha: bool,
    /// Tempo de fala restante, s.
    pub restante_s: f64,
}

// ---------------------------------------------------------------------------------------------
// Estado (vai no snapshot)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoGatilho {
    /// Ocupantes e desde quando, s.
    pub ocupantes: BTreeMap<String, f64>,
    /// Último disparo de permanência por ocupante.
    pub permanencia: BTreeMap<String, f64>,
    /// Ocupantes com a condição verdadeira.
    pub cond: BTreeSet<String>,
    /// Condição sem ocupante estava verdadeira.
    pub cond_global: bool,
    /// Disparou e é de uma vez.
    pub esgotado: bool,
    /// Ligado/desligado por efeito.
    pub ativo: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoCheckpoint {
    pub ativado: bool,
    pub dentro: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoSpawn {
    pub liberado: bool,
    pub cond_anterior: bool,
    pub proxima: Option<f64>,
    pub ondas_feitas: u32,
    pub contador: u32,
    pub vivos: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoRegra {
    pub disparos: u32,
    pub anterior: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoMaquina {
    pub estado: String,
    pub desde: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct RoteiroAtivo {
    pub id: String,
    pub t: f64,
    pub proxima: usize,
    pub esperando_desde: Option<f64>,
    pub serial: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct DialogoAtivo {
    pub id: String,
    pub no: String,
    pub ator: Option<String>,
    pub alvo: Option<String>,
    pub desde: f64,
    pub fim_linha: f64,
    /// Índices reais das opções visíveis.
    pub opcoes: Vec<usize>,
    pub serial: u64,
    pub visao: DialogView,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoMusica {
    pub atual: String,
    pub forcado: Option<String>,
    pub regra_atual: Option<String>,
    /// Por regra: (verdadeira desde, falsa desde).
    pub regras: BTreeMap<String, (Option<f64>, Option<f64>)>,
}

/// Estado do jogo que volta junto com um checkpoint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct EstadoJogo {
    pub iniciado: bool,
    pub rng: DetRng,
    pub gatilhos: BTreeMap<String, EstadoGatilho>,
    pub checkpoints: BTreeMap<String, EstadoCheckpoint>,
    pub objetivos: BTreeMap<String, (StatusObjetivo, f64)>,
    pub antecipados: BTreeSet<String>,
    pub outcome: Outcome,
    pub roteiros: Vec<RoteiroAtivo>,
    pub roteiros_iniciados: BTreeSet<String>,
    pub serial: u64,
    pub maquinas: BTreeMap<String, EstadoMaquina>,
    pub dialogo: Option<DialogoAtivo>,
    pub inventarios: BTreeMap<String, Vec<Pilha>>,
    pub spawns: BTreeMap<String, EstadoSpawn>,
    pub regras: BTreeMap<String, EstadoRegra>,
    pub musica: EstadoMusica,
    pub interacoes_usadas: BTreeSet<String>,
    pub mortos: BTreeSet<String>,
    /// Entidades escondidas: id → definição em RON.
    pub escondidas: BTreeMap<String, String>,
    pub erros: BTreeSet<String>,
}

impl EstadoJogo {
    fn novo(seed: u64) -> Self {
        Self {
            iniciado: false,
            rng: DetRng::new(seed ^ 0x6a6f_676f_5f72_6e67),
            gatilhos: BTreeMap::new(),
            checkpoints: BTreeMap::new(),
            objetivos: BTreeMap::new(),
            antecipados: BTreeSet::new(),
            outcome: Outcome::Jogando,
            roteiros: Vec::new(),
            roteiros_iniciados: BTreeSet::new(),
            serial: 0,
            maquinas: BTreeMap::new(),
            dialogo: None,
            inventarios: BTreeMap::new(),
            spawns: BTreeMap::new(),
            regras: BTreeMap::new(),
            musica: EstadoMusica::default(),
            interacoes_usadas: BTreeSet::new(),
            mortos: BTreeSet::new(),
            escondidas: BTreeMap::new(),
            erros: BTreeSet::new(),
        }
    }
}

/// Checkpoint gravado: o snapshot completo do mundo (todas as extensões) fica no próprio mundo,
/// como snapshot nomeado em memória (`World::named_snapshot`, nome [`nome_checkpoint`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct CheckpointSalvo {
    pub id: String,
    pub passo: u64,
    pub tempo_s: f64,
}

/// Nome do snapshot nomeado do mundo que guarda um checkpoint do jogo.
pub fn nome_checkpoint(id: &str) -> String {
    format!("jogo:checkpoint:{id}")
}

/// Volta ao checkpoint pedida ao mundo (`World::request_restore`), aplicada no fim do passo;
/// o `on_restore` repõe o que não volta (mortes, checkpoints, passo e tempo da partida). A hora do dia
/// volta com o mundo: sem isso o anoitecer do checkpoint disparava de novo no mesmo instante.
#[derive(Clone, Debug)]
pub(crate) struct Restauracao {
    pub checkpoint: String,
    pub persistente: Persistente,
    pub passo: u64,
    pub tempo: f64,
    /// Já passou por um `on_step` (os valores de passo/tempo são os do fim do passo).
    pub visto: bool,
}

/// Estado que sobrevive à volta ao checkpoint (mortes, checkpoints gravados).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Persistente {
    pub mortes: u32,
    pub respawns: u32,
    pub checkpoints: Vec<CheckpointSalvo>,
    pub ultimo_checkpoint: Option<String>,
    pub respawn_em: Option<f64>,
    /// Fim do respiro depois da volta (`respawn.respiro_s`), no tempo da partida.
    pub respiro_ate: Option<f64>,
}

/// Informação de um checkpoint gravado.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckpointInfo {
    /// Id.
    pub id: String,
    /// Nome do snapshot nomeado no mundo (`jogo:checkpoint:<id>`).
    pub snapshot: String,
    /// Passo do pedido de gravação.
    pub passo: u64,
    /// Tempo do pedido de gravação, s.
    pub tempo_s: f64,
}

// ---------------------------------------------------------------------------------------------
// Runtime
// ---------------------------------------------------------------------------------------------

/// Runtime de jogo: extensão `jogo` do [`World`].
pub struct GameRuntime {
    pub(crate) estado: EstadoJogo,
    pub(crate) jog: jog::EstadoJog,
    pub(crate) persistente: Persistente,
    pub(crate) ultimo_comando: Option<Result<Value, GameError>>,
    pub(crate) eventos_passo: Vec<WorldEvent>,
    pub(crate) resumo: Vec<ObjectiveStatus>,
    pub(crate) profundidade: u32,
    pub(crate) restauracao: Option<Restauracao>,
    cache_cond: RefCell<BTreeMap<String, Result<Arc<Condition>, CondError>>>,
    pub(crate) cache_regioes: RefCell<BTreeMap<String, Vec<u32>>>,
    /// Arma → objeto dela, já lido do prefab ([`GameRuntime::preparar_armas`]).
    pub(crate) armas_na_mao: BTreeMap<String, (Modelo, Option<Arc<ModeloDef>>)>,
}

impl std::fmt::Debug for GameRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameRuntime")
            .field("outcome", &self.estado.outcome)
            .field("mortes", &self.persistente.mortes)
            .field("dialogo", &self.estado.dialogo.as_ref().map(|d| &d.id))
            .finish()
    }
}

impl Default for GameRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl GameRuntime {
    /// Runtime novo (o estado é montado no `on_build`).
    pub fn new() -> Self {
        Self {
            estado: EstadoJogo::novo(0),
            jog: jog::EstadoJog::default(),
            persistente: Persistente::default(),
            ultimo_comando: None,
            eventos_passo: Vec::new(),
            resumo: Vec::new(),
            profundidade: 0,
            restauracao: None,
            cache_cond: RefCell::new(BTreeMap::new()),
            cache_regioes: RefCell::new(BTreeMap::new()),
            armas_na_mao: BTreeMap::new(),
        }
    }

    /// Em caixa, para `WorldOptions::extensoes`.
    pub fn boxed() -> Box<dyn WorldExtension<GameRules>> {
        Box::new(Self::new())
    }

    /// Condição compilada (com cache).
    pub(crate) fn condicao(&self, texto: &str) -> Result<Arc<Condition>, CondError> {
        if let Some(r) = self.cache_cond.borrow().get(texto) {
            return r.clone();
        }
        let r = crate::cond::compile(texto).map(Arc::new);
        self.cache_cond
            .borrow_mut()
            .insert(texto.to_string(), r.clone());
        r
    }

    // ---- consultas -----------------------------------------------------------------------

    /// Objetivos com a situação (atualizado a cada passo; para a lista sempre fresca, use
    /// [`JogoNoMundo::objectives`]).
    pub fn objectives(&self) -> Vec<ObjectiveStatus> {
        self.resumo.clone()
    }

    /// Situação de um objetivo.
    pub fn objective_status(&self, id: &str) -> StatusObjetivo {
        self.estado
            .objetivos
            .get(id)
            .map_or(StatusObjetivo::Locked, |s| s.0)
    }

    /// Todos os objetivos obrigatórios concluídos.
    pub fn objectives_done(&self, regras: &GameRules) -> bool {
        regras
            .objetivos
            .iter()
            .filter(|o| !o.opcional)
            .all(|o| self.objective_status(&o.id) == StatusObjetivo::Done)
    }

    /// Resultado da partida.
    pub fn outcome(&self) -> Outcome {
        self.estado.outcome.clone()
    }

    /// Diálogo ativo.
    pub fn dialog(&self) -> Option<DialogView> {
        self.estado.dialogo.as_ref().map(|d| d.visao.clone())
    }

    /// Id do diálogo ativo.
    pub fn dialog_id(&self) -> Option<&str> {
        self.estado.dialogo.as_ref().map(|d| d.id.as_str())
    }

    /// Inventário de uma entidade.
    pub fn inventory(&self, entidade: &str) -> Vec<Pilha> {
        let e = entidade.strip_prefix('/').unwrap_or(entidade);
        self.estado.inventarios.get(e).cloned().unwrap_or_default()
    }

    /// Unidades de um item no inventário.
    pub fn item_count(&self, entidade: &str, item: &str) -> u32 {
        let e = entidade.strip_prefix('/').unwrap_or(entidade);
        self.estado.inventarios.get(e).map_or(0, |v| {
            v.iter()
                .filter(|p| p.item == item)
                .map(|p| p.quantidade)
                .sum()
        })
    }

    /// Estado atual da música.
    pub fn music_state(&self) -> String {
        self.estado.musica.atual.clone()
    }

    /// Estado atual de uma máquina.
    pub fn fsm_state(&self, maquina: &str) -> Option<&str> {
        self.estado.maquinas.get(maquina).map(|m| m.estado.as_str())
    }

    /// Mortes do jogador nesta partida.
    pub fn deaths(&self) -> u32 {
        self.persistente.mortes
    }

    /// Vezes que o jogador voltou a um checkpoint ou ao ponto de nascimento nesta partida.
    pub fn respawns(&self) -> u32 {
        self.persistente.respawns
    }

    /// Roteiros em andamento (id, tempo na linha do tempo).
    pub fn running_scripts(&self) -> Vec<(String, f64)> {
        self.estado
            .roteiros
            .iter()
            .map(|r| (r.id.clone(), r.t))
            .collect()
    }

    /// Checkpoints gravados (o snapshot de cada um está no mundo: [`GameRuntime::checkpoint_snapshot`]).
    pub fn checkpoints(&self) -> Vec<CheckpointInfo> {
        self.persistente
            .checkpoints
            .iter()
            .map(|c| CheckpointInfo {
                id: c.id.clone(),
                snapshot: nome_checkpoint(&c.id),
                passo: c.passo,
                tempo_s: c.tempo_s,
            })
            .collect()
    }

    /// Último checkpoint gravado.
    pub fn last_checkpoint(&self) -> Option<&str> {
        self.persistente.ultimo_checkpoint.as_deref()
    }

    /// Snapshot completo de um checkpoint gravado (guardado no mundo; para salvar em arquivo,
    /// por exemplo).
    pub fn checkpoint_snapshot<'a>(
        &self,
        world: &'a World<GameRules>,
        id: &str,
    ) -> Option<&'a world::Snapshot> {
        world.named_snapshot(&nome_checkpoint(id))
    }

    /// Há uma volta ao checkpoint pedida que o mundo ainda não aplicou (acontece no fim do
    /// passo).
    pub fn restore_pending(&self) -> bool {
        self.restauracao.is_some()
    }

    /// Avalia uma expressão sobre o mundo com este estado de jogo (sem efeitos colaterais).
    pub fn evaluate(&self, world: &World<GameRules>, expr: &str) -> Result<Value, CondError> {
        let c = self.condicao(expr)?;
        let ctx = crate::cond::EvalCtx::new(world)
            .with_game(Some(self))
            .with_events(&self.eventos_passo)
            .with_rng(self.estado.rng.clone());
        c.eval(&ctx)
    }

    /// Mensagens de condições com erro já reportadas (`game.error`).
    pub fn reported_errors(&self) -> Vec<String> {
        self.estado.erros.iter().cloned().collect()
    }

    fn atualizar_resumo(&mut self, w: &World<GameRules>) {
        self.resumo = w
            .game
            .objetivos
            .iter()
            .map(|o| {
                let (st, desde) = self
                    .estado
                    .objetivos
                    .get(&o.id)
                    .copied()
                    .unwrap_or((StatusObjetivo::Locked, 0.0));
                ObjectiveStatus {
                    id: o.id.clone(),
                    titulo: o.titulo.clone(),
                    descricao: o.descricao.clone(),
                    status: st,
                    opcional: o.opcional,
                    oculto: o.oculto,
                    depende_de: o.depende_de.clone(),
                    desde_s: desde,
                }
            })
            .collect();
    }

    /// Ações que as regras de jogabilidade escutam: olhar, atacar, recarregar, trocar de arma e
    /// voltar à pista.
    fn ouvir_acao(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        acao: &str,
        valor: f32,
        eixo: glam::Vec2,
        params: &world::ValueMap,
    ) {
        let apertou = valor >= 0.5;
        match acao {
            "olhar" => self.ouvir_olhar(w, id, params),
            "andar" => self.andar(w, id, valor, eixo),
            "atacar" if apertou && self.combatente(w, id).is_some() => {
                self.pedir_ataque(id, params);
            }
            "acelerar" => {
                self.jog.pedais.insert(id.to_string(), valor);
            }
            "defender" => {
                let l = self.jog.lutas.entry(id.to_string()).or_default();
                l.defende_desde = apertou.then(|| l.defende_desde.unwrap_or(w.sim.time));
            }
            "esquivar" if apertou => {
                self.esquivar(w, id);
            }
            "recarregar" if apertou => {
                self.recarregar(w, id);
            }
            "trocar_arma" if valor.abs() >= 0.5 => {
                self.trocar_arma(w, id, valor.signum() as i32);
            }
            "voltar_a_pista" if apertou => {
                self.voltar_a_pista(w, id);
            }
            _ => {}
        }
    }

    // ---- estado ------------------------------------------------------------------------------

    fn inicializar(&mut self, w: &mut World<GameRules>) {
        self.estado = EstadoJogo::novo(w.scene.seed);
        self.jog = jog::EstadoJog::default();
        self.persistente = Persistente::default();
        self.estado.iniciado = true;
        for (k, v) in w.game.variaveis.clone() {
            if !w.vars.contains(&k) {
                w.vars.set(&k, v);
            }
        }
        for (ent, itens) in w.game.inventarios.clone() {
            let e = ent.strip_prefix('/').unwrap_or(&ent).to_string();
            for p in itens {
                self.guardar_item(w, &e, &p.item, p.quantidade, false);
            }
        }
        for id in w.game.escondidas.clone() {
            let id = id.strip_prefix('/').unwrap_or(&id).to_string();
            self.esconder(w, &id);
        }
        let padrao = w.game.musica.padrao.clone();
        self.estado.musica.atual = padrao.clone();
        w.emit(
            WorldEvent::new("music.state", "regras", "")
                .with("estado", padrao.as_str())
                .with("anterior", "")
                .with("transicao_s", w.game.musica.transicao_s),
        );
        let maquinas = w.game.maquinas.clone();
        for m in &maquinas {
            self.entrar_estado(w, m, &m.inicial.clone(), None);
        }
        self.atualizar_resumo(w);
    }
}

impl WorldExtension<GameRules> for GameRuntime {
    fn name(&self) -> &str {
        NOME_EXTENSAO
    }

    fn on_build(&mut self, world: &mut World<GameRules>) -> WorldResult<()> {
        self.inicializar(world);
        Ok(())
    }

    fn publicar(&self, world: &World<GameRules>, quadro: &mut world::quadro::QuadroMundo) {
        self.publicar_armas(world, quadro);
    }

    fn on_step(&mut self, world: &mut World<GameRules>) {
        if !self.estado.iniciado {
            self.inicializar(world);
        }
        self.preparar_armas(world);
        self.eventos_passo = world.events.clone();
        self.cache_regioes.borrow_mut().clear();
        self.profundidade = 0;
        if let Some(r) = self.restauracao.as_mut() {
            if r.visto {
                // O mundo não aplicou a volta pedida no passo anterior (snapshot sumiu?):
                // renasce no ponto de nascimento.
                let cp = r.checkpoint.clone();
                self.restauracao = None;
                self.erro(
                    world,
                    "respawn",
                    format!("o checkpoint '{cp}' não pôde ser restaurado; renasce no início"),
                );
                self.persistente.ultimo_checkpoint = None;
                if let Err(e) = self.respawn(world) {
                    self.erro(world, "respawn", e.to_string());
                }
            } else {
                r.visto = true;
                r.passo = world.sim.step_index;
                r.tempo = world.sim.time;
                return;
            }
        }
        if let Some(t) = self.persistente.respawn_em
            && world.sim.time + 1e-9 >= t
        {
            self.persistente.respawn_em = None;
            if self.estado.outcome.jogando() {
                match self.respawn(world) {
                    Ok(_) if self.restauracao.is_some() => {
                        if let Some(r) = self.restauracao.as_mut() {
                            r.visto = true;
                        }
                        return;
                    }
                    Ok(_) => {}
                    Err(e) => self.erro(world, "respawn", e.to_string()),
                }
            }
        }
        self.processar_mortes(world);
        self.mover(world);
        self.aplicar_empurroes(world);
        self.processar_deslizes(world);
        if self.estado.outcome.jogando() {
            self.processar_trocas(world);
            self.processar_sensores(world);
            self.processar_estados(world);
            self.processar_coletaveis(world);
            self.processar_sobrevivencia(world);
            self.processar_inimigos(world);
        }
        self.processar_combate(world);
        if self.estado.outcome.jogando() {
            self.processar_corridas(world);
        }
        self.processar_passos(world);
        if self.estado.outcome.jogando() {
            self.processar_gatilhos(world);
            self.processar_checkpoints(world);
            self.processar_regras(world);
            self.processar_spawns(world);
            self.atualizar_objetivos(world);
            self.verificar_finais(world);
            self.processar_maquinas(world);
        }
        self.processar_roteiros(world);
        self.processar_dialogo(world);
        self.processar_musica(world);
        self.atualizar_resumo(world);
    }

    fn on_input(&mut self, world: &mut World<GameRules>, entrada: &InputEvent) -> bool {
        self.profundidade = 0;
        if let InputEvent::Acao {
            entidade,
            acao,
            valor,
            eixo,
            params,
        } = entrada
        {
            self.ouvir_acao(world, entidade, acao, *valor, *eixo, params);
        }
        match entrada {
            InputEvent::Acao {
                entidade,
                acao,
                valor,
                params,
                ..
            } if acao == "interagir" && *valor >= 0.5 => {
                let r = self.interagir_uma_vez(
                    world,
                    entidade,
                    params.get("interacao").and_then(Value::as_str),
                    params.get("alvo").and_then(Value::as_str),
                    Via::Tecla {
                        da_tela: params.get("da_tela") == Some(&Value::Bool(true)),
                    },
                );
                self.ultimo_comando = Some(r.map(|o| {
                    Value::map_from([
                        ("interacao", Value::Text(o.interacao)),
                        ("alvo", Value::Text(o.alvo)),
                    ])
                }));
                false
            }
            InputEvent::Jogo {
                tipo,
                origem,
                alvo,
                dados,
            } if tipo.starts_with("jogo.") => {
                let r = self.comando(world, tipo, origem, alvo, dados);
                self.ultimo_comando = Some(r);
                false
            }
            // botões da interface (fabricação, loja, inventário) chegam como evento do jogador
            InputEvent::Jogo {
                tipo,
                origem,
                alvo,
                dados,
            } => {
                let t = tipo.strip_prefix("game.").unwrap_or(tipo);
                let comando = match t {
                    "fabricar" | "comprar" | "vender" | "construir" | "usar_item" => {
                        format!("jogo.{t}")
                    }
                    "empunhar_arma" => "jogo.equipar".to_string(),
                    _ => return false,
                };
                // sem regra dessas na cena, o evento é só um evento: scripts podem tratá-lo
                let g = &world.game;
                let vale = match t {
                    "fabricar" => !g.receitas.is_empty(),
                    "comprar" | "vender" => !g.lojas.is_empty(),
                    "construir" => !g.construcoes.is_empty(),
                    "usar_item" => {
                        let item = Self::dado_texto(dados, "item");
                        g.uso(&item).is_some()
                            || g.armas.iter().any(|a| a.item.as_ref() == Some(&item))
                    }
                    _ => !g.armas.is_empty(),
                };
                if vale && self.estado.outcome.jogando() {
                    let r = self.comando(world, &comando, origem, alvo, dados);
                    if let Err(e) = &r {
                        world.emit(
                            WorldEvent::new("game.refused", origem, "")
                                .with("comando", comando.as_str())
                                .with("motivo", e.to_string().as_str()),
                        );
                    }
                    self.ultimo_comando = Some(r);
                }
                false
            }
            _ => false,
        }
    }

    fn on_restore(&mut self, world: &mut World<GameRules>) {
        self.preparar_armas(world);
        self.cache_regioes.borrow_mut().clear();
        self.eventos_passo.clear();
        if let Some(r) = self.restauracao.take() {
            self.concluir_respawn(world, r);
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&(VERSAO_ESTADO, &self.estado, &self.persistente, &self.jog))
            .map_err(|e| e.to_string())
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let l = salvo::ler(bytes)?;
        if let Some(de) = l.convertido {
            tracing::info!("estado de jogo convertido ({de}) para a versão {VERSAO_ESTADO}");
        }
        self.jog = l.jog;
        self.estado = l.estado;
        self.persistente = l.persistente;
        self.ultimo_comando = None;
        self.cache_regioes.borrow_mut().clear();
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        let mut h = blake3::Hasher::new();
        h.update(&postcard::to_allocvec(&self.estado).unwrap_or_default());
        h.update(&postcard::to_allocvec(&self.jog).unwrap_or_default());
        h.update(&self.persistente.mortes.to_le_bytes());
        h.update(&self.persistente.respawns.to_le_bytes());
        h.update(
            &self
                .persistente
                .respawn_em
                .map_or(u64::MAX, f64::to_bits)
                .to_le_bytes(),
        );
        if let Some(t) = self.persistente.respiro_ate {
            h.update(&t.to_bits().to_le_bytes());
        }
        if let Some(u) = &self.persistente.ultimo_checkpoint {
            h.update(u.as_bytes());
        }
        for c in &self.persistente.checkpoints {
            h.update(c.id.as_bytes());
            h.update(&c.passo.to_le_bytes());
            h.update(&c.tempo_s.to_bits().to_le_bytes());
        }
        let b = h.finalize();
        let b = b.as_bytes();
        Some(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
}

/// Jogador do mundo (atalho para [`regiao::jogador_id`]).
pub fn player_id(world: &World<GameRules>) -> Option<String> {
    regiao::jogador_id(world)
}
