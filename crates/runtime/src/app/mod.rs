//! O jogo aberto na janela: liga a engine (modo Runtime, gRPC e scripts C# ao vivo), a
//! entrada (teclado, mouse, controle, roteiro), a interface do projeto (`ui/`), o render, o
//! áudio, os saves e as opções do jogador, quadro a quadro.
//!
//! Fluxo de telas (ids padrão; telas que o projeto não define vêm de [`crate::ui_padrao`]):
//! menu principal (`menu_principal`) → jogo (todas as telas `Hud` e `Sobreposicao`: HUD e
//! diálogo) → pausa (`pausa`, ação `pausa`: Esc/Start) → opções (`opcoes`) → inventário
//! (`inventario`, ação `inventario`) → vitória/derrota (`vitoria`/`derrota`, ou a `tela` do
//! `game.won`/`game.lost`/`ui.show`). Telas com `pausa_jogo` e avisos que esperam resposta pausam a simulação.
//!
//! Eventos da interface tratados pelo runtime (`EmitirEvento`; todos seguem também para o jogo
//! como `game.<tipo>`): `ir_menu_principal`, `proxima_fase`, `recarregar_checkpoint`,
//! `carregar_save {slot}`, `salvar_jogo {slot}`, `restaurar_controles`, `sair`.
//! Atalhos fixos: F3 desempenho (Ctrl+Shift+Alt+S troca o nível), F4 (com o painel aberto) mostra a depuração, Shift+F4 alterna malhas ↔ partículas
//! (depuração), F5 salvar rápido, F9 carregar o save mais recente, F6 troca a qualidade, F11 tela
//! cheia.

use crate::abertura::Aberto;
use crate::aplicacao::{Inicio, oculta};
use crate::atendimento::{Atendimento, EntradaQuadro};
use crate::camera_salva::CameraSalva;
use crate::carregamento::Arte;
use crate::combate::{
    OPCAO_RESPINGOS, OPCAO_SANGUE, OPCAO_VEGETACAO, PedidoCombate, respingos_por_nome,
    sangue_por_nome,
};
use crate::controles::{Controles, ResultadoCaptura};
use crate::dados::{CacheImagens, DadosUi, EstadoJogo, Fixos, Vitrines};
use crate::entrada::{self, Entrada};
use crate::leitura::{Comandos, CondicoesNaFila, Extrator, Publicado, Retorno, avaliar};
use crate::medidas::{JanelaMedida, Medidas};
use crate::opcoes::Opcoes;
use crate::placa::Escolha;
use crate::ponte::Ponte;
use crate::prints::Prints;
use crate::reserva::ReservaDaPlaca;
use crate::roteiro::TocadorRoteiro;
use crate::saves::{InfoSave, Saves};
use crate::sobreposicao::{Nivel, Sobreposicao};
use crate::som::Som;
use crate::visao::{ControleCamera, Visao};
use api::{EngineHandle, EventSubscription, GrpcServer, SubscribeOptions};
use game::{ActionMap, InputState};
use glam::Vec2;
use render::QualityPreset;
use runtime::controle::AcaoMenu;
use sim_core::gpu::Contexto;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use ui::data::{PREF_ESCALA, PREF_SINCRONIA};
use ui::{TipoTela, UiCommand, UiInput, UiRuntime, Value};
use world::ValueMap;

/// Ação pesada adiada para o quadro seguinte (o quadro atual mostra "Carregando…").
#[derive(Clone, Debug, PartialEq)]
enum Adiado {
    IniciarJogo(String),
    CarregarSave(String),
    ProximaFase(String),
    ReiniciarFase,
    MenuPrincipal,
}

impl Adiado {
    fn texto(&self) -> &'static str {
        match self {
            Adiado::MenuPrincipal => "Voltando ao menu…",
            Adiado::CarregarSave(_) => "Carregando o jogo salvo…",
            _ => "Carregando…",
        }
    }
}

/// Fala em exibição (legenda e retrato).
#[derive(Clone, Debug)]
struct FalaAtual {
    falante: String,
    nome: String,
    texto: String,
    inicio: f64,
    duracao: f64,
}

/// Ids das telas do fluxo.
#[derive(Clone, Debug, Default)]
struct Telas {
    menu: Option<String>,
    jogo: Vec<String>,
    pausa: Option<String>,
    inventario: Option<String>,
    vitoria: Option<String>,
    derrota: Option<String>,
}

impl Telas {
    fn detectar(rt: &UiRuntime) -> Self {
        let tem = |ids: &[&str]| -> Option<String> {
            ids.iter()
                .find(|id| rt.tela(id).is_some())
                .map(|s| s.to_string())
        };
        let mut jogo: Vec<(u8, String)> = rt
            .telas()
            .into_iter()
            .filter_map(|id| {
                let t = rt.tela(&id)?;
                match t.tipo {
                    TipoTela::Hud => Some((0, id)),
                    TipoTela::Sobreposicao if !t.pausa_jogo => Some((1, id)),
                    _ => None,
                }
            })
            .collect();
        jogo.sort();
        Self {
            menu: tem(&["menu_principal", "menu", "inicio"]),
            jogo: jogo.into_iter().map(|(_, id)| id).collect(),
            pausa: tem(&["pausa", "pause"]),
            inventario: tem(&["inventario", "inventory"]),
            vitoria: tem(&["vitoria", "victory"]),
            derrota: tem(&["derrota", "defeat", "game_over"]),
        }
    }
}

/// Situação das telas num quadro.
#[derive(Clone, Copy, Debug, Default)]
struct EstadoTelas {
    /// Há tela interativa (menu, modal ou sobreposição com foco).
    interativa: bool,
    /// A tela interativa do topo é uma tela do jogo (a caixa de diálogo).
    topo_jogo: bool,
    /// Uma tela opaca cobre o mundo.
    coberto: bool,
}

