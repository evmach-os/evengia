//! Dados que a UI lê ([`UiData`], implementado pelo runtime/api) e comandos que ela emite
//! ([`UiCommand`]); remapeamento de controles ([`ControlsBackend`], implementado com o `game`).

use crate::format::CanalVolume;
use crate::visoes::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use world::{Value, Vars};

/// Objetivo de jogo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Objetivo {
    /// Identificador.
    pub id: String,
    /// Título.
    pub titulo: String,
    /// Descrição.
    pub descricao: String,
    /// Concluído.
    pub concluido: bool,
    /// Progresso (atual, total), se houver.
    pub progresso: Option<(f32, f32)>,
}

/// Item de inventário.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemInventario {
    /// Identificador (vai em `UsarItem`).
    pub id: String,
    /// Nome para exibir.
    pub nome: String,
    /// Quantidade.
    pub quantidade: u32,
    /// Ícone (caminho relativo à pasta `ui/`; vazio = inicial do nome).
    pub icone: String,
    /// Descrição.
    pub descricao: String,
}

/// Interação disponível agora (porta, baú, NPC).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Interacao {
    /// Texto (`"Abrir porta"`).
    pub texto: String,
    /// Ação de controle que dispara (`"interagir"`).
    pub acao: String,
}

/// Diálogo ativo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Dialogo {
    /// Quem fala.
    pub falante: String,
    /// Fala.
    pub texto: String,
    /// Opções de resposta (vazio = só continuar).
    pub opcoes: Vec<String>,
    /// Retrato (caminho relativo à pasta `ui/`).
    pub retrato: String,
}

/// Outra ação que usa o mesmo binding (aviso de conflito no remapeamento).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflito {
    /// Ação em conflito.
    pub acao: String,
    /// Índice do binding em conflito.
    pub indice: u32,
    /// Binding (texto) em comum.
    pub binding: String,
}

/// Remapeamento de controles. A lógica (dispositivos, conflitos, salvar em
/// `%APPDATA%/Evengia/<projeto>/controles.ron`) é do crate `game`; o runtime implementa este
/// trait com ele e o expõe à UI por [`UiData::controles`].
pub trait ControlsBackend {
    /// Ações nomeadas remapeáveis, em ordem de exibição.
    fn acoes(&self) -> Vec<String>;
    /// Texto do binding (`"Espaço"`, `"Botão A"`) ou `None` se vazio.
    fn binding_texto(&self, acao: &str, indice: u32) -> Option<String>;
    /// Começa a esperar a próxima tecla/botão para o binding.
    fn iniciar_captura(&mut self, acao: &str, indice: u32);
    /// Binding sendo capturado agora.
    fn capturando(&self) -> Option<(String, u32)>;
    /// Cancela a captura.
    fn cancelar_captura(&mut self);
    /// Outras ações que usam o mesmo binding.
    fn conflitos(&self, acao: &str, indice: u32) -> Vec<Conflito>;
    /// Volta aos bindings padrão do projeto.
    fn restaurar_padrao(&mut self);
}

