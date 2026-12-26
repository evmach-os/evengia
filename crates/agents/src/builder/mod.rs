//! Construção assistida por IA: um pedido em texto ("vila ribeirinha com ponte quebrada e uma
//! missão de resgate") vira um **rascunho de fase** — uma lista de mudanças propostas, cada uma
//! uma operação do compositor (`world::SceneOp`; as de regras de jogo são `SceneOp::Jogo` com
//! um `game::GameOp`) com descrição e categoria, que o autor aceita ou descarta uma a uma.
//!
//! - [`construir`] com dois backends ([`Backend`]): o motor-llm (o mesmo motor dos
//!   cérebros do ModBridge, por [`crate::llm::MotorLlmBloqueante`]: prompt com o catálogo de
//!   operações e os prefabs do projeto, resposta JSON validada contra o esquema, reparo quando
//!   inválida) e o planejador local por regras (palavras-chave em português, sem LLM). Só IA
//!   local: o cliente do motor recusa endereços fora da máquina.
//! - [`aplicar`]: aplica as mudanças aceitas na engine com autor `ai-builder`. Com
//!   [`Agrupamento::UmPorOperacao`] (padrão) cada mudança vira **um passo de desfazer** (o
//!   autor desfaz uma por uma no editor); com [`Agrupamento::PassoUnico`] todas viram um passo
//!   só (`SceneOp::Lote`: se uma falha, nenhuma fica). As recusadas são descartadas. O
//!   resultado é uma cena autoral comum: abre no editor, edita, desfaz e salva como qualquer
//!   outra.
//! - [`validar`]: análise do jogo sem erros, ao menos uma vitória e uma derrota alcançáveis
//!   pelas regras e pela navegação, e um teste automático curto mostrando as duas acontecendo.

mod catalogo;
mod motor;
mod regras;
mod validacao;

pub use catalogo::{
    ItemResposta, OperacaoCatalogo, RespostaConstrucao, esquema_resposta, ler_operacao, operacoes,
    texto_catalogo,
};
pub use validacao::{
    Ensaio, OpcoesValidacao, RelatorioValidacao, ResumoTesteCurto, ensaiar, validar,
};

use crate::llm::{MotorLlmBloqueante, OpcoesPergunta};
use api::EngineHandle;
use game::GameRules;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use world::{Author, PrefabDef, Project, Scene, SceneOp, Value};

/// Mudança proposta: uma operação do compositor com descrição; o autor aceita (`Some(true)`),
/// recusa (`Some(false)`) ou ainda não decidiu (`None`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MudancaProposta {
    /// Operação (JSON de `world::SceneOp` na `api`).
    pub op: SceneOp,
    /// Descrição para a lista de mudanças.
    pub descricao: String,
    /// Categoria (`terreno`, `água`, `construção`, `personagem`, `jogo`, `ambiente`, `câmera`,
    /// `cena`).
    pub categoria: String,
    /// Decisão do autor.
    pub aceita: Option<bool>,
}

/// Rascunho de fase.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rascunho {
    /// Pedido original.
    pub pedido: String,
    /// Quem gerou (`motor-llm` ou `regras`).
    pub backend: String,
    /// Resumo da fase proposta.
    pub resumo: String,
    /// Mudanças, em ordem de aplicação.
    pub operacoes: Vec<MudancaProposta>,
    /// Avisos (prefab que faltou, recuo para as regras...).
    pub avisos: Vec<String>,
}

impl Rascunho {
    /// Aceita todas.
    pub fn aceitar_todas(&mut self) {
        for m in &mut self.operacoes {
            m.aceita = Some(true);
        }
    }

    /// Aceita a mudança `i`.
    pub fn aceitar(&mut self, i: usize) -> bool {
        self.operacoes
            .get_mut(i)
            .map(|m| m.aceita = Some(true))
            .is_some()
    }

    /// Recusa a mudança `i` (será descartada ao aplicar).
    pub fn recusar(&mut self, i: usize) -> bool {
        self.operacoes
            .get_mut(i)
            .map(|m| m.aceita = Some(false))
            .is_some()
    }

    /// Lista de mudanças em texto (`[x]` aceita, `[ ]` recusada, `[?]` pendente).
    pub fn lista(&self) -> String {
        let mut s = String::new();
        for (i, m) in self.operacoes.iter().enumerate() {
            let marca = match m.aceita {
                Some(true) => "[x]",
                Some(false) => "[ ]",
                None => "[?]",
            };
            s.push_str(&format!(
                "{marca} {:>3}. ({}) {} — {}\n",
                i + 1,
                m.categoria,
                m.descricao,
                m.op.describe()
            ));
        }
        s
    }

