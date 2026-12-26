//! O que a tela mostra. A tela só lê; quem escreve é o agente.

use crate::plano::Plano;
use crate::registro::{EstadoSessao, Registro};
use crate::verificacao::Relatorio;
use mcp::EstadoTarefa;
use mcp::consentimento::Gasto;
use motor::{Custo, Imagem, Origem, PedidoAceite, Uso};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::oneshot;

/// O que o agente está fazendo.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Situacao {
    /// Esperando um pedido.
    #[default]
    Parado,
    /// O modelo está respondendo.
    Pensando,
    /// Na fila do motor.
    NaFila(u32),
    /// O motor está pondo o modelo na memória (etapa e fração).
    Carregando(String, f32),
    /// Usando uma ferramenta.
    Usando(String),
    /// Esperando tarefas longas.
    EsperandoTarefas,
    /// Esperando uma resposta do usuário.
    EsperandoUsuario,
    /// Medindo se o jogo está pronto.
    Verificando(String),
    /// Resumindo a conversa para caber no contexto.
    Compactando,
    /// A conexão com o motor caiu.
    Reconectando(u32),
    /// Pausado.
    Pausado,
}

/// Situação de uma ferramenta ou tarefa.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoItem {
    /// Em andamento.
    #[default]
    Rodando,
    /// Deu certo.
    Ok,
    /// Falhou.
    Erro,
    /// Recusada.
    Recusada,
    /// Cancelada.
    Cancelada,
}

/// Um bloco da conversa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoItem {
    /// Pedido do usuário.
    Usuario {
        /// Texto.
        texto: String,
    },
    /// Resposta do modelo.
    Assistente {
        /// Texto.
        texto: String,
        /// Raciocínio.
        pensamento: String,
        /// Quem respondeu (`None` enquanto responde).
        origem: Option<Origem>,
        /// Custo.
        custo: Custo,
        /// Tokens.
        uso: Uso,
    },
    /// Chamada de ferramenta.
    Ferramenta {
        /// Nome.
        nome: String,
        /// Argumentos, em JSON.
        argumentos: String,
        /// Situação.
        estado: EstadoItem,
        /// Resultado ou erro.
        resultado: String,
        /// O que está fazendo.
        progresso: String,
        /// Duração, ms.
        ms: u64,
    },
    /// Tarefa longa (asset, exportação).
    Tarefa {
        /// Id.
        id: String,
        /// Título.
        titulo: String,
        /// Situação.
        estado: EstadoItem,
        /// 0 a 1.
        fracao: f32,
        /// O que está fazendo, ou o erro.
        mensagem: String,
        /// Resultado: arquivo, modelo, custo, licença, restrição.
        dados: Value,
    },
    /// Aviso.
    Aviso {
        /// Texto.
        texto: String,
        /// Parou o trabalho.
        grave: bool,
    },
    /// Medição do critério de pronto.
    Verificacao(Relatorio),
}

/// Bloco com identidade.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Id na sessão.
    pub id: u64,
    /// Turno em que apareceu.
    pub turno: u32,
    /// Conteúdo.
    pub tipo: TipoItem,
    /// Imagens, em disco.
    pub imagens: Vec<PathBuf>,
}

/// Algo que só o usuário responde.
#[derive(Debug)]
pub enum Pergunta {
    /// Pergunta do agente.
    Texto {
        /// Pergunta.
        pergunta: String,
        /// Opções sugeridas.
        opcoes: Vec<String>,
        /// Resposta.
        resposta: oneshot::Sender<String>,
    },
    /// Aceite de uma geração.
    Aceite {
        /// O que falta aceitar.
        pedido: PedidoAceite,
        /// Resposta.
        resposta: oneshot::Sender<bool>,
    },
}

/// Retrato da conversa.
#[derive(Debug, Default)]
pub struct Visao {
    /// Cresce a cada mudança.
    pub revisao: u64,
    /// Blocos.
    pub itens: Vec<Item>,
    /// Situação.
    pub situacao: Situacao,
    /// Turno atual.
    pub turno: u32,
    /// Turnos desfeitos.
    pub desfeitos: Vec<u32>,
    /// Turnos que dá para desfazer (deste processo).
    pub desfaziveis: Vec<u32>,
    /// Plano.
    pub plano: Plano,
    /// Gasto e teto.
    pub gasto: Gasto,
    /// Quem respondeu por último.
    pub origem: Option<Origem>,
    /// Tokens no contexto e o máximo.
    pub contexto: (u32, u32),
    /// Perguntas esperando.
    pub perguntas: Vec<Pergunta>,
    /// Sessão aberta.
    pub sessao: String,
    /// Título.
    pub titulo: String,
}

/// Onde o agente escreve. Clonar compartilha.
#[derive(Clone)]
pub struct Tela {
    visao: Arc<Mutex<Visao>>,
    avisar: Arc<dyn Fn() + Send + Sync>,
}

impl std::fmt::Debug for Tela {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tela").finish_non_exhaustive()
    }
}