/// O que o canal de controle pediu para este quadro.
#[derive(Debug, Default)]
struct ComandoQuadro {
    entrada: Option<EntradaQuadro>,
    menu: Option<AcaoMenu>,
}

/// O jogo aberto.
pub struct App {
    handle: EngineHandle,
    servidor: Option<GrpcServer>,
    modbridge: Option<api::ModBridgeServer>,
    /// Jogo exportado: sem opções de desenvolvimento.
    exportado: bool,
    projeto: world::Project,
    extrator: Extrator,
    comandos: Comandos,
    /// Pedidos do canal de controle que esperam a simulação.
    leituras_na_fila: std::cell::RefCell<Vec<controle::LeituraNaFila>>,
    condicoes_na_fila: Option<CondicoesNaFila>,
    publicado: Publicado,
    /// Quadro publicado de onde `jogo` saiu.
    numero_lido: Option<u64>,
    fixos: Fixos,
    /// Condições do roteiro do canal de controle, quantas vezes foram avaliadas e o quadro
    /// publicado da última vez.
    condicoes: BTreeMap<String, Result<bool, String>>,
    avaliacoes: u64,
    avaliadas_em: u64,
    /// Receitas e loja, só pedidas com uma tela aberta.
    vitrines: Vitrines,
    vitrines_em: Option<Instant>,
    /// Loja da última tela aberta pelo jogo.
    loja: Option<String>,
    ponte: Arc<Ponte>,
    _reserva: Option<ReservaDaPlaca>,
    /// Custo recente dos quadros na placa, ms.
    custos: Vec<f64>,
    /// Sincronia vertical pedida nas opções, ainda não aplicada.
    sincronia: Option<bool>,
    /// Interações do jogador desde que a fase abriu.
    interacoes_feitas: u64,
    /// Apertos de interagir mandados com um alvo.
    apertos_interagir: u64,
    /// Tela de vitória ou derrota aberta por último.
    tela_de_fim: Option<String>,
    /// Mostra na borda que um programa controla o jogo.
    controlado: bool,
    /// Até este quadro, nada que não seja do jogo pode aparecer: há um print a caminho.
    limpo_ate: u64,
    /// Quem marca o ritmo dos quadros.
    cadencia: runtime::tela::Cadencia,
    vigia_tela: runtime::tela::VigiaDaTela,
    /// Tempo de simulação na tela, sem o tremor da hora em que cada passo sai.
    relogio: api::RelogioExibicao,
    ctx: egui::Context,
    placa: Escolha,
    comando: ComandoQuadro,
    comandado: bool,
    pedir_pausa: bool,
    janela: JanelaMedida,
    /// Tela de carregamento por cima do jogo.
    cobertura: Option<cobertura::Cobertura>,
    /// Quadros em que ainda se confere se a volta ao checkpoint precisa da tela de carregamento.
    conferir_volta: u8,
    /// Volta ao checkpoint pedida e ainda não chegada à tela, há quanto tempo, s.
    voltando: Option<f32>,
    /// [`api::QuadroJogo::voltas`] do quadro na tela: se mudar, este já é o do lugar da volta.
    voltas_na_tela: u32,
    /// Imagem e dicas dela, do projeto.
    arte: Arte,
    /// Ações apertadas com o jogo coberto: só valem depois de soltas.
    presas: BTreeSet<String>,
    /// O quadro anterior começou com uma fase carregando.
    carregava: bool,
    /// `--sem-vsync`: vale mais que a opção do jogador.
    sem_vsync: bool,
    eventos: EventSubscription,
    nome_projeto: String,
    /// Nome da cena aberta.
    nome_da_fase: String,
    cena_inicial: String,
    cena_manifesto: String,
    /// `--cena` com uma fase: o jogo abre direto nela, e o "Novo jogo" começa nela.
    cena_pedida: bool,
    ui: UiRuntime,
    telas: Telas,
    controles: Controles,
    entrada: Entrada,
    estado_input: InputState,
    enviados: BTreeMap<String, (f32, Vec2)>,
    /// Ações ativas no quadro anterior, quando o canal de controle pede ações pelo nome.
    ativas: Option<BTreeSet<String>>,
    olhar_pedido: Vec2,
    /// O mouse só gira a câmera depois deste quadro.
    mouse_apos: u64,
    /// Para onde o jogador olha (`yaw`, `pitch`, graus) e o último valor mandado ao jogo.
    mira: Option<(f32, f32)>,
    mira_enviada: Option<(f32, f32)>,
    /// Mira de um save ou checkpoint, e o tempo simulado em que ela vale: entra quando a tela chegar lá com a câmera
    /// dos olhos.
    mira_salva: Option<((f32, f32), f64)>,
    /// A última câmera do jogador que a tela mostrou: a de uma cena não a apaga.
    camera_lembrada: Option<CameraSalva>,
    /// A câmera do último checkpoint, com o id dele.
    camera_checkpoint: Option<(String, CameraSalva)>,
    /// Partida e cena da fase na tela.
    mundo_na_tela: (u64, String),
    roteiro: Option<TocadorRoteiro>,
    visao: Visao,
    som: Som,
    saves: Saves,
    opcoes: Opcoes,
    arquivo_opcoes: Option<PathBuf>,
    opcoes_sujas: Option<Instant>,
    sobre: Sobreposicao,
    prints: Option<Prints>,
    print_a_cada: Option<u64>,
    imagens: CacheImagens,
    jogo: EstadoJogo,
    virtuais: BTreeMap<String, Value>,
    inventarios_extras: BTreeSet<String>,
    ocultas: BTreeSet<String>,
    /// Jogos salvos (`None` = reler a pasta).
    salvos: Option<Vec<InfoSave>>,
    quadro: u64,
    max_quadros: Option<u64>,
    fechar_em: Option<u64>,
    ultimo: Instant,
    inicio: Instant,
    jogo_iniciado: bool,
    pausa_aplicada: bool,
    proxima_fase: Option<String>,
    adiado: Option<Adiado>,
    adiado_desde: u64,
    troca: Option<fluxo::Troca>,
    fala: Option<FalaAtual>,
    scripts: api::ScriptStatus,
    erros_ui: Vec<String>,
    problemas_materiais: Vec<world::Diagnostic>,
    medidas: Medidas,
    stats: runtime::stats::Painel,
    /// O quadro anterior contou nas medidas (não estava carregando).
    valia_medir: bool,
    /// O S do atalho do painel ainda está apertado: não é comando do jogo.
    s_do_atalho: bool,
    cursor_preso: bool,
    automatico: bool,
    passo_fixo: bool,
    dt_sim: f32,
    tela_cheia: bool,
    finalizado: bool,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("projeto", &self.nome_projeto)
            .field("quadro", &self.quadro)
            .field("jogo_iniciado", &self.jogo_iniciado)
            .finish_non_exhaustive()
    }
}

