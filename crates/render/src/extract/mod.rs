//! Extração só leitura `World` → entrada do renderer ([`RenderScene`]), usada pelo editor, pelo
//! runtime, pelos prints do MCP e pela visão dos agentes.
//!
//! - Partículas vivas do `world.sim` com cor e material visual do `MaterialRegistry` (cores por
//!   estado: molhado, queimado, congelado), emissão por combustão e incandescência, tipo pela
//!   fase e destaques de seleção por entidade.
//! - Geometria estática (heightfield, planos, caixas, esferas e cápsulas da simulação) como
//!   malha de terreno em 3D ou contornos em 2D, reconstruída só quando os colisores mudam.
//! - Ambiente pelo relógio do mundo, pela latitude da cena e pelo clima.
//! - Sobreposições de depuração da visualização pedida.
//! - Câmeras: [`WorldCameraView`] (implementa [`crate::CameraWorld`]) e
//!   [`active_camera_pose`].
//! - Interpolação visual entre os dois últimos passos da simulação
//!   ([`ExtractOptions::alpha`], ver [`interpolacao`]).
//! - O que está fora da área ativa ([`ExtractOptions::outside_active_area`]): partículas dos
//!   `Sim` das regiões reduzidas como impostores esféricos (até [`DIST_REDUZIDAS`] da câmera)
//!   e construções, árvores e rochas congeladas, agregadas, em disco ou adormecidas como malhas
//!   ([`malhas`]).

pub mod ar_do_fogo;
mod camera_view;
pub mod chamas;
mod clima;
mod coplanares;
mod estatico;
mod geometria;
pub(crate) mod gramado;
mod hibridas;
pub mod interpolacao;
pub mod malhas;
mod mao;
mod paisagem;
pub(crate) mod raio;
mod vestir;

pub use camera_view::{
    HeadPoseSource, QuadroCameraView, WorldCameraView, active_camera_pose,
    active_camera_pose_quadro, active_camera_pose_with, camera_em_terceira_pessoa,
    entidade_em_primeira_pessoa, overview_pose, overview_pose_quadro,
};

use self::gramado::Vegetacao;
use crate::debug::{
    ColorMap, ConstraintLine, DebugView, LineSegment, LodRegion, ScalarOverlay, WindVector,
    srgb_to_linear,
};
use crate::pendencias::{Assentar, OQueFalta, Pendencias};
use crate::scene::{
    Dim, Environment, Finish, Highlight, MaterialState, ParticleKind, PosicoesCena, PostSettings,
    RenderParticle, RenderScene, SEM_INTERPOLAR, VisualMaterial,
};
use crate::tarefas::Vez;
use crate::terrain::TerrainMesh;
use glam::{Vec2, Vec3};
pub(crate) use hibridas::misturar_no;
pub use mao::{ClipeNaMao, NaMao};
use rayon::prelude::*;
use sim_core::{ParticleFlags, Phase};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;
use world::quadro::{ParticulasQuadro, Publicador, QuadroMundo, QuadroPar, RegiaoReduzida};
use world::{SceneGame, World};

/// Fonte das regiões de nível de detalhe (o `sim-lod` entra como extensão do mundo).
pub trait LodRegionsSource {
    /// Acrescenta as regiões atuais em `out`.
    fn lod_regions(&self, out: &mut Vec<LodRegion>);

    /// Nível de detalhe mais grosso (escala de cores das caixas).
    fn max_lod_level(&self) -> u8 {
        3
    }
}

/// Onde amostrar o clima para o céu (nuvens, chuva, névoa, vento).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClimateSampling {
    /// No ponto da câmera ([`ExtractOptions::camera_position`]); sem câmera, a média.
    #[default]
    PertoDaCamera,
    /// Média de toda a grade do clima.
    Media,
}

/// Grade de amostragem dos vetores de vento (visualização [`DebugView::Vento`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindGrid {
    /// Amostras por lado.
    pub samples: u32,
    /// Espaço entre amostras, m.
    pub spacing: f32,
    /// Altura das amostras acima do chão, m.
    pub height: f32,
}

impl Default for WindGrid {
    fn default() -> Self {
        Self {
            samples: 15,
            spacing: 3.0,
            height: 1.5,
        }
    }
}

/// Opções da extração.
#[derive(Clone)]
pub struct ExtractOptions<'a> {
    /// Visualização de depuração (só os dados que ela usa são extraídos).
    pub debug_view: DebugView,
    /// Posição da câmera (amostra do clima, grade de vento).
    pub camera_position: Option<Vec3>,
    /// Frente da câmera (centra a grade de vento um pouco à frente).
    pub camera_forward: Option<Vec3>,
    /// Entidades selecionadas (contorno laranja), incluindo as filhas.
    pub selected: BTreeSet<String>,
    /// Entidades sob o cursor (contorno claro).
    pub hovered: BTreeSet<String>,
    /// Reconstrói a superfície dos líquidos (3D).
    pub reconstruct_liquids: bool,
    /// Inclui partículas `NO_COLLIDE` (marcadores invisíveis ficam de fora por padrão).
    pub include_no_collide: bool,
    /// Desenha a geometria estática (terreno, chão, caixas, esferas, cápsulas).
    pub static_geometry: bool,
    /// Desenha as nuvens locais do clima (fontes `Nuvem` da cena) como sprites de gás.
    pub cloud_sprites: bool,
    /// As cores do `VisualDef` estão em sRGB (convertidas para linear). Os arquivos da
    /// biblioteca padrão foram escritos com valores perceptuais.
    pub material_colors_srgb: bool,
    /// Amostragem do clima.
    pub climate: ClimateSampling,
    /// Grade dos vetores de vento.
    pub wind_grid: WindGrid,
    /// Máximo de linhas de restrição (visualização de tensão).
    pub max_constraint_lines: usize,
    /// Faixa de temperatura do mapa de calor, °C.
    pub temperature_range: (f32, f32),
    /// Faixa de deformação relativa das restrições.
    pub strain_range: (f32, f32),
    /// Temperatura em que começa a incandescência, °C.
    pub incandescence_start_c: f32,
    /// Fonte das regiões de nível de detalhe.
    pub lod: Option<&'a dyn LodRegionsSource>,
    /// Pós-processamento posto na cena.
    pub post: PostSettings,
    /// Interpolação visual: `Some(alpha)` desenha as partículas entre o passo anterior e o
    /// atual (`alpha` 0..1 = fração do próximo passo já decorrida, da `api`:
    /// `Engine::interpolation_alpha`); `None` (padrão) desenha o estado atual. Ver
    /// [`interpolacao`].
    pub alpha: Option<f32>,
    /// Desenha o que está fora do `Sim` principal (níveis de detalhe): as partículas das regiões
    /// reduzidas e as construções, árvores e rochas congeladas, agregadas, em disco ou
    /// adormecidas (padrão: sim).
    pub outside_active_area: bool,
    /// Máximo de entidades fora do `Sim` principal montadas (ou remontadas) por extração, as
    /// mais perto da câmera primeiro; as outras entram nas extrações seguintes. 0 (padrão) =
    /// sem limite: a primeira extração depois de abrir um mundo grande monta tudo de uma vez
    /// (gerar o asset das construções adormecidas é o mais caro; ~1,7 s no mundo aberto, em
    /// paralelo), o que serve para prints; quem desenha a 60 Hz pode limitar.
    pub outside_max_builds: usize,
    /// Pasta do projeto, de onde saem modelos, materiais visuais e imagens. Sem ela só aparecem
    /// os modelos que o quadro já traz e as formas prontas.
    pub projeto: Option<&'a std::path::Path>,
    /// Espera a leitura dos arquivos e a montagem das malhas (prints). `false` = o que falta
    /// aparece nos quadros seguintes.
    pub esperar: bool,
    /// Uma tela cobre o mundo: monta tudo o que falta de uma vez, sem dosar por quadro. Muda só quando as
    /// malhas ficam prontas, nunca o que sai delas.
    pub tapado: bool,
    /// Entidade vista por dentro ([`entidade_em_primeira_pessoa`]): o modelo dela não aparece,
    /// só a sombra.
    pub primeira_pessoa: Option<&'a str>,
    /// Personagem e objeto pequeno colados à lente se desfazem ([`camera_em_terceira_pessoa`]).
    pub some_perto: bool,
    /// Modelos presos à câmera (mãos e arma em primeira pessoa).
    pub na_mao: &'a [NaMao],
    /// Luzes curtas da apresentação (clarão de tiro, faísca), no mundo.
    pub luzes_extras: &'a [crate::hibridos::LuzCena],
    /// Chamas de quem arde (3D).
    pub chamas: ModoChamas,
    /// Chão distante além do fim do mundo (3D; padrão: sim).
    pub horizonte: bool,
    /// Tufos de grama por m² perto da câmera, onde o material e o clima criam grama (0 = sem).
    pub grama: f32,
    /// Alcance da grama, m.
    pub grama_alcance: f32,
    /// Quanto do gramado de folhas desenhar ([`Vegetacao::Simples`] = os tufos de antes, com `grama`).
    pub vegetacao: Vegetacao,
    /// Ícones de marcadores, luzes, câmeras e emissores (editor).
    pub icones: bool,
    /// Quanto sangue desenhar: já é o menor entre o que o projeto permite e o que o jogador escolheu.
    pub sangue: Sangue,
}

