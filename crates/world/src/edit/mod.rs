//! Edição da cena: operações com inversa ([`SceneOp`]), desfazer/refazer, histórico com autor e
//! agrupamento de várias operações num passo só. Arquivos do projeto entram no mesmo histórico
//! ([`SceneEditor::apply_files`]).
//!
//! O autor de cada passo é registrado (`user`, `claude`, `script`, `ai-builder`): o MCP usa
//! `claude`, os scripts C# `script` e a construção por IA `ai-builder`. O horário do histórico é
//! de parede (não entra na simulação).

mod arquivos;
mod ops;

pub use arquivos::{EM_MEMORIA_MAX, EdicaoArquivo};
pub use ops::{CameraOp, OpOutcome, SceneOp, apply_op};

use arquivos::{Arquivos, TrocaArquivo};

use crate::error::{WorldError, WorldResult};
use crate::prefab::PrefabLibrary;
use crate::scene::{EntityKind, Scene, SceneGame};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

/// Autor de uma edição.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Author {
    /// Pessoa no editor.
    #[serde(rename = "user")]
    User,
    /// Claude pelo MCP.
    #[serde(rename = "claude")]
    Claude,
    /// Script C#.
    #[serde(rename = "script")]
    Script,
    /// Construção assistida por IA.
    #[serde(rename = "ai-builder")]
    AiBuilder,
}

impl Author {
    /// Nome estável (`user`, `claude`, `script`, `ai-builder`).
    pub fn as_str(self) -> &'static str {
        match self {
            Author::User => "user",
            Author::Claude => "claude",
            Author::Script => "script",
            Author::AiBuilder => "ai-builder",
        }
    }
}

impl FromStr for Author {
    type Err = WorldError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "user" | "" => Ok(Author::User),
            "claude" => Ok(Author::Claude),
            "script" => Ok(Author::Script),
            "ai-builder" => Ok(Author::AiBuilder),
            outro => Err(WorldError::Edicao(format!(
                "autor desconhecido '{outro}' (use user, claude, script ou ai-builder)"
            ))),
        }
    }
}

impl std::fmt::Display for Author {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Entrada do histórico de edição.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Índice (cresce sempre).
    pub indice: u64,
    /// Autor.
    pub autor: Author,
    /// Descrição.
    pub descricao: String,
    /// Horário de parede, ms desde 1970 (UTC).
    pub horario_ms: i64,
    /// Desfeita (e ainda não refeita).
    pub desfeita: bool,
}

/// Histórico de edição (registro de tudo o que foi feito, inclusive o que foi desfeito).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    /// Entradas, da mais antiga para a mais nova.
    pub entradas: Vec<HistoryEntry>,
}

impl History {
    /// Quantidade de entradas.
    pub fn len(&self) -> usize {
        self.entradas.len()
    }

    /// Sem entradas.
    pub fn is_empty(&self) -> bool {
        self.entradas.is_empty()
    }

    /// Última entrada.
    pub fn last(&self) -> Option<&HistoryEntry> {
        self.entradas.last()
    }

    fn push(&mut self, autor: Author, descricao: String) -> usize {
        let indice = self.entradas.last().map_or(0, |e| e.indice + 1);
        self.entradas.push(HistoryEntry {
            indice,
            autor,
            descricao,
            horario_ms: wall_clock_ms(),
            desfeita: false,
        });
        self.entradas.len() - 1
    }
}

fn wall_clock_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug)]
struct UndoStep {
    entrada: usize,
    /// Parte da cena (`None` = só arquivos).
    cena: Option<ParteCena>,
    /// Trocas de arquivo, na ordem em que foram feitas.
    arquivos: Vec<TrocaArquivo>,
    estado: u64,
}

#[derive(Clone, Debug)]
struct ParteCena {
    desfazer: SceneOp,
    refazer: SceneOp,
}

#[derive(Clone, Debug)]
struct Group {
    descricao: String,
    autor: Author,
    feitas: Vec<SceneOp>,
    inversas: Vec<SceneOp>,
    arquivos: Vec<TrocaArquivo>,
    profundidade: u32,
}

impl Group {
    fn vazio(&self) -> bool {
        self.feitas.is_empty() && self.arquivos.is_empty()
    }
}

/// Editor de cena: aplica operações, guarda desfazer/refazer e o histórico, e sabe se há
/// mudanças não salvas.
#[derive(Debug)]
pub struct SceneEditor<G: SceneGame = ()> {
    cena: Scene<G>,
    historico: History,
    desfazer: Vec<UndoStep>,
    refazer: Vec<UndoStep>,
    grupo: Option<Group>,
    prefabs: Option<PrefabLibrary<G>>,
    arquivos: Option<Arquivos>,
    proximo_estado: u64,
    estado_salvo: u64,
    /// Estado da cena antes do passo mais antigo que ainda dá para desfazer.
    estado_base: u64,
    limite: usize,
    revisao: u64,
}