/// Tudo o que a UI lê do jogo. Só `variavel` é obrigatório.
pub trait UiData {
    /// Variável de jogo.
    fn variavel(&self, nome: &str) -> Option<Value>;
    /// Objetivo atual.
    fn objetivo_atual(&self) -> Option<Objetivo> {
        None
    }
    /// Todos os objetivos.
    fn objetivos(&self) -> Vec<Objetivo> {
        Vec::new()
    }
    /// Inventário de uma entidade.
    fn inventario(&self, _entidade: &str) -> Vec<ItemInventario> {
        Vec::new()
    }
    /// Interação disponível.
    fn interacao(&self) -> Option<Interacao> {
        None
    }
    /// Diálogo ativo.
    fn dialogo(&self) -> Option<Dialogo> {
        None
    }
    /// Volume de um canal (0..1).
    fn volume(&self, _canal: CanalVolume) -> f32 {
        1.0
    }
    /// Texto do binding de uma ação (para exibir).
    fn binding(&self, acao: &str, indice: u32) -> Option<String> {
        self.controles().and_then(|c| c.binding_texto(acao, indice))
    }
    /// Remapeamento de controles, se disponível.
    fn controles(&self) -> Option<&dyn ControlsBackend> {
        None
    }
    /// Resolução atual (pixels).
    fn resolucao(&self) -> (u32, u32) {
        (1920, 1080)
    }
    /// Qualidade gráfica atual.
    fn qualidade(&self) -> String {
        "alta".to_string()
    }
    /// Valor de uma opção guardada do jogador (`sangue`); `None` = ainda não escolhida.
    fn opcao(&self, _nome: &str) -> Option<String> {
        None
    }
    /// Qualidades disponíveis.
    fn qualidades(&self) -> Vec<String> {
        ["baixa", "media", "alta", "ultra"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    // ---- jogo: sem implementação, a parte correspondente da interface não aparece

    /// Combate do jogador.
    fn combate(&self) -> Option<CombateUi> {
        None
    }
    /// Necessidades do jogador.
    fn necessidades(&self) -> Vec<NecessidadeUi> {
        Vec::new()
    }
    /// Corrida em andamento.
    fn corrida(&self) -> Option<CorridaUi> {
        None
    }
    /// Minimapa.
    fn minimapa(&self) -> Option<MinimapaUi> {
        None
    }
    /// Receitas que o jogador conhece.
    fn receitas(&self) -> Vec<ReceitaUi> {
        Vec::new()
    }
    /// Loja aberta.
    fn loja(&self) -> Option<LojaUi> {
        None
    }
    /// Construções que o jogador pode erguer.
    fn construcoes(&self) -> Vec<ConstrucaoUi> {
        Vec::new()
    }
    /// Resultado da fase (`None` = ainda jogando).
    fn resultado(&self) -> Option<ResultadoUi> {
        None
    }
    /// Placar, do primeiro ao último. Padrão: o da corrida, se houver.
    fn placar(&self) -> Vec<LinhaPlacar> {
        self.corrida()
            .as_ref()
            .map(placar_da_corrida)
            .unwrap_or_default()
    }
    /// Jogos salvos, do mais recente ao mais antigo.
    fn saves(&self) -> Vec<SaveUi> {
        Vec::new()
    }

    // ---- opções: o padrão lê a preferência de mesmo nome entre as variáveis (é onde
    // `ComandoJogo::equivalente` as guarda)

    /// Placas de vídeo disponíveis.
    fn placas_video(&self) -> Vec<PlacaVideoUi> {
        Vec::new()
    }
    /// Id da placa escolhida (vazio = a automática).
    fn placa_video(&self) -> String {
        match self.variavel(PREF_PLACA) {
            Some(Value::Text(t)) => t,
            _ => String::new(),
        }
    }
    /// Escala da resolução de desenho (1 = a da janela).
    fn escala_resolucao(&self) -> f32 {
        numero_ou(self.variavel(PREF_ESCALA), 1.0)
    }
    /// Tela cheia.
    fn tela_cheia(&self) -> bool {
        self.variavel(PREF_TELA_CHEIA).is_some_and(|v| v.truthy())
    }
    /// Sincronia vertical.
    fn sincronia_vertical(&self) -> bool {
        self.variavel(PREF_SINCRONIA).is_none_or(|v| v.truthy())
    }
    /// Sensibilidade do mouse (1 = normal).
    fn sensibilidade(&self) -> f32 {
        numero_ou(self.variavel(PREF_SENSIBILIDADE), 1.0)
    }
    /// Inverte o eixo Y do olhar.
    fn inverter_y(&self) -> bool {
        self.variavel(PREF_INVERTER_Y).is_some_and(|v| v.truthy())
    }
}

/// Preferência: placa de vídeo.
pub const PREF_PLACA: &str = "placa_video";
/// Preferência: escala da resolução.
pub const PREF_ESCALA: &str = "escala_resolucao";
/// Preferência: tela cheia.
pub const PREF_TELA_CHEIA: &str = "tela_cheia";
/// Preferência: sincronia vertical.
pub const PREF_SINCRONIA: &str = "sincronia_vertical";
/// Preferência: sensibilidade do mouse.
pub const PREF_SENSIBILIDADE: &str = "sensibilidade";
/// Preferência: inverter o eixo Y.
pub const PREF_INVERTER_Y: &str = "inverter_y";

/// Quatro casas: tira o ruído da conversão de 32 para 64 bits.
pub(crate) fn arredondar(v: f32) -> f64 {
    (v as f64 * 1e4).round() / 1e4
}

fn numero_ou(v: Option<Value>, padrao: f32) -> f32 {
    v.and_then(|v| v.as_f64()).map_or(padrao, |v| v as f32)
}

/// Pedido da interface ao jogo ou às opções. Também é escrito nas telas, como ação:
/// `acao: Jogo(ProximaFase)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ComandoJogo {
    /// Escolher a placa de vídeo pelo id.
    EscolherPlaca(String),
    /// Escala da resolução de desenho.
    DefinirEscala(f32),
    /// Ligar ou desligar a tela cheia.
    DefinirTelaCheia(bool),
    /// Ligar ou desligar a sincronia vertical.
    DefinirSincronia(bool),
    /// Sensibilidade do mouse.
    DefinirSensibilidade(f32),
    /// Inverter o eixo Y do olhar.
    DefinirInverterY(bool),
    /// Fabricar a receita.
    FabricarReceita(String),
    /// Comprar da loja.
    Comprar {
        /// Loja.
        loja: String,
        /// Item.
        item: String,
        /// Quantidade.
        quantidade: u32,
    },
    /// Vender à loja.
    Vender {
        /// Loja.
        loja: String,
        /// Item.
        item: String,
        /// Quantidade.
        quantidade: u32,
    },
    /// Construir.
    Construir(String),
    /// Empunhar a arma.
    EmpunharArma(String),
    /// Salvar com o id dado (`"slot_1"`; vazio = salvamento rápido).
    Salvar(String),
    /// Carregar o save (vazio = o mais recente).
    Carregar(String),
    /// Reiniciar a fase atual.
    ReiniciarFase,
    /// Ir para a próxima fase.
    ProximaFase,
    /// Voltar ao menu principal.
    VoltarAoMenu,
}

impl ComandoJogo {
    /// O mesmo pedido nos comandos genéricos: opções viram preferências (variáveis) e o resto
    /// vira evento de jogo (`fabricar`, `comprar`, `proxima_fase`...), que gatilhos e scripts
    /// podem ouvir. Quem recebe o comando trata os que conhece e passa os outros por aqui.
    pub fn equivalente(&self) -> UiCommand {
        let pref = |nome: &str, valor: Value| UiCommand::DefinirVariavel {
            nome: nome.to_string(),
            valor,
        };
        let evento = |tipo: &str, dados: Vec<(&str, Value)>| UiCommand::EmitirEvento {
            tipo: tipo.to_string(),
            dados: Value::map_from(dados),
        };
        let um = |tipo: &str, campo: &str, id: &str| evento(tipo, vec![(campo, id.into())]);
        let negocio = |tipo: &str, loja: &str, item: &str, n: u32| {
            evento(
                tipo,
                vec![
                    ("loja", loja.into()),
                    ("item", item.into()),
                    ("quantidade", n.into()),
                ],
            )
        };
        let save = |tipo: &str, id: &str| {
            let slot = id
                .strip_prefix("slot_")
                .and_then(|n| n.parse::<i64>().ok())
                .unwrap_or(0);
            evento(tipo, vec![("slot", slot.into()), ("nome", id.into())])
        };
        match self {
            ComandoJogo::EscolherPlaca(p) => pref(PREF_PLACA, p.as_str().into()),
            ComandoJogo::DefinirEscala(v) => pref(PREF_ESCALA, arredondar(*v).into()),
            ComandoJogo::DefinirTelaCheia(v) => pref(PREF_TELA_CHEIA, (*v).into()),
            ComandoJogo::DefinirSincronia(v) => pref(PREF_SINCRONIA, (*v).into()),
            ComandoJogo::DefinirSensibilidade(v) => pref(PREF_SENSIBILIDADE, arredondar(*v).into()),
            ComandoJogo::DefinirInverterY(v) => pref(PREF_INVERTER_Y, (*v).into()),
            ComandoJogo::FabricarReceita(r) => um("fabricar", "receita", r),
            ComandoJogo::Comprar {
                loja,
                item,
                quantidade,
            } => negocio("comprar", loja, item, *quantidade),
            ComandoJogo::Vender {
                loja,
                item,
                quantidade,
            } => negocio("vender", loja, item, *quantidade),
            ComandoJogo::Construir(c) => um("construir", "construcao", c),
            ComandoJogo::EmpunharArma(a) => um("empunhar_arma", "arma", a),
            ComandoJogo::Salvar(id) => save("salvar_jogo", id),
            ComandoJogo::Carregar(id) => save("carregar_save", id),
            ComandoJogo::ReiniciarFase => evento("reiniciar_fase", vec![]),
            ComandoJogo::ProximaFase => evento("proxima_fase", vec![]),
            ComandoJogo::VoltarAoMenu => evento("ir_menu_principal", vec![]),
        }
    }
}

/// Comando emitido pela UI (ações de widgets e navegação). Os de pilha (`AbrirTela`,
/// `FecharTela`, `Voltar`, `Continuar`) já foram aplicados ao [`crate::UiRuntime`] e chegam ao
/// jogo como aviso.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum UiCommand {
    /// Abriu uma tela.
    AbrirTela(String),
    /// Fechou a tela do topo.
    FecharTela,
    /// Voltou para a anterior.
    Voltar,
    /// Começar o jogo na cena.
    IniciarJogo(String),
    /// Continuar (despausar).
    Continuar,
    /// Sair do jogo.
    Sair,
    /// Definir variável de jogo.
    DefinirVariavel {
        /// Nome.
        nome: String,
        /// Valor novo.
        valor: Value,
    },
    /// Emitir evento de jogo.
    EmitirEvento {
        /// Tipo.
        tipo: String,
        /// Dados.
        dados: Value,
    },
    /// Remapear o binding (o jogo chama `ControlsBackend::iniciar_captura`).
    Remapear {
        /// Ação.
        acao: String,
        /// Índice do binding.
        indice: u32,
    },
    /// Cancelar o remapeamento em andamento.
    CancelarRemapeamento,
    /// Definir volume de um canal.
    DefinirVolume {
        /// Canal.
        canal: CanalVolume,
        /// Valor (0..1).
        valor: f32,
    },
    /// Definir qualidade gráfica.
    DefinirQualidade(String),
    /// Escolher opção do diálogo ativo.
    EscolherOpcaoDialogo(usize),
    /// Usar item do inventário.
    UsarItem(String),
    /// Pedido ao jogo ou às opções (ver [`ComandoJogo::equivalente`]).
    Jogo(ComandoJogo),
}

