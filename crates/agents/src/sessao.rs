//! Sessão headless sobre um projeto: `api::Engine` em modo `Headless`, com ajudas para dirigir o
//! jogador pelas mesmas ações nomeadas do controle (`andar`, `interagir`) e contar os eventos.

use anyhow::{Context, anyhow};
use api::{ActionInput, Engine, EngineConfig, EngineMode};
use game::{GameRules, Outcome, StatusObjetivo};
use glam::{Vec2, Vec3};
use sim_core::Dim;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use world::{Value, WorldEvent, WorldExtension};

/// Eventos que não vale guardar no registro (física, clima e ecos de entrada).
pub fn interessante(tipo: &str) -> bool {
    !(tipo.starts_with("physics.")
        || tipo.starts_with("climate.")
        || tipo.starts_with("body.step")
        || tipo == "input.action"
        || tipo == "scene.op"
        || tipo == "world.restored")
}

/// Linha legível de um evento.
pub fn descrever(e: &WorldEvent) -> String {
    let dados: Vec<String> = e
        .dados
        .iter()
        .map(|(k, v)| format!("{k}={}", curto(v)))
        .collect();
    let seta = if e.alvo.is_empty() {
        e.origem.clone()
    } else {
        format!("{} → {}", e.origem, e.alvo)
    };
    format!(
        "[t={:>7.2}s] {:<20} {:<26} {}",
        e.tempo_s,
        e.tipo,
        seta,
        dados.join(" ")
    )
}

fn curto(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 60 {
        let mut c: String = s.chars().take(57).collect();
        c.push_str("...");
        c
    } else {
        s
    }
}

/// Sessão de jogo sem janela.
pub struct Sessao {
    /// A engine.
    pub engine: Engine,
    /// Eventos interessantes, em ordem.
    pub log: Vec<WorldEvent>,
    /// Quantos eventos de cada tipo (todos, inclusive os de física).
    pub contagem: BTreeMap<String, usize>,
    /// Imprime os eventos interessantes conforme acontecem.
    pub imprimir: bool,
    /// Tempo de parede gasto nos passos, s.
    pub parede_s: f64,
    /// Passos dados.
    pub passos: u64,
    /// Sinal de quem quer interromper a partida.
    pub parar: Option<Arc<AtomicBool>>,
    /// Por onde o jogador passou, se pedido: um ponto a cada quarto de segundo simulado.
    pub trilha: Option<Vec<Vec3>>,
}

impl Sessao {
    /// Abre o projeto (e a cena, ou a inicial do manifesto) em modo headless.
    pub fn abrir(raiz: &Path, cena: Option<&str>) -> anyhow::Result<Self> {
        Self::abrir_com(raiz, cena, Vec::new())
    }

    /// Como [`Sessao::abrir`], com extensões extras do mundo (ex.: políticas treinadas).
    pub fn abrir_com(
        raiz: &Path,
        cena: Option<&str>,
        extensoes: Vec<Box<dyn WorldExtension<GameRules>>>,
    ) -> anyhow::Result<Self> {
        let mut cfg = EngineConfig::new(raiz, EngineMode::Headless);
        if let Some(c) = cena {
            cfg = cfg.with_scene(c);
        }
        cfg.scripts = api::ScriptHostMode::Off;
        cfg.extensoes = extensoes;
        let engine = Engine::open(cfg)
            .map_err(|e| anyhow!("{e}"))
            .with_context(|| format!("abrindo {}", raiz.display()))?;
        Ok(Self {
            engine,
            log: Vec::new(),
            contagem: BTreeMap::new(),
            imprimir: true,
            parede_s: 0.0,
            passos: 0,
            parar: None,
            trilha: None,
        })
    }

    /// Conta o que o tocador fez: na saída do terminal ou, com [`Self::imprimir`] desligado, só no log. A
    /// saída padrão pode ser o canal de um protocolo.
    fn dizer(&self, t: String) {
        if self.imprimir {
            println!("{t}");
        } else {
            tracing::info!("{}", t.trim());
        }
    }

    /// Alguém pediu para interromper.
    pub fn cancelada(&self) -> bool {
        self.parar
            .as_ref()
            .is_some_and(|p| p.load(Ordering::Relaxed))
    }

