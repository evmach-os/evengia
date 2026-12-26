//! Ações reutilizáveis ([`Effect`]): o que gatilhos, objetivos, interações, diálogos, roteiros,
//! máquinas de estados e regras fazem quando disparam.
//!
//! Nomes de entidade aceitam referências de contexto: `"@ator"` (quem disparou: quem entrou no
//! gatilho, quem interagiu, quem iniciou o diálogo), `"@alvo"` (o alvo da interação ou o NPC do
//! diálogo) e `"@jogador"` (a entidade do jogador).

use super::jogabilidade::{ExplosaoDef, eh_fisico, tipo_fisico, vec_zero};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use world::ext::rigidos::superficies::CanalSuperficie;
use world::{CameraTransition, SceneOp, Value, ValueMap};

pub(crate) fn um() -> f32 {
    1.0
}

pub(crate) fn raio_mancha() -> f32 {
    0.3
}

fn inteiro() -> f32 {
    1.0
}

fn para_baixo() -> Vec3 {
    Vec3::NEG_Y
}

fn tempo_tremor() -> f32 {
    0.3
}

pub(crate) fn raio_particula() -> f32 {
    0.05
}

pub(crate) fn um_u32() -> u32 {
    1
}

pub(crate) fn ator() -> String {
    "@ator".to_string()
}

pub(crate) fn verdadeiro() -> bool {
    true
}

pub(crate) fn eh_verdadeiro(b: &bool) -> bool {
    *b
}

pub(crate) fn eh_falso(b: &bool) -> bool {
    !*b
}

pub(crate) fn eh_um(x: &f32) -> bool {
    *x == 1.0
}

pub(crate) fn eh_um_u32(x: &u32) -> bool {
    *x == 1
}

pub(crate) fn eh_ator(s: &String) -> bool {
    s == "@ator"
}

pub(crate) fn eh_corte(t: &CameraTransition) -> bool {
    *t == CameraTransition::Cut
}

/// Modelo de entidade a criar (spawn).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Modelo {
    /// Instância de prefab.
    Prefab {
        /// Caminho do `*.prefab.ron` (relativo ao projeto) ou nome na biblioteca.
        caminho: String,
        /// Parâmetros.
        #[serde(default, skip_serializing_if = "ValueMap::is_empty")]
        params: ValueMap,
    },
    /// Cópia de uma entidade existente (pode estar escondida, como modelo).
    Entidade {
        /// Id da entidade-modelo.
        id: String,
    },
}

/// Interação de saída de uma vitória ou derrota: o que acontece quando a fase termina.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Saida {
    /// Câmera a ativar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    /// Transição da câmera.
    #[serde(skip_serializing_if = "eh_corte")]
    pub transicao: CameraTransition,
    /// Diálogo a iniciar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialogo: Option<String>,
    /// Roteiro (cena) a tocar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roteiro: Option<String>,
    /// Tela de UI de resultado (id da tela em `ui/*.ui.ron`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tela: Option<String>,
    /// Próxima fase/cena (caminho `cenas/*.scene.ron`): vira o evento `scene.load`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxima: Option<String>,
    /// Estado de música a tocar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub musica: Option<String>,
    /// Outros efeitos.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub efeitos: Vec<Effect>,
}

impl Saida {
    /// Não faz nada.
    pub fn is_empty(&self) -> bool {
        *self == Saida::default()
    }
}