/// Implementação simples de [`UiData`] em memória (pré-visualização no editor, exemplos,
/// jogos pequenos). [`UiDadosMemoria::aplicar`] executa os comandos que mexem nos dados.
#[derive(Clone, Debug, Default)]
pub struct UiDadosMemoria {
    /// Variáveis.
    pub vars: Vars,
    /// Objetivo atual.
    pub objetivo: Option<Objetivo>,
    /// Lista de objetivos.
    pub objetivos: Vec<Objetivo>,
    /// Inventários por entidade.
    pub inventarios: BTreeMap<String, Vec<ItemInventario>>,
    /// Interação disponível.
    pub interacao: Option<Interacao>,
    /// Diálogo ativo.
    pub dialogo: Option<Dialogo>,
    /// Volumes por canal.
    pub volumes: BTreeMap<CanalVolume, f32>,
    /// Bindings para exibir (ação, índice) → texto.
    pub bindings: BTreeMap<(String, u32), String>,
    /// Captura em andamento.
    pub capturando: Option<(String, u32)>,
    /// Resolução.
    pub resolucao: (u32, u32),
    /// Qualidade.
    pub qualidade: String,
    /// Combate do jogador.
    pub combate: Option<CombateUi>,
    /// Necessidades.
    pub necessidades: Vec<NecessidadeUi>,
    /// Corrida.
    pub corrida: Option<CorridaUi>,
    /// Minimapa.
    pub minimapa: Option<MinimapaUi>,
    /// Receitas.
    pub receitas: Vec<ReceitaUi>,
    /// Loja aberta.
    pub loja: Option<LojaUi>,
    /// Construções.
    pub construcoes: Vec<ConstrucaoUi>,
    /// Resultado da fase.
    pub resultado: Option<ResultadoUi>,
    /// Placar (vazio = o da corrida, se houver).
    pub placar: Vec<LinhaPlacar>,
    /// Jogos salvos.
    pub saves: Vec<SaveUi>,
    /// Placas de vídeo.
    pub placas_video: Vec<PlacaVideoUi>,
}