    /// Tempo simulado, s.
    pub fn tempo(&self) -> f64 {
        self.engine.world().sim.time
    }

    /// Um passo; devolve os eventos interessantes dele.
    pub fn passo(&mut self) -> Vec<WorldEvent> {
        let t0 = Instant::now();
        self.engine.step_once();
        self.parede_s += t0.elapsed().as_secs_f64();
        self.passos += 1;
        if let Some(t) = &mut self.trilha {
            let w = self.engine.world();
            if w.sim.time >= t.len() as f64 * 0.25
                && let Some(p) = game::regiao::jogador_id(w).and_then(|id| w.entity_position(&id))
            {
                t.push(p);
            }
        }
        let mut out = Vec::new();
        for e in &self.engine.world().events {
            *self.contagem.entry(e.tipo.clone()).or_insert(0) += 1;
            if interessante(&e.tipo) {
                if self.imprimir {
                    println!("    {}", descrever(e));
                }
                out.push(e.clone());
            }
        }
        self.log.extend(out.iter().cloned());
        out
    }

    /// `n` passos.
    pub fn passos(&mut self, n: u32) {
        for _ in 0..n {
            self.passo();
        }
    }

    /// Roda por `s` segundos simulados.
    pub fn rodar(&mut self, s: f64) {
        let fim = self.tempo() + s;
        while self.tempo() < fim - 1e-9 {
            self.passo();
        }
    }

    /// Avalia uma condição da linguagem de jogo.
    pub fn cond(&self, expr: &str) -> bool {
        self.engine.evaluate_bool(expr).unwrap_or(false)
    }

    /// Valor numérico de uma expressão (NaN se não for número).
    pub fn num(&self, expr: &str) -> f64 {
        self.engine
            .evaluate(expr)
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(f64::NAN)
    }

    /// Valor de uma expressão (texto, para relatório).
    pub fn valor(&self, expr: &str) -> String {
        match self.engine.evaluate(expr) {
            Ok(v) => v.to_string(),
            Err(e) => format!("<erro: {e}>"),
        }
    }

    /// Roda até a condição ficar verdadeira (ou `limite_s` passar). Devolve se ficou.
    pub fn ate(&mut self, expr: &str, limite_s: f64) -> bool {
        let fim = self.tempo() + limite_s;
        while self.tempo() < fim {
            if self.cond(expr) {
                return true;
            }
            self.passo();
        }
        self.cond(expr)
    }

    /// Roda até um evento do tipo dado (ou `limite_s`). Devolve se aconteceu.
    pub fn ate_evento(&mut self, tipo: &str, limite_s: f64) -> bool {
        let fim = self.tempo() + limite_s;
        while self.tempo() < fim {
            if self.passo().iter().any(|e| e.tipo == tipo) {
                return true;
            }
        }
        false
    }

    /// Ação nomeada para uma entidade.
    pub fn acao(&mut self, entidade: &str, acao: &str, valor: f32, eixo: Vec2) {
        let r = self.engine.send_action(ActionInput {
            entidade: entidade.to_string(),
            acao: acao.to_string(),
            valor,
            eixo,
            params: Default::default(),
        });
        if let Err(e) = r {
            self.dizer(format!("    ! ação '{acao}' recusada: {e}"));
        }
    }

    /// Posição de uma entidade.
    pub fn pos(&self, id: &str) -> Option<Vec3> {
        self.engine.world().entity_position(id)
    }