/// Quanto sangue aparece.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sangue {
    /// Nenhum.
    Desligado,
    /// Marca no corpo e respingo pequeno.
    #[default]
    Reduzido,
    /// Também gotas, respingo na parede e poça.
    Normal,
}

/// Como as chamas aparecem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModoChamas {
    /// O que queima só brilha.
    Desligadas,
    /// Só a forma parada, com ruído, também nos fogos próximos.
    Simples,
    /// Os fogos próximos têm o ar em volta resolvido.
    #[default]
    Completas,
}

impl ModoChamas {
    /// Pelo nome no menu. Sem escolha, ou com nome desconhecido, o padrão.
    pub fn por_nome(n: Option<&str>) -> Self {
        match n.map(str::to_lowercase).as_deref() {
            Some("completas") => Self::Completas,
            Some("simples") => Self::Simples,
            Some("desligadas") => Self::Desligadas,
            _ => Self::default(),
        }
    }

    /// Nome no menu.
    pub fn nome(self) -> &'static str {
        match self {
            Self::Desligadas => "Desligadas",
            Self::Simples => "Simples",
            Self::Completas => "Completas",
        }
    }
}

impl Default for ExtractOptions<'_> {
    fn default() -> Self {
        Self {
            debug_view: DebugView::Nenhuma,
            camera_position: None,
            camera_forward: None,
            selected: BTreeSet::new(),
            hovered: BTreeSet::new(),
            reconstruct_liquids: true,
            include_no_collide: false,
            static_geometry: true,
            cloud_sprites: true,
            material_colors_srgb: true,
            climate: ClimateSampling::PertoDaCamera,
            wind_grid: WindGrid::default(),
            max_constraint_lines: 200_000,
            temperature_range: (-10.0, 110.0),
            strain_range: (0.0, 0.1),
            incandescence_start_c: 450.0,
            lod: None,
            post: PostSettings::default(),
            alpha: None,
            outside_active_area: true,
            outside_max_builds: 0,
            projeto: None,
            esperar: false,
            tapado: false,
            primeira_pessoa: None,
            some_perto: false,
            horizonte: true,
            grama: 14.0,
            grama_alcance: 32.0,
            vegetacao: Vegetacao::default(),
            icones: false,
            sangue: Sangue::default(),
            na_mao: &[],
            luzes_extras: &[],
            chamas: ModoChamas::default(),
        }
    }
}

impl std::fmt::Debug for ExtractOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtractOptions")
            .field("debug_view", &self.debug_view)
            .field("camera_position", &self.camera_position)
            .field("selected", &self.selected)
            .field("hovered", &self.hovered)
            .field("lod", &self.lod.is_some())
            .field("alpha", &self.alpha)
            .finish_non_exhaustive()
    }
}

impl ExtractOptions<'_> {
    /// Usa a posição e a frente de uma pose de câmera.
    pub fn with_camera(mut self, pose: &crate::CameraPose) -> Self {
        self.camera_position = Some(pose.position);
        self.camera_forward = Some(pose.forward());
        self
    }

    /// Troca a visualização de depuração.
    pub fn with_debug_view(mut self, view: DebugView) -> Self {
        self.debug_view = view;
        self
    }

    /// Interpola as partículas entre os dois últimos passos (`alpha` 0..1, ver
    /// [`ExtractOptions::alpha`]).
    pub fn with_alpha(mut self, alpha: f32) -> Self {
        self.alpha = Some(alpha);
        self
    }
}

/// Medidas da última extração.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ExtractStats {
    /// Partículas extraídas.
    pub particles: usize,
    /// Partículas puladas (`NO_COLLIDE`).
    pub skipped: usize,
    /// Linhas de restrição extraídas.
    pub constraint_lines: usize,
    /// A geometria estática foi reconstruída nesta extração.
    pub static_rebuilt: bool,
    /// Triângulos da geometria estática (3D).
    pub static_triangles: usize,
    /// Tempo das partículas, ms.
    pub particles_ms: f64,
    /// Tempo da geometria estática (inclui conferir se mudou), ms.
    pub static_ms: f64,
    /// Tempo das sobreposições de depuração, ms.
    pub overlays_ms: f64,
    /// Tempo total, ms.
    pub total_ms: f64,
    /// As posições saíram interpoladas entre dois passos (ver [`ExtractOptions::alpha`]).
    pub interpolated: bool,
    /// Partículas dos `Sim` das regiões reduzidas desenhadas (depois das do `Sim` principal).
    pub reduced_particles: usize,
}

/// Regiões reduzidas a mais que esta distância da câmera (centro da região), m, não têm as
/// partículas desenhadas.
pub const DIST_REDUZIDAS: f32 = 400.0;

/// Máximo de partículas das regiões reduzidas por quadro (as regiões mais perto da câmera
/// primeiro).
pub const PARTICULAS_REDUZIDAS_MAX: usize = 400_000;