impl UiDadosMemoria {
    /// Dados vazios com volumes em 80 %, resolução 1920 × 1080 e qualidade alta. As opções de
    /// vídeo, a sensibilidade e o eixo Y ficam em `vars`, nas chaves `PREF_*`.
    pub fn new() -> Self {
        Self {
            volumes: CanalVolume::TODOS.iter().map(|c| (*c, 0.8)).collect(),
            resolucao: (1920, 1080),
            qualidade: "alta".to_string(),
            ..Self::default()
        }
    }

    /// Aplica os comandos que mudam dados (variáveis, volumes, qualidade, captura, opções e arma
    /// empunhada). Devolve `true` se algo mudou; o que depende de regras do jogo (fabricar,
    /// comprar, salvar...) fica com quem chama.
    pub fn aplicar(&mut self, cmd: &UiCommand) -> bool {
        match cmd {
            UiCommand::DefinirVariavel { nome, valor } => {
                self.vars.set(nome, valor.clone());
                true
            }
            UiCommand::DefinirVolume { canal, valor } => {
                self.volumes.insert(*canal, valor.clamp(0.0, 1.0));
                true
            }
            UiCommand::DefinirQualidade(q) => {
                self.qualidade = q.clone();
                true
            }
            UiCommand::Remapear { acao, indice } => {
                self.capturando = Some((acao.clone(), *indice));
                true
            }
            UiCommand::CancelarRemapeamento => self.capturando.take().is_some(),
            UiCommand::Jogo(ComandoJogo::EmpunharArma(a)) => match &mut self.combate {
                Some(c) if c.armas.contains(a) => {
                    c.arma = a.clone();
                    c.arma_nome = String::new();
                    true
                }
                _ => false,
            },
            UiCommand::Jogo(c) => match c.equivalente() {
                pref @ UiCommand::DefinirVariavel { .. } => self.aplicar(&pref),
                _ => false,
            },
            _ => false,
        }
    }