/// Monta os dados da interface com empréstimos separados dos campos do `App`.
macro_rules! dados_ui {
    ($s:ident, $tam:expr) => {
        DadosUi {
            jogo: &$s.jogo,
            controles: &$s.controles,
            opcoes: &$s.opcoes,
            volumes: $s.som.volumes(),
            qualidade: $s.visao.qualidade(),
            resolucao: $tam,
            virtuais: &$s.virtuais,
            vitrines: &$s.vitrines,
            fixos: &$s.fixos,
            saves: $s.salvos.as_deref().unwrap_or_default(),
            placas: &$s.placa.disponiveis,
            tela_cheia: $s.tela_cheia,
            tem_proxima: $s.proxima_fase.is_some(),
        }
    };
}

mod camera;
mod cobertura;
mod controle;
mod fluxo;
mod info;
mod interface;
mod jogo;

/// Tamanho da janela, px.
pub fn tamanho_px(ctx: &egui::Context) -> (u32, u32) {
    let r = ctx.content_rect();
    let ppp = ctx.pixels_per_point();
    (
        (r.width() * ppp).round().max(1.0) as u32,
        (r.height() * ppp).round().max(1.0) as u32,
    )
}

fn mapa_de_valor(v: &Value) -> ValueMap {
    match v {
        Value::Map(m) => m.clone(),
        Value::Text(t) if !t.is_empty() => {
            let mut m = ValueMap::new();
            m.insert("valor".into(), Value::Text(t.clone()));
            m
        }
        _ => ValueMap::new(),
    }
}

fn slot_de(v: &Value) -> i64 {
    v.get("slot")
        .and_then(Value::as_i64)
        .or_else(|| v.as_i64())
        .unwrap_or(0)
}

/// Eventos do mundo que o runtime trata.
const EVENTOS: [&str; 18] = [
    "ui.",
    "game.",
    "scene.",
    "dialog.",
    "checkpoint",
    "respawn",
    "objective.",
    "inventory.",
    "world.restored",
    "interaction",
    "combat.",
    "superficie.rastro",
    "personagem.pisou",
    "body.step",
    "veiculo.rodou",
    "contato.inicio",
    "contato.mantido",
    "physics.splash",
];

/// Interface do projeto (com recarga a quente no desenvolvimento) e as telas padrão que faltam.
/// Devolve também os erros dos arquivos recusados.
fn abrir_interface(raiz: &std::path::Path, observar: bool) -> (UiRuntime, Vec<String>) {
    let mut rt = UiRuntime::new();
    let pasta = raiz.join("ui");
    if pasta.is_dir() {
        if let Err(e) = rt.carregar_pasta(&pasta) {
            tracing::warn!("interface: {e}");
        }
        if observar && let Err(e) = rt.observar() {
            tracing::warn!("interface: sem recarga a quente por evento ({e}); comparando datas");
        }
    } else {
        tracing::warn!("o projeto não tem a pasta ui/");
    }
    let erros = |rt: &UiRuntime| -> Vec<String> {
        rt.diagnosticos()
            .iter()
            .filter(|d| d.is_error())
            .map(ToString::to_string)
            .collect()
    };
    let antes = erros(&rt);
    crate::ui_padrao::completar(&mut rt);
    let depois = erros(&rt);
    let restantes: Vec<String> = antes.into_iter().filter(|e| depois.contains(e)).collect();
    for e in &restantes {
        tracing::warn!("interface: {e}");
    }
    (rt, restantes)
}

