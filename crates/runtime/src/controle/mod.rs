//! Canal de controle do jogo aberto (docs/CONTRACTS.md): o `mcp` e o editor abrem o
//! `evengia-runtime` de verdade e o comandam por aqui.
//!
//! - Transporte: TCP em `127.0.0.1`, porta livre escolhida pelo jogo, uma mensagem JSON por linha.
//! - O jogo só abre o canal com `--controle <arquivo>` **e** a chave na variável
//!   [`ENV_CHAVE`] (nunca na linha de comando, que outros processos leem). Ele grava o
//!   [`Anuncio`] no arquivo quando a porta está pronta.
//! - A primeira linha do cliente é [`Saudacao`]; chave errada fecha a conexão sem resposta útil.
//! - Depois, cada [`Requisicao`] recebe uma [`Resposta`] com o mesmo `id`, na ordem.
//! - Sem cliente ligado, ou com o processo de `--pid-dono` encerrado, por mais de [`TOLERANCIA`], o jogo
//!   fecha sozinho.
//! - O jogo exportado nunca abre o canal.

mod cliente;
mod dono;
mod servidor;

pub use cliente::{Cliente, ErroControle};
pub use dono::{Dono, Presenca, TOLERANCIA, esperar_abandono};
pub use servidor::{PedidoPendente, Servidor};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Versão do protocolo.
pub const VERSAO: u32 = 1;
/// Variável de ambiente com a chave da sessão.
pub const ENV_CHAVE: &str = "EVENGIA_CONTROLE_CHAVE";
/// Maior linha aceita, bytes (um print 4K em base64 cabe com folga).
pub const LINHA_MAX: usize = 96 * 1024 * 1024;

/// Chave nova de 256 bits, em hexadecimal, do gerador do sistema.
pub fn nova_chave() -> Result<String, ErroControle> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| ErroControle::Chave(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Compara duas chaves sem revelar pelo tempo onde diferem.
pub(crate) fn chaves_iguais(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && !a.is_empty()
        && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// Conteúdo do arquivo que o jogo grava quando o canal está pronto.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anuncio {
    /// Versão do protocolo.
    pub versao: u32,
    /// Porta em `127.0.0.1`.
    pub porta: u16,
    /// Processo do jogo.
    pub pid: u32,
}

/// Primeira linha do cliente.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saudacao {
    /// Versão do protocolo do cliente.
    pub versao: u32,
    /// Chave da sessão.
    pub chave: String,
}

/// Um pedido.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Requisicao {
    /// Repetido na resposta.
    pub id: u64,
    /// O que fazer.
    pub pedido: Pedido,
}

/// Resposta de um pedido: `dados` ou `erro`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Resposta {
    /// O `id` do pedido.
    pub id: u64,
    /// Resultado (o tipo depende do pedido).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub dados: Value,
    /// Mensagem de erro.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erro: Option<String>,
}

