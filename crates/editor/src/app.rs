//! Aplicação eframe do editor: estado, ciclo do quadro (comandos, roteiro, leitura da engine,
//! modelo ECS, painéis, viewport, diálogos), abertura de projetos, tarefas longas em segundo
//! plano, prints da janela e preferências.

use crate::Args;
use crate::camera_editor::{CameraEditor, ModoVista};
use crate::captura::CapturaCompartilhada;
use crate::claude::CanalClaude;
use crate::comandos::{Comando, RecortePrint};
use crate::dados::Dados;
use crate::ecs::{Aba, EstadoVisual, ModeloEditor, ModoFerramenta, Paineis};
use crate::ferramentas::PainelFerramentas;
use crate::ferramentas::estado::pasta_config;
use crate::navegador::{Alvo, Navegador};
use crate::replay_passo::ReplayPassoAPasso;
use crate::roteiro::ExecutorRoteiro;
use crate::sessao::{OpcoesSessao, Sessao};
use crate::viewport::EstadoViewport;
use api::{Engine, EngineHandle};
use mcp::ConfirmDecision;
use parking_lot::Mutex;
use render::{CameraRig, ExtractCache, Renderer};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Resultado de uma tarefa longa.
pub enum ResultadoTarefa {
    /// Projeto aberto.
    Sessao(Box<anyhow::Result<Sessao>>),
    /// Texto de sucesso ou erro.
    Texto(Result<String, String>),
    /// Diagnósticos da validação.
    Validacao(Vec<world::Diagnostic>),
}

/// Tarefa longa em segundo plano (a interface não toca a engine enquanto ela roda).
pub struct Tarefa {
    thread: JoinHandle<ResultadoTarefa>,
}

impl Tarefa {
    /// Roda `f` com a engine numa thread.
    pub fn texto(
        h: EngineHandle,
        f: impl FnOnce(&mut Engine) -> Result<String, String> + Send + 'static,
    ) -> Tarefa {
        Tarefa {
            thread: std::thread::spawn(move || ResultadoTarefa::Texto(h.with_mut(f))),
        }
    }

    /// Valida o projeto numa thread.
    pub fn validacao(h: EngineHandle) -> Tarefa {
        Tarefa {
            thread: std::thread::spawn(move || {
                ResultadoTarefa::Validacao(h.with(|e| e.validate_project()))
            }),
        }
    }

    /// Abre um projeto numa thread.
    pub fn sessao(f: impl FnOnce() -> anyhow::Result<Sessao> + Send + 'static) -> Tarefa {
        Tarefa {
            thread: std::thread::spawn(move || ResultadoTarefa::Sessao(Box::new(f()))),
        }
    }
}

/// Tarefa em andamento.
pub struct TarefaLonga {
    /// Descrição.
    pub titulo: String,
    /// Início.
    pub inicio: Instant,
    tarefa: Tarefa,
}

/// Aviso na barra de status.
#[derive(Clone, Debug)]
pub struct Aviso {
    /// Texto.
    pub texto: String,
    /// É erro.
    pub erro: bool,
    /// Quando.
    pub quando: Instant,
}

/// Preferências do editor (`%APPDATA%/Evengia/editor.ron`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferencias {
    /// Projetos recentes (mais recente primeiro).
    pub recentes: Vec<PathBuf>,
    /// Nível do painel de desempenho (0 = desligado).
    pub stats_nivel: u8,
    /// Canto do painel de desempenho.
    pub stats_canto: String,
}

impl Preferencias {
    fn caminho() -> Option<PathBuf> {
        pasta_config().map(|p| p.join("editor.ron"))
    }

