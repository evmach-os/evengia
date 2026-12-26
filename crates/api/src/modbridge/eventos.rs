//! Ponte de eventos: assina todos os eventos da engine (com tick a cada 6 passos, 10 Hz a
//! 60 Hz) e os traduz para o catálogo do ModBridge, publicando num canal que cada
//! `Events.Subscribe` filtra.
//!
//! | Engine | ModBridge |
//! | --- | --- |
//! | `entity.died`, `entity.spawned` (com o estado), `entity.removed`, `entity.target_changed`, `entity.parameters_changed` | os mesmos |
//! | `dialog.line` (fala de qualquer entidade) | `player.chat` (`message`) e `sound.played` (voz) |
//! | `physics.*`, `body.step` (sons) | `sound.played` (`sound`, `position`, `volume`, `category`) |
//! | `nav.arrived` / `nav.failed` de um companheiro | `companion.action_finished` (`action = "move_to"`) |
//! | meta de um NPC que começou, parou ou mudou | `entity.goal_changed` (`goal`, `running`, `priority`) |
//! | ações longas ([`super::tarefas`]) | `player.task_progress`/`task_finished`, `companion.task_progress`/`action_finished` |
//! | percepção dos jogadores e companheiros que mudou | `perception.changed` (`gained_seen`, `lost_seen`, `heard`, payload) |
//! | estado dos atores que mudou (só para quem pede `include_entity_updates`) | `entity.updated` (payload) |
//! | o resto (exceto `physics.*`, `climate.*`, `input.*`, `api.*`) | `evengia.<tipo>` |

use super::conv::{self, Papel};
use super::proto as mb;
use super::{Adaptador, ID_SESSAO};
use crate::engine::Engine;
use crate::events::{EngineEvent, SubscribeOptions};
use glam::Vec3;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use world::Value;

/// Estado da ponte entre lotes.
#[derive(Default)]
struct EstadoPonte {
    vistos: BTreeMap<String, BTreeSet<String>>,
    ultimo_som: BTreeMap<String, i64>,
    atores: BTreeMap<String, (Vec3, f32, f64, bool)>,
    /// Metas de cada NPC: nome → (em curso, prioridade).
    metas: BTreeMap<String, BTreeMap<String, (bool, i32)>>,
}

pub(crate) fn evento<K: Into<String>>(
    tipo: &str,
    fonte: &str,
    alvo: &str,
    dados: impl IntoIterator<Item = (K, mb::Value)>,
    payload: Option<mb::event::Payload>,
) -> mb::Event {
    mb::Event {
        r#type: tipo.to_string(),
        session: ID_SESSAO.into(),
        timestamp_ms: conv::agora_ms(),
        source: (!fonte.is_empty()).then(|| conv::entity_ref(fonte)),
        target: (!alvo.is_empty()).then(|| conv::entity_ref(alvo)),
        data: dados.into_iter().map(|(k, v)| (k.into(), v)).collect(),
        payload,
    }
}

fn volume_de(tipo: &str) -> f64 {
    match tipo {
        "physics.break" => 0.8,
        "physics.impact" => 0.6,
        "physics.splash" => 0.5,
        "dialog.line" => 0.5,
        "body.step" => 0.2,
        _ => 0.4,
    }
}

fn eh_som(tipo: &str) -> bool {
    matches!(
        tipo,
        "physics.impact" | "physics.break" | "physics.splash" | "body.step"
    )
}

