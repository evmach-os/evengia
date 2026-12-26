//! Rodar uma fase em headless: abre uma engine própria (sem janela, sem scripts), simula por um
//! tempo com ações agendadas e devolve métricas, eventos e o resultado da partida. Usado pela
//! ferramenta `fase_rodar_headless` e pelo `evengia rodar --headless`.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use api::{
    ActionInput, EngineConfig, EngineHandle, EngineMode, ExtensionFactory, ScriptHostMode,
    SubscribeOptions,
};
use glam::Vec2;
use serde::Serialize;
use serde_json::{Value, json};

/// Ação nomeada enviada a uma entidade num instante da simulação.
#[derive(Debug, Clone, PartialEq)]
pub struct AcaoAgendada {
    /// Instante, s de simulação.
    pub segundo: f64,
    /// Entidade.
    pub entidade: String,
    /// Ação (`andar`, `pular`, `interagir`...).
    pub acao: String,
    /// Valor (botão 0/1 ou eixo).
    pub valor: f32,
    /// Eixo 2D.
    pub eixo: [f32; 2],
}

/// Evento observado.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EventoFase {
    /// Tipo (`trigger.enter`, `game.won`, `physics.impact`...).
    pub tipo: String,
    /// Passo.
    pub passo: u64,
    /// Tempo, s.
    pub tempo_s: f64,
    /// Origem.
    pub origem: String,
    /// Alvo.
    pub alvo: String,
}

/// Relatório de uma execução.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RelatorioFase {
    /// Cena executada.
    pub cena: String,
    /// Passos simulados.
    pub passos: u64,
    /// Tempo simulado, s.
    pub segundos_simulados: f64,
    /// Tempo de parede, s.
    pub segundos_parede: f64,
    /// Passos por segundo de parede.
    pub passos_por_segundo: f64,
    /// `jogando`, `venceu` ou `perdeu`.
    pub resultado: String,
    /// Detalhes do resultado.
    pub resultado_detalhe: Value,
    /// Passo em que a partida terminou (se terminou).
    pub terminou_no_passo: Option<u64>,
    /// Objetivos (id, título, situação).
    pub objetivos: Vec<Value>,
    /// Métricas finais.
    pub metricas: Value,
    /// Contagem de eventos por tipo.
    pub eventos_por_tipo: BTreeMap<String, u64>,
    /// Primeiros eventos (sem `tick`).
    pub eventos: Vec<EventoFase>,
    /// Hash final do mundo.
    pub hash_final: String,
    /// Ações aplicadas.
    pub acoes_aplicadas: usize,
}