    /// Lê (ausente = padrão).
    pub fn carregar() -> Self {
        Self::caminho()
            .and_then(|c| std::fs::read_to_string(c).ok())
            .and_then(|t| ron::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Grava.
    pub fn salvar(&self) {
        let Some(c) = Self::caminho() else {
            return;
        };
        if let Some(p) = c.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        match ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::new()) {
            Ok(t) => {
                if let Err(e) = std::fs::write(&c, t) {
                    tracing::warn!("preferências: {e}");
                }
            }
            Err(e) => tracing::warn!("preferências: {e}"),
        }
    }

    /// Acrescenta um projeto recente.
    pub fn lembrar(&mut self, p: &std::path::Path) {
        self.recentes.retain(|x| x != p);
        self.recentes.insert(0, p.to_path_buf());
        self.recentes.truncate(10);
        self.salvar();
    }
}

/// Pedido de print da janela, esperando a imagem.
pub struct PedidoPrint {
    /// Arquivo.
    pub arquivo: PathBuf,
    /// Recorte.
    pub recorte: RecortePrint,
    /// Retângulo do viewport (pontos) no pedido.
    pub rect: egui::Rect,
    /// Pixels por ponto.
    pub ppp: f32,
    /// Imagem quando chegar.
    pub imagem: Arc<Mutex<Option<Arc<egui::ColorImage>>>>,
    /// Pedido em.
    pub pedido: Instant,
}

/// Diálogo de novo projeto.
pub struct NovoProjeto {
    /// Onde criar.
    pub navegador: Navegador,
    /// Nome.
    pub nome: String,
    /// Modelos de jogo do disco.
    pub modelos: Vec<api::ModeloDeJogo>,
    /// Nome do modelo escolhido (`None` = o básico).
    pub modelo: Option<String>,
}

/// Diálogos abertos.
#[derive(Default)]
pub struct Dialogos {
    /// Novo projeto.
    pub novo: Option<NovoProjeto>,
    /// Um arquivo mudou depois da edição que se quer desfazer.
    pub arquivo_mudou: Option<crate::desfazer::ArquivoMudou>,
    /// Aviso de arquivo migrado ou de versão que não abre.
    pub formato: Option<String>,
    /// Abrir a janela do jogo com a cena por salvar.
    pub salvar_e_jogar: bool,
    /// Abrir projeto.
    pub abrir: Option<Navegador>,
    /// Salvar cena como (caminho relativo).
    pub salvar_como: Option<String>,
    /// Empacotar (caminho do .evpack).
    pub empacotar: Option<String>,
    /// Abrir replay.
    pub abrir_replay: Option<Navegador>,
    /// Atalhos.
    pub atalhos: bool,
    /// Sobre.
    pub sobre: bool,
}

/// Estado de interface dos painéis (campos de texto, escolhas).
#[derive(Default)]
pub struct EstadoUi {
    /// Diálogos.
    pub dialogos: Dialogos,
    /// Filtro da hierarquia.
    pub filtro_hierarquia: String,
    /// Renomeando (id, texto).
    pub renomeando: Option<(String, String)>,
    /// Texto RON do kind no inspetor (id, estado).
    pub kind_ron: Option<(String, crate::valor::TextoRon)>,
    /// Kind em edição no inspetor (id, valor de base, valor editado).
    pub kind_edicao: Option<(String, world::Value, world::Value)>,
    /// Mudança em andamento no inspetor de modelo, sprite, emissor ou luz.
    pub rascunho_tipo: Option<crate::paineis::inspetor_hibrido::Rascunho>,
    /// Situação do modo autônomo e do gasto, para o painel do Claude.
    pub consentimento: crate::paineis::consentimento::EstadoConsentimento,
    /// Nova etiqueta.
    pub nova_tag: String,
    /// Transformação em edição no inspetor (id, posição, euler graus, escala).
    pub transform_edicao: Option<(String, glam::Vec3, glam::Vec3, glam::Vec3)>,
    /// Ambiente em edição.
    pub ambiente: Option<world::Ambiente>,
    /// Duração da transição ao ativar câmeras, s.
    pub transicao_camera: f32,
    /// Câmera com pré-visualização.
    pub camera_previa: Option<String>,
    /// Câmera em edição (id, modo em JSON).
    pub camera_json: Option<(String, String, Option<String>)>,
    /// Anos para acelerar.
    pub anos_eras: f64,
    /// Nome do snapshot da era.
    pub snapshot_era: String,
    /// Eras da linha do tempo, com o motivo das que não abrem.
    pub eras: Option<Result<Vec<(world::EraEntry, Option<String>)>, String>>,
    /// Snapshots, com o motivo dos que não abrem.
    pub snapshots: Option<Result<Vec<(api::SnapshotInfo, Option<String>)>, String>>,
    /// Replays encontrados.
    pub replays: Vec<PathBuf>,
    /// A lista de snapshots e replays precisa ser relida.
    pub snapshots_sujos: bool,
    /// Nome do snapshot novo.
    pub nome_snapshot: String,
    /// Nome do replay novo.
    pub nome_replay: String,
    /// Nível mínimo dos logs.
    pub nivel_logs: Option<api::LogLevel>,
    /// Filtro dos logs.
    pub filtro_logs: String,
    /// Diagnósticos da validação.
    pub diagnosticos: Option<Vec<world::Diagnostic>>,
    /// Análise da fase.
    pub analise: Option<game::AnaliseFase>,
    /// Elemento de jogo em edição (tipo, id, texto RON, erro).
    pub elemento_jogo: Option<(String, String, String, Option<String>)>,
    /// Elemento de jogo em foco (por um problema clicado).
    pub foco_jogo: Option<String>,
    /// Expressão de teste da linguagem de condições.
    pub expressao: String,
    /// Resultado da expressão.
    pub resultado_expressao: Option<Result<String, String>>,
    /// Alvo do passo de voltar no tempo (slider).
    pub alvo_voltar: Option<u64>,
    /// Escolha do diálogo de confirmação: lembrar para o grupo.
    pub lembrar_confirmacao: bool,
    /// Passos por clique no replay passo a passo.
    pub passos_replay: u32,
    /// Seguir rolando os logs.
    pub logs_seguir: bool,
    /// Passo escolhido para o ritmo fixo, ms (0 = o passo atual).
    pub ritmo_fixo_ms: f32,
    /// Último ritmo visto na engine (o passo escolhido acompanha trocas feitas por fora).
    pub ritmo_visto: Option<api::engine::Ritmo>,
}

/// Textura do egui com o render do mundo.
pub struct TexturaEgui {
    /// Textura (mantida viva junto com a vista registrada no egui).
    pub _textura: wgpu::Texture,
    /// Vista.
    pub view: wgpu::TextureView,
    /// Id no egui.
    pub id: egui::TextureId,
    /// Tamanho, px.
    pub tamanho: [u32; 2],
}

/// O editor.
pub struct EditorApp {
    pub(crate) args: Args,
    pub(crate) rt: Arc<tokio::runtime::Runtime>,
    pub(crate) device: Arc<wgpu::Device>,
    pub(crate) render_state: egui_wgpu::RenderState,
    pub(crate) renderer: Renderer,
    pub(crate) renderer_previa: Renderer,
    pub(crate) textura: Option<TexturaEgui>,
    pub(crate) textura_previa: Option<TexturaEgui>,
    pub(crate) cache: ExtractCache,
    /// Arquivos do projeto que mudam no disco (modelos e imagens relidos na hora).
    pub(crate) vigia: Option<import::AssetWatcher>,
    pub(crate) cache_previa: ExtractCache,
    pub(crate) rig_previa: CameraRig,
    pub(crate) captura: CapturaCompartilhada,
    pub(crate) canal: Arc<CanalClaude>,
    pub(crate) sessao: Option<Sessao>,
    pub(crate) dados: Option<Dados>,
    pub(crate) modelo: ModeloEditor,
    pub(crate) camera: CameraEditor,
    pub(crate) fila: Vec<Comando>,
    pub(crate) ferramentas: PainelFerramentas,
    pub(crate) ui: EstadoUi,
    pub(crate) roteiro: Option<ExecutorRoteiro>,
    pub(crate) replay: Option<ReplayPassoAPasso>,
    pub(crate) prefs: Preferencias,
    /// Painel de desempenho, o mesmo do jogo.
    pub(crate) stats: runtime::stats::Painel,
    aberto_em: Instant,
    pub(crate) avisos: VecDeque<Aviso>,
    pub(crate) quadros: u64,
    pub(crate) ultimo_quadro: Instant,
    pub(crate) cadencia: runtime::tela::Cadencia,
    vigia_tela: runtime::tela::VigiaDaTela,
    /// Tempo de simulação que o viewport mostra.
    pub(crate) relogio: api::RelogioExibicao,
    pub(crate) dt: f32,
    pub(crate) fps: f32,
    /// Tempo de CPU do quadro da interface (média móvel), ms.
    pub(crate) ms_quadro: f64,
    /// Gravação de desempenho em andamento (menu Ver → Gravar desempenho).
    pub(crate) desempenho: Option<crate::desempenho::Gravador>,
    /// Placa de vídeo e backend do editor.
    pub(crate) adaptador: String,
    pub(crate) vp: EstadoViewport,
    pub(crate) prints: Vec<PedidoPrint>,
    pub(crate) tarefa: Option<TarefaLonga>,
    pub(crate) codigo_saida: Arc<AtomicI32>,
    pub(crate) opcoes_sessao: OpcoesSessao,
    pub(crate) selecao_pendente: Option<Vec<String>>,
    pub(crate) forcar_leitura: bool,
    pub(crate) pedido_confirmacao: Option<crate::claude::PedidoConfirmacao>,
    pub(crate) fechando: bool,
    pub(crate) ia: crate::paineis::ia::EstadoIa,
    /// Arquivos e cenas do projeto para os menus.
    pub(crate) cadastro: crate::leitura::Cadastro,
    /// O jogo no viewport.
    pub(crate) jogar: crate::jogar::Jogar,
    /// O jogo em outra janela.
    pub(crate) janela_jogo: Option<crate::janela_jogo::JanelaJogo>,
    /// Arquivos soltos na janela, sendo copiados.
    pub(crate) soltos: Option<crate::arrastar::Soltos>,
    /// Exportação do jogo.
    pub(crate) exportacao: Option<crate::exportar_jogo::Exportacao>,
    /// Materiais do projeto com versão nova na engine.
    pub(crate) materiais: crate::materiais::Materiais,
    /// Blender ligado ao projeto.
    pub(crate) blender: crate::abrir_blender::LigacaoBlender,
    /// Tela do chat, refeita a cada projeto.
    pub(crate) chat: crate::paineis::chat::PainelChat,
    /// Eventos de mouse sintéticos dos roteiros (um lote por quadro).
    pub(crate) sinteticos: VecDeque<Vec<egui::Event>>,
}

impl EditorApp {
    /// Cria o editor sobre o contexto wgpu do eframe.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        args: Args,
        codigo_saida: Arc<AtomicI32>,
    ) -> anyhow::Result<Self> {
        let rs = cc
            .wgpu_render_state
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("o eframe não criou o contexto wgpu"))?;
        // antes de abrir a cena: entrega a placa também ao solver
        let contexto = render::contexto_da_janela(&rs.instance, &rs.adapter, &rs.device, &rs.queue);
        let device = contexto.dispositivo.clone();
        let formato = wgpu::TextureFormat::Rgba8UnormSrgb;
        let renderer = Renderer::novo(&contexto, formato);
        let mut renderer_previa = Renderer::novo(&contexto, formato);
        renderer_previa.set_quality(render::QualityPreset::Baixa);
        let captura = CapturaCompartilhada::new(contexto);
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("evengia-editor-rt")
                .enable_all()
                .build()?,
        );
        let canal = CanalClaude::new();
        canal.definir_ctx(cc.egui_ctx.clone());
        let roteiro = match &args.roteiro {
            Some(r) => Some(ExecutorRoteiro::carregar(r, args.saida.as_deref())?),
            None => None,
        };
        if roteiro.is_some() {
            *canal.aprovar_automatico.lock() = true;
        }
        let ferramentas = PainelFerramentas::new(
            !args.sem_assistente && roteiro.is_none() && args.frames.is_none(),
        );
        let opcoes_sessao = OpcoesSessao {
            grpc: !args.sem_grpc,
            scripts: !args.sem_scripts,
            mcp: !args.sem_mcp,
            porta_mcp: args.porta_mcp,
            modbridge: args.modbridge.clone(),
            motor: motor::Motor::novo(),
        };
        let mut visuals = egui::Visuals::dark();
        visuals.window_corner_radius = egui::CornerRadius::same(6);
        cc.egui_ctx.set_visuals(visuals);
        // o "pequeno" padrão do egui (9) não se lê numa tela comum
        cc.egui_ctx.all_styles_mut(|s| {
            s.text_styles
                .insert(egui::TextStyle::Small, egui::FontId::proportional(10.5));
        });
        let mut app = Self {
            args: args.clone(),
            rt,
            device,
            render_state: rs.clone(),
            renderer,
            renderer_previa,
            textura: None,
            textura_previa: None,
            cache: ExtractCache::new(),
            vigia: None,
            cache_previa: ExtractCache::new(),
            rig_previa: CameraRig::new(),
            captura,
            canal,
            sessao: None,
            dados: None,
            modelo: ModeloEditor::new(),
            camera: CameraEditor::default(),
            fila: Vec::new(),
            ferramentas,
            ui: EstadoUi {
                transicao_camera: 1.0,
                anos_eras: 100.0,
                passos_replay: 1,
                logs_seguir: true,
                snapshots_sujos: true,
                ..Default::default()
            },
            roteiro,
            replay: None,
            stats: runtime::stats::Painel::default(),
            aberto_em: Instant::now(),
            prefs: Preferencias::carregar(),
            avisos: VecDeque::new(),
            quadros: 0,
            ultimo_quadro: Instant::now(),
            cadencia: runtime::tela::Cadencia::nova(true),
            vigia_tela: runtime::tela::VigiaDaTela::nova(),
            relogio: api::RelogioExibicao::new(),
            dt: 1.0 / 60.0,
            fps: 60.0,
            ms_quadro: 0.0,
            desempenho: None,
            adaptador: {
                let i = rs.adapter.get_info();
                let a = format!("{} ({:?}, {:?})", i.name, i.backend, i.device_type);
                tracing::info!(
                    "placa de vídeo: {a}; carimbos de tempo da GPU: {}",
                    if rs.device.features().contains(
                        wgpu::Features::TIMESTAMP_QUERY
                            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS
                    ) {
                        "sim"
                    } else {
                        "não (o tempo de GPU não é medido)"
                    }
                );
                a
            },
            vp: EstadoViewport::default(),
            prints: Vec::new(),
            tarefa: None,
            codigo_saida,
            opcoes_sessao,
            selecao_pendente: None,
            forcar_leitura: false,
            pedido_confirmacao: None,
            fechando: false,
            ia: Default::default(),
            cadastro: Default::default(),
            // roteiros antigos tocam só a simulação; o passo `Jogar` liga o resto
            jogar: crate::jogar::Jogar {
                completo: args.roteiro.is_none(),
                ..Default::default()
            },
            janela_jogo: None,
            materiais: Default::default(),
            soltos: None,
            exportacao: None,
            blender: Default::default(),
            chat: Default::default(),
            sinteticos: VecDeque::new(),
        };
        if let Some(p) = args.projeto.clone() {
            app.abrir_projeto(p, args.cena.clone());
        }
        Ok(app)
    }

    // -----------------------------------------------------------------------------------------
    // Avisos
    // -----------------------------------------------------------------------------------------

    /// Aviso de sucesso na barra de status.
    pub(crate) fn avisar(&mut self, texto: String) {
        tracing::info!("{texto}");
        self.avisos.push_back(Aviso {
            texto,
            erro: false,
            quando: Instant::now(),
        });
        while self.avisos.len() > 50 {
            self.avisos.pop_front();
        }
    }

    /// Aviso de erro.
    pub(crate) fn avisar_erro(&mut self, texto: String) {
        self.avisos.push_back(Aviso {
            texto,
            erro: true,
            quando: Instant::now(),
        });
        while self.avisos.len() > 50 {
            self.avisos.pop_front();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Projeto
    // -----------------------------------------------------------------------------------------

    /// Abre um projeto (em segundo plano; fecha o atual antes).
    pub(crate) fn abrir_projeto(&mut self, pasta: PathBuf, cena: Option<String>) {
        self.abrir_ou_criar(pasta, cena, None);
    }

    /// Cria um projeto (do modelo básico ou de um modelo de jogo) e abre.
    pub(crate) fn criar_projeto(
        &mut self,
        pasta: PathBuf,
        nome: String,
        modelo: Option<String>,
        cena: Option<String>,
    ) {
        self.abrir_ou_criar(pasta, cena, Some((nome, modelo)));
    }

    fn abrir_ou_criar(
        &mut self,
        pasta: PathBuf,
        cena: Option<String>,
        criar: Option<(String, Option<String>)>,
    ) {
        if self.tarefa.is_some() {
            self.avisar_erro("espere a tarefa em andamento terminar".into());
            return;
        }
        self.fechar_projeto();
        let captura = self.captura.capturador();
        let opcoes = self.opcoes_sessao.clone();
        let rt = self.rt.clone();
        let canal = self.canal.clone();
        let c2 = self.captura.clone();
        let titulo = format!("abrindo {}", pasta.display());
        self.iniciar_tarefa(
            &titulo,
            Tarefa::sessao(move || {
                if let Some((nome, modelo)) = criar {
                    api::criar_projeto(&pasta, &nome, modelo.as_deref())?;
                }
                c2.preaquecer();
                Sessao::abrir(&pasta, cena.as_deref(), captura, &opcoes, &rt, canal)
            }),
        );
    }

    /// Fecha o projeto aberto.
    pub(crate) fn fechar_projeto(&mut self) {
        self.encerrar_partida();
        // espera a cópia e a exportação em andamento: usam a pasta do projeto
        self.soltos = None;
        self.exportacao = None;
        self.materiais = Default::default();
        self.janela_jogo = None;
        self.chat = Default::default();
        self.blender = Default::default();
        self.cadastro = Default::default();
        self.vigia = None;
        *self.captura.projeto.lock() = None;
        self.captura.mudancas.lock().clear();
        self.ui.rascunho_tipo = None;
        self.ui.consentimento = Default::default();
        self.ui.dialogos.arquivo_mudou = None;
        self.ui.dialogos.salvar_e_jogar = false;
        if let Some(s) = self.sessao.take() {
            self.replay = None;
            if let Some(p) = self.pedido_confirmacao.take() {
                p.responder(ConfirmDecision::Recusar {
                    motivo: "o projeto foi fechado no editor".into(),
                });
            }
            while let Some(p) = self.canal.proximo_pedido() {
                p.responder(ConfirmDecision::Recusar {
                    motivo: "o projeto foi fechado no editor".into(),
                });
            }
            s.fechar(&self.rt);
        }
        self.dados = None;
        self.modelo.selecionar(Vec::new());
        self.modelo.definir_nos(Vec::new());
        self.cache = ExtractCache::new();
        self.ui.eras = None;
        self.ui.snapshots = None;
        self.ui.diagnosticos = None;
        self.ui.analise = None;
        self.ui.ambiente = None;
        self.ui.snapshots_sujos = true;
    }

    /// Depois de trocar o mundo (outra cena, reiniciar): caches e câmera.
    pub(crate) fn depois_de_trocar_mundo(&mut self) {
        self.cache.invalidate_static();
        self.forcar_leitura = true;
        self.ui.ambiente = None;
        self.ui.eras = None;
        self.ui.snapshots_sujos = true;
    }

    fn sessao_aberta(&mut self, s: Sessao) {
        self.prefs.lembrar(&s.projeto);
        for a in &s.avisos {
            self.avisos.push_back(Aviso {
                texto: a.clone(),
                erro: true,
                quando: Instant::now(),
            });
        }
        for n in &s.notas {
            self.avisos.push_back(Aviso {
                texto: n.clone(),
                erro: false,
                quando: Instant::now(),
            });
        }
        let nome = s.info.projeto.clone();
        let cena = s.info.cena.clone();
        let dim2 = s.info.dim == "2d";
        let d = Dados::ler(&s.handle, None);
        // Câmera do editor começa na câmera ativa da cena (ou enquadrando o mundo).
        let par = s.handle.quadro();
        let pose = render::active_camera_pose_quadro(
            &par,
            1.0,
            &mut CameraRig::new(),
            &mut render::CameraSwitcher::new(""),
            0.0,
        );
        *self.captura.projeto.lock() = Some(s.projeto.clone());
        self.vigia = import::AssetWatcher::new(&s.projeto, Duration::from_millis(200))
            .inspect_err(|e| self.avisar_erro(format!("arquivos não acompanhados: {e}")))
            .ok();
        let projeto = s.handle.with(|e| e.project().clone());
        self.cadastro = crate::leitura::Cadastro::do_projeto(projeto);
        let alvo = pose.position + pose.forward() * 12.0;
        self.camera = CameraEditor::default();
        self.camera.olhar_para(pose.position, alvo);
        if dim2 {
            self.camera.trocar_modo(ModoVista::OrtoLateral, 0.0);
            self.camera.centro_orto = glam::Vec2::new(alvo.x, alvo.y);
        }
        self.dados = Some(d);
        self.sessao = Some(s);
        self.cache = ExtractCache::new();
        self.forcar_leitura = true;
        self.avisar(format!("projeto '{nome}' aberto (cena {cena})"));
        self.conferir_materiais();
        if let Some(a) = self.cadastro.absoluto(&cena)
            && let Ok(Some(t)) = Self::conferir_versao(crate::versoes::Tipo::Cena, &a, &cena)
        {
            self.avisar_formato(t);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Tarefas
    // -----------------------------------------------------------------------------------------

    /// Começa uma tarefa longa (uma por vez).
    pub(crate) fn iniciar_tarefa(&mut self, titulo: &str, t: Tarefa) {
        tracing::info!("tarefa: {titulo}");
        self.tarefa = Some(TarefaLonga {
            titulo: titulo.to_string(),
            inicio: Instant::now(),
            tarefa: t,
        });
    }

    fn verificar_tarefa(&mut self) {
        let pronta = self
            .tarefa
            .as_ref()
            .is_some_and(|t| t.tarefa.thread.is_finished());
        if !pronta {
            return;
        }
        let Some(t) = self.tarefa.take() else {
            return;
        };
        let s = t.inicio.elapsed().as_secs_f64();
        match t.tarefa.thread.join() {
            Ok(ResultadoTarefa::Sessao(r)) => match *r {
                Ok(sessao) => self.sessao_aberta(sessao),
                Err(e) => {
                    let m = format!("não foi possível abrir o projeto: {e:#}");
                    self.ui.dialogos.formato = self.roteiro.is_none().then(|| m.clone());
                    tracing::error!("{m}");
                    self.avisar_erro(m.clone());
                    if let Some(r) = &mut self.roteiro {
                        r.registrar_erro(&m);
                    }
                }
            },
            Ok(ResultadoTarefa::Texto(Ok(m))) => {
                self.avisar(format!("{m} ({s:.1} s)"));
                self.depois_de_trocar_mundo();
            }
            Ok(ResultadoTarefa::Texto(Err(e))) => {
                let m = format!("{}: {e}", t.titulo);
                self.avisar_erro(m.clone());
                if let Some(r) = &mut self.roteiro {
                    r.registrar_erro(&m);
                }
            }
            Ok(ResultadoTarefa::Validacao(d)) => {
                let (erros, avisos, _) = world::project::summarize(&d);
                self.avisar(format!(
                    "validação: {erros} erro(s), {avisos} aviso(s) em {s:.1} s"
                ));
                self.ui.diagnosticos = Some(d);
                self.modelo.m::<Paineis>().mostrar(Aba::Problemas);
            }
            Err(_) => self.avisar_erro(format!("a tarefa '{}' entrou em pânico", t.titulo)),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Prints da janela
    // -----------------------------------------------------------------------------------------

    /// Pede um print da janela (salvo quando a imagem chegar).
    pub(crate) fn pedir_print(
        &mut self,
        ctx: &egui::Context,
        arquivo: PathBuf,
        recorte: RecortePrint,
    ) {
        let slot: Arc<Mutex<Option<Arc<egui::ColorImage>>>> = Arc::new(Mutex::new(None));
        let s2 = slot.clone();
        let c2 = ctx.clone();
        ctx.request_screenshot(move |img| {
            *s2.lock() = Some(img);
            c2.request_repaint();
        });
        self.prints.push(PedidoPrint {
            arquivo,
            recorte,
            rect: self.vp.rect,
            ppp: ctx.pixels_per_point(),
            imagem: slot,
            pedido: Instant::now(),
        });
    }

    fn verificar_prints(&mut self) {
        let mut restantes = Vec::new();
        for p in std::mem::take(&mut self.prints) {
            let img = p.imagem.lock().take();
            match img {
                Some(img) => match salvar_print(&img, &p) {
                    Ok(()) => {
                        self.avisar(format!("print salvo: {}", p.arquivo.display()));
                        if let Some(r) = &mut self.roteiro {
                            r.prints.push(p.arquivo.clone());
                        }
                    }
                    Err(e) => {
                        let m = format!("print {}: {e}", p.arquivo.display());
                        self.avisar_erro(m.clone());
                        if let Some(r) = &mut self.roteiro {
                            r.registrar_erro(&m);
                        }
                    }
                },
                None if p.pedido.elapsed() > Duration::from_secs(10) => {
                    let m = format!("print {}: a imagem não chegou", p.arquivo.display());
                    self.avisar_erro(m.clone());
                    if let Some(r) = &mut self.roteiro {
                        r.registrar_erro(&m);
                    }
                }
                None => restantes.push(p),
            }
        }
        self.prints = restantes;
    }

    // -----------------------------------------------------------------------------------------
    // Leitura da engine e modelo ECS
    // -----------------------------------------------------------------------------------------

    fn ler_engine(&mut self) {
        if self.tarefa.is_some() {
            return;
        }
        let Some(s) = &self.sessao else {
            return;
        };
        let sel = self.modelo.selecao_principal();
        let h = s.handle.clone();
        match &mut self.dados {
            Some(d) => d.atualizar(&h, sel.as_deref()),
            None => self.dados = Some(Dados::ler(&h, sel.as_deref())),
        }
        if let (Some(p), Some(d)) = (&mut self.jogar.partida, &self.dados) {
            p.ler(&h, &d.cena.game);
        }
        if let Some(d) = &mut self.dados
            && (d.hierarquia_mudou || self.forcar_leitura)
        {
            d.hierarquia_mudou = false;
            let nos = d.nos();
            self.modelo.definir_nos(nos);
        }
        self.forcar_leitura = false;
        self.avisar_problemas_materiais();
    }

    // -----------------------------------------------------------------------------------------
    // Atalhos
    // -----------------------------------------------------------------------------------------

    fn atalhos(&mut self, ctx: &egui::Context) {
        // gravador de desempenho: vale mesmo com um campo de texto em foco
        let gravar = ctx.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                egui::Key::F12,
            ))
        });
        if gravar {
            self.alternar_desempenho();
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let voando = ctx.input(|i| i.pointer.secondary_down());
        let alternar_modo = match self.modelo.r::<crate::ecs::EstadoVisual>().modo_visual {
            render::VisualMode::Malhas => render::VisualMode::Particulas,
            render::VisualMode::Particulas => render::VisualMode::Malhas,
        };
        let mut cmds = Vec::new();
        ctx.input_mut(|i| {
            use egui::{Key, KeyboardShortcut, Modifiers};
            let ctrl = Modifiers::COMMAND;
            if i.consume_shortcut(&KeyboardShortcut::new(ctrl | Modifiers::SHIFT, Key::Z)) {
                cmds.push(Comando::Refazer);
            }
            if i.consume_shortcut(&KeyboardShortcut::new(ctrl, Key::Z)) {
                cmds.push(Comando::Desfazer);
            }
            if i.consume_shortcut(&KeyboardShortcut::new(ctrl, Key::Y)) {
                cmds.push(Comando::Refazer);
            }
            if i.consume_shortcut(&KeyboardShortcut::new(ctrl, Key::S)) {
                cmds.push(Comando::SalvarCena(String::new()));
            }
            if i.consume_shortcut(&KeyboardShortcut::new(ctrl, Key::D)) {
                cmds.push(Comando::Selecionar(vec!["__duplicar__".into()]));
            }
            if voando {
                return;
            }
            if i.consume_key(Modifiers::NONE, Key::Space) {
                cmds.push(Comando::AlternarTocar);
            }
            if i.consume_key(Modifiers::NONE, Key::Period) {
                cmds.push(Comando::Passo(1));
            }
            if i.consume_key(Modifiers::NONE, Key::Comma) {
                cmds.push(Comando::Voltar(60));
            }
            if i.consume_key(Modifiers::NONE, Key::F) {
                cmds.push(Comando::FocarSelecao);
            }
            if i.consume_key(Modifiers::NONE, Key::P) {
                cmds.push(Comando::ModoVisual(alternar_modo));
            }
            if i.consume_key(Modifiers::NONE, Key::Escape) {
                cmds.push(Comando::Selecionar(Vec::new()));
            }
            if i.consume_key(Modifiers::NONE, Key::Delete) {
                cmds.push(Comando::Selecionar(vec!["__remover__".into()]));
            }
        });
        let mut modo = None;
        ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            if voando {
                return;
            }
            for (k, m) in [
                (Key::Q, ModoFerramenta::Selecionar),
                (Key::W, ModoFerramenta::Mover),
                (Key::E, ModoFerramenta::Girar),
                (Key::R, ModoFerramenta::Escalar),
                (Key::B, ModoFerramenta::Pincel),
            ] {
                if i.consume_key(Modifiers::NONE, k) {
                    modo = Some(m);
                }
            }
            for (k, v) in [
                (Key::Num1, render::DebugView::Nenhuma),
                (Key::Num2, render::DebugView::Temperatura),
                (Key::Num3, render::DebugView::Umidade),
                (Key::Num4, render::DebugView::Tensao),
                (Key::Num5, render::DebugView::Vento),
                (Key::Num6, render::DebugView::Lod),
            ] {
                if i.consume_key(Modifiers::NONE, k) {
                    cmds.push(Comando::Visualizacao(v));
                }
            }
        });
        if let Some(m) = modo {
            self.modelo.m::<crate::ecs::Ferramenta>().modo = m;
        }
        for c in cmds {
            match &c {
                Comando::Selecionar(v) if v.first().map(String::as_str) == Some("__duplicar__") => {
                    self.duplicar_selecao();
                }
                Comando::Selecionar(v) if v.first().map(String::as_str) == Some("__remover__") => {
                    self.remover_selecao();
                }
                _ => self.fila.push(c),
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Diálogos
    // -----------------------------------------------------------------------------------------

    fn dialogos(&mut self, ctx: &egui::Context) {
        // Novo projeto
        if let Some(NovoProjeto {
            navegador: nav,
            nome,
            modelos,
            modelo,
        }) = &mut self.ui.dialogos.novo
        {
            let mut aberto = true;
            let mut criar = None;
            egui::Window::new("Novo projeto")
                .open(&mut aberto)
                .default_width(560.0)
                .show(ctx, |ui| {
                    ui.label("Nome do projeto:");
                    ui.text_edit_singleline(nome);
                    ui.label("Modelo:");
                    ui.radio_value(modelo, None, "Básico")
                        .on_hover_text("Uma cena pequena, com menu e HUD, para começar do zero.");
                    for m in modelos.iter() {
                        ui.radio_value(modelo, Some(m.nome.clone()), &m.titulo);
                        if !m.descricao.is_empty() {
                            ui.indent(&m.nome, |ui| {
                                ui.label(egui::RichText::new(&m.descricao).small().weak());
                            });
                        }
                    }
                    ui.label("Pasta onde criar (uma subpasta com o nome será criada):");
                    if let Some(p) = nav.ui(ui) {
                        let base = if p.is_dir() { p } else { nav.pasta.clone() };
                        criar = Some(base);
                    }
                });
            if let Some(base) = criar {
                let n = nome.trim().to_string();
                if !n.is_empty() {
                    let pasta = base.join(n.replace(['/', '\\', ':'], "_"));
                    self.fila.push(Comando::NovoProjeto {
                        pasta,
                        nome: n,
                        modelo: modelo.clone(),
                    });
                    aberto = false;
                }
            }
            if !aberto {
                self.ui.dialogos.novo = None;
            }
        }
        // Abrir projeto
        if let Some(nav) = &mut self.ui.dialogos.abrir {
            let mut aberto = true;
            let mut escolhido = None;
            egui::Window::new("Abrir projeto")
                .open(&mut aberto)
                .default_width(560.0)
                .show(ctx, |ui| {
                    ui.label("Escolha a pasta do projeto (com projeto.evengia.ron):");
                    escolhido = nav.ui(ui);
                });
            if let Some(p) = escolhido {
                let pasta = if p.is_file() {
                    p.parent().map(PathBuf::from).unwrap_or(p)
                } else {
                    p
                };
                if pasta.join("projeto.evengia.ron").is_file() {
                    self.fila.push(Comando::AbrirProjeto { pasta, cena: None });
                    aberto = false;
                } else {
                    self.avisar_erro(format!(
                        "{} não é um projeto (falta projeto.evengia.ron)",
                        pasta.display()
                    ));
                }
            }
            if !aberto {
                self.ui.dialogos.abrir = None;
            }
        }
        // Abrir replay
        if let Some(nav) = &mut self.ui.dialogos.abrir_replay {
            let mut aberto = true;
            let mut escolhido = None;
            egui::Window::new("Abrir replay")
                .open(&mut aberto)
                .default_width(560.0)
                .show(ctx, |ui| {
                    ui.label("Escolha um arquivo .evreplay (inclusive das partidas do teste automático):");
                    escolhido = nav.ui(ui);
                });
            if let Some(p) = escolhido {
                self.fila.push(Comando::AbrirReplay(p));
                aberto = false;
            }
            if !aberto {
                self.ui.dialogos.abrir_replay = None;
            }
        }
        // Salvar como
        if let Some(rel) = &mut self.ui.dialogos.salvar_como {
            let mut aberto = true;
            let mut salvar = false;
            egui::Window::new("Salvar cena como")
                .open(&mut aberto)
                .show(ctx, |ui| {
                    ui.label("Caminho relativo ao projeto (termina em .scene.ron):");
                    ui.add(egui::TextEdit::singleline(rel).desired_width(360.0));
                    salvar = ui.button("Salvar").clicked();
                });
            if salvar {
                self.fila.push(Comando::SalvarCena(rel.clone()));
                aberto = false;
            }
            if !aberto {
                self.ui.dialogos.salvar_como = None;
            }
        }
        // Empacotar
        if let Some(saida) = &mut self.ui.dialogos.empacotar {
            let mut aberto = true;
            let mut ok = false;
            egui::Window::new("Empacotar projeto")
                .open(&mut aberto)
                .show(ctx, |ui| {
                    ui.label("Arquivo .evpack de saída:");
                    ui.add(egui::TextEdit::singleline(saida).desired_width(420.0));
                    ok = ui.button("Empacotar").clicked();
                });
            if ok {
                self.fila.push(Comando::Empacotar(PathBuf::from(
                    saida.trim().trim_matches('"'),
                )));
                aberto = false;
            }
            if !aberto {
                self.ui.dialogos.empacotar = None;
            }
        }
        if self.ui.dialogos.atalhos {
            let mut aberto = true;
            egui::Window::new("Atalhos")
                .open(&mut aberto)
                .show(ctx, |ui| {
                    egui::Grid::new("atalhos").striped(true).show(ui, |ui| {
                        for (k, d) in ATALHOS {
                            ui.label(egui::RichText::new(*k).monospace());
                            ui.label(*d);
                            ui.end_row();
                        }
                    });
                });
            self.ui.dialogos.atalhos = aberto;
        }
        if self.ui.dialogos.sobre {
            let mut aberto = true;
            egui::Window::new("Sobre")
                .open(&mut aberto)
                .show(ctx, |ui| {
                    ui.heading("Evengia — editor");
                    ui.label(format!("versão {}", world::ENGINE_VERSION));
                    ui.label(format!("API {}", api::API_VERSION));
                    ui.label(
                        "Simulação de materiais, corpos e clima; o jogo é uma camada em cima.",
                    );
                });
            self.ui.dialogos.sobre = aberto;
        }
        self.dialogo_arquivo_mudou(ctx);
        self.dialogo_salvar_e_jogar(ctx);
        self.dialogo_formato(ctx);
        self.dialogo_convite(ctx);
        self.janela_exportar(ctx);
        self.janela_materiais(ctx);
        self.dialogo_confirmacao(ctx);
    }

    /// Diálogo de confirmação dos pedidos do Claude (grupo "Confirmar").
    fn dialogo_confirmacao(&mut self, ctx: &egui::Context) {
        if self.pedido_confirmacao.is_none() {
            self.pedido_confirmacao = self.canal.proximo_pedido();
        }
        let Some(p) = &self.pedido_confirmacao else {
            return;
        };
        let mut decisao = None;
        let pendentes = self.canal.pedidos_pendentes();
        egui::Modal::new(egui::Id::unique("confirmacao-claude")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!(" {} ", p.pedido.cliente))
                        .background_color(egui::Color32::from_rgb(204, 120, 70))
                        .color(egui::Color32::WHITE)
                        .strong(),
                );
                ui.heading("pede confirmação");
                ui.weak("(nome informado pelo programa)");
            });
            ui.label(egui::RichText::new(&p.pedido.descricao).strong());
            ui.label(format!(
                "Ferramenta: {} ({})",
                p.pedido.titulo, p.pedido.ferramenta
            ));
            ui.label(format!("Grupo: {}", p.pedido.grupo.nome_exibicao()));
            let fora = crate::paineis::consentimento::sempre_pergunta(&p.pedido.origem);
            let motivo = format!(
                "Por quê: {}",
                crate::paineis::consentimento::motivo(&p.pedido.origem)
            );
            if fora {
                ui.colored_label(egui::Color32::from_rgb(240, 190, 90), motivo);
            } else {
                ui.label(motivo);
            }
            if !p.pedido.arquivos.is_empty() {
                ui.label(format!(
                    "Arquivos que seriam trocados ({}):",
                    p.pedido.arquivos.len()
                ));
                egui::ScrollArea::vertical()
                    .id_salt("arquivos-trocados")
                    .max_height(180.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for a in &p.pedido.arquivos {
                            ui.monospace(a);
                        }
                    });
            }
            ui.label("Argumentos:");
            let mut args = serde_json::to_string_pretty(&p.pedido.argumentos)
                .unwrap_or_else(|_| p.pedido.resumo_argumentos.clone());
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut args)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY),
                    );
                });
            ui.label(format!(
                "Esperando há {:.0} s{}",
                p.recebido.elapsed().as_secs_f64(),
                if pendentes > 0 {
                    format!(" · mais {pendentes} pedido(s) na fila")
                } else {
                    String::new()
                }
            ));
            // código livre e o que sai do projeto perguntam por chamada: lembrar não mudaria nada
            if !fora {
                ui.checkbox(
                    &mut self.ui.lembrar_confirmacao,
                    format!(
                        "Lembrar: permitir sempre o grupo {}",
                        p.pedido.grupo.nome_exibicao()
                    ),
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Aprovar").clicked() {
                    decisao = Some(true);
                }
                if ui.button("Recusar").clicked() {
                    decisao = Some(false);
                }
            });
        });
        if let Some(aprovar) = decisao
            && let Some(p) = self.pedido_confirmacao.take()
        {
            if aprovar
                && self.ui.lembrar_confirmacao
                && let Some(m) = self.sessao.as_ref().and_then(|s| s.mcp.as_ref())
                && let Err(e) = m
                    .servidor
                    .permissoes()
                    .definir_grupo(p.pedido.grupo, mcp::Permissao::Permitir)
            {
                self.avisar_erro(format!("permissões: {e}"));
            }
            self.ui.lembrar_confirmacao = false;
            let nome = p.pedido.ferramenta.clone();
            p.responder(if aprovar {
                ConfirmDecision::Aprovar
            } else {
                ConfirmDecision::Recusar {
                    motivo: "recusado pelo usuário no editor".into(),
                }
            });
            self.avisar(format!(
                "pedido do Claude '{nome}' {}",
                if aprovar { "aprovado" } else { "recusado" }
            ));
        }
    }

    /// Diálogo de abrir projeto.
    pub(crate) fn dialogo_abrir(&mut self) {
        let inicio = self
            .prefs
            .recentes
            .first()
            .and_then(|p| p.parent().map(PathBuf::from))
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        self.ui.dialogos.abrir = Some(Navegador::new(inicio, Alvo::Pasta));
    }

    /// Diálogo de novo projeto.
    pub(crate) fn dialogo_novo(&mut self) {
        let inicio = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        self.ui.dialogos.novo = Some(NovoProjeto {
            navegador: Navegador::new(inicio, Alvo::Pasta),
            nome: "Meu projeto".to_string(),
            modelos: api::modelos_de_jogo(),
            modelo: None,
        });
    }

    /// Diálogo de abrir replay.
    pub(crate) fn dialogo_abrir_replay(&mut self) {
        let inicio = self
            .sessao
            .as_ref()
            .map(|s| s.projeto.join(".evengia").join("replays"))
            .filter(|p| p.is_dir())
            .or_else(|| self.sessao.as_ref().map(|s| s.projeto.clone()))
            .unwrap_or_else(|| PathBuf::from("."));
        self.ui.dialogos.abrir_replay = Some(Navegador::new(
            inicio,
            Alvo::Arquivo(vec!["evreplay".into()]),
        ));
    }

    // -----------------------------------------------------------------------------------------
    // Roteiro
    // -----------------------------------------------------------------------------------------

    fn passo_roteiro(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.roteiro else {
            return;
        };
        if r.terminou
            || self.tarefa.is_some()
            || !self.prints.is_empty()
            || !self.sinteticos.is_empty()
            || self.ia.teste.is_some()
            || self.ia.gerando.is_some()
            || self.soltos.is_some()
            || self
                .exportacao
                .as_ref()
                .is_some_and(crate::exportar_jogo::Exportacao::rodando)
        {
            return;
        }
        if r.esperando() {
            return;
        }
        if r.parar_por_erro() {
            self.terminar_roteiro(ctx);
            return;
        }
        let Some(p) = r.tirar() else {
            self.terminar_roteiro(ctx);
            return;
        };
        let n = r.proximo;
        let total = r.roteiro.passos.len();
        tracing::info!("roteiro: passo {n}/{total}: {p:?}");
        // clique do roteiro: apertar e soltar são quadros seguidos, e numa máquina lenta (sem placa) eles passam do
        // tempo em que o egui ainda conta um clique
        ctx.options_mut(|o| o.input_options.max_click_duration = 60.0);
        if let Err(e) = self.executar_passo(ctx, p) {
            self.avisar_erro(e.clone());
            if let Some(r) = &mut self.roteiro {
                r.registrar_erro(&e);
            }
        }
        if let Some(r) = &mut self.roteiro
            && r.esperar_quadros == 0
        {
            r.esperar_quadros = 1;
        }
    }

    /// Termina o roteiro (passo `Sair`).
    pub(crate) fn terminar_roteiro_publico(&mut self, ctx: &egui::Context) {
        self.terminar_roteiro(ctx);
    }

    fn terminar_roteiro(&mut self, ctx: &egui::Context) {
        let Some(r) = &mut self.roteiro else {
            return;
        };
        if r.terminou {
            return;
        }
        r.terminou = true;
        let mut resumo = r.resumo();
        if self.vp.quadros_tocando > 0 {
            resumo.push_str(&format!(
                "\ninterpolação visual: {} de {} quadros com a simulação tocando desenharam entre dois passos",
                self.vp.quadros_interpolados, self.vp.quadros_tocando
            ));
        }
        let falhou = !r.erros.is_empty();
        let _ = std::fs::write(r.saida.join("resumo.txt"), &resumo);
        if falhou {
            tracing::error!("{resumo}");
            self.codigo_saida.store(1, Ordering::SeqCst);
        } else {
            tracing::info!("{resumo}");
        }
        println!("{resumo}");
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    // -----------------------------------------------------------------------------------------
    // Barra de status
    // -----------------------------------------------------------------------------------------

    /// Liga ou desliga o gravador de desempenho; ao desligar, exporta `.csv` e `.md` e avisa o
    /// caminho (ver [`crate::desempenho`]).
    pub(crate) fn alternar_desempenho(&mut self) {
        match self.desempenho.take() {
            None => {
                let cena = self
                    .dados
                    .as_ref()
                    .map(|d| format!("{} · {}", d.projeto, d.cena_caminho))
                    .unwrap_or_else(|| "nenhum projeto aberto".into());
                self.desempenho = Some(crate::desempenho::Gravador::new(
                    self.adaptador.clone(),
                    cena,
                ));
                self.avisar("gravando o desempenho (Ver > Parar e exportar desempenho)".into());
            }
            Some(g) => {
                let pasta = self
                    .sessao
                    .as_ref()
                    .map(|s| s.projeto.join(".evengia").join("desempenho"))
                    .unwrap_or_else(|| std::env::temp_dir().join("evengia-desempenho"));
                match g.exportar(&pasta) {
                    Ok((_, md)) => {
                        tracing::info!("desempenho exportado: {}", md.display());
                        self.avisar(format!(
                            "desempenho: {} quadros em {:.0} s: {}",
                            g.quadros(),
                            g.segundos(),
                            md.display()
                        ));
                    }
                    Err(e) => self.avisar_erro(format!(
                        "não foi possível exportar o desempenho em {}: {e}",
                        pasta.display()
                    )),
                }
            }
        }
    }

    /// Grava o quadro atual, se o gravador estiver ligado.
    fn registrar_desempenho(&mut self, ms_bruto: f64) {
        let Some(g) = &mut self.desempenho else {
            return;
        };
        let vp = &self.vp;
        let (tocando, p50, p99, pps, sub) = match &self.dados {
            Some(d) => (
                d.tocando,
                d.ritmo.custo_p50_ms,
                d.ritmo.custo_p99_ms,
                d.ritmo.passos_por_s,
                d.ritmo.subpassos,
            ),
            None => (false, 0.0, 0.0, 0.0, 0),
        };
        g.registrar(crate::desempenho::Linha {
            quadro_ms: ms_bruto,
            intervalo_ms: self.dt as f64 * 1000.0,
            extracao_ms: vp.ms_extracao,
            pele_ms: vp.stats_malhas.skin_ms,
            pecas_ms: vp.stats_malhas.pieces_ms,
            grupos_ms: vp.stats_malhas.groups_ms,
            solidos_ms: vp.stats_malhas.solids_ms,
            fora_ms: vp.stats_malhas.outside_ms,
            render_cpu_ms: vp.stats_render.cpu_ms,
            superficie_ms: vp.stats_render.surface_ms,
            gpu_ms: vp.stats_render.gpu_ms,
            tocando,
            passo_p50_ms: p50,
            passo_p99_ms: p99,
            passos_s: pps,
            subpassos: sub,
            particulas: vp.stats_extracao.particles,
            triangulos: vp.stats_render.mesh_triangles + vp.stats_render.terrain_triangles,
            ..Default::default()
        });
    }

    /// Os mesmos atalhos do jogo: F3 liga e desliga, Ctrl+Shift+Alt+S troca o nível.
    fn atalhos_do_painel(&mut self, ctx: &egui::Context) {
        if self.quadros == 0 {
            self.stats.canto =
                runtime::stats::Canto::por_nome(&self.prefs.stats_canto).unwrap_or_default();
            self.stats.definir(self.prefs.stats_nivel);
        }
        let todos = egui::Modifiers::CTRL | egui::Modifiers::SHIFT | egui::Modifiers::ALT;
        let (nivel, liga, depura) = ctx.input_mut(|i| {
            (
                i.consume_key(todos, egui::Key::S),
                i.consume_key(egui::Modifiers::NONE, egui::Key::F3),
                self.stats.nivel() > 0 && i.consume_key(egui::Modifiers::NONE, egui::Key::F4),
            )
        });
        if nivel {
            self.stats.alternar_nivel();
        }
        if liga {
            self.stats.ligar_ou_desligar();
        }
        if depura {
            self.stats.depuracao = !self.stats.depuracao;
            self.stats.definir(3);
        }
        if nivel || liga {
            self.guardar_painel();
        }
    }

    /// Guarda o nível e o canto do painel nas preferências.
    pub(crate) fn guardar_painel(&mut self) {
        self.prefs.stats_nivel = self.stats.nivel();
        self.prefs.stats_canto = self.stats.canto.nome().into();
        self.prefs.salvar();
    }

    /// Conta o quadro e desenha o painel sobre o viewport.
    fn painel_de_desempenho(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.stats.nivel() == 0 {
            return;
        }
        let t = self.aberto_em.elapsed().as_secs_f64();
        let (r, vp) = (&self.vp.stats_render, &self.vp);
        let gpu = |f: fn(&render::TempoEtapas) -> f64| r.etapas.as_ref().map(f);
        self.stats.quadro(&runtime::stats::Quadro {
            t,
            dt_ms: f64::from(self.dt) * 1000.0,
            cpu_ms: frame.info().cpu_usage.map(|s| f64::from(s) * 1000.0),
            gpu_ms: r.gpu_ms,
            etapas: &[
                ("leitura", vp.ms_extracao, None),
                ("desenho", vp.ms_render, r.gpu_ms),
                ("sombras", 0.0, gpu(|e| e.sombras)),
                ("opaca", 0.0, gpu(|e| e.opaca)),
                ("ar do fogo", 0.0, gpu(|e| e.fogo)),
                ("transparente", 0.0, gpu(|e| e.transparente)),
                ("temporal", 0.0, gpu(|e| e.temporal)),
                ("camadas", 0.0, gpu(|e| e.camadas)),
                ("bloom", 0.0, gpu(|e| e.bloom)),
                ("composicao", 0.0, gpu(|e| e.composicao)),
            ],
        });
        if let (Some(rs), Some(s)) = (frame.wgpu_render_state(), &self.sessao) {
            let i = rs.adapter.get_info();
            let placa = runtime::stats::sistema::Placa {
                fabricante: i.vendor,
                modelo: i.device,
            };
            self.stats.ler_sistema(placa, &s.handle);
        }
        let mut painel = std::mem::take(&mut self.stats);
        painel.desenhar(ctx, self.vp.rect, t, Vec::new, || {
            let ritmo = self.dados.as_ref().map(|d| &d.ritmo);
            runtime::stats::Situacao {
                passos_por_s: ritmo.map_or(0.0, |r| r.passos_por_s),
                dt_ms: ritmo.map_or(0.0, |r| f64::from(r.dt_ms)),
                passo_p50_ms: ritmo.map_or(0.0, |r| r.custo_p50_ms),
                passo_p99_ms: ritmo.map_or(0.0, |r| r.custo_p99_ms),
                carga: ritmo.map_or(0.0, |r| r.carga),
                // no Play, o viewport não separa o atraso da tela
                fila_e_passo_ms: None,
                atras_ms: None,
                paradas: match (&self.sessao, &self.dados) {
                    (Some(s), Some(d)) => {
                        runtime::stats::paradas_recentes(&s.handle, d.passo, d.ritmo.passos_por_s)
                    }
                    _ => Vec::new(),
                },
                scripts_pesados: self
                    .dados
                    .as_ref()
                    .map_or_else(Vec::new, |d| d.scripts.pesados.clone()),
                monitor_ms: self.cadencia.monitor().map(|d| d.as_secs_f64() * 1000.0),
                depuracao: self.linhas_desempenho(),
            }
        });
        self.stats = painel;
    }

    /// Detalhe do tempo do quadro (dica da barra de status): quanto foi de CPU em cada etapa.
    /// O "fps" pela diferença entre quadros mente no modo de edição parado (o editor só
    /// redesenha a cada 250 ms sem nada mudando); o tempo de CPU do quadro não.
    fn linhas_desempenho(&self) -> Vec<String> {
        let vp = &self.vp;
        let e = &vp.stats_extracao;
        let m = &vp.stats_malhas;
        let r = &vp.stats_render;
        vec![
            format!(
                "quadro (CPU da interface inteira): {:.1} ms; intervalo entre quadros {:.1} ms ({:.0} fps)",
                self.ms_quadro,
                1000.0 / self.fps.max(1e-3),
                self.fps
            ),
            format!(
                "extração {:.1} ms: partículas {:.1} · estático {:.1}{} · malhas {:.1} (pele {:.1}, peças/árvores {:.1}, grupos {:.1}, sólidos {:.1}, fora da área ativa {:.1})",
                vp.ms_extracao,
                e.particles_ms,
                e.static_ms,
                if e.static_rebuilt { " (refeito)" } else { "" },
                m.total_ms,
                m.skin_ms,
                m.pieces_ms,
                m.groups_ms,
                m.solids_ms,
                m.outside_ms
            ),
            format!(
                "render {:.1} ms: preparo na CPU {:.1} (superfície {:.1}{}) · gravação e envio {:.1}",
                vp.ms_render,
                r.cpu_ms,
                r.surface_ms,
                if r.surface_cached { ", do cache" } else { "" },
                r.encode_ms
            ),
            format!(
                "{} partículas ({} das regiões reduzidas) · {} malhas visuais, {} triângulos · terreno {} triângulos",
                e.particles,
                e.reduced_particles,
                r.visual_meshes,
                r.mesh_triangles,
                r.terrain_triangles
            ),
            format!(
                "fora da área ativa: {} entidades ({} completas, {} impostores, {} fora do orçamento)",
                m.outside_entities, m.outside_full, m.outside_impostors, m.outside_over_budget
            ),
        ]
    }

    fn barra_status(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("status")
            .exact_size(24.0)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if let Some(t) = &self.tarefa {
                        ui.spinner();
                        ui.label(format!(
                            "{} ({:.0} s)",
                            t.titulo,
                            t.inicio.elapsed().as_secs_f64()
                        ));
                        ui.separator();
                    }
                    match &self.dados {
                        Some(d) => {
                            ui.label(format!(
                                "{} · {}{} · passo {} · t {:.2} s · {} partículas · ×{:.2}",
                                d.projeto,
                                d.cena_caminho,
                                if d.sujo { " *" } else { "" },
                                d.passo,
                                d.tempo_s,
                                d.particulas,
                                d.velocidade
                            ));
                            ui.separator();
                            let r = &d.ritmo;
                            ui.label(format!(
                                "dt {:.1} ms{} · p99 {:.1} ms · {:.0} passos/s",
                                r.dt_ms,
                                if r.predefinicao.is_some() {
                                    ""
                                } else {
                                    " (livre)"
                                },
                                r.custo_p99_ms,
                                r.passos_por_s
                            ))
                            .on_hover_text(crate::paineis::linha_tempo::linhas_ritmo(r).join("\n"));
                        }
                        None => {
                            ui.label("nenhum projeto aberto");
                        }
                    }
                    ui.separator();
                    let mut parar = false;
                    if let Some(g) = &self.desempenho {
                        ui.colored_label(
                            egui::Color32::from_rgb(240, 90, 80),
                            format!(
                                "● gravando desempenho: {} quadros, {:.0} s",
                                g.quadros(),
                                g.segundos()
                            ),
                        );
                        parar = ui.small_button("parar e exportar").clicked();
                        ui.separator();
                    }
                    if parar {
                        self.alternar_desempenho();
                    }
                    ui.label(format!(
                        "quadro {:.1} ms · render {:.1} ms · extração {:.1} ms",
                        self.ms_quadro, self.vp.ms_render, self.vp.ms_extracao
                    ))
                    .on_hover_text(self.linhas_desempenho().join("\n"));
                    if let Some(a) = self.avisos.back()
                        && a.quando.elapsed() < Duration::from_secs(8)
                    {
                        ui.separator();
                        let cor = if a.erro {
                            egui::Color32::from_rgb(240, 110, 100)
                        } else {
                            egui::Color32::from_rgb(150, 210, 150)
                        };
                        ui.colored_label(cor, &a.texto);
                    }
                });
            });
    }
}

