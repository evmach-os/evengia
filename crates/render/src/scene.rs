//! Entrada do renderer: tudo o que um quadro precisa, em tipos próprios do `render`.
//!
//! O renderer só lê esta estrutura; quem a monta (extração `World` → [`RenderScene`]) decide
//! cores, materiais visuais e sobreposições a partir do estado da simulação.

use crate::debug::DebugOverlays;
use crate::hibridos::{EmissorCena, IconeCena, LuzCena, ModeloCena, SolCena, SpriteCena};
use crate::terrain::TerrainMesh;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec2, Vec3};
use sim_core::Aabb;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use sim_core::Dim;

/// Tipo visual de partícula (decide o desenho).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ParticleKind {
    /// Sólido: esfera opaca lisa.
    #[default]
    Solido,
    /// Líquido: entra na reconstrução de superfície (3D) ou vira esfera com aparência de água.
    Liquido,
    /// Gás (fumaça, vapor, névoa): sprite volumétrico suave com mistura alfa.
    Gas,
    /// Granular (areia, terra, cascalho): esfera opaca com variação de cor por grão.
    Granular,
    /// Granular que escoa (lama, areia encharcada): entra na mesma superfície dos líquidos, com a
    /// cor do material e quase opaco.
    LiquidoDenso,
    /// Coluna de gás em pé (véu de chuva sob a nuvem): sprite que não gira, com o raio na meia largura e
    /// `velocidade.y` na meia altura, m.
    Coluna,
}

impl ParticleKind {
    /// Código usado na GPU.
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Solido => 0,
            Self::Liquido => 1,
            Self::Gas => 2,
            Self::Granular => 3,
            Self::LiquidoDenso => 4,
            Self::Coluna => 5,
        }
    }

    /// Faz parte da superfície dos líquidos.
    pub fn e_liquido(self) -> bool {
        matches!(self, Self::Liquido | Self::LiquidoDenso)
    }
}

/// Destaque de seleção no editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Highlight {
    /// Sem destaque.
    #[default]
    Nenhum,
    /// Cursor por cima (contorno claro).
    Sobre,
    /// Selecionada (contorno laranja brilhante).
    Selecionado,
}

impl Highlight {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Nenhum => 0,
            Self::Sobre => 1,
            Self::Selecionado => 2,
        }
    }
}

/// Material visual (aparência), independente do material físico.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualMaterial {
    /// Rugosidade, 0 (espelho) a 1 (fosco).
    pub roughness: f32,
    /// Emissão (multiplica a cor base; > 1 alimenta o bloom), 0..16.
    pub emission: f32,
    /// Opacidade, 0..1. Em sólidos e granulares vira transparência pontilhada; em gases é a
    /// densidade do sprite.
    pub opacity: f32,
    /// A cor base já inclui o estado (molhado, queimado, congelado), ex.: vinda das cores por
    /// estado do material. O shader então só ajusta rugosidade e brilho pelo estado.
    pub state_tinted: bool,
}

impl Default for VisualMaterial {
    fn default() -> Self {
        Self {
            roughness: 0.7,
            emission: 0.0,
            opacity: 1.0,
            state_tinted: false,
        }
    }
}

/// Estado do material que muda a aparência, cada um de 0 a 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialState {
    /// Molhado: escurece a cor e deixa a superfície lisa e brilhante.
    pub wet: f32,
    /// Queimado: puxa a cor para o carvão e aumenta a rugosidade.
    pub burnt: f32,
    /// Congelado: clareia para gelo azulado e deixa a superfície lisa.
    pub frozen: f32,
}

/// Partícula a desenhar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderParticle {
    /// Posição, m.
    pub position: Vec3,
    /// Raio, m.
    pub radius: f32,
    /// Cor base linear RGBA.
    pub color: [f32; 4],
    /// Material visual.
    pub material: VisualMaterial,
    /// Estado (molhado, queimado, congelado).
    pub state: MaterialState,
    /// Tipo visual.
    pub kind: ParticleKind,
    /// Destaque de seleção.
    pub highlight: Highlight,
    /// Velocidade, m/s (líquido que corre vira fio).
    pub velocidade: Vec3,
}