/// Pedidos ao jogo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum Pedido {
    /// Devolve [`EstadoJogo`].
    Estado,
    /// Aperta entradas em sequência; responde com [`EstadoJogo`] depois da última.
    Entrada {
        /// Passos, um depois do outro.
        passos: Vec<EntradaJogo>,
    },
    /// Navega a interface; responde com [`EstadoInterface`].
    Menu {
        /// Ação.
        acao: AcaoMenu,
    },
    /// Lê o mundo do jogo sem mudá-lo: variáveis, objetivos e o valor de cada expressão da linguagem de
    /// condições; devolve [`MundoJogo`].
    Avaliar {
        /// Expressões (até 64).
        #[serde(default)]
        expressoes: Vec<String>,
        /// Entidade de quem se quer o inventário.
        #[serde(default)]
        inventario_de: Option<String>,
    },
    /// Quadro final da janela, com HUD; devolve [`PrintJogo`].
    Print,
    /// Erros de C#, da engine e do runtime; devolve [`ErrosJogo`].
    Erros,
    /// Linhas do log a partir de `desde` (número de sequência); devolve [`LogJogo`].
    Log {
        /// Só linhas com sequência maior que esta.
        #[serde(default)]
        desde: u64,
        /// Nível mínimo: `trace`, `debug`, `info`, `warn` ou `error`.
        #[serde(default)]
        nivel: String,
        /// Máximo de linhas (0 = 200).
        #[serde(default)]
        limite: u32,
    },
    /// Medidas desde a última chamada com `reiniciar`; devolve [`DesempenhoJogo`].
    Desempenho {
        /// Zera a janela de medida depois de ler.
        #[serde(default)]
        reiniciar: bool,
    },
    /// Tempo real do quadro, sem apresentar na tela: refaz leitura e desenho `quadros` vezes seguidas,
    /// esperando a placa a cada um. Com a taxa presa à do monitor (ou à da área de trabalho remota), é
    /// a medida que vale. A janela para enquanto isso. Devolve [`MedidaForaDaTela`].
    ForaDaTela {
        /// Quantos (1 a 2000).
        quadros: u32,
    },
    /// Grava `quadros` seguidos da janela, sem compactar, para comparar um com o outro (planos que
    /// piscam). Entradas em andamento continuam. Devolve [`SequenciaJogo`].
    Sequencia {
        /// Quantos (1 a 600).
        quadros: u32,
        /// Arquivo `.rgba` a gravar, com caminho completo.
        arquivo: String,
    },
    /// Começa um roteiro (um por vez); devolve [`EstadoRoteiro`].
    RoteiroIniciar {
        /// O roteiro.
        roteiro: RoteiroJogo,
    },
    /// Andamento do roteiro atual ou do último; devolve [`EstadoRoteiro`].
    RoteiroEstado,
    /// Interrompe o roteiro; devolve [`EstadoRoteiro`].
    RoteiroCancelar,
    /// Fecha o jogo depois de responder.
    Fechar,
}

fn um() -> u32 {
    1
}

/// Entradas apertadas juntas durante alguns quadros. Os nomes são os de `game::input`
/// (`w`, `espaco`, `enter`; controle `sul`, `dpad_baixo`, `lx`, `rt`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EntradaJogo {
    /// Teclas.
    pub teclas: Vec<String>,
    /// Botões do mouse: `esquerdo`, `direito`, `meio`.
    pub mouse_botoes: Vec<String>,
    /// Movimento do mouse por quadro, px (x à direita, y para cima).
    pub mouse: Option<(f32, f32)>,
    /// Posição do ponteiro na janela, 0..1 (origem no canto superior esquerdo).
    pub ponteiro: Option<(f32, f32)>,
    /// Roda do mouse por quadro.
    pub roda: f32,
    /// Botões do controle.
    pub botoes: Vec<String>,
    /// Eixos do controle, -1..1 (gatilhos 0..1).
    pub eixos: BTreeMap<String, f32>,
    /// Ações nomeadas do jogo (`pular`, `atacar`, `acelerar`) e o valor de cada uma, sem passar
    /// pelo mapeamento de teclas.
    #[serde(default)]
    pub acoes: BTreeMap<String, f32>,
    /// Quadros apertado.
    #[serde(default = "um")]
    pub quadros: u32,
    /// Quadros soltos depois.
    pub pausa: u32,
}

impl Default for EntradaJogo {
    fn default() -> Self {
        Self {
            teclas: Vec::new(),
            mouse_botoes: Vec::new(),
            mouse: None,
            ponteiro: None,
            roda: 0.0,
            botoes: Vec::new(),
            eixos: BTreeMap::new(),
            acoes: BTreeMap::new(),
            quadros: 1,
            pausa: 0,
        }
    }
}

impl EntradaJogo {
    /// Confere limites; a mensagem de erro vai para quem pediu.
    pub fn validar(&self) -> Result<(), String> {
        if self.quadros == 0 || self.quadros > 36_000 || self.pausa > 36_000 {
            return Err("`quadros` vai de 1 a 36000 e `pausa` de 0 a 36000".into());
        }
        let finitos = self.roda.is_finite()
            && self
                .eixos
                .values()
                .chain(self.acoes.values())
                .all(|v| v.is_finite())
            && self
                .mouse
                .iter()
                .chain(self.ponteiro.iter())
                .all(|(x, y)| x.is_finite() && y.is_finite());
        if !finitos {
            return Err("há valor não finito na entrada".into());
        }
        if let Some((x, y)) = self.ponteiro
            && !((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y))
        {
            return Err("`ponteiro` é uma fração da janela, de 0 a 1".into());
        }
        Ok(())
    }
}