    /// As operações em JSON (como a `api` recebe no `ApplyOps`).
    pub fn operacoes_json(&self) -> Vec<String> {
        self.operacoes.iter().map(|m| m.op.to_json()).collect()
    }
}

/// Parâmetro de um prefab (para o prompt e o editor).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InfoParam {
    /// Nome.
    pub nome: String,
    /// Tipo (`Bool`, `Inteiro`, `Real`, `Texto`...).
    pub tipo: String,
    /// Padrão.
    pub padrao: Value,
    /// Opções aceitas (vazio = livre).
    pub opcoes: Vec<Value>,
    /// Descrição.
    pub descricao: String,
}

/// Prefab disponível no projeto.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InfoPrefab {
    /// Caminho relativo ao projeto.
    pub caminho: String,
    /// Nome do arquivo sem `.prefab.ron`.
    pub nome: String,
    /// Descrição.
    pub descricao: String,
    /// Categoria.
    pub categoria: String,
    /// Parâmetros.
    pub params: Vec<InfoParam>,
}

/// O que o construtor sabe do projeto: prefabs, materiais e a cena atual.
#[derive(Clone, Debug)]
pub struct ContextoProjeto {
    /// Pasta do projeto (prefabs e materiais do ensaio).
    pub raiz: Option<PathBuf>,
    /// Prefabs.
    pub prefabs: Vec<InfoPrefab>,
    /// Materiais (vazio = não confere).
    pub materiais: Vec<String>,
    /// Cena atual (a base do rascunho).
    pub cena: Scene<GameRules>,
    /// Caminho da cena, relativo ao projeto.
    pub cena_caminho: Option<String>,
}

fn prefabs_do_projeto(p: &Project) -> Vec<InfoPrefab> {
    let mut out = Vec::new();
    for rel in p.prefabs() {
        let Ok(abs) = p.resolve(&rel) else {
            continue;
        };
        let Ok(texto) = std::fs::read_to_string(&abs) else {
            continue;
        };
        let Ok(def) = PrefabDef::<GameRules>::from_ron_str(&texto, &rel) else {
            continue;
        };
        let nome = Path::new(&rel)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&rel)
            .trim_end_matches(".prefab.ron")
            .to_string();
        out.push(InfoPrefab {
            caminho: rel.clone(),
            nome,
            descricao: def.descricao.clone(),
            categoria: def.categoria.clone(),
            params: def
                .params
                .iter()
                .map(|(n, d)| InfoParam {
                    nome: n.clone(),
                    tipo: format!("{:?}", d.tipo),
                    padrao: d.padrao.clone(),
                    opcoes: d.opcoes.clone(),
                    descricao: d.descricao.clone(),
                })
                .collect(),
        });
    }
    out
}

impl ContextoProjeto {
    /// Contexto de um projeto no disco e de uma cena dele (`None` = a inicial).
    pub fn do_projeto(raiz: &Path, cena: Option<&str>) -> Result<Self, ErroBuilder> {
        let (p, _) = Project::open(raiz).map_err(|e| ErroBuilder::Projeto(e.to_string()))?;
        let rel = cena
            .map(str::to_string)
            .unwrap_or_else(|| p.manifesto.cena_inicial.clone());
        let abs = p
            .resolve(&rel)
            .map_err(|e| ErroBuilder::Projeto(e.to_string()))?;
        let cena: Scene<GameRules> =
            Scene::load(&abs).map_err(|e| ErroBuilder::Projeto(e.to_string()))?;
        let (reg, _) = p.materials(None);
        Ok(Self {
            raiz: Some(p.raiz.clone()),
            prefabs: prefabs_do_projeto(&p),
            materiais: reg.names().map(str::to_string).collect(),
            cena,
            cena_caminho: Some(rel),
        })
    }

    /// Contexto da engine aberta (a cena autoral atual).
    pub fn da_engine(handle: &EngineHandle) -> Self {
        handle.with(|e| {
            let p = e.project();
            Self {
                raiz: Some(p.raiz.clone()),
                prefabs: prefabs_do_projeto(p),
                materiais: e.world().materiais.names().map(str::to_string).collect(),
                cena: e.scene().clone(),
                cena_caminho: Some(e.scene_path().to_string()),
            }
        })
    }
}

