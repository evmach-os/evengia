//! Dados visuais comuns da engine (docs/CONTRACTS.md): o que o importador produz, o render
//! desenha e a física rígida usa para montar colisores. Só dados, sem GPU.
//!
//! Convenções: metros, Y para cima, mão direita, frente do modelo em -Z (o importador vira o glTF, cuja
//! frente é +Z), triângulos anti-horários,
//! UV com origem no canto superior esquerdo (glTF), cores de fator em espaço linear.

mod amostra;
mod arquivo;
mod formas;
mod giro;
mod valida;

pub use amostra::{PoseLocal, amostrar_clipe, matrizes_de_pele, misturar_poses};
pub use arquivo::{ArquivoVisual, CAMPOS_TEXTURA, VERSAO_VISUAL};
pub use formas::{
    DeltaForma, EXPRESSOES, FORMAS_ATIVAS_MAX, FORMAS_MAX, FormaExpressao, VISEMAS, aplicar_formas,
    formas_ativas,
};

pub use giro::{girar_matriz, girar_rotacao, girar_vetor};

use glam::{Mat4, Vec2, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Transform};

/// Versão do formato em cache (`.evmodelo`): muda quando os tipos daqui mudam.
pub const VERSAO_FORMATO: u32 = 4;

/// Final do nome dos nós que são só colisor (`porta_col`): não são desenhados, a física usa a malha.
pub const SUFIXO_COLISOR: &str = "_col";

/// Clipes prontos que o Blender da engine gera e que o personagem procura por nome.
pub const CLIPES_PADRAO: [&str; 10] = [
    "parado", "andar", "correr", "pular", "cair", "atacar", "ferido", "morrer", "agachar", "nadar",
];

/// Modelo completo: o conteúdo de um GLB (ou FBX, OBJ, `.blend` convertidos).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Modelo {
    /// Nome para exibir.
    pub nome: String,
    /// Malhas.
    pub malhas: Vec<Malha>,
    /// Materiais visuais.
    pub materiais: Vec<MaterialVisual>,
    /// Texturas.
    pub texturas: Vec<Textura>,
    /// Nós da hierarquia; o pai vem sempre antes do filho.
    pub nos: Vec<No>,
    /// Esqueletos.
    pub esqueletos: Vec<Esqueleto>,
    /// Clipes de animação.
    pub clipes: Vec<Clipe>,
    /// Luzes do arquivo, presas aos nós por [`No::luz`].
    pub luzes: Vec<LuzModelo>,
    /// Caixa envolvente na pose de repouso, no espaço do modelo.
    pub limites: Aabb,
}

/// Nó da hierarquia.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct No {
    /// Nome (encaixes de arma e colisores são achados por ele).
    pub nome: String,
    /// Índice do pai.
    pub pai: Option<u32>,
    /// Transformação local de repouso.
    pub local: Transform,
    /// Malha desenhada neste nó.
    pub malha: Option<u32>,
    /// Esqueleto que deforma a malha.
    pub esqueleto: Option<u32>,
    /// Luz presa a este nó (índice em [`Modelo::luzes`]).
    pub luz: Option<u32>,
    /// Pesos iniciais das formas de expressão deste nó. Vazio = [`FormaExpressao::peso`] da malha.
    pub pesos: Vec<f32>,
}

/// Tipo de luz.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TipoLuz {
    /// Paralela, como o sol.
    Direcional,
    /// Em todas as direções.
    Ponto,
    /// Cone; meios ângulos em radianos.
    Holofote {
        /// Até aqui a luz é cheia.
        interno: f32,
        /// Daqui em diante não há luz.
        externo: f32,
    },
}

/// Luz trazida pelo arquivo (`KHR_lights_punctual`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LuzModelo {
    /// Nome.
    pub nome: String,
    /// Tipo.
    pub tipo: TipoLuz,
    /// Cor linear.
    pub cor: Vec3,
    /// Candelas (ponto e holofote) ou lux (direcional).
    pub intensidade: f32,
    /// Alcance, m. `None` = sem limite.
    pub alcance: Option<f32>,
    /// Para onde aponta, no espaço do nó (unitária). Use este campo, não um eixo fixo do nó.
    pub direcao: Vec3,
}

