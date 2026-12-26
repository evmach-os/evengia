//! O que a `api` publica para quem lê sem travar a engine: o estado do jogo dentro do quadro
//! ([`QuadroJogo`]) e o [`Painel`] da sessão (cena autoral, histórico, métricas, scripts).

use crate::engine::{Engine, RhythmMetrics, SimMetrics};
use crate::scripts::ScriptStatus;
use game::{
    CombateView, CorridaView, DialogView, GameRules, InteractionView, JogoNoMundo, NecessidadeView,
    ObjectiveStatus, Outcome, Pilha,
};
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use world::quadro::{OpcoesDepuracao, QuadroMundo, Vitrine};
use world::{EntityKind, HistoryEntry, Scene, ValueMap, World};

/// Parte do estado do jogo que só muda por acontecimento.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SituacaoJogo {
    /// Objetivos.
    pub objetivos: Vec<ObjectiveStatus>,
    /// Resultado da partida.
    pub resultado: Outcome,
    /// Entidade do jogador.
    pub jogador: Option<String>,
    /// O jogador tem corpo articulado ativo.
    pub jogador_com_corpo: bool,
    /// Inventário de cada entidade que tem ou pode ter itens.
    pub inventarios: BTreeMap<String, Vec<Pilha>>,
    /// Interações ao alcance do jogador.
    pub interacoes: Vec<InteractionView>,
    /// Diálogo ativo.
    pub dialogo: Option<DialogView>,
    /// Necessidades do jogador (fome, sede...).
    pub necessidades: Vec<NecessidadeView>,
    /// Último checkpoint gravado.
    pub ultimo_checkpoint: Option<String>,
    /// Estado da música.
    pub musica: String,
    /// Caminho da cena aberta.
    pub cena: String,
    /// Quem `@jogador` é nas condições.
    pub jogador_das_regras: Option<String>,
    /// Estado de cada máquina.
    pub maquinas: BTreeMap<String, String>,
    /// Sensores de partículas ativos.
    pub sensores: BTreeMap<String, bool>,
    /// Mortes do jogador nesta partida.
    pub mortes: u32,
    /// É dia, pelo ciclo da fase.
    pub de_dia: bool,
    /// Gatilhos, checkpoints e sensores, pelo nome usado nas condições.
    pub regioes: BTreeMap<String, RegiaoJogo>,
}

/// Região nomeada das regras.
#[derive(Clone, Debug, PartialEq)]
pub struct RegiaoJogo {
    /// Volume, no mundo ou, com `seguir`, em relação à posição da entidade.
    pub volume: game::Volume,
    /// Entidade que ela acompanha.
    pub seguir: Option<String>,
}

fn regioes(w: &World<GameRules>) -> BTreeMap<String, RegiaoJogo> {
    let mut m = BTreeMap::new();
    // do que perde para o que ganha quando o nome se repete, como nas condições
    for s in &w.game.sensores {
        m.insert(s.id.clone(), (s.volume.clone(), None));
    }
    for c in game::regiao::todos_checkpoints(w).into_iter().rev() {
        m.insert(c.id, (c.volume, None));
    }
    for g in game::regiao::todos_gatilhos(w).into_iter().rev() {
        m.insert(g.id, (g.volume, g.seguir));
    }
    m.into_iter()
        .map(|(id, (volume, seguir))| {
            let seguir = seguir.map(|s| s.strip_prefix('/').unwrap_or(&s).to_string());
            // o volume de um marcador anda com ele
            let marcador = w
                .entities
                .get(&id)
                .filter(|e| seguir.is_none() && e.tipo == "marcador");
            let r = match marcador {
                Some(e) => RegiaoJogo {
                    volume: volume.translated(-e.transform.translation),
                    seguir: Some(id.clone()),
                },
                None => RegiaoJogo { volume, seguir },
            };
            (id, r)
        })
        .collect()
}