/// Traduz um lote de eventos da engine e faz as varreduras periódicas.
fn traduzir(
    e: &Engine,
    eventos: Vec<EngineEvent>,
    mut st: EstadoPonte,
    a: &Adaptador,
    tick: bool,
) -> (Vec<mb::Event>, EstadoPonte) {
    let mut saida = Vec::new();
    let principal = conv::jogadores(e).into_iter().next();
    for ev in &eventos {
        let d = &ev.dados;
        let txt = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        match ev.tipo.as_str() {
            "entity.died" => saida.push(evento(
                "entity.died",
                &ev.origem,
                &ev.alvo,
                vec![(
                    "cause",
                    conv::texto(
                        &Some(txt("causa"))
                            .filter(|c| !c.is_empty())
                            .unwrap_or_else(|| txt("cause")),
                    ),
                )],
                None,
            )),
            "entity.spawned" => {
                let est = conv::estado(e, &ev.origem, principal.as_deref());
                saida.push(evento(
                    "entity.spawned",
                    &ev.origem,
                    "",
                    Vec::<(String, mb::Value)>::new(),
                    est.map(mb::event::Payload::Entity),
                ));
            }
            "entity.removed" | "entity.target_changed" | "companion.interact" => saida.push(
                evento(&ev.tipo, &ev.origem, &ev.alvo, conv::mapa(&ev.dados), None),
            ),
            "entity.parameters_changed" => saida.push(evento(
                "entity.parameters_changed",
                &ev.origem,
                "",
                d.get("nomes")
                    .map(|n| vec![("names", conv::valor(n))])
                    .unwrap_or_default(),
                None,
            )),
            "dialog.line" => {
                let fala = {
                    let t = txt("text");
                    if t.is_empty() { txt("texto") } else { t }
                };
                saida.push(evento(
                    "player.chat",
                    &ev.origem,
                    &ev.alvo,
                    vec![("message", conv::texto(&fala))],
                    None,
                ));
                if let Some(p) = e.world().entity_position(&ev.origem) {
                    saida.push(evento(
                        "sound.played",
                        &ev.origem,
                        "",
                        vec![
                            ("sound", conv::texto("voice")),
                            ("position", conv::valor(&Value::Vec3(p))),
                            ("volume", conv::real(volume_de("dialog.line"))),
                            ("category", conv::texto("voice")),
                        ],
                        None,
                    ));
                }
            }
            "nav.arrived" | "nav.failed" => {
                let companheiro = e
                    .entity(&ev.origem)
                    .is_ok_and(|v| conv::papel(&v) == Papel::Companheiro);
                // a rota de uma tarefa é detalhe dela: quem avisa o fim é a tarefa
                if companheiro && !a.tarefas.lock().cobre(&ev.origem, ev.passo) {
                    let ok = ev.tipo == "nav.arrived";
                    let mut dados = vec![
                        ("action", conv::texto("move_to")),
                        ("success", conv::booleano(ok)),
                    ];
                    if !ok {
                        dados.push(("reason", conv::texto(&txt("motivo"))));
                    }
                    saida.push(evento(
                        "companion.action_finished",
                        &ev.origem,
                        "",
                        dados,
                        None,
                    ));
                }
                saida.push(evento(
                    &format!("evengia.{}", ev.tipo),
                    &ev.origem,
                    &ev.alvo,
                    conv::mapa(d),
                    None,
                ));
            }
            t if eh_som(t) => {
                let pos = d.get("pos").and_then(Value::as_vec3).unwrap_or_default();
                let mut dados = vec![
                    ("sound", conv::texto(t)),
                    ("position", conv::valor(&Value::Vec3(pos))),
                    ("volume", conv::real(volume_de(t))),
                    (
                        "category",
                        conv::texto(if t == "body.step" { "neutral" } else { "block" }),
                    ),
                ];
                if let Some(m) = d.get("material").and_then(Value::as_str) {
                    dados.push(("material", conv::texto(m)));
                }
                saida.push(evento(
                    "sound.played",
                    if t == "body.step" { &ev.origem } else { "" },
                    "",
                    dados,
                    None,
                ));
            }
            t if t.starts_with("physics.")
                || t.starts_with("climate.")
                || t.starts_with("input.")
                || t.starts_with("api.") => {}
            t => saida.push(evento(
                &format!("evengia.{t}"),
                &ev.origem,
                &ev.alvo,
                conv::mapa(d),
                None,
            )),
        }
    }
    if tick {
        // percepção dos jogadores e companheiros
        let mut observadores: BTreeSet<String> = conv::jogadores(e).into_iter().collect();
        observadores.extend(
            conv::com_papel(e, Papel::Companheiro)
                .into_iter()
                .map(|v| v.id),
        );
        observadores.extend(a.percepcao.lock().keys().cloned());
        st.vistos.retain(|k, _| observadores.contains(k));
        for o in observadores {
            let params = a.params(&o);
            let Some(rel) = conv::perceber(e, &o, &params) else {
                continue;
            };
            let agora: BTreeSet<String> = rel
                .seen
                .iter()
                .filter_map(|s| s.entity.as_ref().map(|r| r.id.clone()))
                .collect();
            let antes = st.vistos.get(&o).cloned().unwrap_or_default();
            let ganhos: Vec<String> = agora.difference(&antes).cloned().collect();
            let perdidos: Vec<String> = antes.difference(&agora).cloned().collect();
            let ultimo = st.ultimo_som.get(&o).copied().unwrap_or(0);
            let novos: Vec<String> = rel
                .heard
                .iter()
                .filter(|h| h.timestamp_ms > ultimo)
                .map(|h| h.sound.clone())
                .collect();
            if let Some(m) = rel.heard.iter().map(|h| h.timestamp_ms).max() {
                st.ultimo_som.insert(o.clone(), m.max(ultimo));
            }
            if !ganhos.is_empty() || !perdidos.is_empty() || !novos.is_empty() {
                let lista = |v: &[String]| {
                    conv::valor(&Value::List(
                        v.iter().map(|s| Value::Text(s.clone())).collect(),
                    ))
                };
                saida.push(evento(
                    "perception.changed",
                    &o,
                    "",
                    vec![
                        ("gained_seen", lista(&ganhos)),
                        ("lost_seen", lista(&perdidos)),
                        ("heard", lista(&novos)),
                    ],
                    Some(mb::event::Payload::Perception(rel)),
                ));
            }
            st.vistos.insert(o, agora);
        }
        // metas dos NPCs
        let mut metas = BTreeMap::new();
        for v in conv::com_papel(e, Papel::Npc) {
            let resumo = a.tarefas.lock().resumo(&v.id);
            let agora: BTreeMap<String, (bool, i32)> = conv::metas(e, &v.id, resumo.as_ref())
                .into_iter()
                .map(|m| (m.name, (m.running, m.priority)))
                .collect();
            // NPC novo: guarda sem anunciar
            if let Some(antes) = st.metas.get(&v.id) {
                let mudou = agora
                    .iter()
                    .filter(|(k, x)| antes.get(*k) != Some(*x))
                    .map(|(k, x)| (k, *x));
                let sumiu = antes
                    .iter()
                    .filter(|(k, x)| x.0 && !agora.contains_key(*k))
                    .map(|(k, x)| (k, (false, x.1)));
                for (nome, (em_curso, prioridade)) in mudou.chain(sumiu) {
                    saida.push(evento(
                        "entity.goal_changed",
                        &v.id,
                        "",
                        vec![
                            ("goal", conv::texto(nome)),
                            ("running", conv::booleano(em_curso)),
                            ("priority", conv::inteiro(prioridade as i64)),
                        ],
                        None,
                    ));
                }
            }
            metas.insert(v.id, agora);
        }
        st.metas = metas;
        // estado dos atores
        if a.atualizacoes.load(Ordering::Relaxed) > 0 {
            let mut atores: Vec<String> = conv::jogadores(e);
            atores.extend(
                conv::com_papel(e, Papel::Companheiro)
                    .into_iter()
                    .map(|v| v.id),
            );
            atores.extend(conv::com_papel(e, Papel::Npc).into_iter().map(|v| v.id));
            let mut novos = BTreeMap::new();
            for id in atores {
                let Some(est) = conv::estado(e, &id, principal.as_deref()) else {
                    continue;
                };
                let p = conv::vec3_de(est.position.as_ref());
                let yaw = est.rotation.as_ref().map_or(0.0, |r| r.yaw);
                let chave = (p, yaw, est.health, est.alive);
                let mudou = st.atores.get(&id).is_none_or(|(q, y, h, v)| {
                    q.distance(p) > 0.01
                        || (y - yaw).abs() > 0.5
                        || *h != est.health
                        || *v != est.alive
                });
                if mudou {
                    saida.push(evento(
                        "entity.updated",
                        &id,
                        "",
                        Vec::<(String, mb::Value)>::new(),
                        Some(mb::event::Payload::Entity(est)),
                    ));
                }
                novos.insert(id, chave);
            }
            st.atores = novos;
        }
    }
    (saida, st)
}