impl No {
    /// O nó é só colisor ([`SUFIXO_COLISOR`]): o render não desenha.
    pub fn e_colisor(&self) -> bool {
        self.nome.to_ascii_lowercase().ends_with(SUFIXO_COLISOR)
    }
}

/// Malha: uma ou mais partes por nível de detalhe.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Malha {
    /// Nome.
    pub nome: String,
    /// Níveis de detalhe, do mais fino (0) ao mais grosso.
    pub niveis: Vec<NivelMalha>,
    /// Caixa envolvente local.
    pub limites: Aabb,
    /// A superfície é fechada (pode virar volume de partículas).
    pub fechada: bool,
    /// Formas de expressão, na ordem de [`Parte::formas`].
    pub formas: Vec<FormaExpressao>,
}

impl Malha {
    /// Índice de uma forma pelo nome, sem diferenciar maiúsculas.
    pub fn forma(&self, nome: &str) -> Option<usize> {
        self.formas
            .iter()
            .position(|f| f.nome.eq_ignore_ascii_case(nome))
    }
}

/// Um nível de detalhe.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NivelMalha {
    /// Fração da altura da tela a partir da qual este nível vale (0 = sempre serve).
    pub tela_min: f32,
    /// Partes, uma por material.
    pub partes: Vec<Parte>,
}

/// Parte de malha com um material. Vetores opcionais ficam vazios ou têm um item por vértice.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Parte {
    /// Material (índice em [`Modelo::materiais`]).
    pub material: Option<u32>,
    /// Posições.
    pub posicoes: Vec<Vec3>,
    /// Normais (obrigatórias; o importador calcula se faltarem).
    pub normais: Vec<Vec3>,
    /// Tangentes; `w` = sinal da bitangente.
    pub tangentes: Vec<Vec4>,
    /// Coordenadas de textura do canal 0, já com a transformação de UV do material aplicada.
    pub uvs: Vec<Vec2>,
    /// Canais 1, 2... Só existem quando texturas do mesmo material usam UV ou transformação
    /// diferentes; [`MaterialVisual::canais_uv`] diz qual canal cada textura lê.
    pub uvs_extras: Vec<Vec<Vec2>>,
    /// Cores por vértice, lineares.
    pub cores: Vec<Vec4>,
    /// Até quatro juntas por vértice (índices em [`Esqueleto::juntas`]).
    pub juntas: Vec<[u16; 4]>,
    /// Pesos das juntas, somando 1.
    pub pesos: Vec<Vec4>,
    /// Triângulos.
    pub indices: Vec<u32>,
    /// Tem peça que não é fechada: o avesso pode aparecer.
    pub aberta: bool,
    /// Deslocamentos de cada forma de [`Malha::formas`], só dos vértices que se mexem.
    pub formas: Vec<DeltaForma>,
}

impl Parte {
    /// Coordenadas de um canal (0 = [`Parte::uvs`]). Canal inexistente devolve o canal 0.
    pub fn canal_uv(&self, canal: u8) -> &[Vec2] {
        match canal {
            0 => &self.uvs,
            n => self.uvs_extras.get(n as usize - 1).unwrap_or(&self.uvs),
        }
    }
}

/// Canal de UV lido por cada textura do material.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CanaisUv {
    /// Cor base.
    pub cor: u8,
    /// Metálico e rugosidade.
    pub metal_rug: u8,
    /// Normal (as tangentes seguem este canal).
    pub normal: u8,
    /// Oclusão.
    pub oclusao: u8,
    /// Emissão.
    pub emissivo: u8,
}

/// Lados desenhados das faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lados {
    /// Os dois na malha aberta, só a frente na fechada.
    #[default]
    Automatico,
    /// Sempre os dois.
    Sim,
    /// Só a frente.
    Nao,
}