/// Rosto de quem fala: pesos e expressão.
pub type Rosto = (BTreeMap<String, f32>, String);

/// Estado do jogo no quadro. Leia com [`QuadroJogo::de`]. Cada parte é um `Arc` que só troca quando o
/// conteúdo muda; os campos de [`SituacaoJogo`] são lidos direto daqui.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuadroJogo {
    /// Muda quando qualquer parte muda.
    pub revisao: u64,
    /// Vezes que o jogador voltou a um checkpoint nesta partida. Muda no próprio quadro em que o mundo
    /// voltou; o evento `respawn` só sai no passo seguinte.
    pub voltas: u32,
    /// Variáveis de jogo.
    pub vars: Arc<ValueMap>,
    /// Objetivos, inventários, diálogo, interações.
    pub situacao: Arc<SituacaoJogo>,
    /// Combate do jogador: vida, arma, pente, recarga.
    pub combate: Option<Arc<CombateView>>,
    /// Corridas da cena.
    pub corridas: Arc<Vec<CorridaView>>,
    /// Rosto de quem fala agora, por entidade.
    pub rostos: Arc<BTreeMap<String, Rosto>>,
}

impl std::ops::Deref for QuadroJogo {
    type Target = SituacaoJogo;
    fn deref(&self) -> &SituacaoJogo {
        &self.situacao
    }
}

/// De quantos em quantos passos a situação é conferida sem nenhum acontecimento (distância das
/// interações, necessidades que caem com o tempo).
const CONFERIR_A_CADA: u64 = 10;

/// Troca `atual` só se `novo` for diferente.
fn trocar<T: PartialEq>(atual: &mut Arc<T>, novo: T) -> bool {
    let mudou = **atual != novo;
    if mudou {
        *atual = Arc::new(novo);
    }
    mudou
}

impl QuadroJogo {
    /// O estado do jogo de um quadro publicado pela engine.
    pub fn de(q: &QuadroMundo) -> Option<&QuadroJogo> {
        q.jogo::<QuadroJogo>()
    }

    /// Refaz o que mudou desde `antes`; o resto é o mesmo `Arc`. `tudo` confere todas as partes (houve
    /// uma edição ou um salto, não só um passo).
    fn atualizar(antes: &Arc<Self>, e: &Engine, tudo: bool) -> Arc<Self> {
        let w = e.world();
        let mut q = Self::clone(antes);
        let mut mudou = false;
        if *q.vars != *w.vars.as_map() {
            q.vars = Arc::new(w.vars.as_map().clone());
            mudou = true;
        }
        // eventos da física, do clima e dos passos dos corpos não mexem com as regras por si
        let aconteceu = w.events.iter().any(|x| {
            x.fisica.is_none()
                && !["climate.", "lod.", "body.step", "nav."]
                    .iter()
                    .any(|p| x.tipo.starts_with(p))
        });
        let voltas = w.game_runtime().map_or(0, |r| r.respawns());
        let voltou = std::mem::replace(&mut q.voltas, voltas) != voltas;
        mudou |= voltou;
        if tudo || aconteceu || voltou || w.sim.step_index.is_multiple_of(CONFERIR_A_CADA) {
            mudou |= trocar(&mut q.situacao, SituacaoJogo::ler(e));
        }
        let rt = w.game_runtime();
        let combate = rt
            .zip(q.situacao.jogador.as_deref())
            .and_then(|(r, j)| r.combat_view(w, j));
        if q.combate.as_deref() != combate.as_ref() {
            q.combate = combate.map(Arc::new);
            mudou = true;
        }
        if !w.game.corridas.is_empty() || !q.corridas.is_empty() {
            let corridas = rt
                .map(|r| {
                    w.game
                        .corridas
                        .iter()
                        .filter_map(|c| r.race_view(w, &c.id))
                        .collect()
                })
                .unwrap_or_default();
            mudou |= trocar(&mut q.corridas, corridas);
        }
        mudou |= Self::atualizar_rostos(&mut q, w);
        if !mudou {
            return antes.clone();
        }
        q.revisao = antes.revisao + 1;
        Arc::new(q)
    }