impl App {
    /// Liga a interface, o áudio, o render, os saves e as opções ao jogo já aberto. `coberta`: a tela de
    /// carregamento que segue na frente, e desde quando.
    pub fn new(
        gpu: &Arc<Contexto>,
        inicio: &Inicio,
        aberto: Aberto,
        ctx: &egui::Context,
        coberta: (Arte, Instant),
    ) -> anyhow::Result<Self> {
        let args = &inicio.args;
        let exportado = inicio.exportado.as_ref();
        let Aberto {
            handle,
            servidor,
            modbridge,
            projeto,
            cena_inicial,
            sem_scripts,
            sons,
            fase,
            renderer,
        } = aberto;
        let raiz = projeto.raiz.clone();
        let roteiro = match &args.entrada {
            Some(p) => Some(TocadorRoteiro::carregar(p)?),
            None => None,
        };
        // controles e opções do jogador
        let dados_jogador = exportado
            .map(|j| j.dados.clone())
            .or_else(|| args.dados_jogador.clone());
        let (controles, avisos) = Controles::carregar(&raiz, dados_jogador.as_deref());
        for a in avisos {
            tracing::warn!("{a}");
        }
        let pasta_dados = dados_jogador.or_else(|| {
            ActionMap::player_path(&controles.mapa.projeto)
                .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        });
        let arquivo_opcoes = crate::opcoes::arquivo_opcoes(pasta_dados.as_deref());
        let (mut opcoes, aviso) = Opcoes::carregar(arquivo_opcoes.as_deref());
        if let Some(a) = aviso {
            tracing::warn!("{a}");
        }
        let qualidade = match args
            .qualidade
            .as_deref()
            .map(|q| (q, QualityPreset::por_nome(q)))
        {
            Some((_, Some(q))) => q,
            Some((q, None)) if exportado.is_none() => {
                anyhow::bail!("--qualidade '{q}': use baixa, media, alta, ultra ou auto")
            }
            _ => QualityPreset::por_nome(&opcoes.qualidade).unwrap_or_default(),
        };
        opcoes.qualidade = qualidade.nome().into();
        let sincronia = !args.sem_vsync && opcoes.bool(PREF_SINCRONIA, true);
        let cadencia = runtime::tela::Cadencia::nova(sincronia);
        let eventos = handle.subscribe(SubscribeOptions {
            prefixos: EVENTOS.map(String::from).to_vec(),
            tick_a_cada: 0,
            cliente: "runtime".into(),
        });
        let placa = inicio.placa.lock().map(|p| p.clone()).unwrap_or_default();
        let (ui_rt, erros_ui) = abrir_interface(&raiz, exportado.is_none());
        let telas = Telas::detectar(&ui_rt);
        tracing::info!(
            "interface: {} tela(s); menu {:?}, jogo {:?}, pausa {:?}",
            ui_rt.telas().len(),
            telas.menu,
            telas.jogo,
            telas.pausa
        );
        let som = Som::novo(args.audio_offline.clone(), opcoes.volumes, sons, &raiz);
        let saves = Saves::new(match exportado {
            Some(j) => j.saves(),
            None => args
                .saves
                .clone()
                .unwrap_or_else(|| Saves::pasta_padrao(&raiz)),
        });
        let print_cfg = args.prints()?;
        let prints = match (&print_cfg, &args.entrada) {
            (Some((_, pasta)), _) => Some(Prints::new(pasta)?),
            (None, Some(r)) => {
                let pasta = r.parent().unwrap_or(std::path::Path::new("."));
                Some(Prints::new(&pasta.join("prints"))?)
            }
            (None, None) => None,
        };
        let automatico = roteiro.is_some();
        let passo_fixo = args.passo_fixo || roteiro.as_ref().is_some_and(|r| r.passo_fixo());
        if passo_fixo {
            tracing::info!("passo fixo: um passo de {:.4} s por quadro", fase.dt);
        }
        let ponte = Ponte::nova();
        handle.definir_ponte(Some(ponte.clone()));
        let mut app = Self {
            extrator: Extrator::new(raiz.clone(), exportado.is_none()),
            comandos: Comandos::new(handle.clone(), passo_fixo),
            leituras_na_fila: Default::default(),
            condicoes_na_fila: None,
            publicado: Publicado::agora(&handle),
            numero_lido: None,
            fixos: Fixos::default(),
            condicoes: BTreeMap::new(),
            avaliacoes: 0,
            avaliadas_em: 0,
            vitrines: Vitrines::default(),
            vitrines_em: None,
            loja: None,
            ponte: ponte.clone(),
            // o jogo exportado não conversa com o motor de IA
            _reserva: exportado
                .is_none()
                .then(|| ReservaDaPlaca::pedir(placa.em_uso.clone()))
                .flatten(),
            custos: Vec::new(),
            sincronia: None,
            interacoes_feitas: 0,
            tela_de_fim: None,
            apertos_interagir: 0,
            controlado: args.controlado(),
            limpo_ate: 0,
            cadencia,
            vigia_tela: runtime::tela::VigiaDaTela::nova(),
            relogio: api::RelogioExibicao::new(),
            ctx: ctx.clone(),
            comando: ComandoQuadro::default(),
            comandado: false,
            pedir_pausa: false,
            janela: JanelaMedida::default(),
            // a contagem de quadros das execuções automáticas não pode depender do relógio
            conferir_volta: 0,
            voltando: None,
            voltas_na_tela: 0,
            cobertura: (!automatico && !args.passo_fixo)
                .then(|| cobertura::Cobertura::da_abertura(0.0)),
            arte: coberta.0,
            presas: BTreeSet::new(),
            carregava: true,
            sem_vsync: args.sem_vsync,
            exportado: exportado.is_some(),
            handle,
            servidor,
            modbridge,
            eventos,
            nome_projeto: inicio.nome.clone(),
            nome_da_fase: String::new(),
            cena_pedida: args.cena.is_some(),
            cena_manifesto: projeto.manifesto.cena_inicial.replace('\\', "/"),
            projeto,
            cena_inicial,
            ui: ui_rt,
            telas,
            controles,
            entrada: Entrada::new(automatico),
            estado_input: InputState::new(),
            enviados: BTreeMap::new(),
            ativas: None,
            olhar_pedido: Vec2::ZERO,
            mouse_apos: 0,
            mira: None,
            mira_enviada: None,
            mira_salva: None,
            camera_lembrada: None,
            camera_checkpoint: None,
            mundo_na_tela: Default::default(),
            roteiro,
            visao: Visao::new(*renderer, gpu, qualidade, opcoes.numero(PREF_ESCALA, 1.0)),
            som,
            saves,
            opcoes,
            arquivo_opcoes,
            opcoes_sujas: None,
            sobre: Sobreposicao::new(),
            prints,
            print_a_cada: print_cfg.map(|(n, _)| n),
            imagens: CacheImagens::default(),
            jogo: EstadoJogo::default(),
            virtuais: BTreeMap::new(),
            inventarios_extras: BTreeSet::new(),
            ocultas: BTreeSet::new(),
            salvos: None,
            quadro: 0,
            max_quadros: args.frames,
            fechar_em: None,
            ultimo: Instant::now(),
            inicio: Instant::now(),
            jogo_iniciado: false,
            pausa_aplicada: true,
            proxima_fase: None,
            adiado: None,
            adiado_desde: 0,
            troca: None,
            fala: None,
            scripts: api::ScriptStatus::default(),
            erros_ui,
            problemas_materiais: Vec::new(),
            medidas: Medidas::default(),
            stats: Default::default(),
            valia_medir: false,
            s_do_atalho: false,
            cursor_preso: false,
            automatico,
            passo_fixo,
            dt_sim: fase.dt,
            tela_cheia: ctx.input(|i| i.viewport().fullscreen).unwrap_or(false),
            finalizado: false,
            placa,
        };
        if let Some(a) = app.placa.aviso.take() {
            app.sobre.avisar(Nivel::Alerta, a);
        }
        app.usar_fase(fase);
        app.aplicar_stats(args.stats_pedido());
        // o Studio pede sempre a cena aberta: se é a do menu, o jogo é o menu, e não o fundo dele
        app.cena_pedida &= !app.cena_e_fundo_do_menu();
        let cena = app.cena_inicial.clone();
        app.mostrar_menu(cena.clone());
        if app.cena_pedida {
            // sem efeito se o projeto não tem menu: o jogo já está começando nela
            app.adiar(Adiado::IniciarJogo(cena));
        }
        if let Some(m) = sem_scripts {
            app.sobre.mostrar_erro(m);
        }
        app.atualizar_virtuais();
        // ligar o render também foi espera
        let s = coberta.1.elapsed().as_secs_f32();
        tracing::info!("abertura: Montando a imagem (aos {s:.1} s)");
        if let Some(c) = &mut app.cobertura {
            *c = cobertura::Cobertura::da_abertura(s);
        }
        Ok(app)
    }