/// Revisão nova de edição, única no processo (um editor novo não repete a de outro).
fn nova_revisao() -> u64 {
    static PROXIMA: AtomicU64 = AtomicU64::new(1);
    PROXIMA.fetch_add(1, Ordering::Relaxed)
}

impl<G: SceneGame> SceneEditor<G> {
    /// Editor sobre uma cena (considerada salva).
    pub fn new(cena: Scene<G>) -> Self {
        Self {
            cena,
            historico: History::default(),
            desfazer: Vec::new(),
            refazer: Vec::new(),
            grupo: None,
            prefabs: None,
            arquivos: None,
            proximo_estado: 1,
            estado_salvo: 0,
            estado_base: 0,
            limite: 1000,
            revisao: nova_revisao(),
        }
    }

    /// Confere parâmetros de prefab ao colocar e ao mudar instâncias.
    pub fn with_prefabs(mut self, mut prefabs: PrefabLibrary<G>) -> Self {
        prefabs.converter_frentes(&mut self.cena);
        self.prefabs = Some(prefabs);
        self
    }

    /// Liga a edição de arquivos do projeto em `raiz` ([`SceneEditor::apply_files`]).
    pub fn with_files(mut self, raiz: &Path) -> Self {
        self.arquivos = Some(Arquivos::new(raiz));
        self
    }

    /// Máximo de passos guardados para desfazer (padrão 1000).
    pub fn with_undo_limit(mut self, limite: usize) -> Self {
        self.limite = limite.max(1);
        self
    }

    /// Cena atual.
    pub fn scene(&self) -> &Scene<G> {
        &self.cena
    }

    /// Muda quando a cena, o histórico ou o estado salvo mudam (para quem guarda cópia).
    pub fn revision(&self) -> u64 {
        self.revisao
    }

    /// Entrega a cena.
    pub fn into_scene(self) -> Scene<G> {
        self.cena
    }

    /// Biblioteca de prefabs, se houver.
    pub fn prefabs_mut(&mut self) -> Option<&mut PrefabLibrary<G>> {
        self.prefabs.as_mut()
    }

    /// Histórico.
    pub fn history(&self) -> &History {
        &self.historico
    }

    /// Há o que desfazer.
    pub fn can_undo(&self) -> bool {
        !self.desfazer.is_empty() || self.grupo.as_ref().is_some_and(|g| !g.vazio())
    }

    /// Há o que refazer.
    pub fn can_redo(&self) -> bool {
        !self.refazer.is_empty()
    }

    fn estado_atual(&self) -> u64 {
        // editar arquivo não deixa a cena por salvar
        self.desfazer
            .iter()
            .rev()
            .find(|s| s.cena.is_some())
            .map_or(self.estado_base, |s| s.estado)
    }

    /// Há mudanças desde o último salvamento.
    pub fn is_dirty(&self) -> bool {
        self.grupo.as_ref().is_some_and(|g| !g.feitas.is_empty())
            || self.estado_atual() != self.estado_salvo
    }

    /// Marca o estado atual como salvo.
    pub fn mark_saved(&mut self) {
        self.estado_salvo = self.estado_atual();
        self.revisao = nova_revisao();
    }

    /// Salva a cena e marca como salva.
    pub fn save(&mut self, caminho: &Path) -> WorldResult<()> {
        self.end_group();
        self.cena.save(caminho)?;
        self.mark_saved();
        Ok(())
    }

