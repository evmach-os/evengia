//! Formato `*.ui.ron` (versão [`UI_FORMAT_VERSION`]): documento com tema e telas; cada tela tem
//! uma árvore de widgets em unidades virtuais (referência 1920 × 1080).
//!
//! RON padrão, sem extensões: variantes que embrulham uma estrutura levam parênteses duplos
//! (`Botao((texto: "Jogar", acao: IniciarJogo("cenas/inicial.scene.ron")))`); campos de texto
//! vazios significam "não definido" (sem `Some(...)`).

use crate::data::ComandoJogo;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use world::Value;

/// Versão atual do formato `*.ui.ron`.
pub const UI_FORMAT_VERSION: u32 = 1;

/// Largura da tela de referência, em unidades virtuais.
pub const REF_LARGURA: f32 = 1920.0;
/// Altura da tela de referência, em unidades virtuais.
pub const REF_ALTURA: f32 = 1080.0;

/// Documento de interface (um arquivo `*.ui.ron`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiDocumento {
    /// Versão do formato.
    pub version: u32,
    /// Tema (cores nomeadas, fonte, estilos); os temas de todos os documentos se somam.
    pub tema: Tema,
    /// Telas.
    pub telas: Vec<Tela>,
}

impl Default for UiDocumento {
    fn default() -> Self {
        Self {
            version: UI_FORMAT_VERSION,
            tema: Tema::default(),
            telas: Vec::new(),
        }
    }
}

/// Tipo de tela.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum TipoTela {
    /// Menu de tela cheia (principal, opções, inventário): recebe foco.
    #[default]
    Menu,
    /// HUD do jogo: não recebe foco, fica por baixo dos menus.
    Hud,
    /// Sobreposição (diálogo, aviso) por cima do HUD: recebe foco se tiver botões.
    Sobreposicao,
    /// Janela modal (confirmação, vitória, derrota): recebe foco e bloqueia as de baixo.
    Modal,
}

/// Uma tela.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tela {
    /// Identificador único entre todos os arquivos de UI do projeto.
    pub id: String,
    /// Tipo.
    pub tipo: TipoTela,
    /// Pausa o jogo enquanto a tela está aberta.
    pub pausa_jogo: bool,
    /// Cor de fundo da tela inteira (`""` = transparente).
    pub fundo: String,
    /// Id do widget que recebe o foco ao abrir (`""` = o primeiro focável).
    pub foco_inicial: String,
    /// Ação do botão "voltar" (Esc / B). `None` = padrão do tipo (Menu e Modal: `Voltar`;
    /// HUD e Sobreposição: nada).
    pub ao_voltar: Option<Acao>,
    /// Usa a área segura (margem do tema) em vez da tela inteira.
    pub area_segura: bool,
    /// Estado local ao abrir (`{"aba": "video"}`), lido nas expressões como `ui.aba` e mudado
    /// pela ação `DefinirLocal`. Não vai para o jogo nem para os saves.
    pub iniciais: BTreeMap<String, Value>,
    /// Widget raiz (posicionado pela âncora dentro da tela).
    pub raiz: Widget,
}

impl Default for Tela {
    fn default() -> Self {
        Self {
            id: String::new(),
            tipo: TipoTela::Menu,
            pausa_jogo: false,
            fundo: String::new(),
            foco_inicial: String::new(),
            ao_voltar: None,
            area_segura: true,
            iniciais: BTreeMap::new(),
            raiz: Widget::Espaco(Espaco::default()),
        }
    }
}

impl Tela {
    /// Ação efetiva do botão voltar.
    pub fn acao_voltar(&self) -> Acao {
        match &self.ao_voltar {
            Some(a) => a.clone(),
            None => match self.tipo {
                TipoTela::Menu | TipoTela::Modal => Acao::Voltar,
                TipoTela::Hud | TipoTela::Sobreposicao => Acao::Nenhuma,
            },
        }
    }
}