    /// Refaz o estado do jogo se a engine publicou algo novo.
    fn ler_jogo(&mut self) {
        let numero = self.publicado.par.atual.numero;
        if self.numero_lido.replace(numero) == Some(numero) {
            return;
        }
        let falante = self.fala.as_ref().map(|f| f.falante.as_str());
        self.jogo = EstadoJogo::ler(
            &self.publicado,
            &self.fixos,
            self.ui.pasta(),
            &mut self.imagens,
            &self.inventarios_extras,
            falante,
        );
    }

    /// Monta o desenho do mundo a partir do quadro publicado.
    fn ler_mundo(&mut self, dt: f32, camera: ControleCamera) {
        let t0 = Instant::now();
        let segura = |acao: &str| self.enviados.get(acao).is_some_and(|e| e.0 > 0.5);
        let pedido = PedidoCombate {
            mirando: segura("mirar"),
            correndo: segura("correr"),
            sangue: sangue_por_nome(self.opcoes.texto(OPCAO_SANGUE).as_deref()),
            respingos: respingos_por_nome(self.opcoes.texto(OPCAO_RESPINGOS).as_deref()),
            chamas: render::ModoChamas::por_nome(
                self.opcoes.texto(crate::opcoes::PREF_CHAMAS).as_deref(),
            ),
            vegetacao: (self.opcoes.texto(OPCAO_VEGETACAO))
                .and_then(|n| render::Vegetacao::por_nome(&n))
                .unwrap_or_default(),
        };
        let tapado = self.cobertura.as_ref().is_some_and(|c| c.tapa());
        let i = self
            .extrator
            .montar(&self.publicado.par, camera, pedido, dt, tapado);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        if let Some(usada) = self.visao.receber(i, ms) {
            self.extrator.devolver(usada);
        }
    }