/// Navegação da interface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AcaoMenu {
    /// Só devolve a tela atual.
    Ver,
    /// Move o foco.
    Cima,
    /// Move o foco.
    Baixo,
    /// Move o foco ou ajusta o valor.
    Esquerda,
    /// Move o foco ou ajusta o valor.
    Direita,
    /// Aciona o item em foco.
    Confirmar,
    /// Volta ou pausa.
    Voltar,
    /// Foca e aciona o elemento com este id ou este texto.
    Acionar(String),
}

/// Situação do jogo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoJogo {
    /// Quadros desenhados.
    pub quadro: u64,
    /// Passo da simulação.
    pub passo: u64,
    /// Tempo simulado, s.
    pub tempo: f64,
    /// Cena aberta.
    pub cena: String,
    /// Telas de interface abertas, de baixo para cima.
    pub telas: Vec<String>,
    /// Pausado.
    pub pausado: bool,
    /// Carregando uma fase (0..1 em `carga`).
    pub carregando: bool,
    /// Fração carregada.
    pub carga: f32,
    /// Por que o jogo não abriu, ou o erro que está na tela (vazio = nenhum).
    pub erro: String,
    /// `vitoria`, `derrota` ou vazio.
    pub resultado: String,
    /// Janela, px.
    pub janela: (u32, u32),
    /// Placa de vídeo em uso.
    pub placa: String,
    /// Qualidade gráfica em uso.
    pub qualidade: String,
    /// Interação que a tela oferece agora (id), ou vazio.
    pub interacao: String,
    /// Interações que o jogador fez desde que a fase abriu, contadas pela simulação.
    pub interacoes_feitas: u64,
    /// Apertos de interagir com uma interação na tela. Tem de ser igual a `interacoes_feitas`: mais
    /// interações que apertos é comando dado em dobro.
    pub apertos_interagir: u64,
    /// Câmera do último quadro desenhado (`None` = nada desenhado ainda).
    pub camera: Option<CameraNaTela>,
}

/// A câmera do último quadro desenhado: já com molas, parede atrás, transição e, se houver, tremor ou recuo.
///
/// Os ângulos são os da ação `olhar`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraNaTela {
    /// Guinada, graus, de -180 a 180. 0 olha para +Z e cresce para a direita de quem olha: 90 é -X.
    pub guinada: f32,
    /// Arfagem, graus. Positiva olha para baixo; negativa, para cima.
    pub arfagem: f32,
    /// Posição, m.
    pub posicao: (f32, f32, f32),
}

/// O mundo do jogo num instante.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MundoJogo {
    /// Passo da simulação da leitura.
    pub passo: u64,
    /// Variáveis de jogo.
    pub variaveis: Value,
    /// Objetivos: `id`, `titulo`, `situacao`, `opcional`, `depende_de`.
    pub objetivos: Vec<Value>,
    /// Resultado da partida.
    pub resultado: Value,
    /// Diálogo ativo, ou nulo.
    pub dialogo: Value,
    /// Estado da música.
    pub musica: String,
    /// Inventário pedido, ou nulo.
    pub inventario: Value,
    /// Uma resposta por expressão, na ordem do pedido.
    pub valores: Vec<ValorAvaliado>,
}

/// Resposta de uma expressão.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ValorAvaliado {
    /// Valor (nulo com `erro`).
    pub valor: Value,
    /// Vale como verdadeiro numa condição.
    pub verdadeiro: bool,
    /// Por que a expressão não vale (vazio = valeu).
    pub erro: String,
}

/// Elemento da interface.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ElementoInterface {
    /// Id na tela.
    pub id: String,
    /// Tipo (`botao`, `texto`, `barra`...).
    pub tipo: String,
    /// Texto mostrado.
    pub texto: String,
    /// Retângulo em fração da janela: x, y, largura, altura.
    pub area: (f32, f32, f32, f32),
    /// Pode ser acionado.
    pub acionavel: bool,
    /// Tem o foco.
    pub foco: bool,
}

