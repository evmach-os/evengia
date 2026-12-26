//! Som do jogo tocado no viewport, sobre `audio::SomDoQuadro`: impactos, passos, vento, música,
//! falas e sons pedidos pelo jogo.
//!
//! O quadro publicado traz só os eventos do último passo; com mais de um passo por quadro da tela,
//! sons se perderiam. Por isso os eventos vêm de um observador do mundo, passo a passo, e o quadro
//! dá os materiais, as posições e o vento.

use audio::{AudioEngine, Canal, ConfigAudio, ConfigSomDoQuadro, EntradaSom, Listener};
use audio::{BackendAtivo, FabricaEscuta, MaterialSonoro, SomDePasso, SomDoQuadro};
use crossbeam_channel::{Receiver, Sender};
use game::GameRules;
use runtime::escuta::{CANAIS, Escuta, Leitor};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use world::quadro::QuadroMundo;
use world::{World, WorldEvent, WorldExtension};

/// Passos guardados. Cheio, o som se perde e a simulação segue.
const LOTES: usize = 512;

/// Leva os eventos sonoros dos passos para fora da simulação, sem travar a engine.
#[derive(Clone)]
pub struct CanalSonoro {
    tx: Sender<Vec<WorldEvent>>,
    rx: Receiver<Vec<WorldEvent>>,
    ligado: Arc<AtomicBool>,
}

impl Default for CanalSonoro {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::bounded(LOTES);
        Self {
            tx,
            rx,
            ligado: Arc::default(),
        }
    }
}

impl CanalSonoro {
    /// Extensão para o mundo aberto e para os refeitos.
    pub fn fabrica(&self) -> api::ExtensionFactory {
        let c = self.clone();
        Arc::new(
            move || vec![Box::new(Observador(c.clone())) as Box<dyn WorldExtension<GameRules>>],
        )
    }

    fn ligar(&self, sim: bool) {
        self.ligado.store(sim, Ordering::Relaxed);
        while self.rx.try_recv().is_ok() {}
    }
}

/// Só observa: sem nome, fica fora do snapshot e do hash do mundo.
struct Observador(CanalSonoro);

fn sonoro(e: &WorldEvent) -> bool {
    e.fisica.is_some()
        || e.tipo == "body.step"
        || ["audio.", "music.", "dialog."]
            .iter()
            .any(|p| e.tipo.starts_with(p))
}

impl WorldExtension<GameRules> for Observador {
    fn name(&self) -> &str {
        ""
    }

    fn on_events(&mut self, _w: &mut World<GameRules>, eventos: &[WorldEvent]) {
        if !self.0.ligado.load(Ordering::Relaxed) {
            return;
        }
        let v: Vec<WorldEvent> = eventos.iter().filter(|e| sonoro(e)).cloned().collect();
        if !v.is_empty() && self.0.tx.try_send(v).is_err() {
            tracing::debug!("som atrasado: eventos de um passo descartados");
        }
    }
}

/// Mistura final para a `api`.
struct Ouvinte(Leitor);

impl api::AudioTap for Ouvinte {
    fn read(&mut self, out: &mut Vec<f32>) -> (u32, u16) {
        // só é entregue depois de um dispositivo abrir
        self.0.ler(out).unwrap_or((0, CANAIS))
    }
}

/// Som de uma partida no viewport.
pub struct Som {
    som: SomDoQuadro,
    canal: CanalSonoro,
    /// Eventos de passos ainda não publicados.
    pendentes: Vec<WorldEvent>,
    /// Revisão dos materiais informados.
    materiais: Option<u64>,
    /// Mistura final, para gravação e ferramentas.
    escuta: Escuta,
}

impl Drop for Som {
    fn drop(&mut self) {
        self.canal.ligar(false);
    }
}