impl Lados {
    /// Desenha o avesso de uma parte?
    pub fn dois(self, aberta: bool) -> bool {
        match self {
            Self::Automatico => aberta,
            Self::Sim => true,
            Self::Nao => false,
        }
    }
}

// No disco: `"auto"`, `"sim"` ou `"nao"`. Os arquivos antigos têm `true` (sim) e `false`, que era o
// padrão e vira automático. No cache binário, um número.
impl Serialize for Lados {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() {
            s.serialize_str(match self {
                Self::Automatico => "auto",
                Self::Sim => "sim",
                Self::Nao => "nao",
            })
        } else {
            s.serialize_u8(*self as u8)
        }
    }
}

impl<'de> Deserialize<'de> for Lados {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Leitor;
        impl serde::de::Visitor<'_> for Leitor {
            type Value = Lados;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("\"auto\", \"sim\", \"nao\", true ou false")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Lados, E> {
                Ok(if v { Lados::Sim } else { Lados::Automatico })
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Lados, E> {
                match v {
                    "auto" => Ok(Lados::Automatico),
                    "sim" => Ok(Lados::Sim),
                    "nao" | "não" => Ok(Lados::Nao),
                    _ => Err(E::invalid_value(serde::de::Unexpected::Str(v), &self)),
                }
            }
        }
        if d.is_human_readable() {
            d.deserialize_any(Leitor)
        } else {
            match u8::deserialize(d)? {
                0 => Ok(Self::Automatico),
                1 => Ok(Self::Sim),
                2 => Ok(Self::Nao),
                n => Err(serde::de::Error::custom(format!("lados: {n}"))),
            }
        }
    }
}

/// Uso da transparência.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModoAlfa {
    /// Opaco.
    #[default]
    Opaco,
    /// Recorte por limiar.
    Recorte,
    /// Mistura.
    Mistura,
}

/// Material PBR (metálico e rugosidade, como o glTF). No disco vira [`ArquivoVisual`]
/// (`*.visual.ron`), com texturas por caminho.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialVisual {
    /// Nome.
    pub nome: String,
    /// Cor base linear com alfa.
    pub cor_base: Vec4,
    /// Metálico, 0..1.
    pub metalico: f32,
    /// Rugosidade, 0..1.
    pub rugosidade: f32,
    /// Emissão linear.
    pub emissivo: Vec3,
    /// Força do mapa de normais.
    pub forca_normal: f32,
    /// Força da oclusão.
    pub forca_oclusao: f32,
    /// Textura de cor base (sRGB).
    pub tex_cor: Option<u32>,
    /// Textura de metálico (B) e rugosidade (G).
    pub tex_metal_rug: Option<u32>,
    /// Mapa de normais.
    pub tex_normal: Option<u32>,
    /// Oclusão (R).
    pub tex_oclusao: Option<u32>,
    /// Emissão (sRGB).
    pub tex_emissivo: Option<u32>,
    /// Transparência.
    pub alfa: ModoAlfa,
    /// Limiar do recorte.
    pub limiar_alfa: f32,
    /// Lados desenhados.
    pub dois_lados: Lados,
    /// Mostra a cor base sem iluminação.
    pub sem_luz: bool,
    /// Canal de UV de cada textura.
    pub canais_uv: CanaisUv,
}

impl Default for MaterialVisual {
    fn default() -> Self {
        Self {
            nome: String::new(),
            cor_base: Vec4::ONE,
            metalico: 0.0,
            rugosidade: 0.8,
            emissivo: Vec3::ZERO,
            forca_normal: 1.0,
            forca_oclusao: 1.0,
            tex_cor: None,
            tex_metal_rug: None,
            tex_normal: None,
            tex_oclusao: None,
            tex_emissivo: None,
            alfa: ModoAlfa::Opaco,
            limiar_alfa: 0.5,
            dois_lados: Lados::Automatico,
            sem_luz: false,
            canais_uv: CanaisUv::default(),
        }
    }
}