/// Tema: cores nomeadas, fonte e estilos por nome. Os estilos com nome de tipo de widget
/// (`botao`, `texto`, `titulo`, `painel`, `barra`, `slider`, `lista`, `dialogo`, `hud`...) são
/// o padrão daquele tipo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tema {
    /// Cores nomeadas (`"primaria": "#E0A040"`), usáveis em qualquer campo de cor.
    pub cores: BTreeMap<String, String>,
    /// Família de fonte padrão.
    pub fonte: Option<Fonte>,
    /// Tamanho de fonte padrão, unidades virtuais (0 = padrão da engine).
    pub tamanho_fonte: f32,
    /// Margem da área segura, fração do lado da tela (ex.: 0,04).
    pub area_segura: Option<f32>,
    /// Estilos por nome.
    pub estilos: BTreeMap<String, Estilo>,
    /// Textos por nome, lidos como `tema.<nome>`: `titulo`, `cena_inicial` e os que as telas do
    /// projeto quiserem.
    pub textos: BTreeMap<String, String>,
}

/// Família de fonte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Fonte {
    /// Proporcional.
    #[default]
    Proporcional,
    /// Monoespaçada.
    Mono,
}

/// Estilo visual. Cores vazias, `tamanho_fonte` 0 e medidas negativas herdam do padrão (0 é
/// um valor válido: `borda: 0` tira a borda).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Estilo {
    /// Herda de outro estilo.
    pub herda: String,
    /// Cor do texto.
    pub cor_texto: String,
    /// Cor de fundo.
    pub cor_fundo: String,
    /// Cor de fundo com foco.
    pub cor_foco: String,
    /// Cor do texto com foco.
    pub cor_texto_foco: String,
    /// Cor da borda.
    pub cor_borda: String,
    /// Cor de destaque (preenchimento de barra e slider, marcadores).
    pub cor_destaque: String,
    /// Tamanho da fonte, unidades virtuais.
    pub tamanho_fonte: f32,
    /// Fonte.
    pub fonte: Option<Fonte>,
    /// Raio dos cantos.
    pub raio: f32,
    /// Espessura da borda.
    pub borda: f32,
    /// Preenchimento interno padrão.
    pub preenchimento: f32,
    /// Altura mínima (botões, linhas de opção).
    pub altura_minima: f32,
}

impl Default for Estilo {
    fn default() -> Self {
        Self {
            herda: String::new(),
            cor_texto: String::new(),
            cor_fundo: String::new(),
            cor_foco: String::new(),
            cor_texto_foco: String::new(),
            cor_borda: String::new(),
            cor_destaque: String::new(),
            tamanho_fonte: 0.0,
            fonte: None,
            raio: -1.0,
            borda: -1.0,
            preenchimento: -1.0,
            altura_minima: -1.0,
        }
    }
}

/// Âncora de posicionamento dentro do retângulo do pai.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ancora {
    /// Canto superior esquerdo.
    #[default]
    TopoEsquerda,
    /// Centro do topo.
    Topo,
    /// Canto superior direito.
    TopoDireita,
    /// Centro da esquerda.
    Esquerda,
    /// Centro.
    Centro,
    /// Centro da direita.
    Direita,
    /// Canto inferior esquerdo.
    BaseEsquerda,
    /// Centro da base.
    Base,
    /// Canto inferior direito.
    BaseDireita,
}

impl Ancora {
    /// Fração (0, 0,5 ou 1) em X e Y.
    pub fn fracao(self) -> (f32, f32) {
        match self {
            Ancora::TopoEsquerda => (0.0, 0.0),
            Ancora::Topo => (0.5, 0.0),
            Ancora::TopoDireita => (1.0, 0.0),
            Ancora::Esquerda => (0.0, 0.5),
            Ancora::Centro => (0.5, 0.5),
            Ancora::Direita => (1.0, 0.5),
            Ancora::BaseEsquerda => (0.0, 1.0),
            Ancora::Base => (0.5, 1.0),
            Ancora::BaseDireita => (1.0, 1.0),
        }
    }
}

/// Tamanho num eixo, em unidades virtuais.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Tamanho {
    /// Pelo conteúdo.
    #[default]
    Auto,
    /// Valor fixo.
    Fixo(f32),
    /// Fração do espaço interno do pai (0..1).
    Fracao(f32),
    /// Ocupa o que sobra (linhas e colunas) ou todo o pai (painel).
    Preencher,
}

/// Alinhamento num eixo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Alinhamento {
    /// Início (esquerda/topo).
    #[default]
    Inicio,
    /// Centro.
    Centro,
    /// Fim (direita/base).
    Fim,
    /// Estica no eixo cruzado; distribui o espaço no eixo principal.
    Esticar,
}