impl Som {
    /// Abre o dispositivo de som e carrega o que o projeto traz.
    pub fn novo(canal: CanalSonoro, raiz: &Path, regras: &GameRules) -> Self {
        canal.ligar(true);
        let escuta = Escuta::nova();
        let porta = escuta.porta();
        let motor = AudioEngine::novo(ConfigAudio {
            escuta: Some(FabricaEscuta::nova(move |taxa| {
                let mut g = porta.abrir(taxa);
                Box::new(move |esquerdo, direito| g.gravar(esquerdo, direito))
            })),
            ..ConfigAudio::default()
        });
        let mut som = SomDoQuadro::novo(motor, raiz, ConfigSomDoQuadro::default());
        som.definir_passos(regras.passos.sons.iter().filter_map(|(material, id)| {
            let s = regras.sons.iter().find(|s| s.id == *id)?;
            Some((
                material.clone(),
                SomDePasso {
                    arquivos: s.arquivos.clone(),
                    sintese: s.sintese.clone(),
                    volume: s.volume,
                    variacao_tom: s.variacao_tom,
                },
            ))
        }));
        Self {
            som,
            canal,
            pendentes: Vec::new(),
            materiais: None,
            escuta,
        }
    }

    /// Mudança na escuta da mistura final: passou a haver som para ouvir (`Some(Some(..))`) ou
    /// deixou de haver (`Some(None)`). Sem dispositivo de som, nunca passa a haver.
    pub fn escuta_mudou(&mut self) -> Option<Option<Box<dyn api::AudioTap>>> {
        let motor = self.som.motor();
        let tocando =
            !matches!(motor.backend(), BackendAtivo::Nulo { .. }) && !motor.dispositivo_falhou();
        self.escuta
            .mudou(tocando)
            .map(|l| l.map(|l| Box::new(Ouvinte(l)) as _))
    }

    /// Som de interface (`clique`, `confirmar`, `cancelar`).
    pub fn interface(&mut self, nome: &str) {
        self.som.interface(nome);
    }

    /// Música do estado do jogo.
    pub fn musica(&mut self, estado: &str) {
        self.som.musica(estado, None);
    }

    /// Para as falas.
    pub fn parar_falas(&mut self) {
        self.som.parar_falas();
    }

    /// Volume de um canal.
    pub fn volume(&self, c: Canal) -> f32 {
        self.som.motor().volume(c)
    }

    /// Muda o volume de um canal nesta partida.
    pub fn definir_volume(&mut self, c: Canal, v: f32) {
        self.som.motor().definir_volume(c, v.clamp(0.0, 1.0));
    }

    /// Cala o mundo com o jogo pausado e o retoma no ponto certo.
    pub fn pausar(&mut self, sim: bool, tempo_s: f64) {
        match (sim, self.som.pausado()) {
            (true, false) => self.som.pausar(),
            (false, true) => self.som.retomar(tempo_s),
            _ => {}
        }
    }

    /// O mundo foi refeito.
    pub fn reiniciar(&mut self) {
        self.pendentes.clear();
        self.canal.ligar(true);
        self.som.reiniciar();
    }

    /// Um quadro da tela, com o último passo publicado.
    pub fn quadro(&mut self, q: &QuadroMundo, ouvinte: Listener) {
        if self.materiais != Some(q.materiais.revisao) {
            self.materiais = Some(q.materiais.revisao);
            self.som
                .definir_materiais(q.materiais.defs().iter().map(MaterialSonoro::from));
        }
        while let Ok(v) = self.canal.rx.try_recv() {
            self.pendentes.extend(v);
        }
        let ate = self.pendentes.partition_point(|e| e.passo <= q.passo);
        self.som.quadro(&EntradaSom {
            passo: q.passo,
            tempo_s: q.tempo_s,
            eventos: &self.pendentes[..ate],
            ouvinte,
            vento: Some(q.clima.amostra(ouvinte.posicao).vento.length()),
            posicao_de: Some(&|id| q.posicao(id)),
        });
        self.pendentes.drain(..ate);
    }
}