impl RenderParticle {
    /// Partícula com material e estado padrão.
    pub fn new(position: Vec3, radius: f32, color: [f32; 4], kind: ParticleKind) -> Self {
        Self {
            position,
            radius,
            color,
            material: VisualMaterial::default(),
            state: MaterialState::default(),
            kind,
            highlight: Highlight::Nenhum,
            velocidade: Vec3::ZERO,
        }
    }
}

/// Vértice de malha de superfície.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct SurfaceVertex {
    /// Posição, m.
    pub position: [f32; 3],
    /// Normal unitária (para fora do volume).
    pub normal: [f32; 3],
}

/// Sólidos parados em volta dos líquidos e do material solto: a superfície encosta neles.
#[derive(Clone, Debug, Default)]
pub struct Solidos {
    /// Colisores do quadro (terreno, caixas, peças dos modelos parados).
    pub lista: Arc<Vec<sim_core::StaticCollider>>,
    /// Muda com a lista.
    pub revisao: u64,
}

/// Aparência de uma malha de superfície.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SurfaceStyle {
    /// Água (ou outro líquido): Fresnel, reflexo do céu, transparência por espessura.
    Liquido {
        /// Cor linear do volume do líquido (absorção colorida).
        tint: [f32; 3],
        /// Coeficiente de absorção, 1/m (maior = mais opaco).
        absorption: f32,
    },
    /// Superfície opaca (ex.: casca de um corpo reconstruída das partículas).
    Opaco {
        /// Cor base linear RGBA.
        color: [f32; 4],
        /// Material visual.
        material: VisualMaterial,
        /// Estado.
        state: MaterialState,
    },
}

impl Default for SurfaceStyle {
    fn default() -> Self {
        Self::Liquido {
            tint: [0.02, 0.11, 0.13],
            absorption: 1.6,
        }
    }
}

/// Espessura de líquido em que a opacidade do material vale, m.
const ESPESSURA_DA_OPACIDADE: f32 = 0.5;

/// Quanto um líquido é denso (lama, lava, leite), 0..1: só a opacidade do material decide.
pub fn turbidez(opacidade: f32) -> f32 {
    ((opacidade - 0.8) / 0.15).clamp(0.0, 1.0)
}

/// Volume de um líquido pela aparência do material: cor linear que ele devolve e absorção, 1/m.
/// `opacidade` = quanto do fundo some atrás de meio metro dele.
pub fn volume_do_liquido(cor: Vec3, opacidade: f32) -> ([f32; 3], f32) {
    let turvo = turbidez(opacidade);
    let absorcao = -(1.0 - opacidade.clamp(0.02, 0.9999)).ln() / ESPESSURA_DA_OPACIDADE;
    // a água devolve azul-esverdeado mesmo quando o material foi pintado de azul puro, e nunca mais
    // que um quinto da luz: o resto é o fundo e o céu
    let mut claro = cor;
    claro.z = claro.z.min(1.35 * claro.x.max(claro.y));
    let luz = claro.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    claro *= (0.2 / luz.max(1e-4)).min(1.0);
    (
        claro.lerp(cor, turvo).to_array(),
        absorcao.max(45.0 * turvo),
    )
}

/// Malha de superfície (ex.: reconstruída por marching cubes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceMesh {
    /// Vértices.
    pub vertices: Vec<SurfaceVertex>,
    /// Índices de triângulos (vazio = vértices em sequência, três por triângulo).
    pub indices: Vec<u32>,
    /// Aparência.
    pub style: SurfaceStyle,
}

impl SurfaceMesh {
    /// Quantidade de triângulos.
    pub fn triangle_count(&self) -> usize {
        if self.indices.is_empty() {
            self.vertices.len() / 3
        } else {
            self.indices.len() / 3
        }
    }
}