/// Aparência pré-calculada de um material.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MatVisual {
    pub color: Vec3,
    pub wet: Vec3,
    pub burnt: Vec3,
    pub frozen: Vec3,
    pub roughness: f32,
    pub emissive: f32,
    pub opacity: f32,
    pub absorption: f32,
    pub granular: bool,
    /// Congela abaixo do ponto de fusão (água, neve, gelo).
    pub congela: bool,
    pub fusao: f32,
    /// Já é produto da queima (brasa, cinza): a cor própria representa o estado.
    pub produto_queima: bool,
    /// Escurece ao queimar, em vez de ficar claro ([`materials::QueimaDef::carboniza`]).
    pub carboniza: bool,
    /// Queima (temperatura de ignição finita).
    pub combustivel: bool,
    /// A chama é desenhada: o que queima não precisa brilhar como ela.
    pub com_chama: bool,
    /// Fumaça branca: sai em bolas pequenas, que se juntam só com um tamanho mínimo.
    pub fumaca_branca: bool,
    /// Pó: cinza, farinha, fuligem. Nunca aparece como esfera.
    pub po: bool,
    /// Em grãos que se soltam quando secos (lama e barro grudam).
    pub solta_grao: bool,
}

/// Cache entre extrações: geometria estática e buffers reaproveitados.
#[derive(Default)]
pub struct ExtractCache {
    static_key: Option<u64>,
    terrain: Option<Arc<TerrainMesh>>,
    static_lines: Vec<LineSegment>,
    horizonte: Option<Arc<TerrainMesh>>,
    /// Chave da planície das cenas sem mapa de alturas (terreno, modelos parados).
    planicie_chave: Option<(Option<u64>, u64)>,
    planicie_medidas: Option<paisagem::MedidasPlanicie>,
    grama: paisagem::Grama,
    gramado: gramado::Gramado,
    oficina_terreno: malhas::oficina::Oficina<(TerrainMesh, Option<TerrainMesh>)>,
    indices: Vec<u32>,
    destaque: Vec<u8>,
    tensao: Vec<f32>,
    mats: Vec<MatVisual>,
    mats_chave: Option<(u64, bool, bool)>,
    acab: Vec<Finish>,
    reserva: Option<RenderScene>,
    stats: ExtractStats,
    // quadros publicados pelo próprio cache, para quem ainda extrai do `World`
    publicador: Publicador,
    par: QuadroPar,
    acervo: hibridas::Acervo,
    marcas: crate::marcas::Marcas,
    clima: clima::ClimaDaTela,
    chamas: chamas::Chamas,
    // malhas visuais (ver `malhas`)
    malhas: malhas::MalhasCache,
    faltam: Assentar,
}

/// O ponto `p` do terreno está coberto de capim.
pub(crate) fn capim_em(q: &QuadroMundo, p: Vec3) -> bool {
    paisagem::capim_em(q, p)
}

/// Material e margem, no mundo, de cada água de cenário.
pub(crate) fn margens_das_aguas(q: &QuadroMundo) -> Vec<(String, Vec<Vec3>)> {
    malhas::fora::margens_das_aguas(q)
}

/// Quadros seguidos sem nada novo para dar a extração por completa.
const QUADROS_QUIETOS: u32 = 3;

impl ExtractCache {
    /// O que ainda não chegou à cena, na última extração. Não inclui o que está longe demais para o detalhe final.
    /// Junte com [`crate::Renderer::pendencias`].
    pub fn pendencias(&self) -> Pendencias {
        self.faltam.agora
    }

    fn contar_pendencias(&mut self) {
        let mut p = Pendencias::default();
        let t = &self.oficina_terreno;
        p.mais(t.em_andamento(), t.feitas(), OQueFalta::Terreno);
        self.malhas.pendentes(&mut p);
        let [modelos, imagens] = self.acervo.pendentes();
        p.mais(modelos.0, modelos.1, OQueFalta::Modelos);
        p.mais(imagens.0, imagens.1, OQueFalta::Texturas);
        let (a, b) = (self.grama.pendentes(), self.gramado.pendentes());
        let grama = (a.0 + b.0, a.1 + b.1);
        p.mais(grama.0, grama.1, OQueFalta::Grama);
        self.faltam.quadro(p, QUADROS_QUIETOS);
    }

    /// Nó de um modelo preso à câmera, na última extração, no referencial da câmera (boca do cano,
    /// saída da cápsula).
    pub fn no_da_mao(&self, nome: &str) -> Option<glam::Mat4> {
        self.acervo
            .nos_da_mao
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(nome))
            .map(|x| x.1)
    }

    /// Quanto a chuva molhou o chão em `p`, 0..1.
    pub(crate) fn molhado_em(&self, p: Vec3) -> f32 {
        self.clima.molhado_em(p)
    }

    /// Marcas vivas.
    pub(crate) fn marcas(&self) -> &crate::marcas::Marcas {
        &self.marcas
    }

    /// O gramado de folhas está sendo desenhado.
    pub(crate) fn tem_folhas(&self) -> bool {
        self.gramado.pendentes().1 > 0
    }

    /// Marcas em superfícies: registre as novas aqui; a extração as mantém.
    pub fn marcas_mut(&mut self) -> &mut crate::marcas::Marcas {
        &mut self.marcas
    }
}

impl std::fmt::Debug for ExtractCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtractCache")
            .field("static_key", &self.static_key)
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl ExtractCache {
    /// Cache vazio.
    pub fn new() -> Self {
        Self::default()
    }

    /// Medidas da última extração.
    pub fn stats(&self) -> &ExtractStats {
        &self.stats
    }

    /// Devolve uma cena já usada: a próxima [`extract_scene`] reaproveita os vetores dela.
    pub fn recycle(&mut self, scene: RenderScene) {
        self.reserva = Some(scene);
    }

    /// Relê modelos, materiais visuais e imagens que mudaram no disco.
    pub fn recarregar(&mut self, mudancas: &[import::AssetChanged]) {
        self.acervo.recarregar(mudancas);
    }

    /// Força reconstruir a geometria estática na próxima extração.
    pub fn invalidate_static(&mut self) {
        self.static_key = None;
    }

    /// Malha estática atual (3D).
    pub fn terrain(&self) -> Option<&Arc<TerrainMesh>> {
        self.terrain.as_ref()
    }
}

fn cor(c: [f32; 3], srgb: bool) -> Vec3 {
    if srgb {
        Vec3::new(
            srgb_to_linear(c[0]),
            srgb_to_linear(c[1]),
            srgb_to_linear(c[2]),
        )
    } else {
        Vec3::from_array(c)
    }
}

/// Aparência de cada material do registro.
pub(crate) fn material_table(
    reg: &materials::MaterialRegistry,
    srgb: bool,
    out: &mut Vec<MatVisual>,
) {
    out.clear();
    out.extend(reg.defs().iter().map(|d| {
        let v = &d.visual;
        let f = &d.physics;
        let nome = d.name.as_str();
        MatVisual {
            color: cor(v.color, srgb),
            wet: cor(v.wet_color, srgb),
            burnt: cor(v.burnt_color, srgb),
            frozen: cor(v.frozen_color, srgb),
            roughness: v.roughness.clamp(0.0, 1.0),
            emissive: v.emissive.max(0.0),
            opacity: v.opacity.clamp(0.0, 1.0),
            absorption: f.water_absorption.max(0.0),
            granular: f.granular,
            congela: f.melting_point.is_finite() && f.melting_point.abs() <= 10.0,
            fusao: if f.melting_point.is_finite() {
                f.melting_point
            } else {
                0.0
            },
            produto_queima: matches!(nome, "brasa" | "cinza" | "carvao"),
            combustivel: f.ignition_point.is_finite(),
            com_chama: false,
            fumaca_branca: nome == "fumaca_branca",
            carboniza: d.queima.carboniza,
            solta_grao: f.granular
                && !["lama", "barro", "argila", "argamassa", "neve"]
                    .iter()
                    .any(|x| nome.contains(x)),
            po: ["cinza", "farinha", "fuligem", "poeira", "cal"]
                .iter()
                .any(|x| nome == *x || nome.starts_with(&format!("{x}_"))),
        }
    }));
    if out.is_empty() {
        out.push(MatVisual {
            color: Vec3::new(1.0, 0.0, 1.0),
            roughness: 0.8,
            opacity: 1.0,
            ..MatVisual::default()
        });
    }
}