const ATALHOS: &[(&str, &str)] = &[
    ("Ctrl+Z", "desfazer cena e arquivos (inclusive do Claude)"),
    ("Ctrl+Y / Ctrl+Shift+Z", "refazer"),
    (
        "Ctrl+Shift+F12",
        "gravar desempenho / parar e exportar (.csv e .md em .evengia/desempenho)",
    ),
    ("Ctrl+S", "salvar a cena"),
    ("Ctrl+D", "duplicar a seleção"),
    ("Delete", "remover a seleção"),
    ("Esc", "limpar a seleção"),
    (
        "Q W E R B",
        "selecionar, mover, girar, escalar, pincel de material",
    ),
    (
        "botão direito + WASD",
        "voar (Q/E descem e sobem, Shift acelera)",
    ),
    (
        "Alt + botão esquerdo / botão do meio",
        "orbitar em torno do pivô",
    ),
    ("Shift + botão do meio", "deslocar a câmera"),
    ("roda do mouse", "aproximar e afastar"),
    ("F", "enquadrar a seleção"),
    ("P", "alternar malhas / partículas (depuração)"),
    ("Espaço", "tocar / pausar"),
    (
        "clique no viewport / Shift+Esc",
        "com o jogo tocando: jogar / soltar teclado e mouse",
    ),
    (".", "avançar um passo"),
    (",", "voltar 1 s"),
    (
        "1..6",
        "visualização: normal, temperatura, umidade, tensão, vento, nível de detalhe",
    ),
    ("Ctrl + clique", "acrescentar à seleção"),
    ("Alt + clique", "selecionar o filho do prefab"),
];