/// Textura RGBA de 8 bits, já decodificada, só o nível 0 (o render gera os demais).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Textura {
    /// Nome.
    pub nome: String,
    /// Largura, px.
    pub largura: u32,
    /// Altura, px.
    pub altura: u32,
    /// Os valores estão em sRGB (cor e emissão); `false` = dados lineares.
    pub srgb: bool,
    /// Repete fora de 0..1.
    pub repetir: bool,
    /// Fora de 0..1 repete espelhada (vale junto com `repetir`).
    pub espelhar: bool,
    /// Amostragem sem suavização (pixel art).
    pub pixelada: bool,
    /// Pixels, `largura * altura * 4` bytes.
    pub rgba: Vec<u8>,
}

/// Esqueleto.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Esqueleto {
    /// Nome.
    pub nome: String,
    /// Juntas: índices em [`Modelo::nos`], pai antes do filho.
    pub juntas: Vec<u32>,
    /// Matriz inversa de repouso de cada junta.
    pub inversas: Vec<Mat4>,
}

/// Clipe de animação.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Clipe {
    /// Nome (`parado`, `andar`, `correr`, `pular`, `atacar`...).
    pub nome: String,
    /// Duração, s.
    pub duracao: f32,
    /// Canais.
    pub canais: Vec<Canal>,
}

/// Interpolação entre chaves. Curvas cúbicas do glTF são reamostradas pelo importador.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interpolacao {
    /// Linear (esférica nas rotações).
    #[default]
    Linear,
    /// Degrau.
    Degrau,
}

/// Canal de animação: um nó, uma propriedade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Canal {
    /// Nó animado.
    pub no: u32,
    /// Interpolação.
    pub interpolacao: Interpolacao,
    /// Instantes das chaves, crescentes, s.
    pub tempos: Vec<f32>,
    /// Valores, um por instante.
    pub valores: Valores,
}

/// Valores de um canal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Valores {
    /// Translação.
    Translacao(Vec<Vec3>),
    /// Rotação.
    Rotacao(Vec<glam::Quat>),
    /// Escala.
    Escala(Vec<Vec3>),
    /// Pesos das formas de expressão da malha do nó.
    Pesos {
        /// Formas por chave ([`Malha::formas`]).
        formas: u32,
        /// `formas` valores por instante, em sequência.
        valores: Vec<f32>,
    },
}

impl Valores {
    /// Quantidade de chaves.
    pub fn chaves(&self) -> usize {
        match self {
            Self::Translacao(v) | Self::Escala(v) => v.len(),
            Self::Rotacao(v) => v.len(),
            Self::Pesos { formas, valores } => valores.len() / (*formas).max(1) as usize,
        }
    }
}

impl Modelo {
    /// Índice de um clipe pelo nome, sem diferenciar maiúsculas.
    pub fn clipe(&self, nome: &str) -> Option<usize> {
        self.clipes
            .iter()
            .position(|c| c.nome.eq_ignore_ascii_case(nome))
    }

    /// Índice de um nó pelo nome.
    pub fn no(&self, nome: &str) -> Option<usize> {
        self.nos.iter().position(|n| n.nome == nome)
    }

    /// Pesos iniciais das formas de expressão de um nó. Vazio = a malha não tem formas.
    pub fn pesos_iniciais(&self, no: usize) -> Vec<f32> {
        let Some(n) = self.nos.get(no) else {
            return Vec::new();
        };
        let Some(m) = n.malha.and_then(|m| self.malhas.get(m as usize)) else {
            return Vec::new();
        };
        if n.pesos.len() == m.formas.len() {
            return n.pesos.clone();
        }
        m.formas.iter().map(|f| f.peso).collect()
    }

    /// Triângulos do nível mais fino.
    pub fn triangulos(&self) -> usize {
        self.malhas
            .iter()
            .filter_map(|m| m.niveis.first())
            .flat_map(|n| &n.partes)
            .map(|p| p.indices.len() / 3)
            .sum()
    }
}
