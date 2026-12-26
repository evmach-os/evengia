//! Tipos comuns: funções, escolha de modelo, modelos, custo, licença, estado e contexto do pedido.

use crate::cancelamento::Cancelamento;
use crate::erro::ErroMotor;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::watch;
use tokio::task::AbortHandle;

/// Para que um modelo é usado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Funcao {
    /// Conversa com ferramentas.
    Conversa,
    /// Imagem.
    Imagem,
    /// Modelo 3D.
    Modelo3d,
    /// Voz (texto para fala).
    Voz,
    /// Transcrição (fala para texto).
    Transcricao,
    /// Música.
    Musica,
    /// Efeitos sonoros.
    Efeitos,
}

impl Funcao {
    /// Todas.
    pub const TODAS: [Funcao; 7] = [
        Funcao::Conversa,
        Funcao::Imagem,
        Funcao::Modelo3d,
        Funcao::Voz,
        Funcao::Transcricao,
        Funcao::Musica,
        Funcao::Efeitos,
    ];

    /// Nome de exibição.
    pub fn nome(self) -> &'static str {
        match self {
            Funcao::Conversa => "conversa",
            Funcao::Imagem => "imagem",
            Funcao::Modelo3d => "modelo 3D",
            Funcao::Voz => "voz",
            Funcao::Transcricao => "transcrição",
            Funcao::Musica => "música",
            Funcao::Efeitos => "efeitos sonoros",
        }
    }

    /// O recurso do motor que atende a função.
    pub fn recurso(self) -> Recurso {
        match self {
            Funcao::Conversa => Recurso::Conversa,
            Funcao::Imagem => Recurso::Imagem,
            Funcao::Modelo3d => Recurso::Modelo3d,
            Funcao::Voz => Recurso::Voz,
            Funcao::Transcricao => Recurso::Transcricao,
            Funcao::Musica => Recurso::Musica,
            Funcao::Efeitos => Recurso::Efeitos,
        }
    }
}

impl fmt::Display for Funcao {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.nome())
    }
}

/// Modelo de uma função.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Escolha {
    /// Usar o padrão definido no motor: o pedido vai sem modelo.
    #[default]
    Padrao,
    /// Um modelo específico, pelo id.
    Modelo(String),
}

impl Escolha {
    /// O id enviado ao motor (`None` = o padrão dele).
    pub fn id(&self) -> Option<&str> {
        match self {
            Escolha::Padrao => None,
            Escolha::Modelo(m) => Some(m),
        }
    }
}

/// Escolha de modelo por função. Função ausente = [`Escolha::Padrao`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Escolhas(BTreeMap<Funcao, Escolha>);

impl Escolhas {
    /// Arquivo das escolhas, dentro do projeto (área que as ferramentas da IA não alteram).
    pub const ARQUIVO: &'static str = ".evengia/ia-modelos.json";

    /// A escolha de uma função.
    pub fn obter(&self, funcao: Funcao) -> Escolha {
        self.0.get(&funcao).cloned().unwrap_or_default()
    }

    /// Troca a escolha de uma função.
    pub fn definir(&mut self, funcao: Funcao, escolha: Escolha) {
        match escolha {
            Escolha::Padrao => {
                self.0.remove(&funcao);
            }
            e => {
                self.0.insert(funcao, e);
            }
        }
    }

    /// Caminho no projeto.
    pub fn caminho(projeto: &Path) -> PathBuf {
        projeto.join(Self::ARQUIVO)
    }