/// Alinhamento horizontal do texto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AlinhamentoTexto {
    /// À esquerda.
    #[default]
    Esquerda,
    /// Centralizado.
    Centro,
    /// À direita.
    Direita,
}

/// Canal de volume.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum CanalVolume {
    /// Música.
    #[default]
    Musica,
    /// Efeitos sonoros.
    Efeitos,
    /// Vozes e diálogos.
    Vozes,
    /// Sons da interface.
    Interface,
}

impl CanalVolume {
    /// Todos os canais.
    pub const TODOS: [CanalVolume; 4] = [
        CanalVolume::Musica,
        CanalVolume::Efeitos,
        CanalVolume::Vozes,
        CanalVolume::Interface,
    ];

    /// Nome em português (usado em expressões: `volume.musica`).
    pub fn nome(self) -> &'static str {
        match self {
            CanalVolume::Musica => "musica",
            CanalVolume::Efeitos => "efeitos",
            CanalVolume::Vozes => "vozes",
            CanalVolume::Interface => "interface",
        }
    }

    /// Canal pelo nome.
    pub fn from_nome(n: &str) -> Option<Self> {
        Self::TODOS.into_iter().find(|c| c.nome() == n)
    }
}

/// Ação de um widget (vira [`crate::UiCommand`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Acao {
    /// Nada.
    #[default]
    Nenhuma,
    /// Abre (empilha) uma tela.
    AbrirTela(String),
    /// Fecha a tela do topo.
    FecharTela,
    /// Volta para a tela anterior.
    Voltar,
    /// Abre a tela se ela existir no projeto (para telas opcionais: loja, saves...).
    AbrirSeExistir(String),
    /// Define um valor do estado local da interface (`ui.<nome>`), como a aba aberta.
    DefinirLocal(String, Value),
    /// Pedido ao jogo ou às opções: `Jogo(ProximaFase)`, `Jogo(Salvar("slot_1"))`.
    Jogo(ComandoJogo),
    /// Começa o jogo na cena dada (aceita ligações: `"${tema.cena_inicial}"`).
    IniciarJogo(String),
    /// Fecha a pausa e continua o jogo.
    Continuar,
    /// Sai do jogo.
    Sair,
    /// Define uma variável de jogo.
    DefinirVariavel(String, Value),
    /// Inverte uma variável booleana.
    AlternarVariavel(String),
    /// Emite um evento de jogo (tipo, dados) para scripts e gatilhos.
    EmitirEvento(String, Value),
    /// Troca a qualidade gráfica.
    DefinirQualidade(String),
    /// Várias ações em ordem.
    Varias(Vec<Acao>),
}

/// Ligação numérica de um slider.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum LigacaoNumero {
    /// Sem ligação.
    #[default]
    Nenhuma,
    /// Volume de um canal (0..1).
    Volume(CanalVolume),
    /// Variável de jogo numérica.
    Variavel(String),
    /// Escala da resolução de desenho.
    EscalaResolucao,
    /// Sensibilidade do mouse.
    Sensibilidade,
}

/// Ligação de um alternador.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LigacaoBool {
    /// A variável do campo `variavel`.
    #[default]
    Variavel,
    /// Tela cheia.
    TelaCheia,
    /// Sincronia vertical.
    SincroniaVertical,
    /// Inverter o eixo Y do olhar.
    InverterY,
}

/// Ligação de texto de um seletor de opções.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum LigacaoTexto {
    /// Sem ligação.
    #[default]
    Nenhuma,
    /// Qualidade gráfica (opções vindas de `UiData::qualidades` se a lista estiver vazia).
    Qualidade,
    /// Placa de vídeo (opções vindas de `UiData::placas_video`).
    PlacaVideo,
    /// Variável de jogo de texto.
    Variavel(String),
    /// Opção do jogador, guardada com volume e controles e igual em todos os saves (`sangue`). A troca sai
    /// como evento `opcao` com `nome` e `valor`.
    Opcao(String),
}

/// Ajuste de imagem.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ajuste {
    /// Estica para o retângulo.
    #[default]
    Esticar,
    /// Cabe inteira mantendo a proporção.
    Conter,
}