    /// Anda com a ação `andar` até chegar perto do alvo (corrigindo a direção a cada passo) e
    /// para. Em 2D o eixo é (x, y) no plano (só x para personagens, que têm gravidade); em 3D, x =
    /// direita (+X) e y = frente (−Z).
    pub fn andar_ate(
        &mut self,
        ent: &str,
        alvo: Vec3,
        tolerancia: f32,
        limite_s: f64,
    ) -> anyhow::Result<bool> {
        let d2 = self.engine.world().scene.dim == Dim::D2;
        let no_chao = {
            use world::EntityKind as K;
            match self.engine.world().defs.get(ent).map(|d| &d.kind) {
                Some(K::Modelo(m)) => m.personagem.is_some(),
                Some(K::Sprite(s)) => s.personagem.is_some(),
                _ => false,
            }
        };
        let fim = self.tempo() + limite_s;
        let mut chegou = false;
        while self.tempo() < fim {
            let Some(p) = self.pos(ent) else {
                return Err(anyhow!("'{ent}' não existe"));
            };
            let d = alvo - p;
            let (dist, eixo) = if d2 {
                let v = Vec2::new(d.x, if no_chao { 0.0 } else { d.y });
                (v.length(), v.normalize_or_zero())
            } else {
                let v = Vec2::new(d.x, d.z);
                (v.length(), Vec2::new(v.x, -v.y).normalize_or_zero())
            };
            if dist <= tolerancia {
                chegou = true;
                break;
            }
            // Perto do alvo, devagar para não passar.
            let escala = (dist / 0.5).clamp(0.2, 1.0);
            self.acao(ent, "andar", 1.0, eixo * escala);
            self.passo();
            if !self.engine.outcome().jogando() {
                break;
            }
        }
        self.acao(ent, "andar", 0.0, Vec2::ZERO);
        self.passo();
        Ok(chegou)
    }

    /// Anda até o ponto pela navegação (ação nomeada `andar_ate` com `destino`: caminho pelo
    /// terreno, evitando água funda; corpos andam pela marcha dos músculos). Espera chegar a
    /// `tolerancia` do ponto (no plano horizontal), o evento `nav.failed` ou o limite.
    pub fn navegar_ate(
        &mut self,
        ent: &str,
        destino: Vec3,
        tolerancia: f32,
        limite_s: f64,
    ) -> anyhow::Result<bool> {
        let mut params = world::ValueMap::new();
        params.insert("destino".into(), Value::Vec3(destino));
        params.insert("distancia".into(), Value::Float(tolerancia.into()));
        self.engine
            .send_action(ActionInput {
                entidade: ent.to_string(),
                acao: "andar_ate".into(),
                valor: 1.0,
                eixo: Vec2::ZERO,
                params,
            })
            .map_err(|e| anyhow!("{e}"))?;
        let fim = self.tempo() + limite_s;
        let mut tentativas = 0;
        while self.tempo() < fim {
            let evs = self.passo();
            let p = self.pos(ent).ok_or_else(|| anyhow!("'{ent}' não existe"))?;
            let d = Vec2::new(destino.x - p.x, destino.z - p.z).length();
            if d <= tolerancia + 0.35 {
                return Ok(true);
            }
            if evs
                .iter()
                .any(|e| e.tipo == "nav.arrived" && e.origem == ent)
            {
                return Ok(d <= tolerancia + 1.0);
            }
            if let Some(f) = evs
                .iter()
                .find(|e| e.tipo == "nav.failed" && e.origem == ent)
            {
                tentativas += 1;
                self.dizer(format!(
                    "    ! navegação de '{ent}' falhou ({}), tentativa {tentativas}",
                    f.dados
                        .get("motivo")
                        .map(|v| v.to_string())
                        .unwrap_or_default()
                ));
                if tentativas >= 3 {
                    return Ok(false);
                }
                let mut params = world::ValueMap::new();
                params.insert("destino".into(), Value::Vec3(destino));
                params.insert("distancia".into(), Value::Float(tolerancia.into()));
                self.engine
                    .send_action(ActionInput {
                        entidade: ent.to_string(),
                        acao: "andar_ate".into(),
                        valor: 1.0,
                        eixo: Vec2::ZERO,
                        params,
                    })
                    .map_err(|e| anyhow!("{e}"))?;
            }
            if !self.engine.outcome().jogando() {
                break;
            }
        }
        Ok(false)
    }

    /// Anda numa direção fixa por `s` segundos (sem corrigir), e para.
    pub fn andar_por(&mut self, ent: &str, eixo: Vec2, s: f64) {
        self.acao(ent, "andar", 1.0, eixo);
        self.rodar(s);
        self.acao(ent, "andar", 0.0, Vec2::ZERO);
        self.passo();
    }