/// Acabamento procedural de uma malha visual: o shader desenha o padrão pela coordenada local
/// do vértice ([`VisualVertex::local`], referencial do objeto, m).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Finish {
    /// Liso (só a cor e a rugosidade).
    #[default]
    Liso,
    /// Tijolo cerâmico: variação de tom, poros e quinas gastas.
    Tijolo,
    /// Madeira aparelhada: veios ao longo do eixo X local.
    Madeira,
    /// Pedra: manchas, grãos e relevo rugoso.
    Pedra,
    /// Telha de barro: tom queimado irregular e brilho fosco.
    Telha,
    /// Pele: luz que atravessa (tom quente nas sombras), poros finos.
    Pele,
    /// Tecido: trama fina e fosca.
    Tecido,
    /// Cabelo: fios ao longo do eixo Y local.
    Cabelo,
    /// Folha: nervuras, translucidez contra o sol, duas faces.
    Folha,
    /// Casca de árvore: sulcos verticais (eixo Y local).
    Casca,
    /// Couro (calçado).
    Couro,
    /// Pelagem de animal: fios curtos.
    Pelagem,
    /// Material em grãos (areia, terra solta, cinza): grão fino que some com a distância.
    Graos,
    /// Folha de grama: balança no vento e encolhe com a distância (a coordenada local guarda o pé e a
    /// altura do ponto).
    Grama,
    /// Alvenaria: tijolo com rejunte nas bordas da face (a coordenada local guarda a distância
    /// às bordas, ver `extract::malhas`).
    Alvenaria,
}

impl Finish {
    /// Código usado na GPU (`params.w` do vértice; 0 = superfície opaca, 1 = terreno; os
    /// acabamentos das malhas visuais vão de 2 em diante e usam a cor já tingida pelo estado).
    pub fn code(self) -> f32 {
        match self {
            Self::Liso => 2.0,
            Self::Tijolo => 3.0,
            Self::Madeira => 4.0,
            Self::Pedra => 5.0,
            Self::Telha => 6.0,
            Self::Pele => 7.0,
            Self::Tecido => 8.0,
            Self::Cabelo => 9.0,
            Self::Folha => 10.0,
            Self::Casca => 11.0,
            Self::Couro => 12.0,
            Self::Pelagem => 13.0,
            Self::Alvenaria => 14.0,
            Self::Grama => 15.0,
            Self::Graos => 16.0,
        }
    }

    /// Acabamento pelo nome do material (`tijolo`, `telha`/`barro`, `pedra`/`granito`,
    /// `madeira`/`pinho`/`carvalho`/`cerne`, `casca`, `folha`/`grama`, `tecido`/`lona`,
    /// `pele`/`musculo`/`gordura`/`carne`).
    pub fn for_material(nome: &str) -> Self {
        let n = nome.to_lowercase();
        let tem = |xs: &[&str]| xs.iter().any(|x| n.contains(x));
        if tem(&["tijolo", "adobe"]) {
            Self::Tijolo
        } else if tem(&["telha", "barro", "argila", "ceramica", "cerâmica"]) {
            Self::Telha
        } else if tem(&[
            "pedra",
            "granito",
            "rocha",
            "basalto",
            "marmore",
            "mármore",
            "arenito",
            "calcario",
            "calcário",
        ]) {
            Self::Pedra
        } else if tem(&["casca"]) {
            Self::Casca
        } else if tem(&[
            "madeira",
            "pinho",
            "carvalho",
            "cerne",
            "tabua",
            "tábua",
            "bambu",
            "eucalipto",
        ]) {
            Self::Madeira
        } else if tem(&["folha", "grama", "capim"]) {
            Self::Folha
        } else if tem(&["tecido", "lona", "corda", "pano"]) {
            Self::Tecido
        } else if tem(&["pele", "musculo", "músculo", "gordura", "carne"]) {
            Self::Pele
        } else if tem(&["couro"]) {
            Self::Couro
        } else {
            Self::Liso
        }
    }
}

/// Vértice de malha visual (layout igual ao da GPU).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct VisualVertex {
    /// Posição, m.
    pub position: [f32; 3],
    /// Normal unitária (para fora).
    pub normal: [f32; 3],
    /// Coordenada do padrão procedural no referencial do objeto, m (veios, tijolos, poros).
    pub local: [f32; 3],
    /// Cor base linear RGBA.
    pub color: [f32; 4],
    /// Rugosidade, emissão, molhado e código do acabamento ([`Finish::code`]).
    pub params: [f32; 4],
    /// Queimado, congelado.
    pub state: [f32; 2],
}