/// Ação ao confirmar um item de inventário.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AcaoItem {
    /// Emite `UsarItem(id)`.
    #[default]
    Usar,
    /// Só mostra.
    Nenhuma,
}

/// De onde vêm as linhas de uma [`Lista`]; os campos ficam em `item.<campo>`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum FonteLista {
    /// Placar: `posicao`, `nome`, `valor`, `jogador`.
    #[default]
    Placar,
    /// Corredores: `posicao`, `nome`, `volta`, `melhor_volta`, `chegada`, `terminou`, `jogador`.
    Corredores,
    /// Receitas: `id`, `nome`, `descricao`, `disponivel`, `motivo`.
    Receitas,
    /// Construções: os mesmos campos das receitas.
    Construcoes,
    /// Ofertas da loja aberta: `id`, `nome`, `compra`, `venda`, `estoque`, `esgotado`,
    /// `situacao` ("Restam 3"), `possui`, `pode_comprar`, `pode_vender`.
    Loja,
    /// Jogos salvos: `id`, `nome`, `data`, `cena`, `tempo`.
    Saves,
    /// Armas do jogador: `id`, `nome`, `empunhada`.
    Armas,
    /// Necessidades: `id`, `nome`, `valor`, `maximo`, `fracao`.
    Necessidades,
    /// Objetivos: `id`, `nome`, `descricao`, `concluido`.
    Objetivos,
    /// Inventário da entidade: `id`, `nome`, `descricao`, `quantidade`.
    Inventario(String),
}

/// O que confirmar numa linha de [`Lista`] faz, com o `item.id` da linha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AcaoLista {
    /// Só mostra.
    #[default]
    Nenhuma,
    /// Fabrica a receita.
    Fabricar,
    /// Compra um.
    Comprar,
    /// Vende um.
    Vender,
    /// Constrói.
    Construir,
    /// Empunha a arma.
    Empunhar,
    /// Carrega o save.
    Carregar,
    /// Salva por cima do save.
    Salvar,
    /// Usa o item.
    Usar,
}

/// Faixa de cor de uma barra.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FaixaCor {
    /// Vale até esta fração (inclusive).
    pub ate: f32,
    /// Cor.
    pub cor: String,
}

/// Desenho da mira.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FormaMira {
    /// Quatro traços com um ponto no meio.
    #[default]
    Cruz,
    /// Só o ponto.
    Ponto,
    /// Círculo com um ponto no meio.
    Circulo,
}