/// Quem gera o rascunho.
pub enum Backend<'a> {
    /// Só o planejador local por regras.
    Regras,
    /// Só o motor-llm (erro se ele não estiver aberto ou não acertar).
    Motor {
        /// Cliente.
        motor: &'a MotorLlmBloqueante,
        /// Opções das perguntas.
        opcoes: OpcoesPergunta,
        /// Rodadas de reparo.
        tentativas: u32,
    },
    /// O motor-llm se estiver aberto (e acertar); senão, as regras.
    Automatico {
        /// Cliente (`None` = procura com o endereço padrão).
        motor: Option<&'a MotorLlmBloqueante>,
        /// Opções das perguntas.
        opcoes: OpcoesPergunta,
        /// Rodadas de reparo.
        tentativas: u32,
    },
}

impl std::fmt::Debug for Backend<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Backend::Regras => f.write_str("Regras"),
            Backend::Motor { tentativas, .. } => write!(f, "Motor({tentativas} tentativas)"),
            Backend::Automatico { tentativas, .. } => {
                write!(f, "Automatico({tentativas} tentativas)")
            }
        }
    }
}

impl Backend<'_> {
    /// Automático com as opções padrão (até 3 rodadas de reparo).
    pub fn automatico() -> Self {
        Backend::Automatico {
            motor: None,
            opcoes: opcoes_padrao(),
            tentativas: 3,
        }
    }
}

/// Opções padrão das perguntas ao motor (reprodutível, resposta longa).
pub fn opcoes_padrao() -> OpcoesPergunta {
    OpcoesPergunta {
        max_tokens: Some(8192),
        temperatura: Some(0.2),
        semente: Some(7),
        prazo: std::time::Duration::from_secs(300),
        ..OpcoesPergunta::default()
    }
}

/// Erros da construção assistida.
#[derive(Debug, thiserror::Error)]
pub enum ErroBuilder {
    /// Projeto ou cena.
    #[error("projeto: {0}")]
    Projeto(String),
    /// O motor-llm falhou (indisponível, prazo, recusa).
    #[error("motor-llm: {0}")]
    Motor(String),
    /// O motor respondeu, mas as operações não passaram na validação depois do reparo.
    #[error("o motor-llm não produziu um rascunho válido: {}", .0.join("; "))]
    RespostaInvalida(Vec<String>),
    /// Aplicação na engine.
    #[error("aplicar: {0}")]
    Aplicar(String),
    /// Validação (teste automático).
    #[error("validação: {0}")]
    Validacao(String),
}

/// Planeja por regras e confere o plano no ensaio (um erro aqui é defeito do planejador: vai
/// para os avisos, para aparecer na lista de mudanças).
fn por_regras(pedido: &str, ctx: &ContextoProjeto) -> Rascunho {
    let mut r = regras::planejar(pedido, ctx);
    let ensaio = ensaiar(ctx, &r.operacoes);
    for e in ensaio.erros {
        r.avisos.push(format!("ensaio: {e}"));
    }
    r
}

/// Gera o rascunho do pedido (ver o módulo).
pub fn construir(
    pedido: &str,
    ctx: &ContextoProjeto,
    backend: &Backend,
) -> Result<Rascunho, ErroBuilder> {
    match backend {
        Backend::Regras => Ok(por_regras(pedido, ctx)),
        Backend::Motor {
            motor,
            opcoes,
            tentativas,
        } => motor::construir(pedido, ctx, motor, opcoes, *tentativas),
        Backend::Automatico {
            motor,
            opcoes,
            tentativas,
        } => {
            let proprio;
            let m = match motor {
                Some(m) => Some(*m),
                None => {
                    proprio = MotorLlmBloqueante::new().ok();
                    proprio.as_ref()
                }
            };
            let Some(m) = m.filter(|m| m.disponivel()) else {
                let mut r = por_regras(pedido, ctx);
                r.avisos.insert(
                    0,
                    "motor-llm não está aberto: rascunho do planejador local por regras".into(),
                );
                return Ok(r);
            };
            match motor::construir(pedido, ctx, m, opcoes, *tentativas) {
                Ok(r) => Ok(r),
                Err(e) => {
                    let mut r = por_regras(pedido, ctx);
                    r.avisos
                        .insert(0, format!("{e}; rascunho do planejador local por regras"));
                    Ok(r)
                }
            }
        }
    }
}

