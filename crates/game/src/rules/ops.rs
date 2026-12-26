//! Operações tipadas sobre a seção de jogo ([`GameOp`]). Viajam em JSON dentro de
//! `world::SceneOp::Jogo(...)` (compositor, `api`, MCP, scripts) e cada uma devolve a inversa
//! para o desfazer.
//!
//! ```json
//! {"Adicionar": {"elemento": {"Objetivo": {"id": "chave", "titulo": "Pegue a chave"}}}}
//! {"Remover": {"tipo": "Gatilho", "id": "chegada"}}
//! {"DefinirVariavel": {"nome": "ouro", "valor": 10}}
//! {"AddTrigger": {"id": "zona", "center": [0, 1, 0], "half_extents": [2, 1, 2], "filter_tag": "jogador"}}
//! {"AddRule": {"id": "r1", "when": "var(\"chaves\") >= 1", "then": [{"SetVar": {"name": "porta", "value": true}}], "once": true}}
//! ```

use super::{
    ArmaDef, Checkpoint, Coletavel, Combatente, ConstrucaoDef, Corrida, Dialogo, Effect, EstadoDef,
    Filtro, Final, GameRules, Gatilho, InimigoDef, Interacao, ItemDef, Loja, Maquina,
    MovimentoSimples, Musica, Necessidade, Objetivo, Pilha, ProjetilDef, Receita, Regra,
    RegraMusica, RegrasRespawn, Roteiro, SensorParticulas, SomDef, Spawn, TrocaCalor, UsoItem,
    Volume,
};
use crate::input::ActionDef;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use world::Value;

/// Tipo de elemento da seção de jogo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TipoElemento {
    /// Gatilho.
    Gatilho,
    /// Spawn.
    Spawn,
    /// Checkpoint.
    Checkpoint,
    /// Objetivo.
    Objetivo,
    /// Condição de vitória.
    Vitoria,
    /// Condição de derrota.
    Derrota,
    /// Roteiro.
    Roteiro,
    /// Máquina de estados.
    Maquina,
    /// Interação.
    Interacao,
    /// Diálogo.
    Dialogo,
    /// Regra simples.
    Regra,
    /// Item.
    Item,
    /// Regra de música.
    RegraMusica,
    /// Movimento simples.
    Movimento,
    /// Ação extra de controle.
    AcaoExtra,
    /// Som.
    Som,
    /// Arma.
    Arma,
    /// Projétil.
    Projetil,
    /// Combatente.
    Combatente,
    /// Inimigo.
    Inimigo,
    /// Uso de item.
    Uso,
    /// Receita.
    Receita,
    /// Loja.
    Loja,
    /// Construção.
    Construcao,
    /// Necessidade.
    Necessidade,
    /// Corrida.
    Corrida,
    /// Sensor.
    Sensor,
    /// Estado.
    Estado,
    /// Coletável.
    Coletavel,
    /// Troca de calor.
    Troca,
}

impl TipoElemento {
    /// Nome em português.
    pub fn nome(self) -> &'static str {
        match self {
            TipoElemento::Gatilho => "gatilho",
            TipoElemento::Spawn => "spawn",
            TipoElemento::Checkpoint => "checkpoint",
            TipoElemento::Objetivo => "objetivo",
            TipoElemento::Vitoria => "vitória",
            TipoElemento::Derrota => "derrota",
            TipoElemento::Roteiro => "roteiro",
            TipoElemento::Maquina => "máquina",
            TipoElemento::Interacao => "interação",
            TipoElemento::Dialogo => "diálogo",
            TipoElemento::Regra => "regra",
            TipoElemento::Item => "item",
            TipoElemento::RegraMusica => "regra de música",
            TipoElemento::Movimento => "movimento",
            TipoElemento::AcaoExtra => "ação extra",
            TipoElemento::Som => "som",
            TipoElemento::Arma => "arma",
            TipoElemento::Projetil => "projétil",
            TipoElemento::Combatente => "combatente",
            TipoElemento::Inimigo => "inimigo",
            TipoElemento::Uso => "uso de item",
            TipoElemento::Receita => "receita",
            TipoElemento::Loja => "loja",
            TipoElemento::Construcao => "construção",
            TipoElemento::Necessidade => "necessidade",
            TipoElemento::Corrida => "corrida",
            TipoElemento::Sensor => "sensor",
            TipoElemento::Estado => "estado",
            TipoElemento::Coletavel => "coletável",
            TipoElemento::Troca => "troca de calor",
        }
    }
}