    fn atualizar_rostos(q: &mut Self, w: &World<GameRules>) -> bool {
        let falante = q.situacao.dialogo.as_ref().map(|d| d.falante.as_str());
        let falando: Vec<_> = w
            .bodies_extension()
            .into_iter()
            .flat_map(|b| {
                w.entities
                    .values()
                    .filter(|e| e.tipo == "corpo")
                    .filter_map(|e| b.body(&e.id))
            })
            .filter(|r| r.rosto.time < r.rosto.speech_end() || falante == Some(r.entidade.as_str()))
            .collect();
        let iguais = q.rostos.len() == falando.len()
            && falando.iter().all(|r| {
                q.rostos
                    .get(&r.entidade)
                    .is_some_and(|(p, x)| p == r.rosto.weights() && x == r.rosto.expression.name())
            });
        if !iguais {
            q.rostos = Arc::new(
                falando
                    .into_iter()
                    .map(|r| {
                        (
                            r.entidade.clone(),
                            (
                                r.rosto.weights().clone(),
                                r.rosto.expression.name().to_string(),
                            ),
                        )
                    })
                    .collect(),
            );
        }
        !iguais
    }
}

impl SituacaoJogo {
    fn ler(e: &Engine) -> Self {
        let w = e.world();
        let rt = w.game_runtime();
        let jogador = jogador(w);
        let mut inventarios: BTreeMap<String, Vec<Pilha>> = BTreeMap::new();
        if let Some(r) = rt {
            for id in w.entities.keys() {
                let v = r.inventory(id);
                if !v.is_empty() {
                    inventarios.insert(id.clone(), v);
                }
            }
        }
        for id in w.game.inventarios.keys().chain(jogador.as_ref()) {
            if !inventarios.contains_key(id) {
                inventarios.insert(id.clone(), w.inventory(id));
            }
        }
        Self {
            objetivos: w.objectives(),
            resultado: w.outcome(),
            jogador_com_corpo: jogador.as_deref().is_some_and(|j| {
                w.bodies_extension()
                    .and_then(|b| b.body(j))
                    .is_some_and(|r| r.ativo)
            }),
            interacoes: jogador
                .as_deref()
                .map(|j| w.interactions_for(j))
                .unwrap_or_default(),
            necessidades: rt
                .zip(jogador.as_deref())
                .map(|(r, j)| r.needs_view(w, j))
                .unwrap_or_default(),
            jogador,
            inventarios,
            dialogo: w.dialog(),
            ultimo_checkpoint: rt.and_then(|r| r.last_checkpoint().map(str::to_string)),
            musica: w.music_state(),
            cena: e.scene_path().to_string(),
            jogador_das_regras: game::regiao::jogador_id(w),
            maquinas: w
                .game
                .maquinas
                .iter()
                .map(|m| {
                    let s = rt.and_then(|r| r.fsm_state(&m.id));
                    (m.id.clone(), s.unwrap_or(&m.inicial).to_string())
                })
                .collect(),
            sensores: w
                .game
                .sensores
                .iter()
                .map(|s| (s.id.clone(), rt.is_some_and(|r| r.sensor_on(&s.id))))
                .collect(),
            mortes: rt.map_or(0, |r| r.deaths()),
            de_dia: w.evaluate("daytime()").is_ok_and(|v| v.truthy()),
            regioes: regioes(w),
        }
    }
}