    /// Termina a captura com o binding novo e devolve os conflitos com outras ações.
    pub fn concluir_captura(&mut self, binding: &str) -> Vec<Conflito> {
        let Some((acao, indice)) = self.capturando.take() else {
            return Vec::new();
        };
        self.bindings
            .insert((acao.clone(), indice), binding.to_string());
        self.conflitos_de(&acao, indice)
    }

    fn conflitos_de(&self, acao: &str, indice: u32) -> Vec<Conflito> {
        let Some(b) = self.bindings.get(&(acao.to_string(), indice)) else {
            return Vec::new();
        };
        self.bindings
            .iter()
            .filter(|((a, i), t)| (a != acao || *i != indice) && *t == b)
            .map(|((a, i), t)| Conflito {
                acao: a.clone(),
                indice: *i,
                binding: t.clone(),
            })
            .collect()
    }
}

impl ControlsBackend for UiDadosMemoria {
    fn acoes(&self) -> Vec<String> {
        let mut v: Vec<String> = self.bindings.keys().map(|(a, _)| a.clone()).collect();
        v.dedup();
        v
    }

    fn binding_texto(&self, acao: &str, indice: u32) -> Option<String> {
        self.bindings.get(&(acao.to_string(), indice)).cloned()
    }

    fn iniciar_captura(&mut self, acao: &str, indice: u32) {
        self.capturando = Some((acao.to_string(), indice));
    }

    fn capturando(&self) -> Option<(String, u32)> {
        self.capturando.clone()
    }

    fn cancelar_captura(&mut self) {
        self.capturando = None;
    }

    fn conflitos(&self, acao: &str, indice: u32) -> Vec<Conflito> {
        self.conflitos_de(acao, indice)
    }

    fn restaurar_padrao(&mut self) {
        self.capturando = None;
    }
}

impl UiData for UiDadosMemoria {
    fn variavel(&self, nome: &str) -> Option<Value> {
        self.vars.get(nome).cloned()
    }

    fn objetivo_atual(&self) -> Option<Objetivo> {
        self.objetivo.clone()
    }

    fn objetivos(&self) -> Vec<Objetivo> {
        self.objetivos.clone()
    }

    fn inventario(&self, entidade: &str) -> Vec<ItemInventario> {
        self.inventarios.get(entidade).cloned().unwrap_or_default()
    }

    fn interacao(&self) -> Option<Interacao> {
        self.interacao.clone()
    }

    fn dialogo(&self) -> Option<Dialogo> {
        self.dialogo.clone()
    }