fn salvar_print(img: &egui::ColorImage, p: &PedidoPrint) -> Result<(), String> {
    let [w, h] = img.resolution();
    let (x0, y0, x1, y1) = match p.recorte {
        RecortePrint::Janela => (0, 0, w, h),
        RecortePrint::Viewport => {
            let r = p.rect;
            let x0 = ((r.min.x * p.ppp).round().max(0.0) as usize).min(w);
            let y0 = ((r.min.y * p.ppp).round().max(0.0) as usize).min(h);
            let x1 = ((r.max.x * p.ppp).round().max(0.0) as usize).min(w);
            let y1 = ((r.max.y * p.ppp).round().max(0.0) as usize).min(h);
            if x1 <= x0 || y1 <= y0 {
                (0, 0, w, h)
            } else {
                (x0, y0, x1, y1)
            }
        }
    };
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut bytes = Vec::with_capacity(cw * ch * 4);
    for y in y0..y1 {
        for x in x0..x1 {
            let c = img.pixels()[y * w + x];
            bytes.extend_from_slice(&[c.r(), c.g(), c.b(), 255]);
        }
    }
    let buf = image::RgbaImage::from_raw(cw as u32, ch as u32, bytes)
        .ok_or("tamanho de imagem inválido")?;
    if let Some(pasta) = p.arquivo.parent() {
        std::fs::create_dir_all(pasta).map_err(|e| e.to_string())?;
    }
    buf.save(&p.arquivo).map_err(|e| e.to_string())
}

