//! Distribuição de eventos aos assinantes (scripts, editor, MCP, IA): cada [`WorldEvent`] de
//! cada passo vai para quem pediu aquele prefixo de tipo, e o evento `tick` sai a cada N passos
//! por assinante (com o tempo simulado desde o tick anterior dele).
//!
//! A engine publica da thread da simulação, depois de cada passo; a fila de cada assinante é
//! limitada ([`CAPACIDADE_FILA`]) e, se encher (cliente lento), os eventos excedentes são
//! descartados e contados — a simulação nunca espera um cliente.

use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;
use world::{Value, ValueMap, WorldEvent};

/// Eventos guardados por assinante antes de começar a descartar.
pub const CAPACIDADE_FILA: usize = 8192;

/// Tipo reservado do evento periódico.
pub const TIPO_TICK: &str = "tick";

/// Evento entregue a um assinante (mesmos campos do `GameEvent` do proto).
#[derive(Clone, Debug, PartialEq)]
pub struct EngineEvent {
    /// Tipo (`tick`, `trigger.enter`, `game.won`, `dialog.line`, `physics.impact`...).
    pub tipo: String,
    /// Passo (do evento; no `tick`, o passo já concluído).
    pub passo: u64,
    /// Tempo simulado, s.
    pub tempo_s: f64,
    /// Origem.
    pub origem: String,
    /// Alvo.
    pub alvo: String,
    /// Dados.
    pub dados: ValueMap,
    /// Só no `tick`: tempo simulado desde o tick anterior deste assinante, s.
    pub dt: f32,
}

impl EngineEvent {
    /// A partir de um evento do mundo.
    pub fn from_world(e: &WorldEvent) -> Self {
        Self {
            tipo: e.tipo.clone(),
            passo: e.passo,
            tempo_s: e.tempo_s,
            origem: e.origem.clone(),
            alvo: e.alvo.clone(),
            dados: e.dados.clone(),
            dt: 0.0,
        }
    }

    /// Evento avulso da engine (não vem de um passo; ex.: `replay.played`).
    pub fn custom(tipo: &str, passo: u64, tempo_s: f64, dados: ValueMap) -> Self {
        Self {
            tipo: tipo.to_string(),
            passo,
            tempo_s,
            origem: "engine".into(),
            alvo: String::new(),
            dados,
            dt: 0.0,
        }
    }

    /// Dado pelo nome.
    pub fn get(&self, chave: &str) -> Option<&Value> {
        self.dados.get(chave)
    }
}

/// O que um assinante quer receber.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubscribeOptions {
    /// Prefixos de tipo (vazio = todos os eventos do mundo).
    pub prefixos: Vec<String>,
    /// `tick` a cada N passos (0 = sem tick). O tick sai mesmo que os prefixos não o incluam.
    pub tick_a_cada: u32,
    /// Nome do cliente (para os logs).
    pub cliente: String,
}

impl SubscribeOptions {
    fn aceita(&self, tipo: &str) -> bool {
        self.prefixos.is_empty() || self.prefixos.iter().any(|p| tipo.starts_with(p.as_str()))
    }
}

struct Assinante {
    id: u64,
    opcoes: SubscribeOptions,
    tx: mpsc::Sender<EngineEvent>,
    ultimo_tick_s: f64,
    descartados: u64,
}

/// Assinatura: recebe os eventos pela fila. Soltar (drop) encerra a assinatura.
#[derive(Debug)]
pub struct EventSubscription {
    /// Id da assinatura.
    pub id: u64,
    /// Fila de eventos.
    pub rx: mpsc::Receiver<EngineEvent>,
}

impl EventSubscription {
    /// Próximo evento já disponível, sem esperar.
    pub fn try_recv(&mut self) -> Option<EngineEvent> {
        self.rx.try_recv().ok()
    }

    /// Espera o próximo evento (bloqueia a thread; não use dentro de um runtime assíncrono).
    pub fn recv_blocking(&mut self) -> Option<EngineEvent> {
        self.rx.blocking_recv()
    }

    /// Espera o próximo evento (assíncrono).
    pub async fn recv(&mut self) -> Option<EngineEvent> {
        self.rx.recv().await
    }

    /// Todos os eventos já disponíveis.
    pub fn drain(&mut self) -> Vec<EngineEvent> {
        let mut v = Vec::new();
        while let Ok(e) = self.rx.try_recv() {
            v.push(e);
        }
        v
    }
}

/// Central de eventos (compartilhada: clones apontam para a mesma).
#[derive(Clone)]
pub struct EventHub {
    assinantes: Arc<Mutex<Vec<Assinante>>>,
    proximo_id: Arc<AtomicU64>,
}

