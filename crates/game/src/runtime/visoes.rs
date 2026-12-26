//! Visões só de leitura das regras de jogabilidade, para a HUD, a `api` e os scripts.

/// Estado de combate de uma entidade.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CombateView {
    /// Entidade.
    pub entidade: String,
    /// Vida.
    pub vida: f32,
    /// Vida máxima.
    pub vida_max: f32,
    /// Arma empunhada (vazio = nenhuma).
    pub arma: String,
    /// Nome da arma.
    pub arma_nome: String,
    /// Tiros no pente (`None` = não gasta munição).
    pub pente: Option<u32>,
    /// Munição na reserva (`None` = infinita).
    pub reserva: Option<u32>,
    /// Andamento da recarga, 0..1 (`None` = não está recarregando).
    pub recarga: Option<f32>,
    /// Fôlego atual e máximo (`None` = não cansa).
    pub folego: Option<(f32, f32)>,
    /// Estados passageiros e o tempo que resta, s.
    pub estados: Vec<(String, f32)>,
    /// Está em guarda.
    pub defendendo: bool,
    /// Não sofre dano agora.
    pub invulneravel: bool,
    /// Armas disponíveis, na ordem de troca.
    pub armas: Vec<String>,
}

/// Necessidade de uma entidade.
#[derive(Clone, Debug, PartialEq)]
pub struct NecessidadeView {
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// Valor.
    pub valor: f32,
    /// Máximo.
    pub maximo: f32,
}

/// Oferta com preço e estoque atuais.
#[derive(Clone, Debug, PartialEq)]
pub struct OfertaView {
    /// Item.
    pub item: String,
    /// Nome do item.
    pub nome: String,
    /// Preço de compra.
    pub compra: Option<u32>,
    /// Preço de venda.
    pub venda: Option<u32>,
    /// Estoque (`None` = infinito).
    pub estoque: Option<u32>,
}

/// Loja.
#[derive(Clone, Debug, PartialEq)]
pub struct LojaView {
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// Dinheiro do comprador.
    pub saldo: u32,
    /// Ofertas.
    pub ofertas: Vec<OfertaView>,
}

/// Receita com a situação para quem pergunta.
#[derive(Clone, Debug, PartialEq)]
pub struct ReceitaView {
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// Dá para fazer agora.
    pub disponivel: bool,
    /// Por que não.
    pub motivo: Option<String>,
}

/// Situação de um corredor.
#[derive(Clone, Debug, PartialEq)]
pub struct CorredorView {
    /// Entidade.
    pub entidade: String,
    /// Posição (1 = primeiro).
    pub posicao: u32,
    /// Volta atual (1..).
    pub volta: u32,
    /// Próximo ponto de volta.
    pub proximo_ponto: u32,
    /// Melhor volta, s.
    pub melhor_volta_s: Option<f64>,
    /// Tempo final, s (`None` = ainda correndo).
    pub chegada_s: Option<f64>,
}

/// Corrida.
#[derive(Clone, Debug, PartialEq)]
pub struct CorridaView {
    /// Id.
    pub id: String,
    /// Voltas.
    pub voltas: u32,
    /// Contagem regressiva restante, s (0 = largou).
    pub contagem_s: f64,
    /// Tempo desde a largada, s.
    pub tempo_s: f64,
    /// Corredores, do primeiro ao último.
    pub corredores: Vec<CorredorView>,
}