    /// Aperta `interagir` (executa a interação disponível mais próxima) e devolve o id da
    /// interação executada (evento `interaction`), se houve.
    pub fn interagir(&mut self, ator: &str) -> Option<String> {
        self.acao(ator, "interagir", 1.0, Vec2::ZERO);
        let evs = self.passo();
        self.acao(ator, "interagir", 0.0, Vec2::ZERO);
        let id = |e: &WorldEvent| {
            e.dados
                .get("interacao")
                .and_then(Value::as_str)
                .unwrap_or(&e.origem)
                .to_string()
        };
        evs.iter()
            .find(|e| e.tipo == "interaction")
            .map(id)
            .or_else(|| {
                self.log
                    .iter()
                    .rev()
                    .take(8)
                    .find(|e| e.tipo == "interaction")
                    .map(id)
            })
    }

    /// Conduz o diálogo ativo até o fim: nas falas com opções escolhe a próxima de `escolhas`
    /// (ou a primeira); nas outras espera a fala acabar. Devolve as falas ditas.
    pub fn conduzir_dialogo(&mut self, escolhas: &[usize], limite_s: f64) -> Vec<String> {
        let mut falas = Vec::new();
        let mut i = 0usize;
        let mut ultimo = String::new();
        let fim = self.tempo() + limite_s;
        while let Some(d) = self.engine.dialog() {
            if self.tempo() > fim {
                self.dizer(format!(
                    "    ! diálogo '{}' não terminou no limite",
                    d.dialogo
                ));
                break;
            }
            let chave = format!("{}:{}", d.dialogo, d.no);
            if chave != ultimo {
                falas.push(format!("{}: {}", d.falante, d.texto));
                ultimo = chave;
            }
            if d.aguardando_escolha {
                let e = escolhas.get(i).copied().unwrap_or(0);
                i += 1;
                let texto = d
                    .opcoes
                    .iter()
                    .find(|o| o.indice == e)
                    .map(|o| o.texto.clone())
                    .unwrap_or_default();
                self.dizer(format!("    > escolhe {e}: \"{texto}\""));
                if let Err(err) = self.engine.choose(e) {
                    self.dizer(format!("    ! escolha recusada: {err}"));
                    break;
                }
            }
            self.passo();
        }
        falas
    }

    /// Situação dos objetivos (`id=status`).
    pub fn objetivos(&self) -> String {
        let (lista, _) = self.engine.objectives();
        lista
            .iter()
            .map(|o| {
                format!(
                    "{}={}{}",
                    o.id,
                    o.status.as_str(),
                    if o.opcional { "(opc.)" } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// O objetivo está concluído.
    pub fn concluido(&self, id: &str) -> bool {
        let (lista, _) = self.engine.objectives();
        lista
            .iter()
            .any(|o| o.id == id && o.status == StatusObjetivo::Done)
    }

    /// Resultado (`playing`/`won`/`lost` e o id da condição).
    pub fn resultado(&self) -> String {
        match self.engine.outcome() {
            Outcome::Jogando => "playing".into(),
            Outcome::Venceu(f) => format!("won ({}: {}, t={:.1}s)", f.id, f.motivo, f.tempo_s),
            Outcome::Perdeu(f) => format!("lost ({}: {}, t={:.1}s)", f.id, f.motivo, f.tempo_s),
        }
    }

    /// Quantos eventos de um tipo.
    pub fn n(&self, tipo: &str) -> usize {
        self.contagem.get(tipo).copied().unwrap_or(0)
    }

    /// Eventos guardados de um tipo.
    pub fn eventos<'a>(&'a self, tipo: &'a str) -> impl Iterator<Item = &'a WorldEvent> + 'a {
        self.log.iter().filter(move |e| e.tipo == tipo)
    }

    /// Resumo da contagem de eventos de jogo (sem física e clima).
    pub fn resumo_eventos(&self) -> String {
        self.contagem
            .iter()
            .filter(|(k, _)| interessante(k))
            .map(|(k, n)| format!("{k}×{n}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Passos por segundo de parede até agora.
    pub fn vazao(&self) -> f64 {
        if self.parede_s > 0.0 {
            self.passos as f64 / self.parede_s
        } else {
            0.0
        }
    }
}