    /// Lê as escolhas do projeto (arquivo ausente = tudo no padrão).
    pub fn carregar(projeto: &Path) -> Result<Self, ErroMotor> {
        let c = Self::caminho(projeto);
        match std::fs::read_to_string(&c) {
            Ok(t) => serde_json::from_str(&t)
                .map_err(|e| ErroMotor::Preferencias(format!("{}: {e}", c.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(ErroMotor::Preferencias(format!("{}: {e}", c.display()))),
        }
    }

    /// Grava as escolhas no projeto.
    pub fn salvar(&self, projeto: &Path) -> Result<(), ErroMotor> {
        let c = Self::caminho(projeto);
        let erro = |e: &dyn fmt::Display| ErroMotor::Preferencias(format!("{}: {e}", c.display()));
        if let Some(p) = c.parent() {
            std::fs::create_dir_all(p).map_err(|e| erro(&e))?;
        }
        let texto = serde_json::to_string_pretty(self).map_err(|e| erro(&e))?;
        let provisorio = c.with_extension("json.tmp");
        std::fs::write(&provisorio, texto).map_err(|e| erro(&e))?;
        std::fs::rename(&provisorio, &c).map_err(|e| erro(&e))
    }
}

/// O que um motor pode oferecer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recurso {
    /// Conversa com ferramentas.
    Conversa,
    /// Gerar imagem.
    Imagem,
    /// Gerar modelo 3D.
    Modelo3d,
    /// Aperfeiçoar um modelo 3D existente.
    Aperfeicoar3d,
    /// Voz.
    Voz,
    /// Transcrição.
    Transcricao,
    /// Música.
    Musica,
    /// Efeitos sonoros.
    Efeitos,
    /// Carregar e descarregar modelos da memória.
    Memoria,
    /// Tirar o fundo de uma imagem.
    Recorte,
    /// Consentimento dos modelos online.
    ConsentimentoOnline,
    /// Baixar modelos.
    Baixar,
    /// Reservar memória da placa para o jogo.
    ReservaPlaca,
}

impl Recurso {
    /// Todos.
    pub const TODOS: [Recurso; 13] = [
        Recurso::Conversa,
        Recurso::Imagem,
        Recurso::Modelo3d,
        Recurso::Aperfeicoar3d,
        Recurso::Voz,
        Recurso::Transcricao,
        Recurso::Musica,
        Recurso::Efeitos,
        Recurso::Memoria,
        Recurso::Recorte,
        Recurso::ConsentimentoOnline,
        Recurso::Baixar,
        Recurso::ReservaPlaca,
    ];

    /// Versão do protocolo do motor em que o recurso apareceu.
    pub fn protocolo_minimo(self) -> u32 {
        match self {
            Recurso::Conversa | Recurso::Memoria => 1,
            Recurso::ConsentimentoOnline => 3,
            Recurso::Modelo3d => 4,
            Recurso::Transcricao => 5,
            Recurso::Voz => 6,
            Recurso::Imagem | Recurso::Aperfeicoar3d => 7,
            Recurso::Recorte
            | Recurso::Musica
            | Recurso::Efeitos
            | Recurso::Baixar
            | Recurso::ReservaPlaca => 8,
        }
    }

    /// Os que um motor deste protocolo oferece.
    pub fn do_protocolo(versao: u32) -> BTreeSet<Recurso> {
        Self::TODOS
            .into_iter()
            .filter(|r| r.protocolo_minimo() <= versao)
            .collect()
    }
}

impl fmt::Display for Recurso {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Recurso::Conversa => "conversa",
            Recurso::Imagem => "geração de imagem",
            Recurso::Modelo3d => "geração de modelo 3D",
            Recurso::Aperfeicoar3d => "aperfeiçoamento de modelo 3D",
            Recurso::Voz => "voz",
            Recurso::Transcricao => "transcrição",
            Recurso::Musica => "geração de música",
            Recurso::Efeitos => "geração de efeitos sonoros",
            Recurso::Memoria => "controle de memória dos modelos",
            Recurso::Recorte => "recorte de fundo",
            Recurso::ConsentimentoOnline => "consentimento dos modelos online",
            Recurso::Baixar => "download de modelos",
            Recurso::ReservaPlaca => "reserva de memória da placa",
        })
    }
}

/// Onde um modelo está.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Situacao {
    /// O motor não informou.
    #[default]
    Desconhecida,
    /// Conhecido, mas não baixado.
    Ausente,
    /// Baixado, fora da memória.
    NoDisco,
    /// Carregando.
    Carregando,
    /// Na RAM.
    NaRam,
    /// Na memória da placa.
    NaVram,
    /// Pronto num provedor online.
    Online,
    /// Falhou.
    Erro,
}

/// Onde manter um modelo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Residencia {
    /// Como configurado no motor.
    #[default]
    Padrao,
    /// Só no disco.
    Disco,
    /// Na RAM.
    Ram,
    /// Na memória da placa.
    Vram,
}