    /// Avalia as condições do roteiro. Conta como avaliação nova quando a simulação publicou
    /// algo desde a anterior ou está parada (aí nada mais vai mudar).
    fn avaliar_condicoes(&mut self, condicoes: &[String]) {
        if condicoes.is_empty() || self.troca.is_some() {
            self.condicoes_na_fila = None;
            return;
        }
        // uma por vez, e só conta quando chega: a segunda depois de um passo começou depois dele
        self.condicoes = match self.condicoes_na_fila.take() {
            Some(f) if f.quais == condicoes => match f.pronta.try_recv() {
                Ok(v) => v,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.condicoes_na_fila = Some(f);
                    return;
                }
                Err(_) => return,
            },
            _ => {
                let v = avaliar(&self.handle, condicoes);
                if condicoes.iter().any(|c| !v.contains_key(c)) {
                    self.condicoes_na_fila = Some(CondicoesNaFila::pedir(&self.handle, condicoes));
                    return;
                }
                v
            }
        };
        let numero = self.publicado.par.atual.numero;
        if numero != self.avaliadas_em || self.pausa_aplicada {
            self.avaliadas_em = numero;
            self.avaliacoes += 1;
        }
    }

    /// Com uma tela aberta, mantém receitas e loja em dia.
    fn pedir_vitrines(&mut self, interativa: bool) {
        let Some(j) = self.jogo.jogador.clone() else {
            return;
        };
        let em_dia = self
            .vitrines_em
            .is_some_and(|t| t.elapsed().as_secs_f32() < 0.25);
        if !interativa || !self.jogo_iniciado || self.carregando() || em_dia {
            return;
        }
        self.vitrines_em = Some(Instant::now());
        let loja = self.loja.clone().or_else(|| self.fixos.loja.clone());
        self.comandos.pedir(move |e| Retorno {
            vitrines: Some(Vitrines::ler(e.world(), &j, loja.as_deref())),
            ..Retorno::default()
        });
    }

    /// Diz ao governador da simulação quanto da placa o desenho ocupa (0 = a simulação está na
    /// CPU e não divide nada).
    fn informar_custo(&mut self) {
        const JANELA: usize = 120;
        if let Some(g) = self.visao.medidas.render.gpu_ms {
            self.custos.push(g);
        }
        if self.custos.len() < JANELA {
            return;
        }
        let p95 = crate::medidas::percentil(&mut self.custos, 0.95);
        self.custos.clear();
        let dividida = sim_core::gpu::shared_enabled();
        self.handle
            .informar_quadro(if dividida { p95 } else { 0.0 });
    }

    /// Aplica a sincronia vertical escolhida nas opções, ou a troca de ritmo que a cadência decidiu.
    fn aplicar_sincronia(&mut self, frame: &mut eframe::Frame, mudou: bool) {
        let pedida = self.sincronia.take();
        if let Some(ligada) = pedida {
            self.cadencia.escolher(ligada && !self.sem_vsync);
        }
        if (pedida.is_some() || mudou)
            && let Some(mut c) = frame.wgpu_surface_config()
        {
            c.present_mode = if self.cadencia.espera_a_tela() {
                wgpu::PresentMode::AutoVsync
            } else {
                wgpu::PresentMode::AutoNoVsync
            };
            frame.set_wgpu_surface_config(c);
        }
    }

    /// Ação de menu do canal de controle, pelo mesmo caminho das teclas de navegação.
    fn aplicar_menu(&mut self, a: Option<AcaoMenu>, i: &mut UiInput, telas: EstadoTelas) {
        match a {
            Some(AcaoMenu::Cima) => i.cima = true,
            Some(AcaoMenu::Baixo) => i.baixo = true,
            Some(AcaoMenu::Esquerda) => i.esquerda = true,
            Some(AcaoMenu::Direita) => i.direita = true,
            // o foco já foi posto no elemento
            Some(AcaoMenu::Confirmar | AcaoMenu::Acionar(_)) => i.confirmar = true,
            Some(AcaoMenu::Voltar) if telas.interativa && !telas.topo_jogo => i.voltar = true,
            Some(AcaoMenu::Voltar) => self.pedir_pausa = true,
            Some(AcaoMenu::Ver) | None => {}
        }
    }

    /// Um quadro da janela.
    pub fn desenhar(
        &mut self,
        ui: &mut egui::Ui,
        frame: &mut eframe::Frame,
        atendimento: Option<&mut Atendimento>,
    ) {
        let ctx = ui.ctx().clone();
        self.cadencia.esperar();
        let t0 = Instant::now();
        let dt_real = (t0 - self.ultimo).as_secs_f64();
        self.ultimo = t0;
        // com passo fixo, todo quadro vale um passo da simulação
        let dt_quadro = if self.passo_fixo {
            self.dt_sim as f64
        } else {
            dt_real
        };
        let dt = dt_quadro.clamp(0.0, 0.25) as f32;
        self.quadro += 1;
        // o tempo deste quadro inclui o trabalho do anterior: um carregamento lá também o estraga
        let carregando = self.carregando();
        let carregava = std::mem::replace(&mut self.carregava, carregando);
        let vale_medir = !carregando && !carregava;
        self.andar_troca();
        self.executar_adiado();
        self.receber_respostas();
        // o par publicado vale do começo ao fim do quadro (na troca de cena, o último antes dela)
        if self.troca.is_none() {
            self.publicado =
                Publicado::na_tela(&self.handle, &mut self.relogio, self.cadencia.monitor());
        }
        self.ler_jogo();
        let tamanho = tamanho_px(&ctx);
        // canal de controle
        let mut condicoes = Vec::new();
        if let Some(a) = atendimento {
            a.quadro(self);
            condicoes = a.condicoes();
            self.comandado = a.comandando();
        }
        let comando = std::mem::take(&mut self.comando);
        // entrada
        // voltar à janela com um botão apertado nunca confirma nem cancela num menu
        let menu = self.entrada.controle_perdido()
            && (self.estado_telas(tamanho).interativa || self.sobre.erro().is_some());
        let mut q = self.entrada.ler(
            &ctx,
            (!menu).then_some(&self.controles.mapa),
            self.roteiro.as_ref(),
            self.quadro,
            comando.entrada.as_ref(),
            tamanho,
        );
        self.atalho_dos_niveis(&mut q);
        if let Some(r) = &self.roteiro
            && r.fim() == self.quadro
        {
            tracing::info!("roteiro de entrada concluído no quadro {}", self.quadro);
        }
        self.controles.dispositivo = q.dispositivo;
        self.controles.quadro = self.quadro;
        self.atalhos(&q);
        self.recarregar_ui(&ctx);
        self.status_scripts();
        self.status_materiais();
        // ações nomeadas (todos os contextos, para as bordas não se perderem entre telas)
        let mut valores = self.estado_input.update(&self.controles.mapa, &q.raw, "*");
        let nenhuma = BTreeMap::new();
        let acoes = comando
            .entrada
            .as_ref()
            .map_or(&nenhuma, |e| &e.dados.acoes);
        entrada::somar_acoes(&self.controles.mapa, acoes, &mut valores, &mut self.ativas);
        // o olhar é lido das entradas brutas (mouse por quadro, alavanca por segundo)
        self.olhar_pedido = entrada::direcao_pedida(acoes, "olhar");
        let antes = self.estado_telas(tamanho);
        // interface
        let mut ui_in = {
            let ctl = &self.controles;
            entrada::ui_input(&q, &valores, |a| ctl.existe(a))
        };
        if antes.topo_jogo {
            // na caixa de diálogo, Esc/B é a pausa do jogo (não fecha a caixa)
            ui_in.voltar = false;
        }
        self.aplicar_menu(comando.menu, &mut ui_in, antes);
        let lendo_erro = self.sobre.erro().is_some();
        if lendo_erro && (ui_in.confirmar || ui_in.voltar || q.ponteiro.is_some_and(|p| p.clicou)) {
            self.sobre.fechar_erro();
        }
        if lendo_erro || self.carregando() {
            ui_in = UiInput::default();
        }
        let t_ui = Instant::now();
        let foco_antes = self.ui.foco();
        let cmds = {
            let dados = dados_ui!(self, tamanho);
            self.ui.update(&ui_in, dt, tamanho, &dados)
        };
        if self.ui.foco() != foco_antes && foco_antes.is_some() && cmds.is_empty() {
            self.som.interface("clique");
        }
        let mut interface_ms = t_ui.elapsed().as_secs_f64() * 1000.0;
        let cancelou = cmds
            .iter()
            .any(|c| matches!(c, UiCommand::CancelarRemapeamento));
        for c in cmds {
            self.tratar_comando(c, &ctx);
        }
        // remapeamento
        if !cancelou && self.controles.em_captura() {
            match self
                .controles
                .processar_captura(self.quadro, &q.novas, &q.raw)
            {
                ResultadoCaptura::Nada => {}
                ResultadoCaptura::Aplicada(m) => {
                    self.ponte.configurar(&self.controles, self.ui.telas());
                    self.som.interface("confirmar");
                    match self.controles.salvar() {
                        Ok(p) => self.sobre.avisar(
                            Nivel::Sucesso,
                            format!("Controle salvo — {m} ({})", p.display()),
                        ),
                        Err(e) => self
                            .sobre
                            .avisar(Nivel::Alerta, format!("{m} (não salvo: {e})")),
                    }
                }
                ResultadoCaptura::Conflito(m) => {
                    self.som.interface("erro");
                    self.sobre.avisar(Nivel::Alerta, format!("Conflito: {m}"));
                }
                ResultadoCaptura::Recusada(m) => {
                    self.som.interface("erro");
                    self.sobre.avisar(Nivel::Alerta, m);
                }
            }
        }
        // jogo
        let depois = self.estado_telas(tamanho);
        let (interativa, coberto) = (depois.interativa, depois.coberto);
        let atalhos =
            (!antes.interativa || antes.topo_jogo) && (!depois.interativa || depois.topo_jogo);
        let cam = self.rotear_jogo(
            &valores,
            &q,
            antes.interativa || interativa || lendo_erro,
            atalhos && !lendo_erro,
            dt,
        );
        self.processar_eventos();
        self.garantir_telas_jogo();
        self.sincronizar_pausa();
        if self.passo_fixo && !self.pausa_aplicada && self.troca.is_none() {
            self.handle.with_mut(|e| {
                e.step(1);
            });
        }
        let jogo_ativo = self.jogo_iniciado && !self.pausa_aplicada && !interativa;
        self.cursor(&ctx, jogo_ativo);
        // mundo
        self.visao.medidas.extracao_ms = 0.0;
        self.visao.medidas.camera_ms = 0.0;
        if !coberto || self.visao.vazia() {
            // as molas da câmera andam pelo tempo entre quadros na tela, não pelo da CPU
            let parado =
                self.jogo_iniciado && self.pausa_aplicada && self.publicado.par.atual.tempo_s > 0.0;
            let dt_camera = if parado {
                // com o jogo parado, o sobrevoo da abertura e as transições também param
                0.0
            } else if self.passo_fixo {
                dt
            } else {
                self.cadencia.na_tela(dt_real).clamp(0.0, 0.25) as f32
            };
            self.ler_mundo(dt_camera, cam);
            self.camera_lembrada = self.camera_do_jogador();
        }
        self.avaliar_condicoes(&condicoes);
        self.pedir_vitrines(interativa);
        self.ponte
            .quadro(self.quadro, &q, &valores, self.ui.pilha());
        let mudou = self.cadencia.observar(self.vigia_tela.ultima());
        if mudou {
            tracing::info!("ritmo dos quadros: {:?}", self.cadencia.ritmo());
        }
        self.aplicar_sincronia(frame, mudou);
        let area = ctx.content_rect();
        if let Some(rs) = frame.wgpu_render_state()
            && let Some(tex) = self.visao.desenhar(rs, [tamanho.0, tamanho.1], coberto)
        {
            ui.painter().image(
                tex,
                area,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        let t_ui = Instant::now();
        // interface do projeto e camada do runtime
        self.atualizar_virtuais();
        {
            let dados = dados_ui!(self, tamanho);
            ui::egui_backend::desenhar(&self.ui, &ctx, &dados);
        }
        self.andar_cobertura(dt_real as f32, coberto);
        let mut info = self.info_quadro(depois);
        info.controlado = self.controlado && self.quadro > self.limpo_ate;
        if info.legenda.is_some() || info.rosto.is_some() || self.sobre.tem_avisos() {
            info.ocupado = self.ocupado_pelo_hud(&ctx);
        }
        self.sobre.desenhar(&ctx, &info);
        if self.stats.nivel() > 0 {
            if let Some(rs) = frame.wgpu_render_state() {
                let i = rs.adapter.get_info();
                let placa = runtime::stats::sistema::Placa {
                    fabricante: i.vendor,
                    modelo: i.device,
                };
                self.stats.ler_sistema(placa, &self.handle);
            }
            let mut painel = std::mem::take(&mut self.stats);
            painel.desenhar(
                &ctx,
                ctx.content_rect(),
                self.inicio.elapsed().as_secs_f64(),
                || self.ocupado_pelo_hud(&ctx),
                || self.situacao_stats(),
            );
            self.stats = painel;
        }
        self.desenhar_cobertura(&ctx);
        interface_ms += t_ui.elapsed().as_secs_f64() * 1000.0;
        // áudio
        let t_som = Instant::now();
        let ouvinte = audio::Listener::new(self.visao.pose.position, self.visao.pose.rotation);
        let mundo = &self.publicado.par.atual;
        let vento = mundo.clima.amostra(self.visao.pose.position).vento.length();
        // com a tela de carregamento fechada, o som e a fala dos primeiros passos esperam por ela
        if !self.carregando() {
            self.som.ouvir(mundo, ouvinte, vento);
        }
        self.som.mixar(dt_quadro);
        if let Some(e) = self.som.escuta_mudou() {
            self.handle.definir_audio(e);
        }
        let som_ms = t_som.elapsed().as_secs_f64() * 1000.0;
        self.salvar_opcoes(false);
        // prints
        if self.prints.is_some() {
            let mut rotulos: Vec<String> = q.prints.clone();
            if let Some(n) = self.print_a_cada
                && self.quadro.is_multiple_of(n)
            {
                rotulos.push(String::new());
            }
            if !rotulos.is_empty() {
                // execuções automáticas: a posição do jogador junto de cada print (conferência)
                if self.automatico
                    && let Some(j) = &self.jogo.jogador
                    && let Some((_, e)) = self.publicado.par.atual.entidade(j)
                {
                    let (p, v) = (e.posicao, e.velocidade);
                    let (c, f) = (self.visao.pose.position, self.visao.pose.forward());
                    tracing::info!(
                        "quadro {}: jogador '{j}' em ({:.2}, {:.2}, {:.2}), velocidade ({:.2}, {:.2}, {:.2}); câmera em ({:.2}, {:.2}, {:.2}) olhando ({:.2}, {:.2}, {:.2})",
                        self.quadro,
                        p.x,
                        p.y,
                        p.z,
                        v.x,
                        v.y,
                        v.z,
                        c.x,
                        c.y,
                        c.z,
                        f.x,
                        f.y,
                        f.z
                    );
                }
                let base = self.rotulo_print();
                for r in rotulos {
                    let rot = if r.is_empty() {
                        base.clone()
                    } else {
                        format!("{r}_{base}")
                    };
                    if let Some(p) = &mut self.prints {
                        p.pedir(&ctx, self.quadro, &rot);
                    }
                }
            }
        }
        // medidas
        let m = &mut self.medidas;
        m.quadros += 1;
        if self.quadro > 1 {
            m.soma_dt += dt_real;
            m.max_dt = m.max_dt.max(dt_real);
            m.janela_dt.push(dt_real);
            if m.janela_dt.len() > 60 {
                m.janela_dt.remove(0);
            }
        }
        let v = &self.visao.medidas;
        if vale_medir {
            let r = &v.render;
            let gpu = |f: fn(&render::TempoEtapas) -> f64| r.etapas.as_ref().map(f);
            let etapas = [
                ("leitura", v.extracao_ms, None),
                ("camera", v.camera_ms, None),
                ("desenho", v.desenho_ms, r.gpu_ms),
                ("sombras", 0.0, gpu(|e| e.sombras)),
                ("opaca", 0.0, gpu(|e| e.opaca)),
                ("transparente", 0.0, gpu(|e| e.transparente)),
                ("temporal", 0.0, gpu(|e| e.temporal)),
                ("camadas", 0.0, gpu(|e| e.camadas)),
                ("bloom", 0.0, gpu(|e| e.bloom)),
                ("composicao", 0.0, gpu(|e| e.composicao)),
                ("interface", interface_ms, None),
                ("som", som_ms, None),
            ];
            self.janela.quadro(dt_real * 1000.0, oculta(&ctx), &etapas);
            self.stats.quadro(&runtime::stats::Quadro {
                t: self.inicio.elapsed().as_secs_f64(),
                dt_ms: dt_real * 1000.0,
                // o do quadro anterior, que inclui a pintura da interface e deixa de fora a espera da tela
                cpu_ms: frame
                    .info()
                    .cpu_usage
                    .filter(|_| self.valia_medir)
                    .map(|s| f64::from(s) * 1000.0),
                gpu_ms: r.gpu_ms,
                etapas: &etapas,
            });
        }
        self.valia_medir = vale_medir;
        let cpu = t0.elapsed().as_secs_f64() * 1000.0;
        m.soma_cpu += cpu;
        m.soma_extracao += self.visao.medidas.extracao_ms;
        m.soma_desenho += self.visao.medidas.desenho_ms;
        if jogo_ativo && !coberto && self.quadro > 1 {
            m.jogo_quadros += 1;
            m.jogo_soma_dt += dt_real;
            m.jogo_max_dt = m.jogo_max_dt.max(dt_real);
            m.jogo_soma_cpu += cpu;
            m.jogo_soma_extracao += self.visao.medidas.extracao_ms;
            m.jogo_soma_desenho += self.visao.medidas.desenho_ms;
            let ms = &self.visao.medidas.malhas;
            m.jogo_soma_pecas_ms += ms.pieces_ms;
            m.jogo_soma_malhas_ms += ms.total_ms;
            m.jogo_max_pecas = m.jogo_max_pecas.max(ms.pieces);
            if self.visao.medidas.alpha < 1.0 {
                m.tocando_quadros += 1;
                m.soma_alpha += self.visao.medidas.alpha as f64;
                m.interpolados += u64::from(self.visao.medidas.interpolado);
            }
        }
        self.informar_custo();
        // fim automático
        if let Some(max) = self.max_quadros
            && self.quadro >= max
            && self.fechar_em.is_none()
        {
            self.fechar_em = Some(self.quadro + 3);
        }
        if let Some(f) = self.fechar_em
            && self.quadro >= f
            && self
                .prints
                .as_ref()
                .is_none_or(|p| p.pendentes() == 0 || self.quadro >= f + 30)
        {
            tracing::info!("{} quadros: fechando", self.quadro);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.finalizar();
    }
}