impl eframe::App for EditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.cadencia.esperar();
        // com a composição lenta (sessão remota parada), o editor não espera por ela
        if self.cadencia.observar(self.vigia_tela.ultima())
            && let Some(mut c) = frame.wgpu_surface_config()
        {
            c.present_mode = if self.cadencia.espera_a_tela() {
                wgpu::PresentMode::AutoVsync
            } else {
                wgpu::PresentMode::AutoNoVsync
            };
            frame.set_wgpu_surface_config(c);
        }
        let agora = Instant::now();
        self.dt = (agora - self.ultimo_quadro).as_secs_f32().clamp(1e-4, 0.25);
        self.ultimo_quadro = agora;
        self.fps = self.fps * 0.9 + (1.0 / self.dt) * 0.1;
        self.ferramentas.atualizar();
        self.atualizar_ia();
        self.verificar_tarefa();
        self.verificar_prints();
        self.atualizar_exportacao();
        self.atualizar_blender();
        if self.tarefa.is_none()
            && let Some(p) = self.canal.tomar_projeto()
        {
            self.abrir_projeto(p, None);
        }
        self.arquivos_soltos(&ctx);
        let mudancas = self.vigia.as_ref().map(|v| v.drain()).unwrap_or_default();
        if !mudancas.is_empty() {
            self.cache.recarregar(&mudancas);
            self.cache_previa.recarregar(&mudancas);
            self.captura.mudancas.lock().extend(mudancas);
            self.cadastro.esquecer_arquivos();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.fechando {
            self.fechando = true;
        }
        self.atalhos_do_painel(&ctx);
        self.atalhos(&ctx);
        self.passo_roteiro(&ctx);
        self.executar_fila(&ctx);
        self.ler_engine();
        if let Some(ids) = self.selecao_pendente.take() {
            self.modelo.selecionar(ids);
        }
        self.modelo.rodar();

        self.menus(ui);
        self.barra_ferramentas(ui);
        self.barra_status(ui);
        self.paineis(ui);
        self.viewport(ui);
        self.painel_de_desempenho(&ctx, frame);
        self.dialogos(&ctx);
        self.aviso_de_arraste(&ctx);
        if let Some(m) = self.sessao.as_ref().and_then(|s| s.mcp.as_ref()) {
            self.ferramentas.url_mcp.clone_from(&m.url);
        }
        self.ferramentas.ui_tela(&ctx);
        self.ferramentas.ui_assistente(&ctx);

        // Estado do viewport para as capturas do MCP/API.
        {
            let mut c = self.captura.viewport.write();
            c.pose = self.vp.pose;
            c.tamanho = self.vp.tamanho_px;
            let v = self.modelo.r::<EstadoVisual>();
            c.visualizacao = v.visualizacao;
            c.qualidade = v.qualidade;
            c.modo_visual = v.modo_visual;
            c.selecionados = self
                .modelo
                .r::<crate::ecs::Destaques>()
                .selecionados
                .clone();
        }

        let ms_bruto = agora.elapsed().as_secs_f64() * 1000.0;
        self.ms_quadro = self.ms_quadro * 0.8 + ms_bruto * 0.2;
        self.registrar_desempenho(ms_bruto);
        self.quadros += 1;
        // `EVENGIA_PERFIL=1`: o detalhe do quadro no log a cada 60 quadros (medir numa máquina
        // sem olhar a dica da barra de status)
        if self.quadros.is_multiple_of(60) && std::env::var_os("EVENGIA_PERFIL").is_some() {
            for l in self.linhas_desempenho() {
                tracing::info!("desempenho: {l}");
            }
        }
        if let Some(max) = self.args.frames
            && self.quadros >= max
        {
            tracing::info!("{} quadros: fechando (--frames)", self.quadros);
            if let Some(r) = &self.roteiro
                && !r.terminou
            {
                self.terminar_roteiro(&ctx);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        let tocando = self.dados.as_ref().is_some_and(|d| d.tocando);
        if tocando
            || self.tarefa.is_some()
            || self.roteiro.is_some()
            || self.camera.em_transicao()
            || !self.prints.is_empty()
            || self.ferramentas.detectando()
            || self.ia.teste.is_some()
            || self.ia.gerando.is_some()
            || !self.sinteticos.is_empty()
            || self.desempenho.is_some()
            || self.stats.nivel() > 0
            || self.jogar.partida.is_some()
            || self.soltos.is_some()
            || self.canal.projeto_pedido()
            || self
                .exportacao
                .as_ref()
                .is_some_and(crate::exportar_jogo::Exportacao::rodando)
        {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(lote) = self.sinteticos.pop_front() {
            raw_input.events.extend(lote);
        }
    }

    fn on_exit(&mut self) {
        self.ia.cancelar_teste();
        if let Some(t) = self.tarefa.take() {
            let _ = t.tarefa.thread.join();
        }
        self.fechar_projeto();
    }
}