/// Elemento da seção de jogo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Elemento {
    /// Gatilho.
    Gatilho(Gatilho),
    /// Spawn.
    Spawn(Spawn),
    /// Checkpoint.
    Checkpoint(Checkpoint),
    /// Objetivo.
    Objetivo(Objetivo),
    /// Condição de vitória.
    Vitoria(Final),
    /// Condição de derrota.
    Derrota(Final),
    /// Roteiro.
    Roteiro(Roteiro),
    /// Máquina.
    Maquina(Maquina),
    /// Interação.
    Interacao(Interacao),
    /// Diálogo.
    Dialogo(Dialogo),
    /// Regra simples.
    Regra(Regra),
    /// Item.
    Item(ItemDef),
    /// Regra de música.
    RegraMusica(RegraMusica),
    /// Movimento.
    Movimento(MovimentoSimples),
    /// Ação extra de controle.
    AcaoExtra(ActionDef),
    /// Som.
    Som(SomDef),
    /// Arma.
    Arma(ArmaDef),
    /// Projétil.
    Projetil(ProjetilDef),
    /// Combatente.
    Combatente(Combatente),
    /// Inimigo.
    Inimigo(InimigoDef),
    /// Uso de item.
    Uso(UsoItem),
    /// Receita.
    Receita(Receita),
    /// Loja.
    Loja(Loja),
    /// Construção.
    Construcao(ConstrucaoDef),
    /// Necessidade.
    Necessidade(Necessidade),
    /// Corrida.
    Corrida(Corrida),
    /// Sensor.
    Sensor(SensorParticulas),
    /// Estado.
    Estado(EstadoDef),
    /// Coletável.
    Coletavel(Coletavel),
    /// Troca de calor.
    Troca(TrocaCalor),
}

macro_rules! lista {
    ($r:expr, $t:expr) => {
        match $t {
            TipoElemento::Gatilho => Lista::G(&mut $r.gatilhos),
            TipoElemento::Spawn => Lista::S(&mut $r.spawns),
            TipoElemento::Checkpoint => Lista::C(&mut $r.checkpoints),
            TipoElemento::Objetivo => Lista::O(&mut $r.objetivos),
            TipoElemento::Vitoria => Lista::F(&mut $r.vitoria),
            TipoElemento::Derrota => Lista::F(&mut $r.derrota),
            TipoElemento::Roteiro => Lista::R(&mut $r.roteiros),
            TipoElemento::Maquina => Lista::M(&mut $r.maquinas),
            TipoElemento::Interacao => Lista::I(&mut $r.interacoes),
            TipoElemento::Dialogo => Lista::D(&mut $r.dialogos),
            TipoElemento::Regra => Lista::Rg(&mut $r.regras),
            TipoElemento::Item => Lista::It(&mut $r.itens),
            TipoElemento::RegraMusica => Lista::Mu(&mut $r.musica.regras),
            TipoElemento::Movimento => Lista::Mv(&mut $r.movimento),
            TipoElemento::AcaoExtra => Lista::A(&mut $r.acoes_extras),
            TipoElemento::Som => Lista::So(&mut $r.sons),
            TipoElemento::Arma => Lista::Ar(&mut $r.armas),
            TipoElemento::Projetil => Lista::Pj(&mut $r.projeteis),
            TipoElemento::Combatente => Lista::Cb(&mut $r.combatentes),
            TipoElemento::Inimigo => Lista::In(&mut $r.inimigos),
            TipoElemento::Uso => Lista::Us(&mut $r.usos),
            TipoElemento::Receita => Lista::Rc(&mut $r.receitas),
            TipoElemento::Loja => Lista::Lj(&mut $r.lojas),
            TipoElemento::Construcao => Lista::Ct(&mut $r.construcoes),
            TipoElemento::Necessidade => Lista::Nc(&mut $r.necessidades),
            TipoElemento::Corrida => Lista::Cr(&mut $r.corridas),
            TipoElemento::Sensor => Lista::Se(&mut $r.sensores),
            TipoElemento::Estado => Lista::Es(&mut $r.estados),
            TipoElemento::Coletavel => Lista::Cl(&mut $r.coletaveis),
            TipoElemento::Troca => Lista::Tc(&mut $r.trocas_calor),
        }
    };
}