impl VisualVertex {
    /// Vértice com material visual e estado.
    pub fn new(
        position: Vec3,
        normal: Vec3,
        local: Vec3,
        color: [f32; 4],
        finish: Finish,
        material: &VisualMaterial,
        state: &MaterialState,
    ) -> Self {
        Self {
            position: position.to_array(),
            normal: normal.to_array(),
            local: local.to_array(),
            color,
            params: [
                material.roughness,
                material.emission,
                state.wet,
                finish.code(),
            ],
            state: [state.burnt, state.frozen],
        }
    }
}

/// O que uma malha visual representa (estatísticas e depuração).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisualMeshKind {
    /// Corpo articulado com pele (skinning pelos ossos).
    Corpo,
    /// Peça rígida com forma registrada (tijolo, tábua, telha, tronco, galho).
    Peca,
    /// Superfície reconstruída de um grupo ou corpo sem forma registrada.
    #[default]
    Reconstruida,
    /// Folhagem (cartões de folhas).
    Folhagem,
    /// Rocha.
    Rocha,
    /// Tronco e galhos de árvore: pipeline próprio (`arvore.wgsl`), com outra leitura do vértice.
    Tronco,
    /// Copa de árvore: cartões recortados, no mesmo pipeline.
    Copa,
}

/// Ligação de um vértice com a paleta de poses do objeto: até quatro poses e os pesos (0..255).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct Juntas {
    /// Poses, contadas do início das poses do objeto.
    pub juntas: [u16; 4],
    /// Pesos; o shader normaliza a soma.
    pub pesos: [u8; 4],
}

impl Default for Juntas {
    fn default() -> Self {
        Self::uma(0)
    }
}

impl Juntas {
    /// Vértice preso a uma pose só.
    pub fn uma(k: u16) -> Self {
        Self {
            juntas: [k, 0, 0, 0],
            pesos: [255, 0, 0, 0],
        }
    }

    /// Até quatro poses com pesos quaisquer.
    pub fn novas(juntas: [u16; 4], pesos: [f32; 4]) -> Self {
        let soma: f32 = pesos.iter().map(|p| p.max(0.0)).sum();
        if soma <= 1e-8 {
            return Self::uma(juntas[0]);
        }
        Self {
            juntas,
            pesos: pesos.map(|p| (p.max(0.0) / soma * 255.0 + 0.5) as u8),
        }
    }
}

/// Pose de uma peça na GPU: matriz afim do repouso para o mundo e aparência. Uma construção é
/// uma malha só com uma pose por peça; um corpo, uma pose por osso; uma folha, uma pose.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Pose {
    /// Linhas da matriz afim 3×4.
    pub linhas: [[f32; 4]; 3],
    /// Multiplica a cor do vértice.
    pub cor: [f32; 4],
    /// Multiplica a rugosidade (nos modelos, a ordem entre faces coplanares); soma à emissão; molhado; destaque ([`Highlight`]).
    pub params: [f32; 4],
    /// Queimado, congelado, mistura (modelos com cor transparente), textura procedural
    /// ([`crate::Superficie`]).
    pub estado: [f32; 4],
}

impl Default for Pose {
    fn default() -> Self {
        Self::nova(Mat4::IDENTITY)
    }
}

impl Pose {
    /// Só a matriz, aparência do vértice.
    pub fn nova(m: Mat4) -> Self {
        let t = m.transpose();
        Self {
            linhas: [
                t.x_axis.to_array(),
                t.y_axis.to_array(),
                t.z_axis.to_array(),
            ],
            cor: [1.0; 4],
            params: [1.0, 0.0, 0.0, 0.0],
            estado: [0.0; 4],
        }
    }

    /// Rotação em torno da origem e translação.
    pub fn rigida(r: Quat, t: Vec3) -> Self {
        Self::nova(Mat4::from_rotation_translation(r, t))
    }

    /// Pose que faz a peça sumir (todos os vértices no mesmo ponto).
    pub fn escondida() -> Self {
        Self {
            linhas: [[0.0; 4]; 3],
            ..Self::default()
        }
    }

    /// Aparência da peça: a cor e a rugosidade do vértice viram multiplicadores.
    pub fn com_aparencia(
        mut self,
        cor: [f32; 4],
        material: &VisualMaterial,
        estado: &MaterialState,
        destaque: Highlight,
    ) -> Self {
        self.cor = cor;
        self.params = [
            material.roughness,
            material.emission,
            estado.wet,
            f32::from(destaque.code()),
        ];
        self.estado = [estado.burnt, estado.frozen, 0.0, 0.0];
        self
    }