impl RelatorioFase {
    /// Resumo legível de várias linhas.
    pub fn texto(&self) -> String {
        let mut s = format!(
            "Fase `{}`: {} passos ({:.2} s simulados em {:.2} s de parede, {:.0} passos/s) · resultado: {}{}\n",
            self.cena,
            self.passos,
            self.segundos_simulados,
            self.segundos_parede,
            self.passos_por_segundo,
            self.resultado,
            self.terminou_no_passo
                .map(|p| format!(" no passo {p}"))
                .unwrap_or_default()
        );
        if !self.objetivos.is_empty() {
            s.push_str("Objetivos: ");
            s.push_str(
                &self
                    .objetivos
                    .iter()
                    .map(|o| {
                        format!(
                            "{} ({})",
                            o["id"].as_str().unwrap_or("?"),
                            o["situacao"].as_str().unwrap_or("?")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            s.push('\n');
        }
        s.push_str(&format!(
            "Métricas: {} partículas, energia cinética {:.2} J, passo médio {:.2} ms\n",
            self.metricas["particulas"],
            self.metricas["energia_cinetica"].as_f64().unwrap_or(0.0),
            self.metricas["passo_ms_medio"].as_f64().unwrap_or(0.0)
        ));
        if !self.eventos_por_tipo.is_empty() {
            s.push_str("Eventos: ");
            s.push_str(
                &self
                    .eventos_por_tipo
                    .iter()
                    .map(|(t, n)| format!("{t} ×{n}"))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            s.push('\n');
        }
        s.push_str(&format!("Hash final: {}", self.hash_final));
        s
    }
}

/// Abre a cena do projeto em headless, com os scripts do projeto se houver, e simula `segundos`. Para cedo se a partida terminar.
pub fn rodar_fase(
    projeto: &Path,
    cena: Option<&str>,
    segundos: f64,
    seed: Option<u64>,
    acoes: &[AcaoAgendada],
    max_eventos: usize,
) -> Result<RelatorioFase, String> {
    rodar_fase_com(projeto, cena, segundos, seed, acoes, max_eventos, None)
}

/// Como [`rodar_fase`], com extensões extras no mundo (as do executável, como as políticas
/// ONNX dos corpos de IA).
pub fn rodar_fase_com(
    projeto: &Path,
    cena: Option<&str>,
    segundos: f64,
    seed: Option<u64>,
    acoes: &[AcaoAgendada],
    max_eventos: usize,
    extensoes: Option<ExtensionFactory>,
) -> Result<RelatorioFase, String> {
    if !(segundos.is_finite() && segundos > 0.0) {
        return Err("`segundos` deve ser positivo".into());
    }
    let mut cfg = EngineConfig::new(projeto, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Auto;
    if let Some(f) = extensoes {
        cfg = cfg.with_extension_factory(f);
    }
    if let Some(c) = cena.filter(|c| !c.trim().is_empty()) {
        cfg = cfg.with_scene(c);
    }
    if let Some(s) = seed {
        cfg = cfg.with_seed(s);
    }
    let h = EngineHandle::open(cfg).map_err(|x| x.to_string())?;
    let r = crate::scripts::HostScripts::ligar(&h, projeto).and_then(|host| {
        let r = simular(&h, segundos, acoes, max_eventos);
        drop(host);
        r
    });
    h.shutdown();
    r
}

fn simular(
    h: &EngineHandle,
    segundos: f64,
    acoes: &[AcaoAgendada],
    max_eventos: usize,
) -> Result<RelatorioFase, String> {
    let mut sub = h.subscribe(SubscribeOptions {
        prefixos: Vec::new(),
        tick_a_cada: 0,
        cliente: "fase-headless".into(),
    });
    let dt = h.with(|e| e.dt()).max(1e-6);
    let passos = (segundos / dt).ceil() as u64;
    let mut agenda: Vec<&AcaoAgendada> = acoes.iter().collect();
    agenda.sort_by(|a, b| a.segundo.total_cmp(&b.segundo));
    let mut proxima = 0usize;
    let mut eventos = Vec::new();
    let mut por_tipo: BTreeMap<String, u64> = BTreeMap::new();
    let mut terminou = None;
    let inicio = Instant::now();
    let mut feitos = 0u64;
    for p in 0..passos {
        while proxima < agenda.len() && agenda[proxima].segundo <= p as f64 * dt {
            let a = agenda[proxima];
            let entrada = ActionInput {
                entidade: a.entidade.clone(),
                acao: a.acao.clone(),
                valor: a.valor,
                eixo: Vec2::new(a.eixo[0], a.eixo[1]),
                params: Default::default(),
            };
            h.with_mut(|e| e.send_action(entrada))
                .map_err(|x| format!("ação '{}' para '{}': {x}", a.acao, a.entidade))?;
            proxima += 1;
        }
        let acabou = h.with_mut(|e| {
            e.step(1);
            (!matches!(e.outcome(), game::Outcome::Jogando)).then(|| e.state().passo)
        });
        feitos += 1;
        for ev in sub.drain() {
            if ev.tipo == "tick" {
                continue;
            }
            *por_tipo.entry(ev.tipo.clone()).or_default() += 1;
            if eventos.len() < max_eventos {
                eventos.push(EventoFase {
                    tipo: ev.tipo,
                    passo: ev.passo,
                    tempo_s: ev.tempo_s,
                    origem: ev.origem,
                    alvo: ev.alvo,
                });
            }
        }
        if acabou.is_some() {
            terminou = acabou;
            break;
        }
    }
    let parede = inicio.elapsed().as_secs_f64();
    let (s, m, (objs, outcome), cena) = h.with(|e| {
        (
            e.state(),
            e.metrics(),
            e.objectives(),
            e.scene_path().to_string(),
        )
    });
    Ok(RelatorioFase {
        cena,
        passos: feitos,
        segundos_simulados: feitos as f64 * dt,
        segundos_parede: parede,
        passos_por_segundo: if parede > 0.0 {
            feitos as f64 / parede
        } else {
            0.0
        },
        resultado: outcome.as_str().to_string(),
        resultado_detalhe: serde_json::to_value(&outcome).unwrap_or(Value::Null),
        terminou_no_passo: terminou,
        objetivos: objs
            .iter()
            .map(|o| json!({ "id": o.id, "titulo": o.titulo, "situacao": format!("{:?}", o.status).to_lowercase() }))
            .collect(),
        metricas: json!({
            "particulas": s.particulas,
            "corpos": s.corpos,
            "massa_total": m.massa_total,
            "energia_cinetica": m.energia_cinetica,
            "energia_potencial": m.energia_potencial,
            "energia_termica": m.energia_termica,
            "passo_ms_medio": m.passo_ms_medio,
            "hora_do_dia": s.hora_do_dia,
        }),
        eventos_por_tipo: por_tipo,
        eventos,
        hash_final: format!("{:016x}", s.hash),
        acoes_aplicadas: proxima,
    })
}
