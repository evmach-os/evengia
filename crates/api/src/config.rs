//! Configuração da engine: projeto, cena, modo, extensões extras e capturador de tela.

use crate::logs::LogBuffer;
use crate::navegacao::NavSettings;
use game::GameRules;
use std::path::PathBuf;
use std::sync::Arc;
use world::{DefaultExtensions, World, WorldExtension};

/// Modo de execução.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EngineMode {
    /// Editor: começa pausado, volta no tempo ligada, recarga a quente de materiais e assets,
    /// host de scripts.
    Editor,
    /// Jogo sem editor: começa tocando, host de scripts.
    Runtime,
    /// Sem janela nem scripts (treino, testes, MCP sem editor): começa pausado.
    Headless,
}

impl EngineMode {
    /// Nome estável (`editor`, `runtime`, `headless`).
    pub fn as_str(self) -> &'static str {
        match self {
            EngineMode::Editor => "editor",
            EngineMode::Runtime => "runtime",
            EngineMode::Headless => "headless",
        }
    }
}

/// Pedido de captura de tela (o `ScreenshotRequest` do proto).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureRequest {
    /// Câmera: vazio = a ativa; `"editor"` = viewport do editor; `"head:<entidade>"` = olhos do
    /// corpo; outro = id de câmera.
    pub camera: String,
    /// Largura, px (0 = a do capturador).
    pub largura: u32,
    /// Altura, px (0 = a do capturador).
    pub altura: u32,
    /// Visualização de depuração: `""`, `"temperature"`, `"moisture"`, `"tension"`, `"wind"`,
    /// `"lod"`.
    pub visualizacao: String,
}

/// Imagem PNG capturada.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Png {
    /// Largura, px.
    pub largura: u32,
    /// Altura, px.
    pub altura: u32,
    /// Bytes do arquivo PNG.
    pub bytes: Vec<u8>,
}

/// Capturador de tela injetado por quem tem o render (editor, runtime, `evengia` cli). Sem ele,
/// `Media.Screenshot` responde `FAILED_PRECONDITION`.
pub trait FrameCapture: Send {
    /// Renderiza o mundo como pedido e devolve o PNG (erro = mensagem para o cliente).
    fn capture(&self, req: CaptureRequest, world: &World<GameRules>) -> Result<Png, String>;

    /// Como [`FrameCapture::capture`], sem compactar: largura, altura e pixels BGRA de 8 bits, linha
    /// a linha a partir do topo, sem folga entre linhas. É a da captura contínua: quem desenha deve
    /// copiar a textura direto. O padrão decodifica o PNG.
    fn capture_bgra(
        &self,
        req: CaptureRequest,
        world: &World<GameRules>,
    ) -> Result<(u32, u32, Vec<u8>), String> {
        png_para_bgra(&self.capture(req, world)?.bytes)
    }
}

/// Decodifica um PNG de 8 ou 16 bits, de qualquer tipo de cor, para BGRA de 8 bits.
fn png_para_bgra(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let erro = |e: png::DecodingError| format!("PNG da captura ilegível: {e}");
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut r = d.read_info().map_err(erro)?;
    let n = r
        .output_buffer_size()
        .ok_or("PNG da captura grande demais")?;
    let mut b = vec![0; n];
    let i = r.next_frame(&mut b).map_err(erro)?;
    b.truncate(i.buffer_size());
    match i.color_type {
        png::ColorType::Rgba => {
            for p in b.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
        }
        // cinza com alfa (cinza e cores sem alfa já ganharam alfa na leitura)
        png::ColorType::GrayscaleAlpha => {
            b = b
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[0], p[0], p[1]])
                .collect();
        }
        outro => return Err(format!("PNG da captura em formato inesperado ({outro:?})")),
    }
    Ok((i.width, i.height, b))
}

/// Escuta da mistura final de áudio, injetada por quem toca o som (runtime, play do editor).
pub trait AudioTap: Send {
    /// Acrescenta a `out` as amostras tocadas desde a última leitura, intercaladas por canal, e
    /// devolve a taxa (Hz) e os canais. Não espera: sem nada novo, não acrescenta nada.
    fn read(&mut self, out: &mut Vec<f32>) -> (u32, u16);
}

/// Fábrica de extensões extras (para reinstalá-las quando o mundo é refeito: outra cena,
/// recarregar a cena autoral).
pub type ExtensionFactory = Arc<dyn Fn() -> Vec<Box<dyn WorldExtension<GameRules>>> + Send + Sync>;

/// Scripts do jogo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptHostMode {
    /// No processo, nos modos Editor e Runtime (padrão). Com `EVENGIA_SCRIPTS=processo`, no host C#
    /// separado, por gRPC.
    Auto,
    /// Sem scripts.
    Off,
    /// Host C# separado, no executável dado, por gRPC.
    Exe(PathBuf),
}