impl std::fmt::Debug for EventHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EventHub")
            .field("assinantes", &self.assinantes.lock().len())
            .finish()
    }
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

impl EventHub {
    /// Central vazia.
    pub fn new() -> Self {
        Self {
            assinantes: Arc::new(Mutex::new(Vec::new())),
            proximo_id: Arc::new(AtomicU64::new(1)),
        }
    }

    /// Nova assinatura. `tempo_s` = tempo simulado atual (base do `dt` do primeiro tick).
    pub fn subscribe(&self, opcoes: SubscribeOptions, tempo_s: f64) -> EventSubscription {
        let (tx, rx) = mpsc::channel(CAPACIDADE_FILA);
        let id = self.proximo_id.fetch_add(1, Ordering::Relaxed);
        let cliente = if opcoes.cliente.trim().is_empty() {
            "cliente".to_string()
        } else {
            opcoes.cliente.clone()
        };
        tracing::info!(
            "{cliente} assinou os eventos (tick a cada {} passo(s){})",
            opcoes.tick_a_cada,
            if opcoes.prefixos.is_empty() {
                String::new()
            } else {
                format!(", tipos {}", opcoes.prefixos.join(", "))
            }
        );
        self.assinantes.lock().push(Assinante {
            id,
            opcoes: SubscribeOptions { cliente, ..opcoes },
            tx,
            ultimo_tick_s: tempo_s,
            descartados: 0,
        });
        EventSubscription { id, rx }
    }

    /// Encerra uma assinatura.
    pub fn unsubscribe(&self, id: u64) {
        let mut g = self.assinantes.lock();
        if let Some(i) = g.iter().position(|a| a.id == id) {
            let a = g.remove(i);
            tracing::info!("{} saiu da assinatura de eventos", a.opcoes.cliente);
        }
    }

    /// Quantidade de assinantes.
    pub fn len(&self) -> usize {
        self.assinantes.lock().len()
    }

    /// Sem assinantes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clientes assinando (nomes).
    pub fn clients(&self) -> Vec<String> {
        self.assinantes
            .lock()
            .iter()
            .map(|a| a.opcoes.cliente.clone())
            .collect()
    }

    /// Publica os eventos de um passo concluído e os ticks devidos. `passo` = índice do passo
    /// já concluído (o `step_index` depois do passo); `tempo_s` = tempo simulado depois dele.
    pub fn publish_step(&self, eventos: &[WorldEvent], passo: u64, tempo_s: f64) {
        let mut g = self.assinantes.lock();
        if g.is_empty() {
            return;
        }
        g.retain_mut(|a| {
            for e in eventos {
                if a.opcoes.aceita(&e.tipo) && !enviar(a, EngineEvent::from_world(e)) {
                    return false;
                }
            }
            let n = a.opcoes.tick_a_cada as u64;
            if n > 0 && passo.is_multiple_of(n) {
                let dt = (tempo_s - a.ultimo_tick_s) as f32;
                a.ultimo_tick_s = tempo_s;
                let tick = EngineEvent {
                    tipo: TIPO_TICK.into(),
                    passo,
                    tempo_s,
                    origem: String::new(),
                    alvo: String::new(),
                    dados: ValueMap::new(),
                    dt,
                };
                if !enviar(a, tick) {
                    return false;
                }
            }
            true
        });
    }

    /// Publica um evento avulso (filtrado pelos prefixos).
    pub fn publish(&self, e: EngineEvent) {
        let mut g = self.assinantes.lock();
        g.retain_mut(|a| !a.opcoes.aceita(&e.tipo) || enviar(a, e.clone()));
    }

    /// Reinicia a base dos ticks (depois de voltar no tempo ou restaurar um snapshot).
    pub fn reset_ticks(&self, tempo_s: f64) {
        for a in self.assinantes.lock().iter_mut() {
            a.ultimo_tick_s = tempo_s;
        }
    }
}

/// Envia; `false` = o assinante foi embora (fila fechada).
fn enviar(a: &mut Assinante, e: EngineEvent) -> bool {
    match a.tx.try_send(e) {
        Ok(()) => true,
        Err(mpsc::error::TrySendError::Full(_)) => {
            a.descartados += 1;
            if a.descartados.is_power_of_two() {
                tracing::warn!(
                    "{} não está lendo os eventos: {} descartado(s)",
                    a.opcoes.cliente,
                    a.descartados
                );
            }
            true
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tracing::info!("{} saiu da assinatura de eventos", a.opcoes.cliente);
            false
        }
    }
}