/// Ação reutilizável.
///
/// ```ron
/// DefinirVar(nome: "porta_aberta", valor: true)
/// SomarVar(nome: "chaves", delta: 1.0)
/// DarItem(item: "chave")                       // entidade padrão: "@ator"
/// Evento(tipo: "porta.aberta", alvo: "porta")
/// IniciarDialogo(id: "velho")
/// Camera(id: "cam_porta", transicao: Smooth(duration_s: 1.0))
/// Cena(op: RemoverEntidade(id: "porta"))
/// Falar(falante: "velho", texto: "Boa sorte!", duracao_s: 2.0)
/// Animar(entidade: "velho", clipe: "acenar")
/// Se(condicao: "var(\"ouro\") >= 10", entao: [TirarItem(item: "ouro", quantidade: 10)])
/// ```
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Effect {
    /// Define uma variável de jogo.
    DefinirVar {
        /// Nome.
        nome: String,
        /// Valor.
        valor: Value,
    },
    /// Soma a uma variável numérica (ausente = 0).
    SomarVar {
        /// Nome.
        nome: String,
        /// Quanto somar.
        delta: f64,
    },
    /// Apaga uma variável.
    ApagarVar {
        /// Nome.
        nome: String,
    },
    /// Dá itens ao inventário de uma entidade (empilha até o limite do item).
    DarItem {
        /// Entidade (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Item.
        item: String,
        /// Quantidade.
        #[serde(default = "um_u32", skip_serializing_if = "eh_um_u32")]
        quantidade: u32,
    },
    /// Tira itens (até o que houver).
    TirarItem {
        /// Entidade (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Item.
        item: String,
        /// Quantidade.
        #[serde(default = "um_u32", skip_serializing_if = "eh_um_u32")]
        quantidade: u32,
    },
    /// Emite um evento de jogo (chega aos scripts e às regras).
    Evento {
        /// Tipo (`porta.aberta`; sem ponto vira `game.<tipo>`).
        tipo: String,
        /// Origem (vazio = quem disparou a regra).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        origem: String,
        /// Alvo.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        alvo: String,
        /// Dados.
        #[serde(default, skip_serializing_if = "ValueMap::is_empty")]
        dados: ValueMap,
    },
    /// Inicia um diálogo (o `@ator` atual vira o ator do diálogo).
    IniciarDialogo {
        /// Id do diálogo.
        id: String,
    },
    /// Encerra o diálogo ativo.
    EncerrarDialogo,
    /// Toca um roteiro (linha do tempo).
    IniciarRoteiro {
        /// Id do roteiro.
        id: String,
    },
    /// Para um roteiro em andamento.
    PararRoteiro {
        /// Id do roteiro.
        id: String,
    },
    /// Troca a câmera ativa.
    Camera {
        /// Id da câmera.
        id: String,
        /// Transição.
        #[serde(default, skip_serializing_if = "eh_corte")]
        transicao: CameraTransition,
    },
    /// Aplica uma operação de cena (a mesma do compositor, da IA e do ModBridge).
    Cena {
        /// Operação.
        op: SceneOp,
    },
    /// Dispara agora um spawn declarado (uma leva).
    Spawnar {
        /// Id do spawn.
        spawn: String,
    },
    /// Cria uma entidade a partir de um modelo.
    Criar {
        /// Id da entidade nova (se já existir, ganha sufixo).
        id: String,
        /// Modelo.
        modelo: Modelo,
        /// Posição.
        ponto: Vec3,
        /// Etiquetas extras.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tags: Vec<String>,
    },
    /// Tira a entidade do mundo (de vez).
    Remover {
        /// Entidade.
        entidade: String,
    },
    /// Tira a entidade do mundo guardando a definição para mostrar de novo.
    Esconder {
        /// Entidade.
        entidade: String,
    },
    /// Devolve ao mundo uma entidade escondida.
    Mostrar {
        /// Entidade.
        entidade: String,
    },
    /// Leva a entidade a um ponto.
    Mover {
        /// Entidade.
        entidade: String,
        /// Ponto, m.
        ponto: Vec3,
    },
    /// Mata a entidade (`vivo = false`, evento `entity.died`).
    Matar {
        /// Entidade (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
    },
    /// Tira vida (propriedade `vida`); em zero, morre.
    Dano {
        /// Entidade (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Quanto.
        quantidade: f32,
    },
    /// Devolve vida.
    Curar {
        /// Entidade (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Quanto.
        quantidade: f32,
    },
    /// Mostra uma tela de UI (`ui.show`).
    MostrarTela {
        /// Id da tela.
        tela: String,
        /// Dados para a tela.
        #[serde(default, skip_serializing_if = "ValueMap::is_empty")]
        dados: ValueMap,
    },
    /// Esconde uma tela de UI (`ui.hide`).
    EsconderTela {
        /// Id da tela.
        tela: String,
    },
    /// Grava um checkpoint agora.
    Checkpoint {
        /// Id do checkpoint.
        id: String,
    },
    /// Encerra a fase com vitória.
    Vencer {
        /// Motivo (aparece no evento e no resultado).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        motivo: String,
        /// Interação de saída.
        #[serde(default, skip_serializing_if = "Saida::is_empty")]
        saida: Saida,
    },
    /// Encerra a fase com derrota.
    Perder {
        /// Motivo.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        motivo: String,
        /// Interação de saída.
        #[serde(default, skip_serializing_if = "Saida::is_empty")]
        saida: Saida,
    },
    /// Fala avulsa (`dialog.line`).
    Falar {
        /// Quem fala.
        falante: String,
        /// Texto.
        texto: String,
        /// Para quem (vazio = todos).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        ouvinte: String,
        /// Tempo na tela, s (0 = pelo tamanho do texto).
        #[serde(default)]
        duracao_s: f32,
        /// Áudio da fala (`audio/...`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audio: Option<String>,
    },
    /// Toca uma animação no corpo da entidade (`anim.play` + ação nomeada `animar`).
    Animar {
        /// Entidade.
        entidade: String,
        /// Clipe.
        clipe: String,
        /// Peso da mistura, 0..1.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        peso: f32,
        /// Velocidade de reprodução.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        velocidade: f32,
        /// Repete até outra animação.
        #[serde(default, skip_serializing_if = "eh_falso")]
        repetir: bool,
    },
    /// Expressão facial (`face.expression`).
    Expressao {
        /// Entidade.
        entidade: String,
        /// Expressão (`sorriso`, `medo`...).
        expressao: String,
        /// Intensidade, 0..1.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        intensidade: f32,
        /// Duração, s (0 = até a próxima).
        #[serde(default)]
        duracao_s: f32,
    },
    /// Força um estado de música (sem estado: volta às regras).
    Musica {
        /// Estado (`exploracao`, `perigo`, `combate`, `vitoria`...).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        estado: Option<String>,
    },
    /// Conclui um objetivo.
    ConcluirObjetivo {
        /// Id.
        id: String,
    },
    /// Falha um objetivo.
    FalharObjetivo {
        /// Id.
        id: String,
    },
    /// Liga ou desliga um gatilho.
    AtivarGatilho {
        /// Id.
        id: String,
        /// Ligado.
        #[serde(default = "verdadeiro")]
        ativo: bool,
    },
    /// Leva uma máquina de estados a um estado.
    IrPara {
        /// Máquina.
        maquina: String,
        /// Estado.
        estado: String,
    },
    /// Manda uma ação nomeada para a entidade (as mesmas do jogador e da IA).
    Acao {
        /// Entidade.
        entidade: String,
        /// Ação (`andar`, `pular`, `interagir`...).
        acao: String,
        /// Valor.
        #[serde(default = "um")]
        valor: f32,
    },
    /// Toca um som: id declarado em `sons`, caminho `audio/...` ou receita de síntese.
    TocarSom {
        /// Som.
        som: String,
        /// Sai desta entidade (vazio = do `ponto`; sem ponto, sem posição).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        entidade: String,
        /// Ponto, m.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ponto: Option<Vec3>,
        /// Multiplicador do volume.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        volume: f32,
        /// Multiplicador do tom.
        #[serde(default = "um", skip_serializing_if = "eh_um")]
        tom: f32,
    },
    /// Para um som que repete.
    PararSom {
        /// Som.
        som: String,
        /// Entidade de onde ele sai.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        entidade: String,
    },
    /// Manda atacar com a arma empunhada.
    Atacar {
        /// Quem ataca.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Em quem (vazio = para onde está olhando).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        alvo: String,
    },
    /// Dano com tipo e autor: passa por resistência, equipe e invulnerabilidade do combatente
    /// (`Dano` tira vida direto).
    Ferir {
        /// Quem sofre.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Quanto, antes da resistência.
        quantidade: f32,
        /// Tipo de dano.
        #[serde(default = "tipo_fisico", skip_serializing_if = "eh_fisico")]
        tipo: String,
        /// Quem causou.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        autor: String,
    },
    /// Põe um estado (`queimando`, `lento`...).
    AplicarEstado {
        /// Quem.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Estado.
        estado: String,
        /// Duração, s (ausente = a do estado).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        segundos: Option<f32>,
    },
    /// Tira um estado.
    TirarEstado {
        /// Quem.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Estado.
        estado: String,
    },
    /// Empurra para a frente por um tempo (turbo de pista, corrente de ar).
    Turbo {
        /// Quem.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Aceleração, m/s².
        aceleracao: f32,
        /// Tempo, s.
        segundos: f32,
    },
    /// Treme a câmera do jogador (evento `camera.shake`; só apresentação).
    Tremer {
        /// Força, 0..1.
        forca: f32,
        /// Tempo, s.
        #[serde(default = "tempo_tremor")]
        segundos: f32,
    },
    /// Amassa um modelo com uma pancada. O material decide se marca, racha ou aguenta.
    Amassar {
        /// Quem (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Energia, J (um carro de 1000 kg a 20 km/h tem 15 mil).
        energia: f32,
        /// Onde bate, no espaço da entidade, m.
        #[serde(default)]
        ponto: Vec3,
        /// Para onde empurra, no espaço da entidade.
        #[serde(default = "para_baixo")]
        direcao: Vec3,
    },
    /// Desamassa um modelo e devolve as partes ao lugar.
    Reparar {
        /// Quem (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Só esta parte (vazio = tudo).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        parte: String,
    },
    /// Solta uma parte do modelo, que vira um corpo próprio; vidro quebra.
    SoltarParte {
        /// Quem (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Nome do nó.
        parte: String,
    },
    /// Suja um modelo.
    Sujar {
        /// Quem (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// `Lama`, `Poeira`, `Fuligem`, `Neve`, `Arranhao` ou `Extra`.
        canal: CanalSuperficie,
        /// Quanto soma, 0..1 do canal cheio.
        #[serde(default = "inteiro")]
        quanto: f32,
        /// Cor (sRGB, 0..1) do canal `Extra`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cor: Option<[f32; 3]>,
        /// Centro da mancha, no espaço da entidade, m. Sem ele, no modelo todo.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ponto: Option<Vec3>,
        /// Raio da mancha, m (só com `ponto`).
        #[serde(default = "raio_mancha")]
        raio: f32,
    },
    /// Limpa um modelo.
    Limpar {
        /// Quem (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Só este canal (sem ele, todos).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        canal: Option<CanalSuperficie>,
        /// Quanto tira, 0..1 do canal cheio.
        #[serde(default = "inteiro")]
        quanto: f32,
        /// Centro da mancha, no espaço da entidade, m. Sem ele, no modelo todo.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ponto: Option<Vec3>,
        /// Raio da mancha, m (só com `ponto`).
        #[serde(default = "raio_mancha")]
        raio: f32,
    },
    /// Molha um modelo.
    Molhar {
        /// Quem (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Quanto soma, 0..1.
        #[serde(default = "inteiro")]
        quanto: f32,
        /// Centro da mancha, no espaço da entidade, m. Sem ele, no modelo todo.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ponto: Option<Vec3>,
        /// Raio da mancha, m (só com `ponto`).
        #[serde(default = "raio_mancha")]
        raio: f32,
    },
    /// Seca um modelo.
    Secar {
        /// Quem (padrão `"@ator"`).
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Quanto tira, 0..1.
        #[serde(default = "inteiro")]
        quanto: f32,
    },
    /// Tira as partículas de uma região.
    TirarParticulas {
        /// Região.
        regiao: String,
        /// Material (vazio = qualquer).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        material: String,
    },
    /// Empunha uma arma (acrescenta à lista de quem não a tem).
    Equipar {
        /// Quem.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Arma.
        arma: String,
    },
    /// Empurra uma entidade.
    Empurrar {
        /// Quem.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Velocidade somada, m/s.
        velocidade: Vec3,
    },
    /// Torna invulnerável por um tempo.
    Invulneravel {
        /// Quem.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
        /// Tempo, s.
        segundos: f32,
    },
    /// Explode num ponto ou numa entidade.
    Explodir {
        /// Entidade (vazio = o `ponto`).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        entidade: String,
        /// Ponto, m (deslocamento, se houver entidade).
        #[serde(default, skip_serializing_if = "vec_zero")]
        ponto: Vec3,
        /// Explosão.
        explosao: ExplosaoDef,
    },
    /// Avisa inimigos sobre uma entidade.
    Alertar {
        /// Grupo (vazio = todos).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        grupo: String,
        /// Quem eles passam a perseguir.
        #[serde(default = "ator", skip_serializing_if = "eh_ator")]
        entidade: String,
    },
    /// Soma (ou tira) de uma necessidade.
    Repor {
        /// Necessidade.
        necessidade: String,
        /// Quanto.
        quantidade: f32,
    },
    /// Larga uma corrida.
    Largar {
        /// Corrida.
        corrida: String,
    },
    /// Solta partículas de um material numa esfera.
    EmitirParticulas {
        /// Material.
        material: String,
        /// Centro, m.
        ponto: Vec3,
        /// Raio da esfera, m.
        raio: f32,
        /// Quantidade.
        quantidade: u32,
        /// Raio de cada partícula, m.
        #[serde(default = "raio_particula")]
        tamanho: f32,
        /// Velocidade, m/s.
        #[serde(default, skip_serializing_if = "vec_zero")]
        velocidade: Vec3,
        /// Temperatura, °C (ausente = ambiente).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        temperatura: Option<f32>,
    },
    /// Esquenta (ou esfria) as partículas de uma região.
    Aquecer {
        /// Região (gatilho, checkpoint, sensor ou entidade com volume).
        regiao: String,
        /// Graus somados, °C.
        graus: f32,
    },
    /// Dispara (ou desliga) um emissor de efeito visual da cena.
    Emitir {
        /// Entidade `Emissor`.
        entidade: String,
        /// Ligado.
        #[serde(default = "verdadeiro", skip_serializing_if = "eh_verdadeiro")]
        ligado: bool,
    },
    /// Leva uma entidade a um ponto em linha reta, no tempo dado (portas, comportas, elevadores).
    Deslizar {
        /// Entidade.
        entidade: String,
        /// Destino, m.
        ponto: Vec3,
        /// Duração, s.
        segundos: f32,
    },
    /// Efeitos condicionais.
    Se {
        /// Condição.
        condicao: String,
        /// Efeitos se verdadeira.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        entao: Vec<Effect>,
        /// Efeitos se falsa.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        senao: Vec<Effect>,
    },
}