/// Cor aproximada do corpo negro para a temperatura (°C).
fn incandescencia(t: f32) -> Vec3 {
    const PONTOS: [(f32, Vec3); 5] = [
        (450.0, Vec3::new(0.25, 0.0, 0.0)),
        (650.0, Vec3::new(0.8, 0.06, 0.0)),
        (900.0, Vec3::new(1.0, 0.3, 0.03)),
        (1200.0, Vec3::new(1.0, 0.6, 0.2)),
        (1700.0, Vec3::new(1.0, 0.88, 0.65)),
    ];
    if t <= PONTOS[0].0 {
        return PONTOS[0].1;
    }
    for w in PONTOS.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        if t <= t1 {
            return c0.lerp(c1, (t - t0) / (t1 - t0));
        }
    }
    PONTOS[4].1
}

/// Madeira que queimou a parte `d`: marrom-escura, depois preta. A brasa fica na frente do fogo, no que acabou de
/// acender, e num ponto ou outro do carvão. Devolve cor e emissão.
fn carvao(c: Vec3, d: f32, k: usize) -> (Vec3, f32) {
    const MARROM: Vec3 = Vec3::new(0.055, 0.026, 0.012);
    const PRETO: Vec3 = Vec3::new(0.008, 0.007, 0.007);
    let c =
        (c.lerp(MARROM, (0.4 + d * 3.0).min(1.0))).lerp(PRETO, ((d - 0.15) / 0.35).clamp(0.0, 1.0));
    let ponto = (k as u32).wrapping_mul(2_654_435_761) >> 29 == 0;
    let brasa = (1.0 - d / 0.25)
        .max(0.0)
        .max(if ponto { 0.45 } else { 0.0 });
    (
        c.lerp(Vec3::new(0.9, 0.13, 0.015), 0.75 * brasa),
        1.6 * brasa,
    )
}