macro_rules! widget_struct {
    (
        $(#[$meta:meta])*
        $name:ident { $( $(#[$fmeta:meta])* $field:ident : $ty:ty = $def:expr ),* $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct $name {
            /// Identificador (foco, recarga, depuração); vazio = gerado pelo caminho na árvore.
            pub id: String,
            /// Âncora dentro do pai (painéis e raiz; em linhas e colunas vale o alinhamento).
            pub ancora: Ancora,
            /// Deslocamento a partir da âncora, unidades virtuais.
            pub deslocamento: (f32, f32),
            /// Largura.
            pub largura: Tamanho,
            /// Altura.
            pub altura: Tamanho,
            /// Preenchimento interno (negativo = o do estilo).
            pub preenchimento: f32,
            /// Condição de visibilidade (`"var.vida < 30"`); vazio = sempre visível.
            pub visivel: String,
            /// Nome do estilo; vazio = o padrão do tipo.
            pub estilo: String,
            $( $(#[$fmeta])* pub $field: $ty, )*
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    id: String::new(),
                    ancora: Ancora::TopoEsquerda,
                    deslocamento: (0.0, 0.0),
                    largura: Tamanho::Auto,
                    altura: Tamanho::Auto,
                    preenchimento: -1.0,
                    visivel: String::new(),
                    estilo: String::new(),
                    $( $field: $def, )*
                }
            }
        }

        impl $name {
            /// Campos comuns.
            pub fn comum(&self) -> Comum<'_> {
                Comum {
                    id: &self.id,
                    ancora: self.ancora,
                    deslocamento: self.deslocamento,
                    largura: self.largura,
                    altura: self.altura,
                    preenchimento: self.preenchimento,
                    visivel: &self.visivel,
                    estilo: &self.estilo,
                }
            }
        }
    };
}

/// Campos comuns de qualquer widget.
#[derive(Clone, Copy, Debug)]
pub struct Comum<'a> {
    /// Identificador.
    pub id: &'a str,
    /// Âncora.
    pub ancora: Ancora,
    /// Deslocamento.
    pub deslocamento: (f32, f32),
    /// Largura.
    pub largura: Tamanho,
    /// Altura.
    pub altura: Tamanho,
    /// Preenchimento (negativo = do estilo).
    pub preenchimento: f32,
    /// Condição de visibilidade.
    pub visivel: &'a str,
    /// Estilo.
    pub estilo: &'a str,
}

widget_struct! {
    /// Painel: posiciona os filhos livremente pelas âncoras; pinta o fundo do estilo.
    Painel {
        /// Filhos.
        filhos: Vec<Widget> = Vec::new(),
        /// Cor de fundo (`""` = do estilo).
        fundo: String = String::new(),
    }
}

widget_struct! {
    /// Coluna ou linha: empilha os filhos no eixo principal.
    Pilha {
        /// Filhos.
        filhos: Vec<Widget> = Vec::new(),
        /// Espaço entre filhos, unidades virtuais.
        espacamento: f32 = 16.0,
        /// Alinhamento no eixo cruzado.
        alinhamento: Alinhamento = Alinhamento::Inicio,
        /// Distribuição no eixo principal (quando nenhum filho preenche).
        justificar: Alinhamento = Alinhamento::Inicio,
        /// Cor de fundo (`""` = nenhuma ou do estilo nomeado).
        fundo: String = String::new(),
    }
}

widget_struct! {
    /// Grade de colunas iguais.
    Grade {
        /// Filhos, linha a linha.
        filhos: Vec<Widget> = Vec::new(),
        /// Colunas.
        colunas: u32 = 2,
        /// Espaço entre células.
        espacamento: f32 = 16.0,
    }
}

widget_struct! {
    /// Texto com ligações (`"Vida: ${var.vida:.0}"`).
    Texto {
        /// Modelo do texto.
        texto: String = String::new(),
        /// Tamanho da fonte (0 = do estilo).
        tamanho_fonte: f32 = 0.0,
        /// Cor (`""` = do estilo).
        cor: String = String::new(),
        /// Alinhamento.
        alinhamento: AlinhamentoTexto = AlinhamentoTexto::Esquerda,
        /// Quebra linhas na largura disponível.
        quebrar: bool = false,
    }
}

widget_struct! {
    /// Botão focável.
    Botao {
        /// Rótulo (aceita ligações).
        texto: String = String::new(),
        /// Ação ao confirmar.
        acao: Acao = Acao::Nenhuma,
        /// Ícone opcional à esquerda (caminho relativo à pasta `ui/`).
        icone: String = String::new(),
        /// Condição que marca o botão como escolhido (aba aberta).
        selecionado: String = String::new(),
        /// Condição para funcionar (vazio = sempre); sem ela o botão fica apagado e sem foco.
        habilitado: String = String::new(),
    }
}

widget_struct! {
    /// Barra de valor (vida, energia, progresso).
    Barra {
        /// Expressão do valor (`"var.vida"`).
        valor: String = String::new(),
        /// Expressão do máximo (`"100"` ou `"var.vida_max"`).
        maximo: String = "100".to_string(),
        /// Cor do preenchimento (`""` = destaque do estilo).
        cor: String = String::new(),
        /// Cor do preenchimento abaixo do limiar.
        cor_baixa: String = String::new(),
        /// Fração abaixo da qual usa `cor_baixa`.
        limiar_baixo: f32 = 0.0,
        /// Cores por faixa: vale a primeira cujo `ate` alcança a fração atual (acima de todas,
        /// `cor`). Prevalece sobre `cor_baixa`.
        faixas: Vec<FaixaCor> = Vec::new(),
        /// Texto por cima (aceita ligações e `${valor}`/`${maximo}`).
        texto: String = String::new(),
    }
}

widget_struct! {
    /// Imagem de arquivo (caminho relativo à pasta `ui/`).
    Imagem {
        /// Caminho relativo.
        caminho: String = String::new(),
        /// Tinta multiplicada (`""` = branco).
        cor: String = String::new(),
        /// Ajuste ao retângulo.
        ajuste: Ajuste = Ajuste::Esticar,
    }
}

widget_struct! {
    /// Lista (1 coluna) ou grade de itens ligada ao inventário de uma entidade.
    ListaItens {
        /// Entidade dona do inventário.
        entidade: String = "jogador".to_string(),
        /// Colunas (1 = lista).
        colunas: u32 = 1,
        /// Tamanho de cada célula, unidades virtuais.
        tamanho_celula: (f32, f32) = (480.0, 72.0),
        /// Espaço entre células.
        espacamento: f32 = 12.0,
        /// Mostra a quantidade.
        mostrar_quantidade: bool = true,
        /// O que confirmar num item faz.
        acao_item: AcaoItem = AcaoItem::Usar,
        /// Texto quando vazio.
        vazio: String = "Nada aqui.".to_string(),
    }
}

widget_struct! {
    /// Lista repetida sobre dados do jogo (placar, receitas, loja, saves...). O que não cabe na
    /// altura vai para outras páginas, que acompanham o foco. Os textos aceitam `item.<campo>`.
    Lista {
        /// Dados.
        fonte: FonteLista = FonteLista::Placar,
        /// Só as linhas que cumprem a condição (`"item.venda >= 0"`).
        filtro: String = String::new(),
        /// Máximo de linhas (0 = todas).
        limite: u32 = 0,
        /// Altura de cada linha, unidades virtuais.
        altura_linha: f32 = 72.0,
        /// Espaço entre linhas.
        espacamento: f32 = 10.0,
        /// Texto principal.
        titulo: String = "${item.nome}".to_string(),
        /// Texto menor embaixo do principal.
        detalhe: String = String::new(),
        /// Texto à direita.
        direita: String = String::new(),
        /// Expressão da fração preenchida ao fundo, 0..1 (vazio = sem barra).
        barra: String = String::new(),
        /// Cores da barra por faixa (acima de todas, o destaque do estilo).
        faixas: Vec<FaixaCor> = Vec::new(),
        /// Mostra o ícone do item (ou a inicial do nome).
        icones: bool = false,
        /// Condição que destaca a linha.
        destaque: String = String::new(),
        /// Condição para a ação valer (sem ela a linha fica apagada).
        habilitado: String = String::new(),
        /// O que confirmar faz.
        acao: AcaoLista = AcaoLista::Nenhuma,
        /// Texto quando não há linhas (vazio = não ocupa espaço).
        vazio: String = String::new(),
    }
}

widget_struct! {
    /// Minimapa (`UiData::minimapa`): jogador no centro e marcas em volta. Some sem dados.
    Minimapa {
        /// Redondo (senão, retangular).
        redondo: bool = true,
        /// Gira o mapa para a frente do jogador ficar no alto.
        girar: bool = true,
        /// Tamanho das marcas, unidades virtuais.
        tamanho_marca: f32 = 16.0,
    }
}

widget_struct! {
    /// Ícone de um item do inventário com a quantidade: imagem ou, sem ela, a inicial do nome.
    IconeItem {
        /// Id do item (aceita ligações: `"${combate.arma}"`).
        item: String = String::new(),
        /// Entidade dona do inventário.
        entidade: String = "jogador".to_string(),
        /// Nome para a inicial quando o item não está no inventário (aceita ligações).
        nome: String = String::new(),
        /// Imagem fixa (vazio = a do item).
        icone: String = String::new(),
        /// Mostra a quantidade.
        mostrar_quantidade: bool = true,
    }
}

widget_struct! {
    /// Mira.
    Mira {
        /// Forma.
        forma: FormaMira = FormaMira::Cruz,
        /// Cor (`""` = destaque do estilo).
        cor: String = String::new(),
        /// Vão entre o centro e os traços, ou raio do círculo, unidades virtuais.
        abertura: f32 = 10.0,
        /// Comprimento dos traços.
        comprimento: f32 = 14.0,
        /// Espessura.
        espessura: f32 = 3.0,
    }
}

widget_struct! {
    /// Contagem regressiva: segundos inteiros que faltam e, ao zerar, um texto por instantes.
    ContagemRegressiva {
        /// Expressão do tempo que falta, s.
        valor: String = "corrida.contagem".to_string(),
        /// Expressão do tempo desde que zerou, s.
        depois: String = "corrida.tempo".to_string(),
        /// Texto ao zerar (vazio = nenhum).
        texto_final: String = "Já!".to_string(),
        /// Por quanto tempo o texto final fica, s.
        duracao_final: f32 = 1.0,
    }
}

widget_struct! {
    /// Slider ligado a volume ou variável.
    Slider {
        /// Rótulo.
        rotulo: String = String::new(),
        /// Ligação.
        ligacao: LigacaoNumero = LigacaoNumero::Nenhuma,
        /// Mínimo.
        minimo: f32 = 0.0,
        /// Máximo.
        maximo: f32 = 1.0,
        /// Passo de um toque (esquerda/direita).
        passo: f32 = 0.05,
        /// Mostra o valor como porcentagem.
        porcentagem: bool = true,
    }
}

widget_struct! {
    /// Alternador (liga/desliga) de uma variável booleana.
    Alternador {
        /// Rótulo.
        rotulo: String = String::new(),
        /// Ligação (o padrão usa `variavel`).
        ligacao: LigacaoBool = LigacaoBool::Variavel,
        /// Variável booleana.
        variavel: String = String::new(),
        /// Texto quando ligado.
        texto_ligado: String = "Sim".to_string(),
        /// Texto quando desligado.
        texto_desligado: String = "Não".to_string(),
    }
}

widget_struct! {
    /// Seletor de opções (esquerda/direita troca).
    Seletor {
        /// Rótulo.
        rotulo: String = String::new(),
        /// Opções (vazio com `Qualidade` = as de `UiData::qualidades`; `PlacaVideo` ignora).
        opcoes: Vec<String> = Vec::new(),
        /// Ligação.
        ligacao: LigacaoTexto = LigacaoTexto::Nenhuma,
    }
}

widget_struct! {
    /// Remapeamento de controle: mostra o binding atual da ação e pede um novo ao confirmar.
    SeletorDeControle {
        /// Ação nomeada (`pular`, `interagir`...).
        acao: String = String::new(),
        /// Índice do binding (0 = principal, 1 = alternativo...).
        indice: u32 = 0,
        /// Rótulo (`""` = nome da ação).
        rotulo: String = String::new(),
    }
}

widget_struct! {
    /// Caixa do diálogo ativo: falante, texto e opções focáveis.
    CaixaDeDialogo {
        /// Mostra o nome do falante.
        mostrar_falante: bool = true,
        /// Mostra o retrato (`Dialogo::retrato`).
        mostrar_retrato: bool = true,
    }
}

widget_struct! {
    /// Indicador da interação disponível com o binding atual da ação.
    IndicadorDeInteracao {
        /// Ação de controle mostrada.
        acao: String = "interagir".to_string(),
        /// Formato (`${binding}` e `${texto}` além das ligações normais).
        formato: String = "[${binding}] ${texto}".to_string(),
    }
}

widget_struct! {
    /// Objetivo atual (e opcionalmente a lista).
    ObjetivoAtual {
        /// Título acima do objetivo (`""` = sem título).
        titulo: String = "Objetivo".to_string(),
        /// Mostra a lista de objetivos.
        mostrar_lista: bool = false,
        /// Mostra o progresso (`3/5`).
        mostrar_progresso: bool = true,
    }
}

widget_struct! {
    /// Espaço vazio (com `Preencher`, empurra os vizinhos).
    Espaco {}
}

/// Widget.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Widget {
    /// Painel livre.
    Painel(Painel),
    /// Coluna.
    Coluna(Pilha),
    /// Linha.
    Linha(Pilha),
    /// Grade.
    Grade(Grade),
    /// Texto.
    Texto(Texto),
    /// Botão.
    Botao(Botao),
    /// Barra.
    Barra(Barra),
    /// Imagem.
    Imagem(Imagem),
    /// Lista ou grade de itens.
    ListaItens(ListaItens),
    /// Lista repetida sobre dados.
    Lista(Lista),
    /// Minimapa.
    Minimapa(Minimapa),
    /// Ícone de item.
    IconeItem(IconeItem),
    /// Mira.
    Mira(Mira),
    /// Contagem regressiva.
    ContagemRegressiva(ContagemRegressiva),
    /// Slider.
    Slider(Slider),
    /// Alternador.
    Alternador(Alternador),
    /// Seletor de opções.
    Seletor(Seletor),
    /// Remapeamento de controle.
    SeletorDeControle(SeletorDeControle),
    /// Caixa de diálogo.
    CaixaDeDialogo(CaixaDeDialogo),
    /// Indicador de interação.
    IndicadorDeInteracao(IndicadorDeInteracao),
    /// Objetivo atual.
    ObjetivoAtual(ObjetivoAtual),
    /// Espaço.
    Espaco(Espaco),
}