/// Configuração de [`crate::Engine::open`].
pub struct EngineConfig {
    /// Pasta do projeto (com `projeto.evengia.ron`).
    pub projeto: PathBuf,
    /// Cena, relativa ao projeto (`None` = a cena inicial do manifesto).
    pub cena: Option<String>,
    /// Modo.
    pub modo: EngineMode,
    /// Semente que substitui a da cena.
    pub seed: Option<u64>,
    /// Extensões extras do mundo (depois das padrão, do runtime de jogo e da extensão `api`).
    pub extensoes: Vec<Box<dyn WorldExtension<GameRules>>>,
    /// Fábrica das extensões extras para quando o mundo é refeito (sem ela, um mundo refeito
    /// fica só com as extensões padrão, o jogo e a `api`).
    pub fabrica_extensoes: Option<ExtensionFactory>,
    /// Capturador de tela.
    pub captura: Option<Box<dyn FrameCapture>>,
    /// Escuta do áudio (ver [`crate::EngineHandle::ler_audio`]).
    pub audio: Option<Box<dyn AudioTap>>,
    /// Extensões padrão do `world`.
    pub padrao: DefaultExtensions,
    /// Voltar no tempo: (snapshots guardados, um a cada N passos). `None` = padrão do modo
    /// (Editor: 120 × 30 passos = 1 minuto a 60 Hz; outros: desligado).
    pub voltar_no_tempo: Option<(usize, u64)>,
    /// Liga a recarga a quente de materiais e assets (`None` = só no Editor).
    pub recarga_a_quente: Option<bool>,
    /// Começa tocando (`None` = só no Runtime).
    pub tocando: Option<bool>,
    /// Escreve a memória compartilhada desde a abertura (senão, só depois do primeiro
    /// `OpenSharedMemory`).
    pub memoria_compartilhada: bool,
    /// Máximo de passos por avanço de tempo real (limite de recuperação; o excesso é
    /// descartado para a simulação não entrar em espiral).
    pub passos_max_por_avanco: u32,
    /// Passos entre hashes de verificação dos replays gravados.
    pub replay_intervalo: u32,
    /// Scripts do jogo.
    pub scripts: ScriptHostMode,
    /// Buffer de logs (padrão: [`LogBuffer::global`]).
    pub logs: Option<LogBuffer>,
    /// Navegação e locomoção (extensão `nav`; `None` = desligada).
    pub navegacao: Option<NavSettings>,
    /// Ritmo da simulação (`None` = padrão do modo: adaptativo no Editor e no Runtime, o passo
    /// da cena no Headless). Ver [`crate::engine::ritmo`].
    pub ritmo: Option<crate::engine::Ritmo>,
    /// Salvamento automático em thread própria (`None` = desligado).
    pub salvamento_automatico: Option<crate::engine::AutoSave>,
}

impl EngineConfig {
    /// Configuração padrão para o projeto e o modo dados.
    pub fn new(projeto: impl Into<PathBuf>, modo: EngineMode) -> Self {
        Self {
            projeto: projeto.into(),
            cena: None,
            modo,
            seed: None,
            extensoes: Vec::new(),
            fabrica_extensoes: None,
            captura: None,
            audio: None,
            padrao: DefaultExtensions::all(),
            voltar_no_tempo: None,
            recarga_a_quente: None,
            tocando: None,
            memoria_compartilhada: false,
            passos_max_por_avanco: 8,
            replay_intervalo: 10,
            scripts: ScriptHostMode::Auto,
            logs: None,
            navegacao: Some(NavSettings::default()),
            ritmo: None,
            salvamento_automatico: None,
        }
    }

    /// Com a cena dada.
    pub fn with_scene(mut self, cena: &str) -> Self {
        self.cena = Some(cena.to_string());
        self
    }

    /// Com a semente dada.
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    /// Com um capturador de tela.
    pub fn with_capture(mut self, c: Box<dyn FrameCapture>) -> Self {
        self.captura = Some(c);
        self
    }

    /// Com uma escuta de áudio.
    pub fn with_audio(mut self, a: Box<dyn AudioTap>) -> Self {
        self.audio = Some(a);
        self
    }

    /// Com uma extensão extra.
    pub fn with_extension(mut self, e: Box<dyn WorldExtension<GameRules>>) -> Self {
        self.extensoes.push(e);
        self
    }

    /// Com uma fábrica de extensões extras: as extensões dela entram já no primeiro mundo e,
    /// de novo, em cada mundo refeito (outra cena, recarregar a cena autoral). Compõe com a
    /// fábrica que já houver (as extensões das duas, na ordem em que foram dadas). É por aqui
    /// que os executáveis instalam o que a `api` não conhece (as políticas ONNX do `agents`,
    /// o observador de áudio do runtime).
    pub fn with_extension_factory(mut self, f: ExtensionFactory) -> Self {
        self.extensoes.extend(f());
        self.fabrica_extensoes = Some(match self.fabrica_extensoes.take() {
            None => f,
            Some(antes) => Arc::new(move || {
                let mut v = antes();
                v.extend(f());
                v
            }),
        });
        self
    }
}

impl std::fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineConfig")
            .field("projeto", &self.projeto)
            .field("cena", &self.cena)
            .field("modo", &self.modo)
            .field("seed", &self.seed)
            .field("extensoes", &self.extensoes.len())
            .field("captura", &self.captura.is_some())
            .field("audio", &self.audio.is_some())
            .finish()
    }
}