    fn check_prefab(&mut self, op: &SceneOp) -> WorldResult<()> {
        let Some(lib) = self.prefabs.as_mut() else {
            return Ok(());
        };
        let (caminho, params) = match op {
            SceneOp::ColocarPrefab {
                caminho, params, ..
            } => (caminho.clone(), params.clone()),
            SceneOp::AdicionarEntidade { entidade, .. } => match &entidade.kind {
                EntityKind::Prefab {
                    caminho, params, ..
                } => (caminho.clone(), params.clone()),
                _ => return Ok(()),
            },
            SceneOp::Lote { ops, .. } => {
                for o in ops {
                    self.check_prefab(o)?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        let erros = lib.get(&caminho)?.check_params(&params);
        if erros.is_empty() {
            Ok(())
        } else {
            Err(WorldError::Prefab(erros.join("; ")))
        }
    }

    /// Aplica uma operação. Fora de um grupo, vira um passo de desfazer e uma entrada do
    /// histórico; dentro, entra no passo do grupo.
    pub fn apply(&mut self, op: SceneOp, autor: Author) -> WorldResult<OpOutcome> {
        self.check_prefab(&op)?;
        let out = apply_op(&mut self.cena, &op)?;
        self.revisao = nova_revisao();
        if let Some(g) = &mut self.grupo {
            g.feitas.push(op);
            g.inversas.push(out.inversa.clone());
            return Ok(out);
        }
        self.push_step(
            autor,
            out.descricao.clone(),
            Some(ParteCena {
                desfazer: out.inversa.clone(),
                refazer: op,
            }),
            Vec::new(),
        );
        Ok(out)
    }

    /// Escreve, troca ou apaga arquivos do projeto: tudo ou nada, num passo de desfazer (ou no do
    /// grupo aberto). Devolve os caminhos que mudaram.
    pub fn apply_files(
        &mut self,
        edicoes: Vec<EdicaoArquivo>,
        autor: Author,
        descricao: &str,
    ) -> WorldResult<Vec<String>> {
        let a = self.arquivos()?;
        let mut trocas = Vec::new();
        for e in edicoes {
            if trocas
                .iter()
                .any(|t: &TrocaArquivo| t.caminho().eq_ignore_ascii_case(e.caminho.trim()))
            {
                return Err(WorldError::Edicao(format!(
                    "arquivo '{}' repetido no mesmo pedido",
                    e.caminho
                )));
            }
            trocas.extend(a.preparar(e)?);
        }
        a.aplicar(&trocas)?;
        Ok(self.guardar_trocas(trocas, autor, descricao))
    }

    /// Põe no histórico mudanças que outro programa já fez no disco (Blender, gerador): cada item
    /// traz o conteúdo **anterior** do arquivo (`None` = não existia).
    pub fn record_files(
        &mut self,
        anteriores: Vec<EdicaoArquivo>,
        autor: Author,
        descricao: &str,
    ) -> WorldResult<Vec<String>> {
        let a = self.arquivos()?;
        let mut trocas = Vec::new();
        for e in anteriores {
            trocas.extend(a.registrar(e)?);
        }
        Ok(self.guardar_trocas(trocas, autor, descricao))
    }

    fn arquivos(&self) -> WorldResult<Arquivos> {
        self.arquivos.clone().ok_or_else(|| {
            WorldError::Edicao("este editor não está ligado a um projeto (sem arquivos)".into())
        })
    }

    fn guardar_trocas(
        &mut self,
        trocas: Vec<TrocaArquivo>,
        autor: Author,
        descricao: &str,
    ) -> Vec<String> {
        let ids: Vec<String> = trocas.iter().map(|t| t.caminho().to_string()).collect();
        if trocas.is_empty() {
            return ids;
        }
        match &mut self.grupo {
            Some(g) => g.arquivos.extend(trocas),
            None => {
                let d = if descricao.trim().is_empty() {
                    format!("arquivos: {}", ids.join(", "))
                } else {
                    descricao.to_string()
                };
                self.push_step(autor, d, None, trocas);
            }
        }
        self.revisao = nova_revisao();
        ids
    }

    fn push_step(
        &mut self,
        autor: Author,
        descricao: String,
        cena: Option<ParteCena>,
        arquivos: Vec<TrocaArquivo>,
    ) {
        self.revisao = nova_revisao();
        let entrada = self.historico.push(autor, descricao);
        let estado = self.proximo_estado;
        self.proximo_estado += 1;
        self.desfazer.push(UndoStep {
            entrada,
            cena,
            arquivos,
            estado,
        });
        if self.desfazer.len() > self.limite {
            let velho = self.desfazer.remove(0);
            if velho.cena.is_some() {
                self.estado_base = velho.estado;
            }
        }
        self.refazer.clear();
    }

    /// Aplica várias operações. Com `passo_unico`, viram um passo só de desfazer (e, se uma
    /// falhar, nenhuma fica). Devolve os ids criados/alterados.
    pub fn apply_many(
        &mut self,
        ops: Vec<SceneOp>,
        autor: Author,
        passo_unico: bool,
        descricao: Option<&str>,
    ) -> WorldResult<Vec<String>> {
        if passo_unico {
            let lote = SceneOp::Lote {
                descricao: descricao.map(str::to_string),
                ops,
            };
            return Ok(self.apply(lote, autor)?.ids);
        }
        let mut ids = Vec::new();
        for op in ops {
            ids.extend(self.apply(op, autor)?.ids);
        }
        Ok(ids)
    }

    /// Começa um grupo: as operações seguintes viram um passo só (aninhável).
    pub fn begin_group(&mut self, descricao: &str, autor: Author) {
        match &mut self.grupo {
            Some(g) => g.profundidade += 1,
            None => {
                self.grupo = Some(Group {
                    descricao: descricao.to_string(),
                    autor,
                    feitas: Vec::new(),
                    inversas: Vec::new(),
                    arquivos: Vec::new(),
                    profundidade: 1,
                })
            }
        }
    }

    /// Fecha o grupo aberto (o mais externo registra o passo). Devolve a entrada criada.
    pub fn end_group(&mut self) -> Option<&HistoryEntry> {
        let g = self.grupo.as_mut()?;
        if g.profundidade > 1 {
            g.profundidade -= 1;
            return None;
        }
        let g = self.grupo.take()?;
        if g.vazio() {
            return None;
        }
        let cena = (!g.feitas.is_empty()).then(|| {
            let mut inversas = g.inversas;
            inversas.reverse();
            ParteCena {
                desfazer: SceneOp::Lote {
                    ops: inversas,
                    descricao: Some(g.descricao.clone()),
                },
                refazer: SceneOp::Lote {
                    ops: g.feitas,
                    descricao: Some(g.descricao.clone()),
                },
            }
        });
        self.push_step(g.autor, g.descricao, cena, g.arquivos);
        self.historico.last()
    }

    /// Aplica um passo num sentido: a cena e os arquivos, ou nada. Devolve o resultado da cena.
    fn aplicar_passo(
        &mut self,
        op: Option<&SceneOp>,
        trocas: &[TrocaArquivo],
        descricao: &str,
    ) -> WorldResult<OpOutcome> {
        let copias = if trocas.is_empty() {
            Vec::new()
        } else {
            self.arquivos()?.aplicar(trocas)?
        };
        let mut out = match op {
            Some(op) => match apply_op(&mut self.cena, op) {
                Ok(o) => o,
                Err(e) => {
                    let volta: Vec<TrocaArquivo> =
                        trocas.iter().rev().map(TrocaArquivo::inversa).collect();
                    if !volta.is_empty() {
                        self.arquivos()?.aplicar(&volta)?;
                    }
                    return Err(e);
                }
            },
            None => OpOutcome {
                inversa: SceneOp::Lote {
                    ops: Vec::new(),
                    descricao: None,
                },
                ids: Vec::new(),
                descricao: descricao.to_string(),
                nivel_cena: false,
                jogo: false,
                arquivos: Vec::new(),
                copias: Vec::new(),
            },
        };
        out.arquivos = trocas.iter().map(|t| t.caminho().to_string()).collect();
        out.copias = copias;
        Ok(out)
    }

    fn descricao_de(&self, entrada: usize) -> String {
        self.historico
            .entradas
            .get(entrada)
            .map(|e| e.descricao.clone())
            .unwrap_or_default()
    }

    /// Desfaz o último passo, de cena, de arquivos ou dos dois. Devolve o resultado (ids e
    /// arquivos afetados) ou `None` se não havia.
    pub fn undo(&mut self) -> WorldResult<Option<OpOutcome>> {
        while self.grupo.is_some() {
            self.end_group();
        }
        let Some(mut passo) = self.desfazer.pop() else {
            return Ok(None);
        };
        let trocas: Vec<TrocaArquivo> = passo
            .arquivos
            .iter()
            .rev()
            .map(TrocaArquivo::inversa)
            .collect();
        let descricao = self.descricao_de(passo.entrada);
        let op = passo.cena.as_ref().map(|c| c.desfazer.clone());
        match self.aplicar_passo(op.as_ref(), &trocas, &descricao) {
            Ok(out) => {
                self.historico.entradas[passo.entrada].desfeita = true;
                self.revisao = nova_revisao();
                if let Some(c) = &mut passo.cena {
                    c.refazer = out.inversa.clone();
                }
                self.refazer.push(passo);
                Ok(Some(out))
            }
            Err(e) => {
                self.desfazer.push(passo);
                Err(e)
            }
        }
    }

    /// Refaz o último passo desfeito.
    pub fn redo(&mut self) -> WorldResult<Option<OpOutcome>> {
        let Some(mut passo) = self.refazer.pop() else {
            return Ok(None);
        };
        let trocas = passo.arquivos.clone();
        let descricao = self.descricao_de(passo.entrada);
        let op = passo.cena.as_ref().map(|c| c.refazer.clone());
        match self.aplicar_passo(op.as_ref(), &trocas, &descricao) {
            Ok(out) => {
                self.historico.entradas[passo.entrada].desfeita = false;
                self.revisao = nova_revisao();
                if let Some(c) = &mut passo.cena {
                    c.desfazer = out.inversa.clone();
                }
                self.desfazer.push(passo);
                Ok(Some(out))
            }
            Err(e) => {
                self.refazer.push(passo);
                Err(e)
            }
        }
    }
}