/// Interface na tela.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoInterface {
    /// Telas abertas, de baixo para cima.
    pub telas: Vec<String>,
    /// Elementos visíveis.
    pub elementos: Vec<ElementoInterface>,
}

/// Print do quadro final.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PrintJogo {
    /// Largura, px.
    pub largura: u32,
    /// Altura, px.
    pub altura: u32,
    /// PNG em base64.
    pub png: String,
    /// Quadro capturado.
    pub quadro: u64,
}

/// Erro com lugar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ErroJogo {
    /// `script`, `engine` ou `runtime`.
    pub origem: String,
    /// `error` ou `warning`.
    pub severidade: String,
    /// Arquivo relativo ao projeto, se houver.
    pub arquivo: String,
    /// Linha, a partir de 1 (0 = sem linha).
    pub linha: u32,
    /// Coluna.
    pub coluna: u32,
    /// Código (`CS0103`).
    pub codigo: String,
    /// Mensagem.
    pub mensagem: String,
}

/// Erros do jogo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ErrosJogo {
    /// Situação dos scripts: `ok`, `error` ou vazio (nenhum host respondeu).
    pub scripts: String,
    /// Erros e avisos.
    pub erros: Vec<ErroJogo>,
}

/// Linha de log.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinhaLog {
    /// Número de sequência.
    pub seq: u64,
    /// Nível.
    pub nivel: String,
    /// Origem.
    pub alvo: String,
    /// Texto.
    pub texto: String,
}

/// Linhas de log.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogJogo {
    /// Linhas, da mais antiga para a mais nova.
    pub linhas: Vec<LinhaLog>,
    /// Use em `desde` na próxima leitura.
    pub ultimo: u64,
}

/// Tempo de uma etapa.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EtapaTempo {
    /// Nome (`extracao`, `sombras`, `interface`...).
    pub nome: String,
    /// Média na CPU, ms.
    pub cpu_ms: f32,
    /// Média na GPU, ms (`None` = a placa não mede).
    pub gpu_ms: Option<f32>,
}

/// Desempenho medido.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesempenhoJogo {
    /// Medido num executável de desenvolvimento, bem mais lento que o do jogo exportado.
    pub desenvolvimento: bool,
    /// Quadros na janela de medida.
    pub quadros: u64,
    /// Duração da janela, s.
    pub segundos: f64,
    /// Quadros por segundo.
    pub fps: f32,
    /// Quadro médio, ms.
    pub quadro_ms: f32,
    /// 99% dos quadros ficam abaixo, ms.
    pub p99_ms: f32,
    /// Pior quadro, ms.
    pub pior_ms: f32,
    /// 1% low: quadros por segundo do 1% mais lento (média deles). `None` com menos de 100 quadros.
    pub low_1_fps: Option<f32>,
    /// 0,1% low. `None` com menos de 1000 quadros.
    pub low_01_fps: Option<f32>,
    /// Desvio padrão do intervalo entre quadros, ms: o quanto o movimento treme.
    pub desvio_ms: f32,
    /// Quadros com intervalo maior que uma vez e meia o mediano, %.
    pub irregulares_pct: f32,
    /// Vezes por segundo que a área de trabalho é composta (0 = não medida). Numa sessão remota, varia
    /// com o cliente.
    pub tela_hz: f32,
    /// Custo do passo da simulação: mediana, ms.
    pub passo_p50_ms: f32,
    /// Custo do passo da simulação: p99, ms.
    pub passo_p99_ms: f32,
    /// Passo atual da simulação, ms.
    pub dt_ms: f32,
    /// Partículas vivas.
    pub particulas: u64,
    /// Quadros com a janela minimizada (o sistema limita a taxa; não servem de medida).
    pub quadros_ocultos: u64,
    /// Etapas do quadro.
    pub etapas: Vec<EtapaTempo>,
}