/// Avança as ações longas e o giro da alavanca virtual (só pega a engine se houver algo).
async fn avancar_tarefas(a: &Arc<Adaptador>, eventos: &[EngineEvent]) {
    let girando = a.entrada.girando();
    if !girando && a.tarefas.lock().vazia() {
        return;
    }
    let falhas: BTreeMap<String, String> = eventos
        .iter()
        .filter(|e| e.tipo == "nav.failed")
        .map(|e| {
            let motivo = e.dados.get("motivo").and_then(Value::as_str).unwrap_or("");
            (e.origem.clone(), motivo.to_string())
        })
        .collect();
    let a2 = a.clone();
    let r =
        a.h.call_mut(move |e| {
            if girando && let Err(x) = a2.entrada.girar(e) {
                tracing::debug!("ModBridge: girar o olhar: {x}");
            }
            a2.tarefas.lock().avancar(e, &falhas)
        })
        .await;
    match r {
        Ok(v) => a.publicar(v),
        Err(e) => tracing::warn!("ModBridge: tarefas: {e}"),
    }
}

/// Laço da ponte (roda no runtime do servidor até ele parar).
pub(crate) async fn ponte(a: Arc<Adaptador>) {
    let mut sub = a.h.subscribe(SubscribeOptions {
        prefixos: Vec::new(),
        tick_a_cada: 6,
        cliente: "modbridge".into(),
    });
    let mut lote: Vec<EngineEvent> = Vec::new();
    let mut st = EstadoPonte::default();
    loop {
        if a.parar.load(Ordering::SeqCst) {
            break;
        }
        let tick = tokio::select! {
            ev = sub.recv() => match ev {
                Some(ev) if ev.tipo == crate::events::TIPO_TICK => true,
                Some(ev) => { lote.push(ev); false }
                None => break,
            },
            _ = tokio::time::sleep(Duration::from_millis(250)) => !lote.is_empty(),
        };
        if !tick {
            continue;
        }
        let eventos = std::mem::take(&mut lote);
        avancar_tarefas(&a, &eventos).await;
        let a2 = a.clone();
        let estado = std::mem::take(&mut st);
        let r =
            a.h.call(move |e| traduzir(e, eventos, estado, &a2, true))
                .await;
        match r {
            Ok((saida, novo)) => {
                st = novo;
                for m in saida {
                    let _ = a.eventos.send(m);
                }
            }
            Err(e) => {
                tracing::warn!("ModBridge: ponte de eventos: {e}");
                break;
            }
        }
    }
}