/// O que um modelo de conversa aceita.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capacidades {
    /// Lê imagens.
    pub imagem: bool,
    /// Ouve áudio.
    pub audio: bool,
    /// Lê vídeo.
    pub video: bool,
    /// Raciocina antes de responder.
    pub pensamento: bool,
    /// Chama ferramentas.
    pub ferramentas: bool,
    /// Responde JSON por esquema.
    pub json: bool,
}

/// Preço de um modelo pago, em dólares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Preco {
    /// Por milhão de tokens de entrada.
    pub entrada_por_milhao: f64,
    /// Por milhão de tokens de saída.
    pub saida_por_milhao: f64,
    /// Por geração (imagem, 3D, música...).
    pub por_geracao: f64,
}

impl Preco {
    /// Custo de um uso de conversa.
    pub fn custo(&self, uso: &Uso) -> f64 {
        (f64::from(uso.entrada) * self.entrada_por_milhao
            + f64::from(uso.saida) * self.saida_por_milhao)
            / 1e6
    }
}

/// Licença de um modelo ou do que ele gera.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Licenca {
    /// Nome (`apache-2.0`, `stability-community`...).
    pub nome: String,
    /// Endereço do texto.
    pub url: Option<String>,
    /// Restrição que o usuário precisa conhecer (`None` = sem restrição conhecida).
    pub restricao: Option<String>,
    /// Exige aceite antes do primeiro uso.
    pub exige_aceite: bool,
}

/// Se um modelo local cabe na memória, nas contas do motor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cabe {
    /// O motor não disse.
    #[default]
    NaoSei,
    /// Cabe com a memória livre de agora.
    Agora,
    /// Cabe, se outros modelos ou programas liberarem memória.
    SeLiberar,
    /// Não cabe neste computador.
    Nao,
}

/// Um modelo conhecido pelo motor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ModeloInfo {
    /// Id usado em [`Escolha::Modelo`].
    pub id: String,
    /// Nome de exibição.
    pub nome: String,
    /// Funções que atende.
    pub funcoes: BTreeSet<Funcao>,
    /// Funções em que é o padrão do motor.
    pub padrao_em: BTreeSet<Funcao>,
    /// Situação.
    pub situacao: Situacao,
    /// Progresso da carga ou do download, 0 a 1.
    pub progresso: f32,
    /// Dispositivo (`cpu`, `gpu:0`), quando local.
    pub dispositivo: String,
    /// O que aceita na conversa.
    pub capacidades: Capacidades,
    /// Tokens de contexto (0 = não informado).
    pub contexto_max: u32,
    /// Bytes na RAM.
    pub bytes_ram: u64,
    /// Bytes na placa.
    pub bytes_vram: u64,
    /// Bytes em disco.
    pub bytes_disco: u64,
    /// Se cabe na memória deste computador agora.
    pub cabe: Cabe,
    /// Roda fora da máquina (`None` = o motor não informou).
    pub online: Option<bool>,
    /// Provedor, se informado.
    pub provedor: Option<String>,
    /// Preço (`None` = desconhecido).
    pub preco: Option<Preco>,
    /// Licença, se informada.
    pub licenca: Option<Licenca>,
    /// Erro da carga.
    pub erro: Option<String>,
}

/// Uma placa de vídeo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placa {
    /// Índice.
    pub indice: u32,
    /// Nome.
    pub nome: String,
    /// Memória total, bytes.
    pub vram_total: u64,
    /// Memória livre, bytes.
    pub vram_livre: u64,
}

/// Retrato do motor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EstadoMotor {
    /// Versão do programa.
    pub versao_motor: String,
    /// Versão do protocolo.
    pub versao_protocolo: u32,
    /// O que esta combinação de motor e cliente oferece.
    pub recursos: BTreeSet<Recurso>,
    /// Modelos.
    pub modelos: Vec<ModeloInfo>,
    /// Clientes conectados.
    pub clientes: u32,
    /// Sessões abertas.
    pub sessoes: u32,
    /// Pedidos na fila.
    pub na_fila: u32,
    /// RAM total.
    pub ram_total: u64,
    /// RAM livre.
    pub ram_livre: u64,
    /// Placas.
    pub placas: Vec<Placa>,
}

impl EstadoMotor {
    /// Maior memória livre entre as placas (`None` = nenhuma placa informada).
    pub fn vram_livre(&self) -> Option<u64> {
        self.placas.iter().map(|p| p.vram_livre).max()
    }
}