    /// Leva um ponto do repouso para o mundo.
    pub fn aplicar(&self, p: Vec3) -> Vec3 {
        let v = p.extend(1.0);
        Vec3::from_array(self.linhas.map(|l| glam::Vec4::from_array(l).dot(v)))
    }
}

static PROXIMA_MALHA: AtomicU64 = AtomicU64::new(1);

/// Malha visual opaca (construção, corpo, rocha, árvore, sólido reconstruído). Não muda depois de
/// criada: a [`Self::revisao`] é única e a GPU guarda os buffers por ela, então uma malha que se
/// repete entre quadros não é reenviada.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VisualMesh {
    revisao: u64,
    limites: Option<Aabb>,
    vertices: Vec<VisualVertex>,
    juntas: Vec<Juntas>,
    indices: Vec<u32>,
    kind: VisualMeshKind,
}

impl VisualMesh {
    /// Malha nova. `juntas` vazio = tudo na primeira pose do objeto.
    pub fn nova(
        kind: VisualMeshKind,
        vertices: Vec<VisualVertex>,
        juntas: Vec<Juntas>,
        indices: Vec<u32>,
    ) -> Self {
        debug_assert!(juntas.is_empty() || juntas.len() == vertices.len());
        let mut b = Aabb::EMPTY;
        for v in &vertices {
            let p = Vec3::from_array(v.position);
            if p.is_finite() {
                b.grow(p);
            }
        }
        Self {
            revisao: PROXIMA_MALHA.fetch_add(1, Ordering::Relaxed),
            limites: (b.min.x <= b.max.x).then_some(b),
            vertices,
            juntas,
            indices,
            kind,
        }
    }

    /// Identidade do conteúdo, única no processo.
    pub fn revisao(&self) -> u64 {
        self.revisao
    }

    /// Caixa no repouso.
    pub fn limites(&self) -> Option<Aabb> {
        self.limites
    }

    /// Vértices.
    pub fn vertices(&self) -> &[VisualVertex] {
        &self.vertices
    }

    /// Ligações com as poses (vazio = tudo na primeira).
    pub fn juntas(&self) -> &[Juntas] {
        &self.juntas
    }

    /// Índices de triângulos.
    pub fn indices(&self) -> &[u32] {
        &self.indices
    }

    /// O que a malha é.
    pub fn kind(&self) -> VisualMeshKind {
        self.kind
    }
}

/// Uma malha desenhada na cena, com as poses dela em [`RenderScene::poses`].
#[derive(Clone, Debug)]
pub struct ObjetoCena {
    /// Malha.
    pub malha: Arc<VisualMesh>,
    /// Faixa das poses: `instancias` blocos de mesmo tamanho, um por instância.
    pub poses: Range<u32>,
    /// Cópias desenhadas.
    pub instancias: u32,
    /// Quantos índices da malha entram no desenho, do começo (0 = todos).
    pub indices: u32,
    /// Caixa no mundo que envolve todas as instâncias (descarte).
    pub limites: Aabb,
    /// Destaque de seleção em alguma pose.
    pub destaque: bool,
}

/// Como os sólidos e corpos aparecem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum VisualMode {
    /// Malhas: corpos com pele, peças com a forma delas, superfícies reconstruídas (padrão).
    #[default]
    Malhas,
    /// Depuração: todas as partículas como esferas (sem as malhas visuais).
    Particulas,
}

/// Quanto o vento já levou o que ele leva: a soma do vento de cada instante, no plano (x, z). O shader não pode
/// multiplicar o vento de agora pelo tempo: quando o vento mudasse, o desenho saltaria.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Deriva {
    /// Nuvens do céu, m.
    pub nuvens: Vec2,
    /// Ondas da água, em rumo do vento × segundos; dá a volta quando o ruído delas repete.
    pub ondas: Vec2,
    /// Gotas de chuva, m; dá a volta na caixa delas.
    pub chuva: Vec2,
}