impl Default for Widget {
    fn default() -> Self {
        Widget::Espaco(Espaco::default())
    }
}

impl Widget {
    /// Campos comuns.
    pub fn comum(&self) -> Comum<'_> {
        match self {
            Widget::Painel(w) => w.comum(),
            Widget::Coluna(w) | Widget::Linha(w) => w.comum(),
            Widget::Grade(w) => w.comum(),
            Widget::Texto(w) => w.comum(),
            Widget::Botao(w) => w.comum(),
            Widget::Barra(w) => w.comum(),
            Widget::Imagem(w) => w.comum(),
            Widget::ListaItens(w) => w.comum(),
            Widget::Lista(w) => w.comum(),
            Widget::Minimapa(w) => w.comum(),
            Widget::IconeItem(w) => w.comum(),
            Widget::Mira(w) => w.comum(),
            Widget::ContagemRegressiva(w) => w.comum(),
            Widget::Slider(w) => w.comum(),
            Widget::Alternador(w) => w.comum(),
            Widget::Seletor(w) => w.comum(),
            Widget::SeletorDeControle(w) => w.comum(),
            Widget::CaixaDeDialogo(w) => w.comum(),
            Widget::IndicadorDeInteracao(w) => w.comum(),
            Widget::ObjetivoAtual(w) => w.comum(),
            Widget::Espaco(w) => w.comum(),
        }
    }

    /// Nome do tipo (também é o nome do estilo padrão).
    pub fn tipo(&self) -> &'static str {
        match self {
            Widget::Painel(_) => "painel",
            Widget::Coluna(_) => "coluna",
            Widget::Linha(_) => "linha",
            Widget::Grade(_) => "grade",
            Widget::Texto(_) => "texto",
            Widget::Botao(_) => "botao",
            Widget::Barra(_) => "barra",
            Widget::Imagem(_) => "imagem",
            Widget::ListaItens(_) => "lista",
            Widget::Lista(_) => "lista",
            Widget::Minimapa(_) => "minimapa",
            Widget::IconeItem(_) => "icone",
            Widget::Mira(_) => "mira",
            Widget::ContagemRegressiva(_) => "contagem",
            Widget::Slider(_) => "slider",
            Widget::Alternador(_) => "alternador",
            Widget::Seletor(_) => "seletor",
            Widget::SeletorDeControle(_) => "controle",
            Widget::CaixaDeDialogo(_) => "dialogo",
            Widget::IndicadorDeInteracao(_) => "interacao",
            Widget::ObjetivoAtual(_) => "objetivo",
            Widget::Espaco(_) => "espaco",
        }
    }

    /// Filhos (containers).
    pub fn filhos(&self) -> &[Widget] {
        match self {
            Widget::Painel(w) => &w.filhos,
            Widget::Coluna(w) | Widget::Linha(w) => &w.filhos,
            Widget::Grade(w) => &w.filhos,
            _ => &[],
        }
    }

    /// Pode receber foco (os que geram filhos focáveis dinâmicos também contam).
    pub fn focavel(&self) -> bool {
        matches!(
            self,
            Widget::Botao(_)
                | Widget::Slider(_)
                | Widget::Alternador(_)
                | Widget::Seletor(_)
                | Widget::SeletorDeControle(_)
                | Widget::ListaItens(_)
                | Widget::CaixaDeDialogo(_)
        ) || matches!(self, Widget::Lista(l) if l.acao != AcaoLista::Nenhuma)
    }

    /// Visita a árvore em pré-ordem com o caminho de índices.
    pub fn visitar<'a>(
        &'a self,
        caminho: &mut Vec<usize>,
        f: &mut impl FnMut(&'a Widget, &[usize]),
    ) {
        f(self, caminho);
        for (i, c) in self.filhos().iter().enumerate() {
            caminho.push(i);
            c.visitar(caminho, f);
            caminho.pop();
        }
    }
}
