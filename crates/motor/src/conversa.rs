//! Conversa: mensagens, ferramentas, eventos e a [`Sessao`] com histórico próprio e reconexão.

use crate::erro::ErroMotor;
use crate::fiscal::{Fiscal, GuardaConversa};
use crate::recuperar::recuperar_com_trecho;
use crate::tipos::{Contexto, Custo, Funcao, ModeloInfo, Origem, Uso};
use crate::transporte::{SessaoTransporte, Transporte};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// Quem fala.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Papel {
    /// Usuário (ou a engine, em nome dele).
    Usuario,
    /// Modelo.
    Assistente,
    /// Resultado de ferramenta.
    Ferramenta,
}

/// Imagem codificada (PNG, JPEG, WebP...).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Imagem {
    /// Tipo MIME.
    pub mime: String,
    /// Bytes do arquivo.
    #[serde(with = "em_base64")]
    pub dados: Arc<Vec<u8>>,
}

impl Imagem {
    /// Imagem a partir dos bytes do arquivo; o tipo sai da assinatura.
    pub fn nova(dados: Vec<u8>) -> Result<Self, ErroMotor> {
        let mime = match dados.as_slice() {
            [0x89, b'P', b'N', b'G', ..] => "image/png",
            [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
            [
                b'R',
                b'I',
                b'F',
                b'F',
                _,
                _,
                _,
                _,
                b'W',
                b'E',
                b'B',
                b'P',
                ..,
            ] => "image/webp",
            [b'G', b'I', b'F', b'8', ..] => "image/gif",
            [b'B', b'M', ..] => "image/bmp",
            _ => {
                return Err(ErroMotor::PedidoInvalido(
                    "a imagem precisa ser PNG, JPEG, WebP, GIF ou BMP".into(),
                ));
            }
        };
        Ok(Self {
            mime: mime.into(),
            dados: Arc::new(dados),
        })
    }
}

mod em_base64 {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::sync::Arc;

    pub fn serialize<S: Serializer>(v: &Arc<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v.as_slice()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<Vec<u8>>, D::Error> {
        let t = String::deserialize(d)?;
        STANDARD
            .decode(t)
            .map(Arc::new)
            .map_err(serde::de::Error::custom)
    }
}

/// Uma chamada de ferramenta pedida pelo modelo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChamadaFerramenta {
    /// Id da chamada.
    pub id: String,
    /// Ferramenta.
    pub nome: String,
    /// Argumentos.
    pub argumentos: Value,
    /// O modelo escreveu a chamada como texto e ela foi recuperada.
    #[serde(default)]
    pub recuperada: bool,
    /// Os argumentos não eram JSON válido (o texto original); a chamada não deve ser executada.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalida: Option<String>,
}

/// Resultado de uma ferramenta.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResultadoFerramenta {
    /// Id da chamada.
    pub chamada_id: String,
    /// Ferramenta.
    pub nome: String,
    /// Texto ou JSON.
    pub conteudo: String,
    /// Responde a uma chamada recuperada do texto (o motor não a conhece).
    #[serde(default)]
    pub recuperada: bool,
}

/// Um pedaço de mensagem.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Parte {
    /// Texto.
    Texto(String),
    /// Imagem.
    Imagem(Imagem),
    /// Chamada feita pelo modelo.
    Chamada(ChamadaFerramenta),
    /// Resultado de uma chamada.
    Resultado(ResultadoFerramenta),
}

/// Uma mensagem do histórico.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mensagem {
    /// Quem fala.
    pub papel: Papel,
    /// Conteúdo.
    pub partes: Vec<Parte>,
}

impl Mensagem {
    /// Texto do usuário.
    pub fn usuario(texto: impl Into<String>) -> Self {
        Self {
            papel: Papel::Usuario,
            partes: vec![Parte::Texto(texto.into())],
        }
    }

    /// Texto do modelo.
    pub fn assistente(texto: impl Into<String>) -> Self {
        Self {
            papel: Papel::Assistente,
            partes: vec![Parte::Texto(texto.into())],
        }
    }