/// Jogador do mundo: `GameRules.jogador`, a etiqueta `jogador` ou `player`, o corpo com
/// controlador de jogador ou o que o runtime de jogo indica.
pub fn jogador(w: &World<GameRules>) -> Option<String> {
    if let Some(j) = &w.game.jogador {
        let j = j.strip_prefix('/').unwrap_or(j);
        if w.entities.contains_key(j) {
            return Some(j.to_string());
        }
    }
    let etiqueta = ["jogador", "player"].iter().find_map(|tag| {
        w.entities
            .values()
            .find(|e| e.vivo && e.tags.iter().any(|t| t == tag))
    });
    let achado = etiqueta.or_else(|| {
        w.entities.values().find(|e| {
            matches!(
                w.defs.get(&e.id).map(|d| &d.kind),
                Some(EntityKind::Corpo { controlador: Some(c), .. }) if c == "jogador" || c == "player"
            )
        })
    });
    achado
        .map(|e| e.id.clone())
        .or_else(|| game::runtime::player_id(w).filter(|j| w.entities.contains_key(j)))
}

/// Estado da sessão que não faz parte do mundo: o que o editor e o painel de desempenho mostram.
#[derive(Clone, Debug)]
pub struct Painel {
    /// Nome do projeto.
    pub projeto: String,
    /// Pasta do projeto.
    pub pasta: PathBuf,
    /// Cena aberta.
    pub cena_caminho: String,
    /// Cena autoral.
    pub cena: Arc<Scene<GameRules>>,
    /// Histórico de edição (cena e arquivos).
    pub historico: Arc<Vec<HistoryEntry>>,
    /// Muda quando a cena autoral, o histórico ou o salvamento mudam.
    pub revisao_edicao: u64,
    /// Há o que desfazer.
    pub pode_desfazer: bool,
    /// Há o que refazer.
    pub pode_refazer: bool,
    /// Cena com mudanças não salvas.
    pub sujo: bool,
    /// Tocando.
    pub tocando: bool,
    /// Multiplicador de tempo.
    pub velocidade: f32,
    /// Passos com snapshot no anel de voltar no tempo.
    pub voltar: Vec<u64>,
    /// Gravando replay.
    pub gravando: bool,
    /// Há capturador de tela.
    pub captura: bool,
    /// Scripts C#.
    pub scripts: ScriptStatus,
    /// Arquivos de material (e compostos e regras) recusados ou com campo que a engine não conhece.
    pub problemas_materiais: Vec<world::Diagnostic>,
    /// Processo do host de scripts.
    pub host_pid: Option<u32>,
    /// Métricas da simulação.
    pub metricas: SimMetrics,
    /// Métricas dos ritmos.
    pub ritmo: RhythmMetrics,
}

/// Intervalo das atualizações do painel que não vêm de uma edição.
const PAINEL_A_CADA: Duration = Duration::from_millis(250);

/// Vitrines da engine: o mundo e o painel.
#[derive(Clone, Debug)]
pub struct VitrineEngine {
    /// Quadros do mundo.
    pub mundo: Arc<Vitrine>,
    painel: Arc<Mutex<Arc<Painel>>>,
}

impl VitrineEngine {
    /// Último painel.
    pub fn painel(&self) -> Arc<Painel> {
        self.painel.lock().clone()
    }
}

/// Publicação dentro da engine.
pub(crate) struct Publicacao {
    mundo: world::Publicador,
    vitrine: VitrineEngine,
    jogo: Arc<QuadroJogo>,
    revisao: u64,
    revisao_anterior: u64,
    passo: u64,
    /// Dados de depuração do último quadro.
    depuracao: OpcoesDepuracao,
    painel_em: Instant,
    custo_s: f64,
}

impl Engine {
    /// Liga a publicação de quadros (o [`crate::EngineHandle`] liga sozinho) e devolve de onde
    /// lê-los.
    pub fn ligar_publicacao(&mut self) -> VitrineEngine {
        if let Some(p) = &self.publicacao {
            return p.vitrine.clone();
        }
        let mundo = world::Publicador::new();
        let vitrine = VitrineEngine {
            mundo: mundo.vitrine(),
            painel: Arc::new(Mutex::new(Arc::new(self.montar_painel(None)))),
        };
        self.publicacao = Some(Publicacao {
            mundo,
            vitrine: vitrine.clone(),
            jogo: Arc::default(),
            revisao: u64::MAX,
            revisao_anterior: 0,
            passo: 0,
            depuracao: OpcoesDepuracao::default(),
            painel_em: Instant::now(),
            custo_s: 0.0,
        });
        self.publicar_mudancas();
        vitrine
    }