/// Ambiente: hora, posição do sol e da lua, clima visível.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Environment {
    /// Hora do dia, 0..24 (12 = meio-dia solar).
    pub time_of_day: f32,
    /// Dia do ano, 1..365.
    pub day_of_year: f32,
    /// Latitude, graus (negativa no hemisfério sul).
    pub latitude_deg: f32,
    /// Cobertura de nuvens, 0..1.
    pub cloud_cover: f32,
    /// Chuva que cai em volta da câmera, 0..1.
    pub rain: f32,
    /// Chuva por perto, que já fecha o céu, 0..1. Vale a maior entre ela e [`Self::rain`].
    pub rain_sky: f32,
    /// Névoa, 0..1.
    pub fog: f32,
    /// Cor do zênite linear que substitui a calculada (ex.: céu de outro planeta).
    pub sky_color: Option<[f32; 3]>,
    /// Vento visível (deriva das nuvens, inclinação da chuva), m/s.
    pub wind: Vec3,
    /// Quanto o vento já levou cada coisa.
    pub deriva: Deriva,
    /// Tempo de animação, s (nuvens, chuva, cintilação das estrelas).
    pub time_s: f32,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            time_of_day: 12.0,
            day_of_year: 172.0,
            latitude_deg: -23.5,
            cloud_cover: 0.3,
            rain: 0.0,
            rain_sky: 0.0,
            fog: 0.1,
            sky_color: None,
            wind: Vec3::new(3.0, 0.0, 1.0),
            deriva: Deriva::default(),
            time_s: 0.0,
        }
    }
}

/// Ajustes de pós-processamento e correção de cor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostSettings {
    /// Exposição automática pela luz do ambiente (dia/noite).
    pub auto_exposure: bool,
    /// Ajuste de exposição em EV (somado à automática).
    pub exposure_ev: f32,
    /// Contraste (1 = neutro).
    pub contrast: f32,
    /// Saturação (1 = neutra).
    pub saturation: f32,
    /// Temperatura de cor: negativo esfria (azul), positivo aquece (laranja), -1..1.
    pub temperature: f32,
    /// Intensidade do bloom.
    pub bloom_intensity: f32,
    /// Limiar de luminância do bloom.
    pub bloom_threshold: f32,
    /// Multiplicador da névoa por distância e altura.
    pub fog_scale: f32,
    /// Escurecimento das bordas, 0..1.
    pub vignette: f32,
}

impl Default for PostSettings {
    fn default() -> Self {
        Self {
            auto_exposure: true,
            exposure_ev: 0.0,
            contrast: 1.05,
            saturation: 1.05,
            temperature: 0.0,
            bloom_intensity: 0.06,
            bloom_threshold: 1.2,
            fog_scale: 1.0,
            vignette: 0.15,
        }
    }
}

/// Sinal em [`RenderScene::indices_sim`]: a partícula nasceu agora, trocou de dono ou deu um salto.
pub const SEM_INTERPOLAR: u32 = 1 << 31;

/// Posições do solver no dispositivo compartilhado (`vec4`: xyz e raio, por índice do `Sim`).
#[derive(Clone, Debug)]
pub struct PosicoesCena {
    /// Passo anterior.
    pub anterior: sim_core::gpu::PosicoesGpu,
    /// Último passo.
    pub atual: sim_core::gpu::PosicoesGpu,
    /// Fração entre os dois, 0..1.
    pub alpha: f32,
}