impl Effect {
    /// Nome curto da variante (para mensagens).
    pub fn nome(&self) -> &'static str {
        match self {
            Effect::DefinirVar { .. } => "DefinirVar",
            Effect::SomarVar { .. } => "SomarVar",
            Effect::ApagarVar { .. } => "ApagarVar",
            Effect::DarItem { .. } => "DarItem",
            Effect::TirarItem { .. } => "TirarItem",
            Effect::Evento { .. } => "Evento",
            Effect::IniciarDialogo { .. } => "IniciarDialogo",
            Effect::EncerrarDialogo => "EncerrarDialogo",
            Effect::IniciarRoteiro { .. } => "IniciarRoteiro",
            Effect::PararRoteiro { .. } => "PararRoteiro",
            Effect::Camera { .. } => "Camera",
            Effect::Cena { .. } => "Cena",
            Effect::Spawnar { .. } => "Spawnar",
            Effect::Criar { .. } => "Criar",
            Effect::Remover { .. } => "Remover",
            Effect::Esconder { .. } => "Esconder",
            Effect::Mostrar { .. } => "Mostrar",
            Effect::Mover { .. } => "Mover",
            Effect::Matar { .. } => "Matar",
            Effect::Dano { .. } => "Dano",
            Effect::Curar { .. } => "Curar",
            Effect::MostrarTela { .. } => "MostrarTela",
            Effect::EsconderTela { .. } => "EsconderTela",
            Effect::Checkpoint { .. } => "Checkpoint",
            Effect::Vencer { .. } => "Vencer",
            Effect::Perder { .. } => "Perder",
            Effect::Falar { .. } => "Falar",
            Effect::Animar { .. } => "Animar",
            Effect::Expressao { .. } => "Expressao",
            Effect::Musica { .. } => "Musica",
            Effect::ConcluirObjetivo { .. } => "ConcluirObjetivo",
            Effect::FalharObjetivo { .. } => "FalharObjetivo",
            Effect::AtivarGatilho { .. } => "AtivarGatilho",
            Effect::IrPara { .. } => "IrPara",
            Effect::Acao { .. } => "Acao",
            Effect::TocarSom { .. } => "TocarSom",
            Effect::PararSom { .. } => "PararSom",
            Effect::Atacar { .. } => "Atacar",
            Effect::Equipar { .. } => "Equipar",
            Effect::AplicarEstado { .. } => "AplicarEstado",
            Effect::TirarEstado { .. } => "TirarEstado",
            Effect::Turbo { .. } => "Turbo",
            Effect::Tremer { .. } => "Tremer",
            Effect::Amassar { .. } => "Amassar",
            Effect::Reparar { .. } => "Reparar",
            Effect::SoltarParte { .. } => "SoltarParte",
            Effect::Sujar { .. } => "Sujar",
            Effect::Limpar { .. } => "Limpar",
            Effect::Molhar { .. } => "Molhar",
            Effect::Secar { .. } => "Secar",
            Effect::TirarParticulas { .. } => "TirarParticulas",
            Effect::Ferir { .. } => "Ferir",
            Effect::Empurrar { .. } => "Empurrar",
            Effect::Invulneravel { .. } => "Invulneravel",
            Effect::Explodir { .. } => "Explodir",
            Effect::Alertar { .. } => "Alertar",
            Effect::Repor { .. } => "Repor",
            Effect::Largar { .. } => "Largar",
            Effect::EmitirParticulas { .. } => "EmitirParticulas",
            Effect::Aquecer { .. } => "Aquecer",
            Effect::Deslizar { .. } => "Deslizar",
            Effect::Emitir { .. } => "Emitir",
            Effect::Se { .. } => "Se",
        }
    }

    /// Visita este efeito e os aninhados (`Se`, saídas de `Vencer`/`Perder`).
    pub fn walk(&self, f: &mut dyn FnMut(&Effect)) {
        f(self);
        match self {
            Effect::Se { entao, senao, .. } => {
                entao.iter().for_each(|e| e.walk(f));
                senao.iter().for_each(|e| e.walk(f));
            }
            Effect::Vencer { saida, .. } | Effect::Perder { saida, .. } => {
                saida.efeitos.iter().for_each(|e| e.walk(f));
            }
            _ => {}
        }
    }

    /// Converte o JSON de uma ação de regra vinda da `api`/SDK: um [`Effect`], uma
    /// [`SceneOp`] (vira [`Effect::Cena`]) ou um atalho do SDK C# (`SetVar`, `Delete`,
    /// `SetTransform`, `Rename`).
    pub fn from_rule_json(json: &serde_json::Value) -> Result<Effect, String> {
        if let Ok(e) = serde_json::from_value::<Effect>(json.clone()) {
            return Ok(e);
        }
        if let Ok(op) = serde_json::from_value::<SceneOp>(json.clone()) {
            return Ok(Effect::Cena { op });
        }
        let (variante, campos) = match json {
            serde_json::Value::Object(m) if m.len() == 1 => m
                .iter()
                .next()
                .map(|(k, v)| (k.as_str(), v.clone()))
                .unwrap_or(("", serde_json::Value::Null)),
            serde_json::Value::String(s) => (s.as_str(), serde_json::Value::Null),
            _ => return Err(format!("ação de regra inválida: {json}")),
        };
        let texto = |c: &str| -> Result<String, String> {
            campos
                .get(c)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| format!("'{variante}' precisa do campo '{c}'"))
        };
        match variante {
            "SetVar" => {
                let nome = texto("name")?;
                let valor = campos
                    .get("value")
                    .map(Value::from_json)
                    .transpose()
                    .map_err(|e| e.to_string())?;
                Ok(match valor {
                    Some(v) => Effect::DefinirVar { nome, valor: v },
                    None => Effect::ApagarVar { nome },
                })
            }
            "Delete" => Ok(Effect::Remover {
                entidade: texto("id")?,
            }),
            "SetTransform" => {
                let id = texto("id")?;
                let transform =
                    serde_json::from_value(campos.get("transform").cloned().unwrap_or_default())
                        .map_err(|e| format!("'SetTransform': {e}"))?;
                Ok(Effect::Cena {
                    op: SceneOp::Transformar { id, transform },
                })
            }
            "Rename" => Ok(Effect::Cena {
                op: SceneOp::Renomear {
                    id: texto("id")?,
                    nome: Some(texto("name")?),
                    novo_id: None,
                },
            }),
            outro => Err(format!(
                "ação de regra desconhecida '{outro}' (use um Effect do jogo ou uma SceneOp)"
            )),
        }
    }
}