    fn volume(&self, canal: CanalVolume) -> f32 {
        self.volumes.get(&canal).copied().unwrap_or(1.0)
    }

    fn controles(&self) -> Option<&dyn ControlsBackend> {
        Some(self)
    }

    fn resolucao(&self) -> (u32, u32) {
        self.resolucao
    }

    fn qualidade(&self) -> String {
        self.qualidade.clone()
    }

    fn combate(&self) -> Option<CombateUi> {
        self.combate.clone()
    }

    fn necessidades(&self) -> Vec<NecessidadeUi> {
        self.necessidades.clone()
    }

    fn corrida(&self) -> Option<CorridaUi> {
        self.corrida.clone()
    }

    fn minimapa(&self) -> Option<MinimapaUi> {
        self.minimapa.clone()
    }

    fn receitas(&self) -> Vec<ReceitaUi> {
        self.receitas.clone()
    }

    fn loja(&self) -> Option<LojaUi> {
        self.loja.clone()
    }

    fn construcoes(&self) -> Vec<ConstrucaoUi> {
        self.construcoes.clone()
    }

    fn resultado(&self) -> Option<ResultadoUi> {
        self.resultado.clone()
    }

    fn placar(&self) -> Vec<LinhaPlacar> {
        if !self.placar.is_empty() {
            return self.placar.clone();
        }
        self.corrida
            .as_ref()
            .map(placar_da_corrida)
            .unwrap_or_default()
    }

    fn saves(&self) -> Vec<SaveUi> {
        self.saves.clone()
    }

    fn placas_video(&self) -> Vec<PlacaVideoUi> {
        self.placas_video.clone()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    struct SoVariaveis;
    impl UiData for SoVariaveis {
        fn variavel(&self, _nome: &str) -> Option<Value> {
            None
        }
    }

    #[test]
    fn padroes_sem_implementacao() {
        let d = SoVariaveis;
        assert!(d.combate().is_none());
        assert!(d.placar().is_empty());
        assert_eq!(d.escala_resolucao(), 1.0);
        assert_eq!(d.sensibilidade(), 1.0);
        assert!(d.sincronia_vertical());
        assert!(!d.tela_cheia());
        assert!(!d.inverter_y());
        assert_eq!(d.placa_video(), "");
    }

    #[test]
    fn opcoes_vao_e_voltam_pelas_preferencias() {
        let mut d = UiDadosMemoria::new();
        for c in [
            ComandoJogo::EscolherPlaca("gpu1".into()),
            ComandoJogo::DefinirEscala(0.75),
            ComandoJogo::DefinirTelaCheia(true),
            ComandoJogo::DefinirSincronia(false),
            ComandoJogo::DefinirSensibilidade(1.5),
            ComandoJogo::DefinirInverterY(true),
        ] {
            assert!(d.aplicar(&UiCommand::Jogo(c)));
        }
        assert_eq!(d.placa_video(), "gpu1");
        assert_eq!(d.escala_resolucao(), 0.75);
        assert!(d.tela_cheia());
        assert!(!d.sincronia_vertical());
        assert_eq!(d.sensibilidade(), 1.5);
        assert!(d.inverter_y());
    }

    #[test]
    fn save_vira_evento_com_slot_e_nome() {
        let UiCommand::EmitirEvento { tipo, dados } =
            ComandoJogo::Salvar("slot_3".into()).equivalente()
        else {
            panic!("esperava um evento");
        };
        assert_eq!(tipo, "salvar_jogo");
        assert_eq!(dados.get("slot"), Some(&Value::Int(3)));
        assert_eq!(dados.get("nome"), Some(&Value::Text("slot_3".into())));
    }

    #[test]
    fn so_empunha_arma_que_tem() {
        let mut d = UiDadosMemoria::new();
        let arco = UiCommand::Jogo(ComandoJogo::EmpunharArma("arco".into()));
        assert!(!d.aplicar(&arco));
        d.combate = Some(CombateUi {
            armas: vec!["arco".into()],
            ..Default::default()
        });
        assert!(d.aplicar(&arco));
        assert_eq!(d.combate().map(|c| c.arma), Some("arco".to_string()));
        assert!(!d.aplicar(&UiCommand::Jogo(ComandoJogo::EmpunharArma("laser".into()))));
    }
}