/// Tudo o que o renderer desenha num quadro.
#[derive(Clone, Debug)]
pub struct RenderScene {
    /// 2D (plano `z = 0`, círculos chapados) ou 3D.
    pub dim: Dim,
    /// Partículas.
    pub particles: Vec<RenderParticle>,
    /// Índice no `Sim` de cada partícula, com [`SEM_INTERPOLAR`] nas que valem pelo passo atual
    /// (`u32::MAX` ou fora do vetor = não é do `Sim`).
    pub indices_sim: Vec<u32>,
    /// Muda quando o mundo é trocado ou salta de estado: o que foi montado do estado de antes não serve de base para
    /// as posições de agora.
    pub sessao: u64,
    /// Posições dos dois últimos passos já na GPU: as partículas do `Sim` são desenhadas por elas,
    /// interpoladas no shader, e a CPU não reenvia o que só se moveu.
    pub posicoes: Option<PosicoesCena>,
    /// Malhas de superfície prontas (água adormecida, corpos reconstruídos pelo chamador).
    /// Enquanto o `Arc` for o mesmo, nada é reenviado à GPU.
    pub surfaces: Vec<Arc<SurfaceMesh>>,
    /// Malhas visuais (corpos, peças, rochas, árvores, sólidos reconstruídos); só no modo
    /// [`VisualMode::Malhas`].
    pub objetos: Vec<ObjetoCena>,
    /// Poses dos objetos.
    pub poses: Vec<Pose>,
    /// Partícula `i` desenhada por uma malha visual (escondida no modo [`VisualMode::Malhas`];
    /// vazio = nenhuma).
    pub covered: Vec<bool>,
    /// Partículas destacadas que nenhum objeto com contorno próprio representa (índices em
    /// [`Self::particles`]): entram no contorno de seleção mesmo quando cobertas.
    pub contornadas: Vec<u32>,
    /// Modelos com malha e textura.
    pub modelos: Vec<ModeloCena>,
    /// Matrizes de nós e de pele dos modelos.
    pub matrizes: Vec<Mat4>,
    /// Pesos das formas de expressão dos modelos.
    pub pesos: Vec<f32>,
    /// Sprites.
    pub sprites: Vec<SpriteCena>,
    /// Emissores de efeito.
    pub emissores: Vec<EmissorCena>,
    /// Luzes de ponto e holofotes.
    pub luzes: Vec<LuzCena>,
    /// Volumes de chama.
    pub chamas: Vec<crate::extract::chamas::ChamaCena>,
    /// Sol da cena (`None` = o do céu, com sombras).
    pub sol: Option<SolCena>,
    /// Luz ambiente uniforme somada à do céu, linear.
    pub ambiente: Vec3,
    /// Ícones do editor (vazio no jogo).
    pub icones: Vec<IconeCena>,
    /// Marcas em superfícies.
    pub marcas: Vec<crate::marcas::MarcaCena>,
    /// Desenha os líquidos como superfície (só 3D), refeita por blocos onde mudou; as partículas
    /// líquidas então não são desenhadas como esferas.
    pub reconstruct_liquids: bool,
    /// Aparência da superfície reconstruída dos líquidos.
    pub liquid_style: SurfaceStyle,
    /// Sólidos em que os líquidos encostam.
    pub solidos: Solidos,
    /// Terreno (compartilhado: a malha só sobe para a GPU quando a revisão muda).
    pub terrain: Option<Arc<TerrainMesh>>,
    /// Chão distante, só visual: sem sombra e fora do enquadramento da cena.
    pub horizonte: Option<Arc<TerrainMesh>>,
    /// O que o chão do mundo lembra.
    pub memoria: Arc<world::ext::memoria::Memoria>,
    /// Folhas do gramado em volta da câmera.
    pub gramado: Option<crate::extract::gramado::GramadoCena>,
    /// Sobreposições de depuração.
    pub overlays: DebugOverlays,
    /// Ambiente (hora, clima).
    pub environment: Environment,
    /// Quanto cada lugar em volta da câmera está molhado de chuva (`None` = o chão segue `environment.rain`).
    pub molhado: Option<Arc<Molhado>>,
    /// Pós-processamento.
    pub post: PostSettings,
}

/// Janela de células de clima em volta da câmera com o quanto o chão delas está molhado.
#[derive(Clone, Debug, PartialEq)]
pub struct Molhado {
    /// Canto mínimo da janela (x, z), m.
    pub origem: Vec2,
    /// Lado da célula, m.
    pub lado: f32,
    /// [`Self::N`] × [`Self::N`] valores 0..1, em linhas de x.
    pub valores: Vec<f32>,
    /// Quanto chove agora em cada uma, 0..1: ali a nuvem tapa o sol.
    pub chove: Vec<f32>,
}

impl Molhado {
    /// Células da janela em cada eixo.
    pub const N: usize = 32;
}

