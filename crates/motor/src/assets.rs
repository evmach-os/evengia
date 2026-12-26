//! Pedidos e resultados de geração: imagem, 3D, voz, música, efeitos e transcrição.

use crate::conversa::Imagem;
use crate::erro::ErroMotor;
use crate::tipos::{Custo, Funcao, Licenca, Origem, Recurso};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Idioma (`pt-BR`, `en`...).
pub type Idioma = String;

/// Pedido de imagem.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PedidoImagem {
    /// O que gerar.
    pub descricao: String,
    /// O que evitar.
    pub evitar: Option<String>,
    /// Largura e altura em pixels.
    pub tamanho: [u32; 2],
    /// Fundo transparente (sprites, ícones): o fundo é recortado depois de gerar.
    pub transparente: bool,
    /// Semente.
    pub semente: Option<u64>,
    /// Imagens de referência ou a editar.
    pub referencias: Vec<Imagem>,
}

/// Detalhe do 3D gerado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Qualidade3d {
    /// Rápida, para testar a ideia.
    #[default]
    Rascunho,
    /// Lenta, para o jogo pronto.
    Final,
}

/// Lado do objeto numa foto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lado {
    /// Não informado.
    #[default]
    Livre,
    /// Frente.
    Frente,
    /// Costas.
    Costas,
    /// Lado esquerdo.
    Esquerda,
    /// Lado direito (à direita de quem olha a frente).
    Direita,
}

/// Pedido de modelo 3D. O gerador local parte de imagem; gere uma antes se só houver texto.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PedidoModelo3d {
    /// Descrição.
    pub descricao: String,
    /// Imagens do objeto (a primeira é a principal).
    pub imagens: Vec<Imagem>,
    /// O lado de cada imagem, na mesma ordem (faltando = não informado).
    pub lados: Vec<Lado>,
    /// Qualidade.
    pub qualidade: Qualidade3d,
    /// Teto de triângulos (`None` = o do modelo).
    pub triangulos_max: Option<u32>,
    /// Semente.
    pub semente: Option<u64>,
}

/// Pedido para melhorar um modelo 3D.
///
/// Com `tarefa` (de um [`ArquivoGerado`] com `pode_aperfeicoar`), o motor refaz a superfície e a
/// textura com as mesmas fotos. Sem ela, texturiza o `glb` de novo pela instrução ou pela imagem.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PedidoAperfeicoar3d {
    /// Tarefa que gerou a peça neste motor.
    pub tarefa: Option<String>,
    /// O GLB (ignorado com `tarefa`).
    pub glb: Vec<u8>,
    /// O que mudar.
    pub instrucao: String,
    /// Imagens de referência.
    pub imagens: Vec<Imagem>,
    /// Qualidade.
    pub qualidade: Qualidade3d,
}

/// Emoções que a voz interpreta.
pub const EMOCOES: [&str; 7] = [
    "neutra", "alegre", "sussurro", "raiva", "medo", "triste", "surpresa",
];

/// Pedido de fala.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PedidoFala {
    /// Texto a falar (textos longos são falados em partes e juntados).
    pub texto: String,
    /// Id de uma voz salva no motor (`None` = a padrão).
    pub voz: Option<String>,
    /// Sem `voz`, escolhe uma voz salva deste idioma.
    pub idioma: Option<Idioma>,
    /// Emoção: `neutra`, `alegre`, `sussurro`, `raiva`, `medo`, `triste` ou `surpresa`.
    pub instrucao: Option<String>,
}

/// Pedido de transcrição.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PedidoTranscricao {
    /// Áudio em WAV.
    pub wav: Vec<u8>,
    /// Idioma (`None` = detectar).
    pub idioma: Option<Idioma>,
    /// Nomes e palavras prováveis, para sair escritos certo.
    pub vocabulario: Option<String>,
}

/// Trecho com instante.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrechoTranscrito {
    /// Início, segundos.
    pub inicio_s: f64,
    /// Fim, segundos.
    pub fim_s: f64,
    /// Texto.
    pub texto: String,
}

/// Transcrição pronta.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcricao {
    /// Texto inteiro.
    pub texto: String,
    /// Trechos (vazio se o modelo não marca instantes).
    pub trechos: Vec<TrechoTranscrito>,
    /// Quem transcreveu.
    pub origem: Origem,
    /// Custo.
    pub custo: Custo,
}

/// Pedido de música.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PedidoMusica {
    /// Estilo, clima, instrumentos.
    pub descricao: String,
    /// Duração, segundos.
    pub duracao_s: f32,
    /// Emenda o fim no começo. O andamento vem da descrição (`120 bpm`); sem ele, 100, porque com
    /// andamento livre a emenda costuma aparecer.
    pub laco: bool,
    /// Letra (`None` = instrumental).
    pub letra: Option<String>,
    /// Semente.
    pub semente: Option<u64>,
}

/// Pedido de efeito sonoro.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PedidoEfeito {
    /// O som, em inglês: o modelo deste computador só entende inglês e chinês, e o motor não traduz.
    pub descricao: String,
    /// Duração, segundos.
    pub duracao_s: f32,
    /// Semente.
    pub semente: Option<u64>,
}