enum Lista<'a> {
    G(&'a mut Vec<Gatilho>),
    S(&'a mut Vec<Spawn>),
    C(&'a mut Vec<Checkpoint>),
    O(&'a mut Vec<Objetivo>),
    F(&'a mut Vec<Final>),
    R(&'a mut Vec<Roteiro>),
    M(&'a mut Vec<Maquina>),
    I(&'a mut Vec<Interacao>),
    D(&'a mut Vec<Dialogo>),
    Rg(&'a mut Vec<Regra>),
    It(&'a mut Vec<ItemDef>),
    Mu(&'a mut Vec<RegraMusica>),
    Mv(&'a mut Vec<MovimentoSimples>),
    A(&'a mut Vec<ActionDef>),
    So(&'a mut Vec<SomDef>),
    Ar(&'a mut Vec<ArmaDef>),
    Pj(&'a mut Vec<ProjetilDef>),
    Cb(&'a mut Vec<Combatente>),
    In(&'a mut Vec<InimigoDef>),
    Us(&'a mut Vec<UsoItem>),
    Rc(&'a mut Vec<Receita>),
    Lj(&'a mut Vec<Loja>),
    Ct(&'a mut Vec<ConstrucaoDef>),
    Nc(&'a mut Vec<Necessidade>),
    Cr(&'a mut Vec<Corrida>),
    Se(&'a mut Vec<SensorParticulas>),
    Es(&'a mut Vec<EstadoDef>),
    Cl(&'a mut Vec<Coletavel>),
    Tc(&'a mut Vec<TrocaCalor>),
}

impl Lista<'_> {
    fn posicao(&self, id: &str) -> Option<usize> {
        match self {
            Lista::G(v) => v.iter().position(|x| x.id == id),
            Lista::S(v) => v.iter().position(|x| x.id == id),
            Lista::C(v) => v.iter().position(|x| x.id == id),
            Lista::O(v) => v.iter().position(|x| x.id == id),
            Lista::F(v) => v.iter().position(|x| x.id == id),
            Lista::R(v) => v.iter().position(|x| x.id == id),
            Lista::M(v) => v.iter().position(|x| x.id == id),
            Lista::I(v) => v.iter().position(|x| x.id == id),
            Lista::D(v) => v.iter().position(|x| x.id == id),
            Lista::Rg(v) => v.iter().position(|x| x.id == id),
            Lista::It(v) => v.iter().position(|x| x.id == id),
            Lista::Mu(v) => v.iter().position(|x| x.chave() == id),
            Lista::Mv(v) => v.iter().position(|x| x.id == id),
            Lista::A(v) => v.iter().position(|x| x.nome == id),
            Lista::So(v) => v.iter().position(|x| x.id == id),
            Lista::Ar(v) => v.iter().position(|x| x.id == id),
            Lista::Pj(v) => v.iter().position(|x| x.id == id),
            Lista::Cb(v) => v.iter().position(|x| x.id == id),
            Lista::In(v) => v.iter().position(|x| x.id == id),
            Lista::Us(v) => v.iter().position(|x| x.item == id),
            Lista::Rc(v) => v.iter().position(|x| x.id == id),
            Lista::Lj(v) => v.iter().position(|x| x.id == id),
            Lista::Ct(v) => v.iter().position(|x| x.id == id),
            Lista::Nc(v) => v.iter().position(|x| x.id == id),
            Lista::Cr(v) => v.iter().position(|x| x.id == id),
            Lista::Se(v) => v.iter().position(|x| x.id == id),
            Lista::Es(v) => v.iter().position(|x| x.id == id),
            Lista::Cl(v) => v.iter().position(|x| x.id == id),
            Lista::Tc(v) => v.iter().position(|x| x.id == id),
        }
    }

    fn remover(&mut self, i: usize, tipo: TipoElemento) -> Elemento {
        match self {
            Lista::G(v) => Elemento::Gatilho(v.remove(i)),
            Lista::S(v) => Elemento::Spawn(v.remove(i)),
            Lista::C(v) => Elemento::Checkpoint(v.remove(i)),
            Lista::O(v) => Elemento::Objetivo(v.remove(i)),
            Lista::F(v) => {
                if tipo == TipoElemento::Vitoria {
                    Elemento::Vitoria(v.remove(i))
                } else {
                    Elemento::Derrota(v.remove(i))
                }
            }
            Lista::R(v) => Elemento::Roteiro(v.remove(i)),
            Lista::M(v) => Elemento::Maquina(v.remove(i)),
            Lista::I(v) => Elemento::Interacao(v.remove(i)),
            Lista::D(v) => Elemento::Dialogo(v.remove(i)),
            Lista::Rg(v) => Elemento::Regra(v.remove(i)),
            Lista::It(v) => Elemento::Item(v.remove(i)),
            Lista::Mu(v) => Elemento::RegraMusica(v.remove(i)),
            Lista::Mv(v) => Elemento::Movimento(v.remove(i)),
            Lista::A(v) => Elemento::AcaoExtra(v.remove(i)),
            Lista::So(v) => Elemento::Som(v.remove(i)),
            Lista::Ar(v) => Elemento::Arma(v.remove(i)),
            Lista::Pj(v) => Elemento::Projetil(v.remove(i)),
            Lista::Cb(v) => Elemento::Combatente(v.remove(i)),
            Lista::In(v) => Elemento::Inimigo(v.remove(i)),
            Lista::Us(v) => Elemento::Uso(v.remove(i)),
            Lista::Rc(v) => Elemento::Receita(v.remove(i)),
            Lista::Lj(v) => Elemento::Loja(v.remove(i)),
            Lista::Ct(v) => Elemento::Construcao(v.remove(i)),
            Lista::Nc(v) => Elemento::Necessidade(v.remove(i)),
            Lista::Cr(v) => Elemento::Corrida(v.remove(i)),
            Lista::Se(v) => Elemento::Sensor(v.remove(i)),
            Lista::Es(v) => Elemento::Estado(v.remove(i)),
            Lista::Cl(v) => Elemento::Coletavel(v.remove(i)),
            Lista::Tc(v) => Elemento::Troca(v.remove(i)),
        }
    }

    fn len(&self) -> usize {
        match self {
            Lista::G(v) => v.len(),
            Lista::S(v) => v.len(),
            Lista::C(v) => v.len(),
            Lista::O(v) => v.len(),
            Lista::F(v) => v.len(),
            Lista::R(v) => v.len(),
            Lista::M(v) => v.len(),
            Lista::I(v) => v.len(),
            Lista::D(v) => v.len(),
            Lista::Rg(v) => v.len(),
            Lista::It(v) => v.len(),
            Lista::Mu(v) => v.len(),
            Lista::Mv(v) => v.len(),
            Lista::A(v) => v.len(),
            Lista::So(v) => v.len(),
            Lista::Ar(v) => v.len(),
            Lista::Pj(v) => v.len(),
            Lista::Cb(v) => v.len(),
            Lista::In(v) => v.len(),
            Lista::Us(v) => v.len(),
            Lista::Rc(v) => v.len(),
            Lista::Lj(v) => v.len(),
            Lista::Ct(v) => v.len(),
            Lista::Nc(v) => v.len(),
            Lista::Cr(v) => v.len(),
            Lista::Se(v) => v.len(),
            Lista::Es(v) => v.len(),
            Lista::Cl(v) => v.len(),
            Lista::Tc(v) => v.len(),
        }
    }
}

impl Elemento {
    /// Tipo.
    pub fn tipo(&self) -> TipoElemento {
        match self {
            Elemento::Gatilho(_) => TipoElemento::Gatilho,
            Elemento::Spawn(_) => TipoElemento::Spawn,
            Elemento::Checkpoint(_) => TipoElemento::Checkpoint,
            Elemento::Objetivo(_) => TipoElemento::Objetivo,
            Elemento::Vitoria(_) => TipoElemento::Vitoria,
            Elemento::Derrota(_) => TipoElemento::Derrota,
            Elemento::Roteiro(_) => TipoElemento::Roteiro,
            Elemento::Maquina(_) => TipoElemento::Maquina,
            Elemento::Interacao(_) => TipoElemento::Interacao,
            Elemento::Dialogo(_) => TipoElemento::Dialogo,
            Elemento::Regra(_) => TipoElemento::Regra,
            Elemento::Item(_) => TipoElemento::Item,
            Elemento::RegraMusica(_) => TipoElemento::RegraMusica,
            Elemento::Movimento(_) => TipoElemento::Movimento,
            Elemento::AcaoExtra(_) => TipoElemento::AcaoExtra,
            Elemento::Som(_) => TipoElemento::Som,
            Elemento::Arma(_) => TipoElemento::Arma,
            Elemento::Projetil(_) => TipoElemento::Projetil,
            Elemento::Combatente(_) => TipoElemento::Combatente,
            Elemento::Inimigo(_) => TipoElemento::Inimigo,
            Elemento::Uso(_) => TipoElemento::Uso,
            Elemento::Receita(_) => TipoElemento::Receita,
            Elemento::Loja(_) => TipoElemento::Loja,
            Elemento::Construcao(_) => TipoElemento::Construcao,
            Elemento::Necessidade(_) => TipoElemento::Necessidade,
            Elemento::Corrida(_) => TipoElemento::Corrida,
            Elemento::Sensor(_) => TipoElemento::Sensor,
            Elemento::Estado(_) => TipoElemento::Estado,
            Elemento::Coletavel(_) => TipoElemento::Coletavel,
            Elemento::Troca(_) => TipoElemento::Troca,
        }
    }

    /// Id.
    pub fn id(&self) -> &str {
        match self {
            Elemento::Gatilho(x) => &x.id,
            Elemento::Spawn(x) => &x.id,
            Elemento::Checkpoint(x) => &x.id,
            Elemento::Objetivo(x) => &x.id,
            Elemento::Vitoria(x) | Elemento::Derrota(x) => &x.id,
            Elemento::Roteiro(x) => &x.id,
            Elemento::Maquina(x) => &x.id,
            Elemento::Interacao(x) => &x.id,
            Elemento::Dialogo(x) => &x.id,
            Elemento::Regra(x) => &x.id,
            Elemento::Item(x) => &x.id,
            Elemento::RegraMusica(x) => x.chave(),
            Elemento::Movimento(x) => &x.id,
            Elemento::AcaoExtra(x) => &x.nome,
            Elemento::Som(x) => &x.id,
            Elemento::Arma(x) => &x.id,
            Elemento::Projetil(x) => &x.id,
            Elemento::Combatente(x) => &x.id,
            Elemento::Inimigo(x) => &x.id,
            Elemento::Uso(x) => &x.item,
            Elemento::Receita(x) => &x.id,
            Elemento::Loja(x) => &x.id,
            Elemento::Construcao(x) => &x.id,
            Elemento::Necessidade(x) => &x.id,
            Elemento::Corrida(x) => &x.id,
            Elemento::Sensor(x) => &x.id,
            Elemento::Estado(x) => &x.id,
            Elemento::Coletavel(x) => &x.id,
            Elemento::Troca(x) => &x.id,
        }
    }

    /// Insere (no fim ou na posição) na seção.
    pub(crate) fn inserir_em_pos(self, r: &mut GameRules, indice: Option<usize>) {
        fn ins<T>(v: &mut Vec<T>, x: T, i: Option<usize>) {
            let i = i.unwrap_or(v.len()).min(v.len());
            v.insert(i, x);
        }
        match self {
            Elemento::Gatilho(x) => ins(&mut r.gatilhos, x, indice),
            Elemento::Spawn(x) => ins(&mut r.spawns, x, indice),
            Elemento::Checkpoint(x) => ins(&mut r.checkpoints, x, indice),
            Elemento::Objetivo(x) => ins(&mut r.objetivos, x, indice),
            Elemento::Vitoria(x) => ins(&mut r.vitoria, x, indice),
            Elemento::Derrota(x) => ins(&mut r.derrota, x, indice),
            Elemento::Roteiro(x) => ins(&mut r.roteiros, x, indice),
            Elemento::Maquina(x) => ins(&mut r.maquinas, x, indice),
            Elemento::Interacao(x) => ins(&mut r.interacoes, x, indice),
            Elemento::Dialogo(x) => ins(&mut r.dialogos, x, indice),
            Elemento::Regra(x) => ins(&mut r.regras, x, indice),
            Elemento::Item(x) => ins(&mut r.itens, x, indice),
            Elemento::RegraMusica(x) => ins(&mut r.musica.regras, x, indice),
            Elemento::Movimento(x) => ins(&mut r.movimento, x, indice),
            Elemento::AcaoExtra(x) => ins(&mut r.acoes_extras, x, indice),
            Elemento::Som(x) => ins(&mut r.sons, x, indice),
            Elemento::Arma(x) => ins(&mut r.armas, x, indice),
            Elemento::Projetil(x) => ins(&mut r.projeteis, x, indice),
            Elemento::Combatente(x) => ins(&mut r.combatentes, x, indice),
            Elemento::Inimigo(x) => ins(&mut r.inimigos, x, indice),
            Elemento::Uso(x) => ins(&mut r.usos, x, indice),
            Elemento::Receita(x) => ins(&mut r.receitas, x, indice),
            Elemento::Loja(x) => ins(&mut r.lojas, x, indice),
            Elemento::Construcao(x) => ins(&mut r.construcoes, x, indice),
            Elemento::Necessidade(x) => ins(&mut r.necessidades, x, indice),
            Elemento::Corrida(x) => ins(&mut r.corridas, x, indice),
            Elemento::Sensor(x) => ins(&mut r.sensores, x, indice),
            Elemento::Estado(x) => ins(&mut r.estados, x, indice),
            Elemento::Coletavel(x) => ins(&mut r.coletaveis, x, indice),
            Elemento::Troca(x) => ins(&mut r.trocas_calor, x, indice),
        }
    }

    /// Insere no fim.
    pub(crate) fn inserir_em(self, r: &mut GameRules) {
        self.inserir_em_pos(r, None);
    }

    /// O único elemento de uma seção com um elemento só.
    pub(crate) fn primeiro_de(r: &GameRules) -> Option<Elemento> {
        let r = r.clone();
        r.gatilhos
            .into_iter()
            .map(Elemento::Gatilho)
            .chain(r.spawns.into_iter().map(Elemento::Spawn))
            .chain(r.checkpoints.into_iter().map(Elemento::Checkpoint))
            .chain(r.objetivos.into_iter().map(Elemento::Objetivo))
            .chain(r.vitoria.into_iter().map(Elemento::Vitoria))
            .chain(r.derrota.into_iter().map(Elemento::Derrota))
            .chain(r.roteiros.into_iter().map(Elemento::Roteiro))
            .chain(r.maquinas.into_iter().map(Elemento::Maquina))
            .chain(r.interacoes.into_iter().map(Elemento::Interacao))
            .chain(r.dialogos.into_iter().map(Elemento::Dialogo))
            .chain(r.regras.into_iter().map(Elemento::Regra))
            .chain(r.itens.into_iter().map(Elemento::Item))
            .chain(r.musica.regras.into_iter().map(Elemento::RegraMusica))
            .chain(r.movimento.into_iter().map(Elemento::Movimento))
            .chain(r.acoes_extras.into_iter().map(Elemento::AcaoExtra))
            .chain(r.sons.into_iter().map(Elemento::Som))
            .chain(r.armas.into_iter().map(Elemento::Arma))
            .chain(r.projeteis.into_iter().map(Elemento::Projetil))
            .chain(r.combatentes.into_iter().map(Elemento::Combatente))
            .chain(r.inimigos.into_iter().map(Elemento::Inimigo))
            .chain(r.usos.into_iter().map(Elemento::Uso))
            .chain(r.receitas.into_iter().map(Elemento::Receita))
            .chain(r.lojas.into_iter().map(Elemento::Loja))
            .chain(r.construcoes.into_iter().map(Elemento::Construcao))
            .chain(r.necessidades.into_iter().map(Elemento::Necessidade))
            .chain(r.corridas.into_iter().map(Elemento::Corrida))
            .chain(r.sensores.into_iter().map(Elemento::Sensor))
            .chain(r.estados.into_iter().map(Elemento::Estado))
            .chain(r.coletaveis.into_iter().map(Elemento::Coletavel))
            .chain(r.trocas_calor.into_iter().map(Elemento::Troca))
            .next()
    }
}

fn verdadeiro() -> bool {
    true
}

/// Operação sobre a seção de jogo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GameOp {
    /// Acrescenta um elemento (no fim ou na posição).
    Adicionar {
        /// Elemento.
        elemento: Elemento,
        /// Posição na lista.
        #[serde(default)]
        indice: Option<usize>,
    },
    /// Remove um elemento pelo tipo e id.
    Remover {
        /// Tipo.
        tipo: TipoElemento,
        /// Id.
        id: String,
    },
    /// Troca um elemento existente (mesmo tipo e id).
    Substituir {
        /// Elemento novo.
        elemento: Elemento,
    },
    /// Define (ou apaga, sem valor) uma variável inicial.
    DefinirVariavel {
        /// Nome.
        nome: String,
        /// Valor.
        #[serde(default)]
        valor: Option<Value>,
    },
    /// Define (ou apaga) o inventário inicial de uma entidade.
    DefinirInventario {
        /// Entidade.
        entidade: String,
        /// Itens.
        #[serde(default)]
        itens: Option<Vec<Pilha>>,
    },
    /// Define a entidade do jogador.
    DefinirJogador {
        /// Id.
        #[serde(default)]
        id: Option<String>,
    },
    /// Troca as regras de música.
    DefinirMusica {
        /// Música.
        musica: Musica,
    },
    /// Troca as regras de renascimento.
    DefinirRespawn {
        /// Regras.
        respawn: RegrasRespawn,
    },
    /// Troca a lista de entidades escondidas ao abrir.
    DefinirEscondidas {
        /// Ids.
        ids: Vec<String>,
    },
    /// Várias operações como uma só (se uma falha, nenhuma fica).
    Lote {
        /// Operações.
        ops: Vec<GameOp>,
    },
    /// Atalho do SDK: gatilho em caixa (só eventos `trigger.enter`/`trigger.exit`).
    AddTrigger {
        /// Id.
        id: String,
        /// Centro, m.
        center: Vec3,
        /// Meias dimensões, m.
        half_extents: Vec3,
        /// Etiqueta aceita (ausente = qualquer entidade).
        #[serde(default)]
        filter_tag: Option<String>,
    },
    /// Atalho do SDK: regra "quando condição, então ações".
    AddRule {
        /// Id.
        id: String,
        /// Condição.
        when: String,
        /// Ações (JSON de [`Effect`], de `SceneOp` ou atalhos do SDK).
        #[serde(default)]
        then: Vec<serde_json::Value>,
        /// Só uma vez.
        #[serde(default = "verdadeiro")]
        once: bool,
    },
}

impl GameOp {
    /// JSON da operação (para `SceneOp::Jogo`).
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    /// `world::SceneOp::Jogo` com esta operação.
    pub fn to_scene_op(&self) -> world::SceneOp {
        world::SceneOp::Jogo(self.to_json())
    }

    /// Aplica e devolve a inversa.
    pub fn apply(&self, r: &mut GameRules) -> Result<GameOp, String> {
        match self {
            GameOp::Adicionar { elemento, indice } => {
                let tipo = elemento.tipo();
                let id = elemento.id().to_string();
                if lista!(r, tipo).posicao(&id).is_some() {
                    return Err(format!("{} '{id}' já existe", tipo.nome()));
                }
                elemento.clone().inserir_em_pos(r, *indice);
                Ok(GameOp::Remover { tipo, id })
            }
            GameOp::Remover { tipo, id } => {
                let mut l = lista!(r, *tipo);
                let i = l
                    .posicao(id)
                    .ok_or_else(|| format!("{} '{id}' não existe", tipo.nome()))?;
                let antigo = l.remover(i, *tipo);
                Ok(GameOp::Adicionar {
                    elemento: antigo,
                    indice: Some(i),
                })
            }
            GameOp::Substituir { elemento } => {
                let tipo = elemento.tipo();
                let id = elemento.id().to_string();
                let mut l = lista!(r, tipo);
                let i = l
                    .posicao(&id)
                    .ok_or_else(|| format!("{} '{id}' não existe", tipo.nome()))?;
                let antigo = l.remover(i, tipo);
                debug_assert!(i <= l.len());
                elemento.clone().inserir_em_pos(r, Some(i));
                Ok(GameOp::Substituir { elemento: antigo })
            }
            GameOp::DefinirVariavel { nome, valor } => {
                if nome.trim().is_empty() {
                    return Err("variável com nome vazio".into());
                }
                let antes = match valor {
                    Some(v) => r.variaveis.insert(nome.clone(), v.clone()),
                    None => r.variaveis.remove(nome),
                };
                Ok(GameOp::DefinirVariavel {
                    nome: nome.clone(),
                    valor: antes,
                })
            }
            GameOp::DefinirInventario { entidade, itens } => {
                let antes = match itens {
                    Some(v) => r.inventarios.insert(entidade.clone(), v.clone()),
                    None => r.inventarios.remove(entidade),
                };
                Ok(GameOp::DefinirInventario {
                    entidade: entidade.clone(),
                    itens: antes,
                })
            }
            GameOp::DefinirJogador { id } => {
                let antes = std::mem::replace(&mut r.jogador, id.clone());
                Ok(GameOp::DefinirJogador { id: antes })
            }
            GameOp::DefinirMusica { musica } => {
                let antes = std::mem::replace(&mut r.musica, musica.clone());
                Ok(GameOp::DefinirMusica { musica: antes })
            }
            GameOp::DefinirRespawn { respawn } => {
                let antes = std::mem::replace(&mut r.respawn, respawn.clone());
                Ok(GameOp::DefinirRespawn { respawn: antes })
            }
            GameOp::DefinirEscondidas { ids } => {
                let antes = std::mem::replace(&mut r.escondidas, ids.clone());
                Ok(GameOp::DefinirEscondidas { ids: antes })
            }
            GameOp::Lote { ops } => {
                let copia = r.clone();
                let mut inversas = Vec::with_capacity(ops.len());
                for (i, op) in ops.iter().enumerate() {
                    match op.apply(r) {
                        Ok(inv) => inversas.push(inv),
                        Err(e) => {
                            *r = copia;
                            return Err(format!("operação {} do lote: {e}", i + 1));
                        }
                    }
                }
                inversas.reverse();
                Ok(GameOp::Lote { ops: inversas })
            }
            GameOp::AddTrigger {
                id,
                center,
                half_extents,
                filter_tag,
            } => {
                let mut g = Gatilho::new(id, Volume::caixa(*center, *half_extents));
                g.filtro = Filtro::tag(filter_tag.as_deref().unwrap_or("*"));
                GameOp::Adicionar {
                    elemento: Elemento::Gatilho(g),
                    indice: None,
                }
                .apply(r)
            }
            GameOp::AddRule {
                id,
                when,
                then,
                once,
            } => {
                crate::cond::compile(when).map_err(|e| format!("regra '{id}': {e}"))?;
                let efeitos = then
                    .iter()
                    .enumerate()
                    .map(|(i, j)| {
                        Effect::from_rule_json(j).map_err(|e| format!("ação {}: {e}", i + 1))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                GameOp::Adicionar {
                    elemento: Elemento::Regra(Regra {
                        id: id.clone(),
                        quando: Some(when.clone()),
                        evento: None,
                        de: None,
                        efeitos,
                        uma_vez: *once,
                    }),
                    indice: None,
                }
                .apply(r)
            }
        }
    }
}