/// Converte a partícula `k` da simulação.
#[inline]
fn particula(
    p: &ParticulasQuadro,
    mats: &[MatVisual],
    destaque: &[u8],
    inicio_incandescencia: f32,
    k: usize,
) -> RenderParticle {
    let mv = mats.get(p.material[k].index()).unwrap_or(&mats[0]);
    let fase = p.fase[k];
    let escoa = fase == Phase::Liquid || p.sinais[k].contains(ParticleFlags::FLUIDA);
    // seca, a areia que escoa continua sendo grão
    let encharcado = p.umidade[k] > 0.4 * mv.absorption.clamp(1e-3, 1.0);
    let kind = match fase {
        Phase::Gas => ParticleKind::Gas,
        // lama e areia encharcada escoam: superfície densa, não grãos
        _ if escoa && mv.granular && (encharcado || fase == Phase::Liquid) => {
            ParticleKind::LiquidoDenso
        }
        Phase::Liquid => ParticleKind::Liquido,
        Phase::Solid if mv.granular => ParticleKind::Granular,
        Phase::Solid => ParticleKind::Solido,
    };
    let t = p.temperatura[k];
    let solido = fase == Phase::Solid;
    let queimando = p.sinais[k].contains(ParticleFlags::BURNING);
    let wet = if solido {
        let m = p.umidade[k].max(0.0);
        if mv.absorption > 1e-3 {
            (m / mv.absorption).clamp(0.0, 1.0)
        } else {
            m.clamp(0.0, 1.0)
        }
    } else {
        0.0
    };
    let burnt = if mv.produto_queima || !solido {
        0.0
    } else if queimando {
        p.dano[k].clamp(0.35, 1.0)
    } else if mv.combustivel {
        p.dano[k].clamp(0.0, 1.0)
    } else {
        0.0
    };
    let frozen = if mv.congela && t < mv.fusao {
        ((mv.fusao - t) / 4.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut c = mv.color.lerp(mv.wet, wet);
    c = c.lerp(mv.burnt, burnt);
    c = c.lerp(mv.frozen, frozen);
    let mut emissao = mv.emissive * 6.0;
    // com a chama desenhada, a fumaça quente não brilha como ela
    let brilha_quente = t > inicio_incandescencia && !(mv.com_chama && fase == Phase::Gas);
    if queimando && mv.carboniza && solido {
        let d = p.dano[k].clamp(0.0, 1.0);
        (c, emissao) = carvao(c, d, k);
    } else if brilha_quente {
        let g = ((t - inicio_incandescencia) / 900.0).clamp(0.0, 1.0);
        c = c.lerp(incandescencia(t), (g * 1.5).min(1.0));
        emissao = emissao.max(g * 1.5 + g * g * 7.0);
    }
    if queimando && !(mv.carboniza && solido) {
        let (tinge, brilha) = if mv.com_chama {
            (0.35, 0.7)
        } else {
            (0.55, 3.0)
        };
        c = c.lerp(Vec3::new(1.0, 0.42, 0.08), tinge);
        emissao = if mv.com_chama {
            brilha
        } else {
            emissao.max(brilha)
        };
    }
    let mut opacidade = if solido { 1.0 } else { mv.opacity.max(0.02) };
    let mut raio = p.raio[k] * (1.0 - 0.45 * burnt);
    if mv.com_chama && fase == Phase::Gas {
        // perto do fogo claro as bolas pequenas viram pontos: maiores e mais ralas, elas se juntam
        opacidade *= 0.3;
        raio = 3.0
            * if mv.fumaca_branca {
                raio.max(0.05)
            } else {
                raio
            };
    }
    let highlight = match destaque.get(k).copied().unwrap_or(0) {
        1 => Highlight::Sobre,
        2 => Highlight::Selecionado,
        _ => Highlight::Nenhum,
    };
    RenderParticle {
        position: p.pos[k],
        // o que queima encolhe antes de virar cinza
        radius: raio,
        color: [c.x, c.y, c.z, 1.0],
        material: VisualMaterial {
            roughness: mv.roughness,
            emission: emissao.min(16.0),
            opacity: opacidade,
            state_tinted: true,
        },
        state: MaterialState { wet, burnt, frozen },
        kind,
        highlight,
        velocidade: p.vel[k],
    }
}

/// Monta a entrada do renderer a partir do par de quadros publicado (`EngineHandle::quadro`):
/// não toca no mundo nem espera o passo. Interpola por [`ExtractOptions::alpha`] ou, sem ele, pelo
/// andamento do par.
pub fn extract_quadro(
    par: &QuadroPar,
    opts: &ExtractOptions<'_>,
    cache: &mut ExtractCache,
) -> RenderScene {
    let mut cena = cache.reserva.take().unwrap_or_default();
    extract_quadro_into(par, opts, cache, &mut cena);
    cena
}

/// Atalho para ferramentas sem janela: publica o estado do mundo num quadro próprio e extrai dele,
/// esperando o que normalmente ficaria pronto depois.
pub fn extract_scene<G: SceneGame>(
    world: &World<G>,
    opts: &ExtractOptions<'_>,
    cache: &mut ExtractCache,
) -> RenderScene {
    let mut cena = cache.reserva.take().unwrap_or_default();
    extract_into(world, opts, cache, &mut cena);
    cena
}

/// Como [`extract_scene`], escrevendo numa cena existente (os vetores dela são reaproveitados).
pub fn extract_into<G: SceneGame>(
    world: &World<G>,
    opts: &ExtractOptions<'_>,
    cache: &mut ExtractCache,
    cena: &mut RenderScene,
) {
    cache
        .publicador
        .vitrine()
        .definir_depuracao(depuracao_para(opts.debug_view));
    cache.sync_interpolation(world);
    let par = cache.par.clone();
    let opts = ExtractOptions {
        // sem pedido de interpolação, o estado atual
        alpha: Some(opts.alpha.unwrap_or(1.0)),
        esperar: true,
        ..opts.clone()
    };
    extract_quadro_into(&par, &opts, cache, cena);
}

/// Dados de depuração que uma visualização precisa no quadro
/// (`EngineHandle::depurar_quadro`).
pub fn depuracao_para(view: DebugView) -> world::quadro::OpcoesDepuracao {
    world::quadro::OpcoesDepuracao {
        restricoes: view == DebugView::Tensao,
        regioes: view == DebugView::Lod,
    }
}

/// Posições dos dois passos que já estão na placa; `None` se faltar alguma (passo na CPU).
fn posicoes_do_par(par: &QuadroPar, alpha: f32) -> Option<PosicoesCena> {
    // falso = a placa já reaproveitou uma das posições: valem as da CPU
    if !par.na_placa {
        return None;
    }
    let atual = par.atual.posicoes_gpu.as_ref()?.dado.as_ref().clone();
    let anterior = if alpha != 1.0 {
        par.anterior.posicoes_gpu.as_ref()?.dado.as_ref().clone()
    } else {
        atual.clone()
    };
    Some(PosicoesCena {
        anterior,
        atual,
        alpha,
    })
}

/// Índice da partícula para o shader. Quem o par decidiu não interpolar (nasceu, trocou de dono,
/// saltou) leva [`SEM_INTERPOLAR`], para a GPU decidir igual à CPU.
fn indice_no_solver(i: u32, desenhada: Vec3, antes: &[Vec3], agora: &[Vec3]) -> u32 {
    let p = agora[i as usize];
    if desenhada == p && antes.get(i as usize) != Some(&p) {
        i | SEM_INTERPOLAR
    } else {
        i
    }
}

/// Como [`extract_quadro`], escrevendo numa cena existente.
pub fn extract_quadro_into(
    par: &QuadroPar,
    opts: &ExtractOptions<'_>,
    cache: &mut ExtractCache,
    cena: &mut RenderScene,
) {
    let t0 = Instant::now();
    crate::tarefas::tapar(opts.tapado);
    let mut stats = ExtractStats::default();
    let q = &*par.atual;
    let p = &q.particulas;
    let n = p.len();
    let alpha = if par.interpolavel() {
        opts.alpha.unwrap_or_else(|| par.alpha()).clamp(0.0, 1.5)
    } else {
        1.0
    };
    cache.clima.atualizar(q, opts.camera_position, alpha);
    cena.molhado = opts
        .camera_position
        .and_then(|p| cache.clima.molhado(p))
        .map(Arc::new);
    let chave_mats = (
        q.materiais.revisao,
        opts.material_colors_srgb,
        opts.chamas != ModoChamas::Desligadas,
    );
    if cache.mats_chave != Some(chave_mats) {
        material_table(&q.materiais, opts.material_colors_srgb, &mut cache.mats);
        cache
            .mats
            .iter_mut()
            .for_each(|m| m.com_chama = chave_mats.2);
        cache.acab.clear();
        cache.acab.extend(
            q.materiais
                .defs()
                .iter()
                .map(|d| Finish::for_material(&d.name)),
        );
        cache.mats_chave = Some(chave_mats);
    }

    // destaques por entidade (filhas incluídas)
    let destacadas = hibridas::destaques(q, opts);
    cache.destaque.clear();
    if !destacadas.is_empty() {
        cache.destaque.resize(n, 0);
        for (id, h) in &destacadas {
            let Some((_, s)) = q.entidade(id) else {
                continue;
            };
            for &i in s.particulas.de(&q.indices) {
                if let Some(d) = cache.destaque.get_mut(i as usize) {
                    *d = (*h).code();
                }
            }
        }
    }

    // partículas visíveis
    cache.indices.clear();
    for (i, f) in p.sinais.iter().enumerate() {
        if f.contains(ParticleFlags::DEAD) {
            continue;
        }
        if f.contains(ParticleFlags::NO_COLLIDE) && !opts.include_no_collide {
            stats.skipped += 1;
            continue;
        }
        cache.indices.push(i as u32);
    }
    {
        let (mats, destaque) = (&cache.mats, &cache.destaque);
        let (indices, saida) = (&cache.indices, &mut cena.particles);
        let inicio = opts.incandescence_start_c;
        crate::tarefas::no_quadro(|| {
            indices
                .par_iter()
                .with_min_len(1024)
                .map(|&i| {
                    let mut rp = particula(p, mats, destaque, inicio, i as usize);
                    if alpha != 1.0 {
                        rp.position = par.particula(i, alpha);
                    }
                    rp
                })
                .collect_into_vec(saida);
        });
    }
    cena.indices_sim.clear();
    cena.sessao = q.sessao;
    cena.memoria = q.memoria.clone();
    cena.posicoes = posicoes_do_par(par, alpha);
    if cena.posicoes.is_some() && alpha != 1.0 {
        let (antes, agora) = (&par.anterior.particulas.pos, &p.pos);
        cena.indices_sim.extend(
            cache
                .indices
                .iter()
                .zip(&cena.particles)
                .map(|(&i, rp)| indice_no_solver(i, rp.position, antes, agora)),
        );
    } else {
        cena.indices_sim.extend_from_slice(&cache.indices);
    }
    stats.interpolated = alpha != 1.0;
    stats.particles = cena.particles.len();
    if opts.outside_active_area && q.dim == Dim::D3 && !opts.debug_view.is_heatmap() {
        stats.reduced_particles =
            particulas_reduzidas(q, opts, &cache.mats, alpha, &mut cena.particles);
    }
    if opts.cloud_sprites && !opts.debug_view.is_heatmap() {
        let (aqui, fechado) = (cache.clima.na_camera())
            .map_or((0.0, 0.0), |c| (c.chuva, c.nuvens.max(c.chuva_ceu * 0.9)));
        nuvens_locais(q, &cache.clima, (aqui, fechado), &mut cena.particles);
    }
    stats.particles_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // sobreposições de depuração
    let t1 = Instant::now();
    preencher_depuracao(q, opts, cache, cena, &mut stats);
    stats.overlays_ms = t1.elapsed().as_secs_f64() * 1000.0;

    // geometria estática
    let t2 = Instant::now();
    cena.dim = q.dim;
    if opts.static_geometry {
        let chave = estatico::static_key(q, opts.material_colors_srgb);
        if cache.static_key != Some(chave) {
            if q.dim == Dim::D3 {
                // o terreno anterior vale até o novo chegar
                let (copia, mats) = (par.atual.clone(), cache.mats.clone());
                cache
                    .oficina_terreno
                    .pedir_na_vez(Vez::Chao, 0, chave, move || {
                        let malha = estatico::build_mesh(&copia, &mats);
                        let longe = paisagem::horizonte(&malha, &copia);
                        (malha, longe)
                    });
                for (_, sig, (malha, longe)) in cache.oficina_terreno.colher(opts.esperar) {
                    stats.static_rebuilt = true;
                    cache.static_key = Some(sig);
                    cache.horizonte = longe.map(Arc::new);
                    cache.terrain = (!malha.indices.is_empty()).then(|| Arc::new(malha));
                }
                cache.static_lines.clear();
            } else {
                stats.static_rebuilt = true;
                cache.static_key = Some(chave);
                cache.horizonte = None;
                let cheio = estatico::build_fill_2d(q, &cache.mats);
                cache.terrain = (!cheio.indices.is_empty()).then(|| Arc::new(cheio));
                cache.static_lines = estatico::build_lines_2d(q, &cache.mats);
            }
        }
        cena.terrain = cache.terrain.clone();
        cena.horizonte = cache.horizonte.clone().filter(|_| opts.horizonte);
        cena.overlays.lines.extend_from_slice(&cache.static_lines);
    } else {
        cena.terrain = None;
        cena.horizonte = None;
    }
    stats.static_triangles = cena.terrain.as_ref().map_or(0, |t| t.indices.len() / 3);
    stats.static_ms = t2.elapsed().as_secs_f64() * 1000.0;

    cena.surfaces.clear();
    cena.reconstruct_liquids = opts.reconstruct_liquids;
    cena.solidos = crate::scene::Solidos {
        lista: q.terreno.dado.clone(),
        revisao: q.chao,
    };
    // água que dorme fora da simulação: a mesma cor da que está em partículas
    cena.liquid_style = q
        .materiais
        .defs()
        .iter()
        .position(|d| d.name == "agua")
        .and_then(|i| cache.mats.get(i))
        .map_or_else(crate::scene::SurfaceStyle::default, |m| {
            let (tint, absorption) = crate::scene::volume_do_liquido(m.color, m.opacity);
            crate::scene::SurfaceStyle::Liquido { tint, absorption }
        });
    cena.environment = ambiente_do_quadro(q, opts, &cache.clima, alpha);
    cena.post = opts.post;
    hibridas::extrair(par, alpha, opts, &mut cache.acervo, &destacadas, cena);
    if opts.chamas != ModoChamas::Desligadas && !opts.debug_view.is_heatmap() {
        cache.chamas.quadro(
            par,
            alpha,
            opts.camera_position,
            opts.chamas == ModoChamas::Completas,
            &mut cena.chamas,
            &mut cena.luzes,
        );
        chamas::esconder_na_chama(&cena.chamas, &mut cena.particles);
    } else {
        cena.chamas.clear();
    }
    if q.dim == Dim::D3 {
        cache
            .marcas
            .quadro(par, alpha, opts.sangue, &mut cena.marcas);
    } else {
        cena.marcas.clear();
    }
    if opts.static_geometry && q.dim == Dim::D3 && !paisagem::tem_mapa(q) {
        // depende das caixas dos modelos, que acabam de ser conferidas
        let c = &cache.acervo.coplanares;
        let aguas = malhas::fora::caixas_das_aguas(q);
        let mut das_aguas = c.chave;
        for v in aguas.iter().flat_map(|b| [b.min, b.max]) {
            v.to_array()
                .iter()
                .for_each(|x| malhas::fnv(&mut das_aguas, x.to_bits().into()));
        }
        let chave = Some((cache.static_key, das_aguas));
        if cache.planicie_chave != chave {
            let refaz = cache.planicie_chave.map(|k| k.0) != Some(cache.static_key);
            cache.planicie_chave = chave;
            // um objeto que para ou volta a andar quase nunca muda o contorno da cena
            let paradas = [&c.caixas[..], &aguas].concat();
            let medidas = paisagem::medidas_da_planicie(q, &paradas);
            if refaz || cache.horizonte.is_none() || cache.planicie_medidas != medidas {
                cache.planicie_medidas = medidas;
                let cor = estatico::cor_do_chao(q, &cache.mats);
                cache.horizonte = medidas.map(|m| Arc::new(paisagem::malha_da_planicie(q, cor, m)));
            }
        }
        cena.horizonte = cache.horizonte.clone().filter(|_| opts.horizonte);
    }
    let pedido = malhas::Pedido::de(opts);
    crate::tarefas::no_quadro(|| malhas::extrair(par, alpha, &pedido, cache, cena));
    // areia seca que cai: depois das partículas do solver, que têm índice
    if !opts.debug_view.is_heatmap() {
        cena.particles.extend_from_slice(cache.malhas.farelo());
        if opts.chamas != ModoChamas::Desligadas {
            cache.chamas.vapor(q.tempo_s, &mut cena.particles);
        }
    }
    if let (Some(camera), Dim::D3, false) =
        (opts.camera_position, q.dim, opts.debug_view.is_heatmap())
        && opts.static_geometry
    {
        let mats = q.materiais.clone();
        let visuais = &cache.mats;
        let chave = q.chao ^ q.materiais.revisao.rotate_left(20);
        // cada casa que chega refaz a grama em volta: toda de uma vez, só quando o resto já chegou
        let antes = cache.faltam.agora;
        let toda = opts.tapado && antes.total > 0 && antes.o_que >= OQueFalta::Grama;
        let chao_de = |i: usize| {
            q.terreno.get(i).map_or((0.0, [0.0; 4]), |c| {
                (
                    paisagem::cobertura_do_material(mats.name(c.material)),
                    estatico::camada(visuais, c.material).color,
                )
            })
        };
        if opts.vegetacao == Vegetacao::Simples {
            cache.grama.extrair(
                q,
                chave,
                chao_de,
                camera,
                opts.grama,
                opts.grama_alcance,
                opts.esperar,
                toda,
                cena,
            );
        } else {
            let pressa = (opts.esperar, toda);
            // esta chave também muda com as pinturas
            let chave = cache.static_key.unwrap_or(chave);
            (cache.gramado).extrair(q, chave, chao_de, camera, opts.vegetacao, pressa, cena);
        }
    }
    stats.total_ms = t0.elapsed().as_secs_f64() * 1000.0;
    if !opts.esperar && stats.total_ms > 25.0 {
        tracing::warn!(
            "engasgo na leitura do mundo: {:.0} ms (partículas {:.0}, depuração {:.0}, terreno {:.0}, malhas e modelos {:.0})",
            stats.total_ms,
            stats.particles_ms,
            stats.overlays_ms,
            stats.static_ms,
            stats.total_ms - stats.particles_ms - stats.overlays_ms - stats.static_ms
        );
    }
    cache.contar_pendencias();
    cache.stats = stats;
}

/// Partículas dos `Sim` das regiões reduzidas (material solto e corpos que se mexem) até
/// [`DIST_REDUZIDAS`] da câmera, das regiões mais perto para as mais longe, no máximo
/// [`PARTICULAS_REDUZIDAS_MAX`]. Devolve quantas entraram.
fn particulas_reduzidas(
    q: &QuadroMundo,
    opts: &ExtractOptions<'_>,
    mats: &[MatVisual],
    alpha: f32,
    out: &mut Vec<RenderParticle>,
) -> usize {
    let mut regioes: Vec<(f32, &RegiaoReduzida)> = q
        .reduzidas
        .iter()
        .map(|r| {
            let d = opts.camera_position.map_or(0.0, |p| p.distance(r.centro));
            (d, r)
        })
        .filter(|(d, _)| *d <= DIST_REDUZIDAS)
        .collect();
    regioes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut n = 0;
    'regioes: for (_, r) in regioes {
        let p = &*r.particulas;
        for (i, f) in p.sinais.iter().enumerate() {
            if f.contains(ParticleFlags::DEAD)
                || (f.contains(ParticleFlags::NO_COLLIDE) && !opts.include_no_collide)
            {
                continue;
            }
            if n >= PARTICULAS_REDUZIDAS_MAX {
                break 'regioes;
            }
            let mut rp = particula(p, mats, &[], opts.incandescence_start_c, i);
            rp.position = r.posicao(i, alpha);
            out.push(rp);
            n += 1;
        }
    }
    n
}

/// Bolas de uma nuvem e colunas do véu de chuva dela.
const BOLAS_DA_NUVEM: usize = 240;
const COLUNAS_DO_VEU: usize = 6;

/// Nuvens locais do clima: bolas de gás do tamanho que cobre a área, com a base reta e escura e o topo em
/// tufos claros, e, quando chove, um véu de colunas até o chão, que de longe parece névoa e de perto são faixas
/// que descem. As posições saem de um sorteio fixo pelo id da nuvem. Perto da câmera cada bola se abre sozinha
/// (`fs_gas`).
fn nuvens_locais(
    q: &QuadroMundo,
    clima: &clima::ClimaDaTela,
    (chuva_aqui, fechado): (f32, f32),
    out: &mut Vec<RenderParticle>,
) {
    for (k, nuvem) in q.clima.nuvens.iter().enumerate() {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in nuvem.id.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        let mut sorteio = move || {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            (h >> 40) as f32 / (1u64 << 24) as f32
        };
        let (umidade, chove) = (nuvem.umidade, clima.nuvem(k));
        let meia = nuvem.meia_area.max(Vec2::splat(0.5));
        // a grande é vista de longe: mais alta, e a névoa do lugar daria a ela a cor do horizonte. Debaixo do céu
        // fechado ela é parte dele
        let coberto = chuva_aqui.max(((fechado - 0.55) / 0.35).clamp(0.0, 1.0));
        let tamanho = ((meia.min_element() - 10.0) / 50.0).clamp(0.0, 1.0);
        let grande = tamanho * (1.0 - coberto);
        let altura = (meia.min_element() * (0.6 + 0.15 * tamanho)).clamp(1.0, 90.0);
        let nevoa = 1.0 - 0.65 * grande;
        let raio = (4.0 * meia.x * meia.y / BOLAS_DA_NUVEM as f32).sqrt() * 1.15;
        let tufos: [(Vec2, f32); 6] = std::array::from_fn(|_| {
            let c = Vec2::new(sorteio(), sorteio()) * 1.3 - Vec2::splat(0.65);
            (c, 0.45 + 0.55 * sorteio())
        });
        // de baixo de um céu fechado o sol não bate nela: escurece junto com ele, e um pouco mais
        let luz = 1.0 - 0.55 * coberto;
        let (base, topo) = (
            (0.62 - 0.22 * umidade - 0.16 * chove) * (1.0 - 0.35 * grande) * luz,
            (1.0 - 0.12 * umidade) * luz,
        );
        for _ in 0..BOLAS_DA_NUVEM {
            let (r, a) = (sorteio().sqrt(), sorteio() * std::f32::consts::TAU);
            let p = Vec2::from_angle(a) * r;
            let beira = 1.0 - r * r;
            let tufo = tufos.iter().fold(0.3f32, |m, (c, t)| {
                m.max(t * (1.0 - p.distance_squared(*c) / 0.35))
            });
            let sobe = sorteio() * tufo * beira.sqrt();
            // no alto da grande, tufos menores: o contorno sai com gomos
            let miudo = 1.0 - 0.6 * grande * sobe.min(1.0);
            let raio = raio * (0.65 + 0.5 * sorteio()) * (0.6 + 0.4 * beira) * miudo;
            let c = base + (topo - base) * (sobe * 1.3).min(1.0);
            let mut b = RenderParticle::new(
                Vec3::new(
                    nuvem.centro.x + p.x * meia.x,
                    nuvem.altitude + raio * 0.5 + sobe * altura,
                    nuvem.centro.y + p.y * meia.y,
                ),
                raio,
                [c * 0.97, c, c * 1.05, nevoa],
                ParticleKind::Gas,
            );
            let cheia = (0.3 + 0.35 * umidade) * (0.45 + 0.55 * beira);
            b.material.opacity = cheia + (1.0 - cheia) * 0.6 * grande;
            out.push(b);
        }
        // dentro da chuva quem aparece são as gotas em volta da câmera
        let forca = chove * (1.0 - 0.7 * chuva_aqui);
        if forca < 0.01 {
            continue;
        }
        let alto = nuvem.altitude + raio;
        let centro = Vec3::new(nuvem.centro.x, nuvem.altitude, nuvem.centro.y);
        let chao = q
            .chao_abaixo(centro, 400.0)
            .unwrap_or(nuvem.altitude - 20.0);
        // passa do chão: o terreno em volta pode ser mais baixo, e o que sobra fica escondido
        let baixo = chao - meia.min_element() * 0.4 - 1.0;
        let lado = meia * 1.7 / COLUNAS_DO_VEU as f32;
        let veu = luz * (1.0 - 0.55 * grande);
        for i in 0..COLUNAS_DO_VEU * COLUNAS_DO_VEU {
            let casa = Vec2::new((i % COLUNAS_DO_VEU) as f32, (i / COLUNAS_DO_VEU) as f32);
            let p = (casa + Vec2::new(sorteio(), sorteio())) * lado - meia * 0.85;
            let beira = 1.0 - (p / meia).length_squared();
            if beira <= 0.0 {
                continue;
            }
            let mut v = RenderParticle::new(
                Vec3::new(
                    nuvem.centro.x + p.x,
                    (alto + baixo) * 0.5,
                    nuvem.centro.y + p.y,
                ),
                lado.max_element() * 0.8,
                [0.40 * veu, 0.43 * veu, 0.48 * veu, 1.0],
                ParticleKind::Coluna,
            );
            v.velocidade.y = ((alto - baixo) * 0.5).max(0.5);
            v.material.opacity = 0.11 * (1.0 + 5.0 * grande) * forca * beira.sqrt();
            out.push(v);
        }
    }
}

/// Ambiente do quadro: relógio, latitude da cena e clima. O tempo de animação acompanha a
/// interpolação (nuvens, chuva e ondas não andam aos saltos), e o clima vem da grade amaciada da vista.
fn ambiente_do_quadro(
    q: &QuadroMundo,
    opts: &ExtractOptions<'_>,
    tela: &clima::ClimaDaTela,
    alpha: f32,
) -> Environment {
    let amostra = match (opts.climate, opts.camera_position) {
        (ClimateSampling::PertoDaCamera, Some(p)) => q.clima.amostra(p),
        _ => q.clima.media(),
    };
    let clock = &q.relogio;
    let dias = clock.dias_por_ano.max(1.0);
    let perto = match (opts.climate, opts.camera_position) {
        (ClimateSampling::PertoDaCamera, Some(_)) => tela.na_camera(),
        _ => None,
    };
    // sem grade ou sem câmera, a média do mundo
    let na_tela = perto.unwrap_or_else(|| {
        let chuva = (amostra.precipitacao / clima::CHUVA_CHEIA).clamp(0.0, 1.0);
        clima::NaTela {
            chuva,
            chuva_ceu: chuva,
            nuvens: amostra.nuvens.clamp(0.0, 1.0),
            umidade: amostra.umidade_relativa.clamp(0.0, 1.0),
        }
    });
    let fog =
        (((na_tela.umidade - 0.8) / 0.2).clamp(0.0, 1.0) * 0.6 + na_tela.chuva_ceu * 0.3 + 0.05)
            .min(1.0);
    Environment {
        time_of_day: clock.hour_of_day() as f32,
        day_of_year: (clock.day_of_year() * 365.0 / dias) as f32,
        latitude_deg: q.latitude,
        cloud_cover: na_tela.nuvens.max(na_tela.chuva_ceu * 0.9),
        rain: na_tela.chuva,
        rain_sky: na_tela.chuva_ceu,
        fog,
        sky_color: None,
        wind: tela.vento(),
        deriva: tela.deriva(),
        time_s: (q.tempo_s - f64::from(q.dt) * f64::from(1.0 - alpha)) as f32,
    }
}

fn reaproveitar(o: &mut Option<ScalarOverlay>) -> Vec<f32> {
    o.take().map(|s| s.values).unwrap_or_default()
}

fn preencher_depuracao(
    q: &QuadroMundo,
    opts: &ExtractOptions<'_>,
    cache: &mut ExtractCache,
    cena: &mut RenderScene,
    stats: &mut ExtractStats,
) {
    let p = &q.particulas;
    let ov = &mut cena.overlays;
    let mut temp = reaproveitar(&mut ov.temperature);
    let mut umid = reaproveitar(&mut ov.moisture);
    let mut tens = reaproveitar(&mut ov.stress);
    ov.wind.clear();
    ov.lod_regions.clear();
    ov.constraints.clear();
    ov.lines.clear();
    match opts.debug_view {
        DebugView::Temperatura => {
            cache
                .indices
                .par_iter()
                .map(|&i| p.temperatura[i as usize])
                .collect_into_vec(&mut temp);
            ov.temperature = Some(ScalarOverlay::new(
                temp,
                opts.temperature_range,
                ColorMap::Turbo,
            ));
        }
        DebugView::Umidade => {
            cache
                .indices
                .par_iter()
                .map(|&i| p.umidade[i as usize])
                .collect_into_vec(&mut umid);
            ov.moisture = Some(ScalarOverlay::new(umid, (0.0, 1.0), ColorMap::Azul));
        }
        DebugView::Tensao => {
            cache.tensao.clear();
            cache.tensao.resize(p.len(), 0.0);
            for c in &q.restricoes {
                if !p.viva(c.a) || !p.viva(c.b) {
                    continue;
                }
                let (a, b) = (p.pos[c.a as usize], p.pos[c.b as usize]);
                let s = c.deformacao;
                let (ia, ib) = (c.a as usize, c.b as usize);
                cache.tensao[ia] = cache.tensao[ia].max(s);
                cache.tensao[ib] = cache.tensao[ib].max(s);
                if ov.constraints.len() < opts.max_constraint_lines {
                    ov.constraints.push(ConstraintLine { a, b, tension: s });
                }
            }
            let t = &cache.tensao;
            cache
                .indices
                .par_iter()
                .map(|&i| t[i as usize])
                .collect_into_vec(&mut tens);
            ov.stress = Some(ScalarOverlay::new(tens, opts.strain_range, ColorMap::Turbo));
            ov.tension_range = opts.strain_range;
            ov.tension_colormap = ColorMap::Turbo;
            stats.constraint_lines = ov.constraints.len();
        }
        DebugView::Vento => vetores_de_vento(q, opts, &mut ov.wind),
        DebugView::Lod => {
            if let Some(fonte) = opts.lod {
                fonte.lod_regions(&mut ov.lod_regions);
                ov.lod_max_level = fonte.max_lod_level();
            } else {
                ov.lod_regions.extend(q.regioes.iter().map(|r| LodRegion {
                    bounds: r.caixa,
                    level: r.nivel as u8,
                }));
                ov.lod_max_level = 3;
            }
        }
        DebugView::Nenhuma => {}
    }
}

/// Vetores de vento do clima numa grade em volta da câmera, à altura pedida sobre o chão.
fn vetores_de_vento(q: &QuadroMundo, opts: &ExtractOptions<'_>, out: &mut Vec<WindVector>) {
    let g = opts.wind_grid;
    let n = g.samples.clamp(1, 64) as i32;
    let base = opts
        .camera_position
        .unwrap_or_else(|| q.limites.map(|b| b.center()).unwrap_or(Vec3::ZERO));
    let frente = opts
        .camera_forward
        .map(|f| Vec3::new(f.x, 0.0, f.z).normalize_or_zero())
        .unwrap_or(Vec3::ZERO);
    let centro = base + frente * (n as f32 * g.spacing * 0.4);
    let topo = q
        .limites
        .map(|b| b.max.y)
        .unwrap_or(centro.y + 50.0)
        .max(centro.y + 5.0);
    let d2 = q.dim == Dim::D2;
    let meio = (n - 1) as f32 * 0.5;
    for a in 0..n {
        for b in 0..n {
            let x = centro.x + (a as f32 - meio) * g.spacing;
            let (z, y) = if d2 {
                // 2D: grade no plano XY
                (q.plano_z, centro.y + (b as f32 - meio) * g.spacing)
            } else {
                let z = centro.z + (b as f32 - meio) * g.spacing;
                let chao = q
                    .raio(
                        Vec3::new(x, topo, z),
                        Vec3::NEG_Y,
                        topo - centro.y + 200.0,
                        sim_core::BodyId::NONE,
                    )
                    .map(|h| h.point.y)
                    .unwrap_or(0.0);
                (z, chao + g.height)
            };
            let ponto = Vec3::new(x, y, z);
            let v = q.clima.amostra(ponto).vento;
            if v.is_finite() {
                out.push(WindVector {
                    origin: ponto,
                    velocity: v,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quem_salta_vai_sem_interpolar() {
        let antes = [Vec3::ZERO, Vec3::ZERO, Vec3::ONE];
        let agora = [Vec3::X, Vec3::X * 90.0, Vec3::ONE, Vec3::Y];
        let f = |i: u32, p| indice_no_solver(i, p, &antes, &agora);
        assert_eq!(f(0, Vec3::X * 0.5), 0);
        assert_eq!(f(1, agora[1]), 1 | SEM_INTERPOLAR);
        // parada: tanto faz, interpola
        assert_eq!(f(2, Vec3::ONE), 2);
        // nasceu agora
        assert_eq!(f(3, Vec3::Y), 3 | SEM_INTERPOLAR);
    }
}