/// Quadro medido sem apresentar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MedidaForaDaTela {
    /// Quadros medidos.
    pub quadros: u32,
    /// Tamanho do desenho, px.
    pub tamanho: (u32, u32),
    /// Quadro médio, ms: leitura, desenho e a espera da placa, um depois do outro. No jogo eles se
    /// sobrepõem, então este é o pior caso.
    pub media_ms: f32,
    /// Mediana, ms.
    pub p50_ms: f32,
    /// 99% ficam abaixo, ms.
    pub p99_ms: f32,
    /// Pior, ms.
    pub pior_ms: f32,
    /// Parte da CPU (leitura do mundo e envio do desenho), média, ms.
    pub cpu_ms: f32,
    /// Interface, que fica fora destes quadros: média medida na tela, ms.
    pub interface_ms: f32,
}

/// Quadros seguidos gravados: `altura × largura × 4` bytes RGBA cada, um depois do outro.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SequenciaJogo {
    /// Arquivo gravado.
    pub arquivo: String,
    /// Largura, px.
    pub largura: u32,
    /// Altura, px.
    pub altura: u32,
    /// Número de cada quadro, na ordem do arquivo.
    pub quadros: Vec<u64>,
}

/// Roteiro com condição de fim: entradas em ordem e o que se espera ver.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoteiroJogo {
    /// Passos, um depois do outro.
    pub passos: Vec<PassoRoteiro>,
    /// Condição do jogo (linguagem de condições) que encerra com sucesso. Vazia = a vitória do
    /// jogo ou, sem regra de vitória, chegar ao fim dos passos.
    pub vitoria: String,
    /// Condição que encerra com falha. Vazia = a derrota do jogo.
    pub derrota: String,
    /// Limite de tempo de parede, s (0 = 120).
    pub limite_s: f32,
    /// Falha se aparecer erro de C# ou da engine.
    pub falhar_com_erros: bool,
}

/// Passo do roteiro: exatamente um dos campos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PassoRoteiro {
    /// Aperta entradas.
    Entrada(EntradaJogo),
    /// Navega a interface.
    Menu(AcaoMenu),
    /// Espera a condição valer; falha depois do limite, s.
    Esperar {
        /// Condição.
        condicao: String,
        /// Limite, s.
        limite_s: f32,
    },
    /// Confere a condição na hora.
    Conferir {
        /// Condição.
        condicao: String,
    },
    /// Guarda um print com este nome no resultado.
    Print(String),
}

/// Como está um roteiro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaseRoteiro {
    /// Nenhum roteiro ainda.
    #[default]
    Nenhum,
    /// Rodando.
    Rodando,
    /// Condição de vitória atingida.
    Vitoria,
    /// Condição de derrota atingida, conferência falsa ou espera estourada.
    Falha,
    /// Passou do limite de tempo.
    Tempo,
    /// Interrompido.
    Cancelado,
}

/// Andamento e resultado de um roteiro.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoRoteiro {
    /// Fase.
    pub fase: FaseRoteiro,
    /// Passo atual (a partir de 0).
    pub passo: u32,
    /// Total de passos.
    pub passos: u32,
    /// Tempo de parede, s.
    pub segundos: f32,
    /// Motivo do fim.
    pub motivo: String,
    /// Resultado da partida ao terminar: `vitoria`, `derrota` ou vazio.
    pub resultado: String,
    /// Erros de C#, da engine e do runtime durante o roteiro.
    pub erros: Vec<String>,
    /// Prints: nome e imagem (só depois do fim; durante o roteiro fica vazio).
    pub prints: Vec<(String, PrintJogo)>,
}

impl Resposta {
    /// Sucesso com dados.
    pub fn ok(id: u64, dados: &impl Serialize) -> Self {
        match serde_json::to_value(dados) {
            Ok(dados) => Self {
                id,
                dados,
                erro: None,
            },
            Err(e) => Self::falha(id, e.to_string()),
        }
    }

    /// Erro.
    pub fn falha(id: u64, erro: impl Into<String>) -> Self {
        Self {
            id,
            dados: Value::Null,
            erro: Some(erro.into()),
        }
    }
}

#[cfg(test)]
mod testes;