/// Qualquer pedido que gera arquivo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PedidoAsset {
    /// Imagem.
    Imagem(PedidoImagem),
    /// Modelo 3D.
    Modelo3d(PedidoModelo3d),
    /// Melhorar um modelo 3D.
    Aperfeicoar3d(PedidoAperfeicoar3d),
    /// Fala.
    Fala(PedidoFala),
    /// Música.
    Musica(PedidoMusica),
    /// Efeito sonoro.
    Efeito(PedidoEfeito),
    /// Tirar o fundo de uma imagem.
    Recorte(Imagem),
}

impl PedidoAsset {
    /// Função que escolhe o modelo.
    pub fn funcao(&self) -> Funcao {
        match self {
            Self::Imagem(_) | Self::Recorte(_) => Funcao::Imagem,
            Self::Modelo3d(_) | Self::Aperfeicoar3d(_) => Funcao::Modelo3d,
            Self::Fala(_) => Funcao::Voz,
            Self::Musica(_) => Funcao::Musica,
            Self::Efeito(_) => Funcao::Efeitos,
        }
    }

    /// Recurso do motor necessário.
    pub fn recurso(&self) -> Recurso {
        match self {
            Self::Aperfeicoar3d(p) if p.tarefa.is_some() => Recurso::Aperfeicoar3d,
            Self::Recorte(_) => Recurso::Recorte,
            p => p.funcao().recurso(),
        }
    }

    /// Confere o que dá para recusar antes de falar com o motor.
    pub fn validar(&self) -> Result<(), ErroMotor> {
        let texto = |t: &str, nome: &str| {
            if t.trim().is_empty() {
                Err(ErroMotor::PedidoInvalido(format!("{nome} vazio")))
            } else {
                Ok(())
            }
        };
        let duracao = |s: f32| {
            if s.is_finite() && s > 0.0 && s <= 600.0 {
                Ok(())
            } else {
                Err(ErroMotor::PedidoInvalido(format!(
                    "duração de {s} s (use de 0 a 600)"
                )))
            }
        };
        match self {
            Self::Imagem(p) => {
                texto(&p.descricao, "descrição")?;
                if p.tamanho.iter().any(|t| !(64..=4096).contains(t)) {
                    return Err(ErroMotor::PedidoInvalido(format!(
                        "tamanho {}×{} (cada lado de 64 a 4096)",
                        p.tamanho[0], p.tamanho[1]
                    )));
                }
                Ok(())
            }
            Self::Modelo3d(p) if p.imagens.is_empty() => texto(&p.descricao, "descrição"),
            Self::Modelo3d(_) => Ok(()),
            Self::Recorte(_) => Ok(()),
            Self::Aperfeicoar3d(p) if p.tarefa.is_some() => Ok(()),
            Self::Aperfeicoar3d(p) => {
                if !p.glb.starts_with(b"glTF") {
                    return Err(ErroMotor::PedidoInvalido("o arquivo não é um GLB".into()));
                }
                if p.imagens.is_empty() {
                    texto(&p.instrucao, "instrução")?;
                }
                Ok(())
            }
            Self::Fala(p) => {
                texto(&p.texto, "texto")?;
                match p.instrucao.as_deref() {
                    Some(e) if !EMOCOES.contains(&e) => Err(ErroMotor::PedidoInvalido(format!(
                        "emoção `{e}` desconhecida (use {})",
                        EMOCOES.join(", ")
                    ))),
                    _ => Ok(()),
                }
            }
            Self::Musica(p) => {
                texto(&p.descricao, "descrição")?;
                duracao(p.duracao_s)
            }
            Self::Efeito(p) => {
                texto(&p.descricao, "descrição")?;
                duracao(p.duracao_s)
            }
        }
    }
}

/// O que se sabe antes de gerar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Estimativa {
    /// Modelo que vai atender.
    pub origem: Origem,
    /// Custo previsto.
    pub custo: Custo,
    /// Licença do modelo.
    pub licenca: Option<Licenca>,
    /// Memória da placa necessária, bytes (0 = nenhuma ou não informada).
    pub bytes_vram: u64,
    /// Tempo previsto, segundos.
    pub segundos: Option<f32>,
}

impl fmt::Display for Estimativa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} · {}", self.origem, self.custo)?;
        if let Some(l) = &self.licenca {
            write!(f, " · licença {}", l.nome)?;
        }
        Ok(())
    }
}

/// Arquivo gerado, com a procedência.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ArquivoGerado {
    /// Conteúdo.
    pub dados: Vec<u8>,
    /// Tipo MIME (`image/png`, `model/gltf-binary`, `audio/wav`).
    pub mime: String,
    /// Extensão sem ponto.
    pub extensao: String,
    /// Quem gerou.
    pub origem: Origem,
    /// Custo.
    pub custo: Custo,
    /// Licença do resultado.
    pub licenca: Option<Licenca>,
    /// Semente usada, se informada.
    pub semente: Option<u64>,
    /// Tempo da geração, ms.
    pub ms: f64,
    /// Id da tarefa no motor, se houver.
    pub tarefa: Option<String>,
    /// O modelo 3D pode ser aperfeiçoado pela tarefa ([`PedidoAperfeicoar3d::tarefa`]).
    pub pode_aperfeicoar: bool,
}