impl Tela {
    /// Tela que chama `avisar` a cada mudança (pedir um quadro novo; não pode bloquear).
    pub fn nova(avisar: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            visao: Arc::default(),
            avisar,
        }
    }

    /// Lê a visão. Segure pouco: o agente espera para escrever.
    pub fn ver(&self) -> MutexGuard<'_, Visao> {
        self.visao.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Muda a visão e avisa.
    pub(crate) fn mudar<R>(&self, f: impl FnOnce(&mut Visao) -> R) -> R {
        let r = {
            let mut v = self.ver();
            v.revisao += 1;
            f(&mut v)
        };
        (self.avisar)();
        r
    }

    pub(crate) fn situacao(&self, s: Situacao) {
        self.mudar(|v| v.situacao = s);
    }

    /// Mostra uma sessão (nova ou reaberta).
    pub(crate) fn carregar(&self, e: &EstadoSessao, itens: Vec<Item>) {
        let processo = std::process::id();
        self.mudar(|v| {
            v.itens = itens;
            for i in &mut v.itens {
                interromper(&mut i.tipo);
            }
            v.situacao = Situacao::Parado;
            v.turno = e.turnos.last().map_or(0, |t| t.numero);
            v.desfeitos = e
                .turnos
                .iter()
                .filter(|t| t.desfeito)
                .map(|t| t.numero)
                .collect();
            v.desfaziveis = e
                .turnos
                .iter()
                .filter(|t| !t.desfeito && t.processo == processo)
                .map(|t| t.numero)
                .collect();
            v.plano = e.plano.clone();
            v.contexto.0 = 0;
            v.perguntas.clear();
            v.sessao = e.id.clone();
            v.titulo = e.titulo.clone();
        });
    }

    /// Acrescenta um bloco e devolve o id.
    pub(crate) fn acrescentar(
        &self,
        registro: &Registro,
        tipo: TipoItem,
        imagens: &[Imagem],
    ) -> u64 {
        let caminhos = guardar(registro, imagens);
        let item = self.mudar(|v| {
            let item = Item {
                id: v.itens.last().map_or(1, |i| i.id + 1),
                turno: v.turno,
                tipo,
                imagens: caminhos,
            };
            v.itens.push(item.clone());
            item
        });
        let id = item.id;
        gravar(registro, &item);
        id
    }

    /// Muda um bloco sem gravar (texto chegando, progresso).
    pub(crate) fn mudar_item(&self, id: u64, f: impl FnOnce(&mut Item)) {
        self.mudar(|v| {
            if let Some(i) = v.itens.iter_mut().rfind(|i| i.id == id) {
                f(i);
            }
        });
    }

    /// Muda um bloco pela última vez e grava.
    pub(crate) fn concluir_item(
        &self,
        registro: &Registro,
        id: u64,
        imagens: &[Imagem],
        f: impl FnOnce(&mut TipoItem),
    ) {
        let caminhos = guardar(registro, imagens);
        let item = self.mudar(|v| {
            let i = v.itens.iter_mut().rfind(|i| i.id == id)?;
            f(&mut i.tipo);
            i.imagens.extend(caminhos);
            Some(i.clone())
        });
        if let Some(i) = item {
            gravar(registro, &i);
        }
    }

    pub(crate) fn aviso(&self, registro: &Registro, texto: impl Into<String>, grave: bool) {
        let tipo = TipoItem::Aviso {
            texto: texto.into(),
            grave,
        };
        self.acrescentar(registro, tipo, &[]);
    }

    pub(crate) fn tarefa(&self, registro: &Registro, item: u64, e: &EstadoTarefa) {
        let final_ = e.fase.terminou();
        let f = |t: &mut TipoItem| {
            if let TipoItem::Tarefa {
                estado,
                fracao,
                mensagem,
                ..
            } = t
            {
                *estado = match e.fase {
                    mcp::FaseTarefa::Rodando | mcp::FaseTarefa::Cancelando => EstadoItem::Rodando,
                    mcp::FaseTarefa::Concluida => EstadoItem::Ok,
                    mcp::FaseTarefa::Falhou => EstadoItem::Erro,
                    mcp::FaseTarefa::Cancelada => EstadoItem::Cancelada,
                };
                *fracao = e.progresso;
                mensagem.clone_from(&e.mensagem);
            }
        };
        if final_ {
            self.concluir_item(registro, item, &[], f);
        } else {
            self.mudar_item(item, |i| f(&mut i.tipo));
        }
    }
}

fn interromper(t: &mut TipoItem) {
    if let TipoItem::Ferramenta { estado, .. } | TipoItem::Tarefa { estado, .. } = t
        && *estado == EstadoItem::Rodando
    {
        *estado = EstadoItem::Cancelada;
    }
}

fn guardar(registro: &Registro, imagens: &[Imagem]) -> Vec<PathBuf> {
    imagens
        .iter()
        .filter_map(|i| match registro.imagem(i) {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!("imagem da conversa não guardada: {e}");
                None
            }
        })
        .collect()
}

fn gravar(registro: &Registro, i: &Item) {
    match serde_json::to_value(i) {
        Ok(v) => registro.evento("item", v),
        Err(e) => tracing::warn!("bloco da conversa não gravado: {e}"),
    }
}