impl Default for RenderScene {
    fn default() -> Self {
        Self {
            dim: Dim::D3,
            particles: Vec::new(),
            surfaces: Vec::new(),
            objetos: Vec::new(),
            poses: Vec::new(),
            covered: Vec::new(),
            contornadas: Vec::new(),
            modelos: Vec::new(),
            matrizes: Vec::new(),
            pesos: Vec::new(),
            indices_sim: Vec::new(),
            sessao: 0,
            posicoes: None,
            sprites: Vec::new(),
            emissores: Vec::new(),
            luzes: Vec::new(),
            chamas: Vec::new(),
            sol: None,
            ambiente: Vec3::ZERO,
            icones: Vec::new(),
            marcas: Vec::new(),
            reconstruct_liquids: true,
            liquid_style: SurfaceStyle::default(),
            solidos: Solidos::default(),
            terrain: None,
            horizonte: None,
            memoria: Arc::default(),
            gramado: None,
            overlays: DebugOverlays::default(),
            environment: Environment::default(),
            molhado: None,
            post: PostSettings::default(),
        }
    }
}

impl RenderScene {
    /// Cena vazia na dimensão dada.
    pub fn new(dim: Dim) -> Self {
        Self {
            dim,
            ..Self::default()
        }
    }

    /// Acrescenta um objeto com as poses dadas (uma instância).
    pub fn push_objeto(&mut self, malha: Arc<VisualMesh>, poses: &[Pose], limites: Aabb) {
        let ini = self.poses.len() as u32;
        self.poses.extend_from_slice(poses);
        self.objetos.push(ObjetoCena {
            malha,
            poses: ini..self.poses.len() as u32,
            instancias: 1,
            indices: 0,
            limites,
            destaque: poses.iter().any(|p| p.params[3] > 0.5),
        });
    }

    /// Acrescenta uma malha já no mundo (uma pose neutra).
    pub fn push_malha(&mut self, malha: Arc<VisualMesh>) {
        if let Some(b) = malha.limites() {
            self.push_objeto(malha, &[Pose::default()], b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn liquidos_pela_aparencia_do_material() {
        let lin = |c: [f32; 3]| Vec3::from_array(c.map(|x: f32| x.powf(2.2)));
        // água da engine: perto da cor de referência (0,02 0,11 0,13; 1,6 por metro)
        let ([r, g, b], a) = volume_do_liquido(lin([0.10, 0.32, 0.78]), 0.55);
        let longe = (r - 0.02).abs().max((g - 0.11).abs()).max((b - 0.13).abs());
        assert!(longe < 0.035, "{r} {g} {b}");
        assert!((a - 1.6).abs() < 0.1);
        assert_eq!(turbidez(0.55), 0.0);
        // óleo: transparente e amarelo
        let ([r, _, b], _) = volume_do_liquido(lin([0.75, 0.55, 0.1]), 0.6);
        assert!(r > 3.0 * b);
        // lama, lava e leite: densos, com a cor do material
        for (c, o) in [
            ([0.34, 0.19, 0.11], 1.0),
            ([1.0, 0.35, 0.05], 1.0),
            ([0.95, 0.94, 0.9], 0.97),
        ] {
            let (v, a) = volume_do_liquido(lin(c), o);
            assert!(Vec3::from_array(v).distance(lin(c)) < 1e-5);
            assert!(turbidez(o) >= 1.0 && a >= 45.0);
        }
    }

    #[test]
    fn cada_malha_tem_a_propria_revisao() {
        let a = VisualMesh::nova(VisualMeshKind::Peca, Vec::new(), Vec::new(), Vec::new());
        let b = VisualMesh::nova(VisualMeshKind::Peca, Vec::new(), Vec::new(), Vec::new());
        assert_ne!(a.revisao(), b.revisao());
        assert_eq!(a.clone().revisao(), a.revisao());
    }

    #[test]
    fn pose_aplica_como_a_matriz() {
        let r = Quat::from_rotation_z(0.7);
        let t = Vec3::new(1.0, 2.0, 3.0);
        let p = Vec3::new(0.3, -0.4, 0.5);
        assert!((Pose::rigida(r, t).aplicar(p) - (r * p + t)).length() < 1e-5);
        assert_eq!(Pose::escondida().aplicar(p), Vec3::ZERO);
    }

    #[test]
    fn pesos_das_juntas_somam_perto_de_um() {
        let j = Juntas::novas([1, 2, 3, 4], [0.5, 0.25, 0.25, 0.0]);
        let soma: u32 = j.pesos.iter().map(|&p| u32::from(p)).sum();
        assert!((253..=257).contains(&soma));
        assert_eq!(Juntas::novas([7, 0, 0, 0], [0.0; 4]), Juntas::uma(7));
    }
}