    /// Resultados das ferramentas de uma rodada.
    pub fn resultados(resultados: Vec<ResultadoFerramenta>) -> Self {
        Self {
            papel: Papel::Ferramenta,
            partes: resultados.into_iter().map(Parte::Resultado).collect(),
        }
    }

    /// Acrescenta imagens.
    pub fn com_imagens(mut self, imagens: impl IntoIterator<Item = Imagem>) -> Self {
        self.partes.extend(imagens.into_iter().map(Parte::Imagem));
        self
    }

    /// Só o texto.
    pub fn texto(&self) -> String {
        self.partes
            .iter()
            .filter_map(|p| match p {
                Parte::Texto(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Chamadas feitas nesta mensagem.
    pub fn chamadas(&self) -> impl Iterator<Item = &ChamadaFerramenta> {
        self.partes.iter().filter_map(|p| match p {
            Parte::Chamada(c) => Some(c),
            _ => None,
        })
    }
}

/// Ferramenta oferecida ao modelo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ferramenta {
    /// Nome.
    pub nome: String,
    /// O que faz.
    pub descricao: String,
    /// JSON Schema dos argumentos.
    pub esquema: Value,
}

/// Parâmetros da geração.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpcoesConversa {
    /// Teto de tokens de cada resposta. Sempre enviado: o padrão do motor (256) corta chamadas
    /// de ferramenta no meio.
    pub max_tokens: u32,
    /// Temperatura (`None` = a do motor).
    pub temperatura: Option<f32>,
    /// Corte top-k.
    pub top_k: Option<u32>,
    /// Corte top-p.
    pub top_p: Option<f32>,
    /// Semente.
    pub semente: Option<u64>,
    /// Raciocínio (`None` = o do motor).
    pub pensar: Option<bool>,
    /// Textos que encerram a geração.
    pub parar_em: Vec<String>,
    /// Prioridade na fila.
    pub prioridade: i32,
}

impl Default for OpcoesConversa {
    fn default() -> Self {
        Self {
            max_tokens: 8192,
            temperatura: None,
            top_k: None,
            top_p: None,
            semente: None,
            pensar: None,
            parar_em: Vec::new(),
            prioridade: 0,
        }
    }
}

/// Como abrir uma conversa.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Abertura {
    /// Nome da sessão (aparece no motor).
    pub nome: String,
    /// Modelo (`None` = o padrão do motor).
    pub modelo: Option<String>,
    /// Instruções de sistema.
    pub sistema: String,
    /// Ferramentas.
    pub ferramentas: Vec<Ferramenta>,
    /// Parâmetros.
    pub opcoes: OpcoesConversa,
}

/// Pergunta avulsa.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PedidoPergunta {
    /// Modelo (`None` = o padrão do motor).
    pub modelo: Option<String>,
    /// Instruções de sistema.
    pub sistema: String,
    /// Mensagens; a última é do usuário.
    pub mensagens: Vec<Mensagem>,
    /// Parâmetros.
    pub opcoes: OpcoesConversa,
    /// JSON Schema da resposta.
    pub esquema: Option<Value>,
}

/// Por que a geração parou.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motivo {
    /// Terminou.
    #[default]
    Fim,
    /// Bateu no teto de tokens: a resposta está cortada.
    Limite,
    /// Cancelada.
    Cancelado,
    /// Texto de parada.
    Parada,
    /// Pediu ferramentas.
    Ferramenta,
    /// Outro, como o motor escreveu.
    Outro(String),
}

/// Resposta completa.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RespostaConversa {
    /// Texto, sem o raciocínio.
    pub texto: String,
    /// Raciocínio.
    pub pensamento: String,
    /// Motivo da parada.
    pub motivo: Motivo,
    /// Chamadas de ferramenta, na ordem.
    pub chamadas: Vec<ChamadaFerramenta>,
    /// Tokens.
    pub uso: Uso,
    /// Quem respondeu.
    pub origem: Origem,
    /// Custo.
    pub custo: Custo,
    /// Tempo total, ms.
    pub ms: f64,
}