/// Quem respondeu e onde executou.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origem {
    /// Modelo que de fato respondeu.
    pub modelo: String,
    /// Provedor, se informado.
    pub provedor: Option<String>,
    /// Executou fora da máquina (`None` = o motor não informou).
    pub online: Option<bool>,
    /// Dispositivo, quando local.
    pub dispositivo: Option<String>,
}

impl fmt::Display for Origem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.modelo.is_empty() {
            "modelo não informado"
        } else {
            &self.modelo
        })?;
        if let Some(p) = &self.provedor {
            write!(f, " · {p}")?;
        }
        f.write_str(match self.online {
            Some(true) => " · online",
            Some(false) => " · nesta máquina",
            None => " · local de execução não informado",
        })
    }
}

/// Tokens de uma resposta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uso {
    /// Tokens no contexto ao começar.
    pub entrada: u32,
    /// Desses, os que já estavam prontos.
    pub reusados: u32,
    /// Tokens gerados.
    pub saida: u32,
}

impl Uso {
    /// Tokens que contam para o teto: os processados agora e os gerados.
    pub fn cobraveis(&self) -> u64 {
        u64::from(self.entrada.saturating_sub(self.reusados)) + u64::from(self.saida)
    }
}

/// Custo de uma resposta ou geração.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Custo {
    /// O motor não informou e o preço do modelo não é conhecido.
    #[default]
    Desconhecido,
    /// Dólares (zero = sem cobrança).
    Dolares(f64),
}

impl Custo {
    /// Valor em dólares, se conhecido.
    pub fn dolares(self) -> Option<f64> {
        match self {
            Custo::Desconhecido => None,
            Custo::Dolares(v) => Some(v),
        }
    }
}

impl fmt::Display for Custo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Custo::Desconhecido => f.write_str("custo não informado"),
            Custo::Dolares(v) => write!(f, "US$ {v:.4}"),
        }
    }
}

/// Andamento de um pedido longo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Progresso {
    /// O que está fazendo.
    pub etapa: String,
    /// 0 a 1 (`None` = sem estimativa).
    pub fracao: Option<f32>,
    /// Posição na fila (`None` = já começou).
    pub posicao_fila: Option<u32>,
    /// Tarefa no motor, para [`crate::Motor::custo_da_tarefa`].
    #[serde(default)]
    pub tarefa: Option<String>,
}

/// O que o usuário já aceitou para um pedido.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Aceite {
    /// Custo máximo aceito, em dólares.
    pub custo_max: f64,
    /// Aceita gerar sem saber o preço.
    pub preco_desconhecido: bool,
    /// Aceita a licença do modelo.
    pub licenca: bool,
}

/// Acompanhamento de um pedido: cancelamento, progresso e aceite.
#[derive(Clone, Default)]
pub struct Contexto {
    /// Sinal de cancelamento.
    pub cancelar: Cancelamento,
    /// Recebe o andamento (chamado na tarefa do pedido; não pode bloquear).
    pub progresso: Option<Arc<dyn Fn(Progresso) + Send + Sync>>,
    /// O que o usuário já aceitou.
    pub aceite: Aceite,
}

impl fmt::Debug for Contexto {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Contexto")
            .field("cancelado", &self.cancelar.cancelado())
            .field("aceite", &self.aceite)
            .finish_non_exhaustive()
    }
}

impl Contexto {
    /// Contexto com um sinal de cancelamento.
    pub fn com_cancelamento(cancelar: Cancelamento) -> Self {
        Self {
            cancelar,
            ..Self::default()
        }
    }

    /// Informa o andamento, se alguém escuta.
    pub fn informar(&self, p: Progresso) {
        if let Some(f) = &self.progresso {
            f(p);
        }
    }
}

/// Aceite dado por uma pessoa, depois de ler o texto na tela.
///
/// Só a interface cria um: nenhum agente, ferramenta ou script pode aceitar licença ou envio de
/// dados em nome do usuário.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AceitePessoa {
    versao: String,
}

impl AceitePessoa {
    /// Registra o aceite da versão do texto que foi mostrada. **Só** no clique de uma pessoa.
    pub fn registrar(versao_mostrada: impl Into<String>) -> Self {
        Self {
            versao: versao_mostrada.into(),
        }
    }