/// Como [`construir`] no modo automático, com um [`motor::Motor`] já em uso: valem o modelo escolhido
/// pelo usuário e o teto do projeto. Bloqueia.
pub fn construir_com_motor(
    pedido: &str,
    ctx: &ContextoProjeto,
    motor: &::motor::Motor,
) -> Result<Rascunho, ErroBuilder> {
    let m = MotorLlmBloqueante::com(crate::llm::MotorLlm::com_motor(motor.clone()))
        .map_err(|e| ErroBuilder::Motor(e.to_string()))?;
    let backend = Backend::Automatico {
        motor: Some(&m),
        opcoes: opcoes_padrao(),
        tentativas: 3,
    };
    construir(pedido, ctx, &backend)
}

/// Quais mudanças aplicar.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Selecao {
    /// As marcadas como aceitas (as recusadas são descartadas; as pendentes ficam de fora).
    Marcadas,
    /// Todas (marca todas como aceitas).
    Todas,
    /// Só os índices dados (as outras viram recusadas).
    Indices(Vec<usize>),
}

/// Como as mudanças entram no desfazer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Agrupamento {
    /// Um passo de desfazer por mudança (desfaz uma por uma; uma que falha não derruba as
    /// outras).
    #[default]
    UmPorOperacao,
    /// Um passo só para todas (`SceneOp::Lote`; se uma falha, nenhuma fica).
    PassoUnico,
}

/// Resultado de [`aplicar`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResultadoAplicacao {
    /// Índices aplicados.
    pub aplicadas: Vec<usize>,
    /// Índices descartados (recusados).
    pub descartadas: Vec<usize>,
    /// Índices pendentes (sem decisão, não aplicados).
    pub pendentes: Vec<usize>,
    /// Índices que falharam, com o erro.
    pub falhas: Vec<(usize, String)>,
    /// Passos de desfazer criados.
    pub passos_desfazer: usize,
    /// Ids criados/alterados.
    pub ids: Vec<String>,
}

/// Aplica as mudanças aceitas na engine com autor `ai-builder` (ver o módulo).
pub fn aplicar(
    handle: &EngineHandle,
    rascunho: &mut Rascunho,
    selecao: &Selecao,
    agrupamento: Agrupamento,
) -> Result<ResultadoAplicacao, ErroBuilder> {
    match selecao {
        Selecao::Todas => rascunho.aceitar_todas(),
        Selecao::Indices(v) => {
            for (i, m) in rascunho.operacoes.iter_mut().enumerate() {
                m.aceita = Some(v.contains(&i));
            }
        }
        Selecao::Marcadas => {}
    }
    let mut r = ResultadoAplicacao::default();
    let mut escolhidas = Vec::new();
    for (i, m) in rascunho.operacoes.iter().enumerate() {
        match m.aceita {
            Some(true) => escolhidas.push(i),
            Some(false) => r.descartadas.push(i),
            None => r.pendentes.push(i),
        }
    }
    if escolhidas.is_empty() {
        return Ok(r);
    }
    let antes = handle.with(|e| e.history().len());
    match agrupamento {
        Agrupamento::UmPorOperacao => {
            for i in escolhidas {
                let op = rascunho.operacoes[i].op.clone();
                match handle.with_mut(|e| e.apply_ops(vec![op], Author::AiBuilder, true)) {
                    Ok(a) => {
                        r.aplicadas.push(i);
                        r.ids.extend(a.ids);
                    }
                    Err(e) => r.falhas.push((i, e.to_string())),
                }
            }
        }
        Agrupamento::PassoUnico => {
            let ops: Vec<SceneOp> = escolhidas
                .iter()
                .map(|&i| rascunho.operacoes[i].op.clone())
                .collect();
            let lote = SceneOp::Lote {
                ops,
                descricao: Some(format!("Construção assistida: {}", rascunho.pedido)),
            };
            match handle.with_mut(|e| e.apply_ops(vec![lote], Author::AiBuilder, true)) {
                Ok(a) => {
                    r.aplicadas = escolhidas;
                    r.ids = a.ids;
                }
                Err(e) => return Err(ErroBuilder::Aplicar(e.to_string())),
            }
        }
    }
    r.passos_desfazer = handle.with(|e| e.history().len()).saturating_sub(antes);
    Ok(r)
}