/// O que acontece durante a geração.
#[derive(Clone, Debug, PartialEq)]
pub enum EventoConversa {
    /// Pedaço da resposta.
    Texto(String),
    /// Pedaço do raciocínio.
    Pensamento(String),
    /// Na fila (1 = o próximo).
    Fila(u32),
    /// O modelo pediu uma ferramenta.
    Chamada(ChamadaFerramenta),
    /// A conexão caiu: o texto parcial desta resposta deve ser descartado.
    Reconectando {
        /// Tentativa.
        tentativa: u32,
        /// O que houve.
        motivo: String,
    },
    /// Aviso para o usuário.
    Aviso(String),
}

/// Conversa em fluxo com ferramentas.
///
/// O histórico daqui é a fonte da verdade. Se a conexão cai, uma sessão nova é aberta no motor com
/// o histórico inteiro e o último pedido é repetido, sem depender do que o motor guardou.
pub struct Sessao {
    transporte: Arc<dyn Transporte>,
    abertura: Abertura,
    historico: Vec<Mensagem>,
    /// No `Mutex` só para a sessão ser `Sync`; o acesso é sempre por `get_mut`.
    aberta: Option<Mutex<Box<dyn SessaoTransporte>>>,
    fiscal: Arc<RwLock<Option<Arc<dyn Fiscal>>>>,
    /// O modelo que atende, quando o motor informa.
    modelo: Option<ModeloInfo>,
    /// Tentativas de reabrir depois de uma queda.
    pub tentativas: u32,
    /// Espera antes da primeira nova tentativa (dobra a cada uma, até 30 s).
    pub espera: Duration,
}

impl std::fmt::Debug for Sessao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sessao")
            .field("nome", &self.abertura.nome)
            .field("mensagens", &self.historico.len())
            .field("aberta", &self.aberta.is_some())
            .finish_non_exhaustive()
    }
}

impl Sessao {
    pub(crate) fn nova(
        transporte: Arc<dyn Transporte>,
        abertura: Abertura,
        historico: Vec<Mensagem>,
        fiscal: Arc<RwLock<Option<Arc<dyn Fiscal>>>>,
    ) -> Self {
        Self {
            transporte,
            fiscal,
            abertura,
            historico,
            aberta: None,
            modelo: None,
            tentativas: 4,
            espera: Duration::from_millis(500),
        }
    }

    /// Histórico confirmado.
    pub fn historico(&self) -> &[Mensagem] {
        &self.historico
    }

    /// O modelo que atende, quando o motor informa (depois do primeiro envio).
    pub fn modelo(&self) -> Option<&ModeloInfo> {
        self.modelo.as_ref()
    }

    /// Como a conversa foi aberta.
    pub fn abertura(&self) -> &Abertura {
        &self.abertura
    }

    /// Troca o histórico (compactação). A sessão do motor é refeita no próximo envio.
    pub async fn trocar_historico(&mut self, historico: Vec<Mensagem>) {
        self.fechar().await;
        self.historico = historico;
    }

    /// Troca modelo, instruções, ferramentas ou parâmetros. Vale no próximo envio.
    pub async fn trocar_abertura(&mut self, abertura: Abertura) {
        if abertura != self.abertura {
            self.fechar().await;
            self.abertura = abertura;
        }
    }

    /// Fecha a sessão no motor; o histórico fica.
    pub async fn fechar(&mut self) {
        if let Some(s) = self.aberta.take()
            && let Err(e) = s
                .into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .fechar()
                .await
        {
            tracing::debug!("sessão do motor não fechou: {e}");
        }
    }