    /// A versão do texto aceita.
    pub fn versao(&self) -> &str {
        &self.versao
    }
}

/// Provedor de modelos online.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvedorOnline {
    /// Id (`anthropic`).
    pub id: String,
    /// Nome de exibição.
    pub nome: String,
    /// Há chave configurada no motor. A chave em si nunca sai dele.
    pub chave_configurada: bool,
}

/// Consentimento para mandar dados a provedores online.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConsentimentoOnline {
    /// Aceito.
    pub aceito: bool,
    /// Versão do texto que vale agora.
    pub versao: String,
    /// Título.
    pub titulo: String,
    /// Texto, para mostrar inteiro.
    pub texto: String,
    /// Provedores.
    pub provedores: Vec<ProvedorOnline>,
}

/// Uso comercial do que um modelo gera.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsoComercial {
    /// Livre.
    Livre,
    /// Permitido até um limite.
    ComLimite,
    /// Proibido.
    Proibido,
    /// Não informado.
    #[default]
    Desconhecido,
}

/// Situação de um download.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoBaixa {
    /// Não baixado.
    #[default]
    Ausente,
    /// Na fila.
    NaFila,
    /// Baixando.
    Baixando,
    /// Conferindo os arquivos.
    Conferindo,
    /// Pronto.
    Pronto,
    /// Falhou.
    Erro,
    /// Parado; continua de onde parou.
    Cancelado,
}

/// Modelo que o motor sabe baixar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Baixavel {
    /// Função.
    pub funcao: Funcao,
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// Descrição.
    pub descricao: String,
    /// Tamanho do download.
    pub bytes: u64,
    /// Já baixados.
    pub bytes_baixados: u64,
    /// Situação.
    pub estado: EstadoBaixa,
    /// Erro do último download.
    pub erro: Option<String>,
    /// Licença. Com [`Licenca::exige_aceite`], baixar pede um [`AceitePessoa`].
    pub licenca: Licenca,
    /// Versão do texto da licença, para o aceite.
    pub versao_licenca: String,
    /// Uso comercial.
    pub uso_comercial: UsoComercial,
    /// Memória da placa no pico, bytes (0 = não usa ou não informada).
    pub bytes_vram: u64,
    /// Recomendado pelo motor.
    pub recomendado: bool,
}

/// O que há para baixar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Baixaveis {
    /// Modelos.
    pub modelos: Vec<Baixavel>,
    /// Espaço livre no disco dos modelos, bytes.
    pub disco_livre: u64,
}

/// Pedido de memória para o jogo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PedidoReserva {
    /// Nome do programa.
    pub cliente: String,
    /// Nome da placa, como em [`Placa::nome`] (vazio = a que o motor usaria primeiro).
    pub placa: String,
    /// Bytes da placa que o motor não deve ocupar.
    pub bytes_vram: u64,
    /// Bytes de RAM que o motor não deve ocupar.
    pub bytes_ram: u64,
}

/// Situação de uma reserva.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EstadoReserva {
    /// O motor está cumprindo a reserva (falso enquanto ele está fechado).
    pub ativa: bool,
    /// A memória pedida já está livre.
    pub atendida: bool,
    /// Memória livre na placa.
    pub vram_livre: u64,
    /// RAM livre.
    pub ram_livre: u64,
    /// O que falta liberar.
    pub esperando: String,
}

/// Reserva em vigor. Vale enquanto este valor existir; se o motor reabrir, ela é refeita.
#[derive(Debug)]
pub struct Reserva {
    estado: watch::Receiver<EstadoReserva>,
    tarefa: AbortHandle,
}

impl Reserva {
    /// Reserva mantida por uma tarefa, abortada ao soltar.
    pub(crate) fn nova(estado: watch::Receiver<EstadoReserva>, tarefa: AbortHandle) -> Self {
        Self { estado, tarefa }
    }

    /// Situação agora.
    pub fn estado(&self) -> EstadoReserva {
        self.estado.borrow().clone()
    }

    /// Espera a próxima mudança.
    pub async fn mudou(&mut self) -> EstadoReserva {
        if self.estado.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
        self.estado()
    }
}

impl Drop for Reserva {
    fn drop(&mut self) {
        self.tarefa.abort();
    }
}