    /// Custo de parede do último passo, para o atraso da tela: sobe na hora, desce devagar.
    pub(crate) fn registrar_custo_publicacao(&mut self, custo: Duration) {
        if let Some(p) = &mut self.publicacao {
            p.custo_s = custo.as_secs_f64().max(p.custo_s * 0.97);
        }
    }

    /// O mundo saltou de estado: o próximo quadro não interpola com o anterior.
    pub(crate) fn saltar_publicacao(&mut self) {
        if let Some(p) = &mut self.publicacao {
            p.mundo.saltar();
        }
    }

    /// Publica o que mudou desde a última vez: o quadro (se o mundo mudou), o andamento e o
    /// painel. Barato quando nada mudou.
    pub fn publicar_mudancas(&mut self) {
        let Some(mut p) = self.publicacao.take() else {
            return;
        };
        let ritmo = self.ritmo_quadro(p.custo_s);
        let depuracao = p.vitrine.mundo.depuracao();
        if p.revisao != self.revisao || p.depuracao != depuracao {
            p.depuracao = depuracao;
            p.revisao = self.revisao;
            // mais de uma mudança, ou nenhum passo novo: houve edição ou entrada
            let passo = self.world.sim.step_index;
            let so_um_passo = p.revisao_anterior + 1 == self.revisao && p.passo + 1 == passo;
            p.jogo = QuadroJogo::atualizar(&p.jogo, self, !so_um_passo);
            p.revisao_anterior = self.revisao;
            p.passo = passo;
            p.mundo
                .publicar(&self.world, ritmo, Some(p.jogo.clone() as _));
        } else {
            p.vitrine.mundo.definir_ritmo(ritmo);
        }
        let antes = p.vitrine.painel();
        let mudou = antes.revisao_edicao != self.editor.revision()
            || antes.tocando != self.is_playing()
            || antes.velocidade != self.speed()
            || antes.gravando != self.is_recording()
            || antes.cena_caminho != self.scene_path()
            || antes.scripts != self.script_status();
        if mudou || p.painel_em.elapsed() >= PAINEL_A_CADA {
            p.painel_em = Instant::now();
            let novo = Arc::new(self.montar_painel(Some(&antes)));
            *p.vitrine.painel.lock() = novo;
        }
        self.publicacao = Some(p);
    }

    fn montar_painel(&self, antes: Option<&Painel>) -> Painel {
        let revisao = self.editor.revision();
        let mesmo = antes.filter(|a| a.revisao_edicao == revisao);
        let metricas = self.metrics();
        Painel {
            projeto: self.projeto.manifesto.nome.clone(),
            pasta: self.projeto.raiz.clone(),
            cena_caminho: self.cena_caminho.clone(),
            cena: mesmo.map_or_else(|| Arc::new(self.scene().clone()), |a| a.cena.clone()),
            historico: mesmo.map_or_else(
                || Arc::new(self.history().entradas.clone()),
                |a| a.historico.clone(),
            ),
            revisao_edicao: revisao,
            pode_desfazer: self.editor.can_undo(),
            pode_refazer: self.editor.can_redo(),
            sujo: self.editor.is_dirty(),
            tocando: self.is_playing(),
            velocidade: self.speed(),
            voltar: self.rewind_steps(),
            gravando: self.is_recording(),
            captura: self.has_capture(),
            scripts: self.script_status(),
            problemas_materiais: self
                .world
                .materials_extension()
                .map(|m| m.problemas())
                .unwrap_or_default(),
            host_pid: self.script_host_pid(),
            metricas,
            ritmo: self.rhythm_metrics(),
        }
    }
}