    async fn tentar(
        &mut self,
        mensagens: &[Mensagem],
        ctx: &Contexto,
        eventos: &(dyn Fn(EventoConversa) + Send + Sync),
    ) -> Result<RespostaConversa, ErroMotor> {
        let nova = self.aberta.is_none();
        if nova {
            let s = self
                .transporte
                .abrir(self.abertura.clone(), ctx.clone())
                .await?;
            // Vale quem abriu de fato: o padrão do motor pode ter ido para a reserva.
            self.modelo = modelo_da_conversa(&*self.transporte, Some(s.modelo())).await;
            self.aberta = Some(Mutex::new(s));
        }
        let fiscal = self
            .fiscal
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let guarda =
            GuardaConversa::abrir(fiscal, self.modelo.as_ref(), self.previsto(mensagens)).await?;
        let Some(s) = self.aberta.as_mut() else {
            return Err(ErroMotor::MotorIndisponivel("a sessão não abriu".into()));
        };
        let s = s.get_mut().unwrap_or_else(|e| e.into_inner());
        let mut r = async {
            if nova && !self.historico.is_empty() {
                s.adicionar(self.historico.clone(), ctx.clone()).await?;
            }
            s.gerar(mensagens.to_vec(), ctx.clone(), eventos).await
        }
        .await;
        if let Ok(r) = &mut r {
            completar_custo(r, self.modelo.as_ref());
        }
        if let Some(g) = guarda {
            g.acertar(r.as_ref().map(|r| (r.uso, r.custo)));
        }
        let r = r?;
        conferir_origem(&r, self.modelo.as_ref())?;
        Ok(r)
    }

    /// Tokens que a próxima resposta pode usar.
    fn previsto(&self, novas: &[Mensagem]) -> Uso {
        previsto(
            &self.abertura.sistema,
            self.abertura
                .ferramentas
                .iter()
                .map(|f| f.descricao.len() + f.esquema.to_string().len())
                .sum(),
            self.historico.iter().chain(novas),
            self.abertura.opcoes.max_tokens,
        )
    }

    /// Envia mensagens e gera a resposta. As duas só entram no histórico se der certo; no
    /// cancelamento, entram só as enviadas (resultados de ferramentas já executadas não se perdem).
    pub async fn enviar(
        &mut self,
        mensagens: Vec<Mensagem>,
        ctx: &Contexto,
        eventos: &(dyn Fn(EventoConversa) + Send + Sync),
    ) -> Result<RespostaConversa, ErroMotor> {
        let mut espera = self.espera;
        let mut tentativa = 0;
        let mut resposta = loop {
            if ctx.cancelar.cancelado() {
                self.historico.extend(mensagens);
                self.aberta = None;
                return Err(ErroMotor::Cancelado);
            }
            match self.tentar(&mensagens, ctx, eventos).await {
                Ok(r) => break r,
                Err(e) if e.perdeu_sessao() && tentativa < self.tentativas => {
                    self.aberta = None;
                    tentativa += 1;
                    eventos(EventoConversa::Reconectando {
                        tentativa,
                        motivo: e.to_string(),
                    });
                    tokio::select! {
                        _ = tokio::time::sleep(espera) => {}
                        _ = ctx.cancelar.esperar() => {}
                    }
                    espera = (espera * 2).min(Duration::from_secs(30));
                }
                Err(e) => {
                    // O motor pode ter ficado com meia conversa: a próxima abre do histórico.
                    self.aberta = None;
                    if e == ErroMotor::Cancelado {
                        self.historico.extend(mensagens);
                    }
                    return Err(e);
                }
            }
        };
        self.recuperar(&mensagens, &mut resposta, eventos);
        let mut partes = Vec::new();
        if !resposta.texto.trim().is_empty() {
            partes.push(Parte::Texto(resposta.texto.clone()));
        }
        partes.extend(resposta.chamadas.iter().cloned().map(Parte::Chamada));
        self.historico.extend(mensagens);
        if !partes.is_empty() {
            self.historico.push(Mensagem {
                papel: Papel::Assistente,
                partes,
            });
        }
        Ok(resposta)
    }

    /// Chamada escrita como texto no fim da resposta vira chamada, a não ser que o trecho seja
    /// cópia de um dado lido por ferramenta (texto de arquivo não dispara ferramenta).
    fn recuperar(
        &self,
        novas: &[Mensagem],
        r: &mut RespostaConversa,
        eventos: &(dyn Fn(EventoConversa) + Send + Sync),
    ) {
        if !r.chamadas.is_empty() || r.motivo == Motivo::Limite {
            return;
        }
        let nomes: Vec<&str> = self
            .abertura
            .ferramentas
            .iter()
            .map(|f| f.nome.as_str())
            .collect();
        let Some((chamadas, inicio)) = recuperar_com_trecho(&r.texto, &nomes) else {
            return;
        };
        let trecho = r.texto[inicio..].trim();
        let copiado = self
            .historico
            .iter()
            .chain(novas)
            .flat_map(|m| &m.partes)
            .any(|p| matches!(p, Parte::Resultado(x) if x.conteudo.contains(trecho)));
        if copiado {
            eventos(EventoConversa::Aviso(
                "o modelo repetiu uma chamada de ferramenta que veio de um arquivo; ela foi ignorada"
                    .into(),
            ));
            return;
        }
        r.texto.truncate(inicio);
        r.texto.truncate(r.texto.trim_end().len());
        r.motivo = Motivo::Ferramenta;
        for c in &chamadas {
            eventos(EventoConversa::Chamada(c.clone()));
        }
        r.chamadas = chamadas;
    }
}

/// O modelo de conversa que vai atender: o pedido ou o padrão do motor.
pub(crate) async fn modelo_da_conversa(
    t: &dyn Transporte,
    pedido: Option<&str>,
) -> Option<ModeloInfo> {
    t.modelos(Some(Funcao::Conversa))
        .await
        .ok()?
        .into_iter()
        .find(|m| match pedido {
            Some(id) => m.id == id,
            None => m.padrao_em.contains(&Funcao::Conversa),
        })
}

/// Autorizado como local e respondido online: o motor trocou de modelo no meio do pedido. O uso já
/// foi contado; a resposta é recusada e quem chamou para.
pub(crate) fn conferir_origem(
    r: &RespostaConversa,
    modelo: Option<&ModeloInfo>,
) -> Result<(), ErroMotor> {
    let autorizado_local = modelo.is_some_and(|m| m.online == Some(false));
    if autorizado_local && r.origem.online == Some(true) {
        return Err(ErroMotor::ForaDoOrcamento(format!(
            "o motor-llm trocou o modelo deste computador por um online ({}) no meio do pedido; a resposta foi descartada. Confira a reserva do padrão no motor-llm ou escolha o modelo.",
            r.origem.modelo
        )));
    }
    Ok(())
}

/// Sem custo informado pelo motor, calcula pelo preço do modelo, se houver.
pub(crate) fn completar_custo(r: &mut RespostaConversa, modelo: Option<&ModeloInfo>) {
    if r.custo == Custo::Desconhecido
        && let Some(p) = modelo.and_then(|m| m.preco)
    {
        r.custo = Custo::Dolares(p.custo(&r.uso));
    }
}

/// Tokens fixos de cada mensagem (papel e marcações do modelo).
const POR_MENSAGEM: usize = 8;

/// Estimativa folgada, sempre para cima: três letras por token, 1.200 tokens por imagem e o custo fixo
/// de cada mensagem.
pub(crate) fn previsto<'a>(
    sistema: &str,
    ferramentas: usize,
    mensagens: impl Iterator<Item = &'a Mensagem>,
    max_tokens: u32,
) -> Uso {
    let mut quantas = 1; // as instruções de sistema
    let letras: usize = mensagens
        .inspect(|_| quantas += 1)
        .flat_map(|m| &m.partes)
        .map(|p| match p {
            Parte::Texto(t) => t.len(),
            Parte::Imagem(_) => 3600,
            Parte::Chamada(c) => c.nome.len() + c.argumentos.to_string().len(),
            Parte::Resultado(r) => r.conteudo.len(),
        })
        .sum();
    let total = (sistema.len() + ferramentas + letras).div_ceil(3) + quantas * POR_MENSAGEM;
    Uso {
        entrada: u32::try_from(total).unwrap_or(u32::MAX),
        reusados: 0,
        saida: max_tokens,
    }
}
