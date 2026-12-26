//! [`UiRuntime`]: documentos carregados, pilha de telas, foco e navegação por teclado, controle
//! e ponteiro, execução das ações, recarga a quente da pasta `ui/` e desenho genérico.

use crate::data::{ComandoJogo, UiCommand, UiData};
use crate::draw::{self, UiDrawList};
use crate::format::*;
use crate::input::UiInput;
use crate::layout::{
    self, Ambiente, CacheExpr, Caixa, Comportamento, CtxDados, LayoutTela, UiLayout,
};
use crate::text::{MedidorEgui, MedidorTexto};
use crate::theme::TemaResolvido;
use crate::validate::{self, ContextoValidacao};
use notify::{RecursiveMode, Watcher};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use world::{Diagnostic, Value};

/// Erro do runtime de UI.
#[derive(Debug, thiserror::Error)]
pub enum UiError {
    /// Falha de leitura/escrita.
    #[error("erro de E/S em {0}: {1}")]
    Io(String, String),
    /// O documento tem erros de validação (o primeiro vai na mensagem).
    #[error("{} erro(s) de validação; primeiro: {}", .0.len(), .0.first().map(|d| d.to_string()).unwrap_or_default())]
    Validacao(Vec<Diagnostic>),
    /// Falha do observador de arquivos.
    #[error("observador de arquivos: {0}")]
    Observador(String),
    /// Tela não definida.
    #[error("tela inexistente: {0}")]
    TelaInexistente(String),
}

/// Extensão dos arquivos de UI.
pub const EXTENSAO: &str = ".ui.ron";

/// Tela aberta na pilha.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TelaAtiva {
    /// Id da tela.
    pub id: String,
    /// Chave do elemento com foco (mantida entre recargas quando ainda existe).
    pub foco: Option<String>,
}

/// Resultado da recarga de um arquivo.
#[derive(Clone, Debug, PartialEq)]
pub enum ResultadoRecarga {
    /// Recarregado; telas definidas agora no arquivo e avisos.
    Recarregado {
        /// Telas.
        telas: Vec<String>,
        /// Avisos.
        avisos: Vec<Diagnostic>,
    },
    /// Arquivo apagado: as telas dele saíram.
    Removido,
    /// Rejeitado por erros: a versão anterior continua valendo.
    Rejeitado(Vec<Diagnostic>),
}

/// Recarga de um arquivo.
#[derive(Clone, Debug, PartialEq)]
pub struct Recarga {
    /// Nome do arquivo (relativo à pasta `ui/`).
    pub arquivo: String,
    /// Resultado.
    pub resultado: ResultadoRecarga,
}

#[derive(Clone, Debug)]
struct DocCarregado {
    doc: UiDocumento,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    Cima,
    Baixo,
    Esquerda,
    Direita,
}

/// Runtime da interface.
pub struct UiRuntime {
    docs: BTreeMap<String, DocCarregado>,
    telas: BTreeMap<String, (String, usize)>,
    tema: TemaResolvido,
    pasta: Option<PathBuf>,
    pilha: Vec<TelaAtiva>,
    diags: BTreeMap<String, Vec<Diagnostic>>,
    watcher: Option<notify::RecommendedWatcher>,
    sujos: Arc<Mutex<BTreeSet<PathBuf>>>,
    vistos: BTreeMap<PathBuf, (Option<SystemTime>, u64)>,
    medidor: Box<dyn MedidorTexto>,
    cache: CacheExpr,
    repeticao: (Option<Dir>, f32),
    /// Estado local (`ui.<nome>`).
    locais: BTreeMap<String, Value>,
    /// Página de cada lista (`tela/lista`).
    paginas: BTreeMap<String, usize>,
    /// Última posição do ponteiro: parado, ele não tira o foco do teclado e do controle.
    ultimo_ponteiro: Option<(f32, f32)>,
}

impl std::fmt::Debug for UiRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiRuntime")
            .field("docs", &self.docs.keys().collect::<Vec<_>>())
            .field("pilha", &self.pilha)
            .field("pasta", &self.pasta)
            .finish()
    }
}

impl Default for UiRuntime {
    fn default() -> Self {
        Self::new()
    }
}

fn nome_relativo(pasta: &Path, p: &Path) -> String {
    p.strip_prefix(pasta)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn eh_ui(p: &Path) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(EXTENSAO))
}

fn listar(pasta: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let mut ents: Vec<PathBuf> = std::fs::read_dir(pasta)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    ents.sort();
    for p in ents {
        if p.is_dir() {
            listar(&p, out)?;
        } else if eh_ui(&p) {
            out.push(p);
        }
    }
    Ok(())
}

impl UiRuntime {
    /// Runtime vazio (medição de texto com as fontes do egui).
    pub fn new() -> Self {
        Self::com_medidor(Box::new(MedidorEgui::new()))
    }

    /// Runtime com outro medidor de texto.
    pub fn com_medidor(medidor: Box<dyn MedidorTexto>) -> Self {
        Self {
            docs: BTreeMap::new(),
            telas: BTreeMap::new(),
            tema: TemaResolvido::padrao(),
            pasta: None,
            pilha: Vec::new(),
            diags: BTreeMap::new(),
            watcher: None,
            sujos: Arc::new(Mutex::new(BTreeSet::new())),
            vistos: BTreeMap::new(),
            medidor,
            cache: CacheExpr::default(),
            repeticao: (None, 0.0),
            locais: BTreeMap::new(),
            paginas: BTreeMap::new(),
            ultimo_ponteiro: None,
        }
    }

    /// Carrega todos os `*.ui.ron` da pasta (e subpastas). Arquivos com erro ficam de fora e
    /// os diagnósticos ficam em [`Self::diagnosticos`].
    pub fn carregar_pasta(&mut self, pasta: impl AsRef<Path>) -> Result<(), UiError> {
        let pasta = pasta.as_ref().to_path_buf();
        let mut arqs = Vec::new();
        listar(&pasta, &mut arqs)
            .map_err(|e| UiError::Io(pasta.display().to_string(), e.to_string()))?;
        self.pasta = Some(pasta.clone());
        // 1ª passada: lê tudo (para conhecer telas e tema de todos)
        let mut lidos: Vec<(String, String, Option<UiDocumento>, Vec<Diagnostic>)> = Vec::new();
        for p in &arqs {
            let nome = nome_relativo(&pasta, p);
            let texto = match std::fs::read_to_string(p) {
                Ok(t) => t,
                Err(e) => {
                    self.diags.insert(
                        nome.clone(),
                        vec![Diagnostic::erro(
                            &nome,
                            (0, 0),
                            "arquivo-ilegivel",
                            e.to_string(),
                        )],
                    );
                    continue;
                }
            };
            let (doc, d) = validate::ler_documento(&texto, &nome);
            self.vistos.insert(p.clone(), assinatura(p));
            lidos.push((nome, texto, doc, d));
        }
        // 2ª passada: valida cada um contra os outros
        for k in 0..lidos.len() {
            let (nome, texto, doc, mut d) = lidos[k].clone();
            let Some(doc) = doc else {
                self.diags.insert(nome, d);
                continue;
            };
            let mut tema = TemaResolvido::padrao();
            let mut externas = BTreeSet::new();
            for (j, (_, _, outro, _)) in lidos.iter().enumerate() {
                if let (true, Some(o)) = (j != k, outro) {
                    tema.juntar(&o.tema);
                    externas.extend(o.telas.iter().map(|t| t.id.clone()));
                }
            }
            // telas repetidas: só a do primeiro arquivo (em ordem de nome) fica
            let reservadas: BTreeSet<String> = lidos[..k]
                .iter()
                .filter_map(|(_, _, o, _)| o.as_ref())
                .flat_map(|o| o.telas.iter().map(|t| t.id.clone()))
                .collect();
            let ctx = ContextoValidacao {
                telas_externas: externas,
                telas_reservadas: reservadas,
                tema: Some(tema),
                pasta: Some(pasta.clone()),
                checar_alvos: true,
            };
            d.extend(validate::validar_documento(&doc, &texto, &nome, &ctx));
            let tem_erro = world::diag::has_errors(&d);
            self.diags.insert(nome.clone(), d);
            if !tem_erro {
                self.docs.insert(nome, DocCarregado { doc });
            }
        }
        self.reindexar();
        Ok(())
    }

    /// Carrega (ou substitui) um documento a partir do texto. Com erros, nada muda e os
    /// diagnósticos voltam no `Err`; sem erros, volta a lista de avisos.
    pub fn carregar_texto(
        &mut self,
        nome: &str,
        texto: &str,
    ) -> Result<Vec<Diagnostic>, Vec<Diagnostic>> {
        let (doc, mut d) = validate::ler_documento(texto, nome);
        let Some(doc) = doc else {
            self.diags.insert(nome.to_string(), d.clone());
            return Err(d);
        };
        let mut tema = TemaResolvido::padrao();
        let mut externas = BTreeSet::new();
        for (k, o) in &self.docs {
            if k != nome {
                tema.juntar(&o.doc.tema);
                externas.extend(o.doc.telas.iter().map(|t| t.id.clone()));
            }
        }
        let ctx = ContextoValidacao {
            telas_reservadas: externas.clone(),
            telas_externas: externas,
            tema: Some(tema),
            pasta: self.pasta.clone(),
            checar_alvos: true,
        };
        d.extend(validate::validar_documento(&doc, texto, nome, &ctx));
        self.diags.insert(nome.to_string(), d.clone());
        if world::diag::has_errors(&d) {
            return Err(d);
        }
        self.docs.insert(nome.to_string(), DocCarregado { doc });
        self.reindexar();
        Ok(d)
    }

    /// Remove um documento (as telas dele saem da pilha).
    pub fn remover_documento(&mut self, nome: &str) -> bool {
        let ok = self.docs.remove(nome).is_some();
        self.diags.remove(nome);
        if ok {
            self.reindexar();
        }
        ok
    }

    fn reindexar(&mut self) {
        self.telas.clear();
        let mut tema = TemaResolvido::padrao();
        for (nome, d) in &self.docs {
            tema.juntar(&d.doc.tema);
            for (i, t) in d.doc.telas.iter().enumerate() {
                self.telas.entry(t.id.clone()).or_insert((nome.clone(), i));
            }
        }
        self.tema = tema;
        self.cache.limpar();
        // a pilha mantém as telas que ainda existem (e o foco delas)
        let telas = &self.telas;
        self.pilha.retain(|t| telas.contains_key(&t.id));
    }

    /// Pasta `ui/` carregada.
    pub fn pasta(&self) -> Option<&Path> {
        self.pasta.as_deref()
    }

    /// Diagnósticos da última carga/recarga de todos os arquivos.
    pub fn diagnosticos(&self) -> Vec<Diagnostic> {
        self.diags.values().flatten().cloned().collect()
    }

    /// Arquivos carregados.
    pub fn documentos(&self) -> Vec<String> {
        self.docs.keys().cloned().collect()
    }

    /// Ids das telas, em ordem.
    pub fn telas(&self) -> Vec<String> {
        self.telas.keys().cloned().collect()
    }

    /// Definição de uma tela.
    pub fn tela(&self, id: &str) -> Option<&Tela> {
        let (doc, i) = self.telas.get(id)?;
        self.docs.get(doc)?.doc.telas.get(*i)
    }

    /// Tema efetivo.
    pub fn tema(&self) -> &TemaResolvido {
        &self.tema
    }

    // ------------------------------------------------------------------ pilha

    /// Abre (empilha) uma tela.
    pub fn abrir(&mut self, id: &str) -> Result<(), UiError> {
        if self.tela(id).is_none() {
            return Err(UiError::TelaInexistente(id.to_string()));
        }
        if self.pilha.last().is_some_and(|t| t.id == id) {
            return Ok(());
        }
        self.preparar(id);
        self.pilha.push(TelaAtiva {
            id: id.to_string(),
            foco: None,
        });
        Ok(())
    }

    /// Volta o estado local e as páginas da tela ao inicial.
    fn preparar(&mut self, id: &str) {
        let nomes: Vec<String> = self
            .tela(id)
            .map(|t| t.iniciais.keys().cloned().collect())
            .unwrap_or_default();
        for n in nomes {
            self.locais.remove(&n);
        }
        let prefixo = format!("{id}/");
        self.paginas.retain(|k, _| !k.starts_with(&prefixo));
    }

    /// Valor do estado local (`ui.<nome>`) mudado desde que a tela abriu.
    pub fn local(&self, nome: &str) -> Option<&Value> {
        self.locais.get(nome)
    }

    /// Define um valor do estado local (`ui.<nome>`), como a ação `DefinirLocal`.
    pub fn definir_local(&mut self, nome: &str, valor: impl Into<Value>) {
        self.locais.insert(nome.to_string(), valor.into());
    }

    /// Fecha a tela do topo.
    pub fn fechar(&mut self) -> Option<String> {
        self.pilha.pop().map(|t| t.id)
    }

    /// Troca a pilha inteira (ex.: `["hud"]` ao começar o jogo).
    pub fn substituir_pilha(&mut self, ids: &[&str]) -> Result<(), UiError> {
        for id in ids {
            if self.tela(id).is_none() {
                return Err(UiError::TelaInexistente(id.to_string()));
            }
        }
        for id in ids {
            // as que já estavam abertas continuam como estavam
            if !self.pilha.iter().any(|t| t.id == *id) {
                self.preparar(id);
            }
        }
        self.pilha = ids
            .iter()
            .map(|id| TelaAtiva {
                id: id.to_string(),
                foco: None,
            })
            .collect();
        Ok(())
    }

    /// Ids das telas abertas, de baixo para cima.
    pub fn pilha(&self) -> Vec<String> {
        self.pilha.iter().map(|t| t.id.clone()).collect()
    }

    /// Telas abertas com o foco de cada uma.
    pub fn pilha_detalhada(&self) -> &[TelaAtiva] {
        &self.pilha
    }

    /// Alguma tela aberta pausa o jogo.
    pub fn pausa_jogo(&self) -> bool {
        self.pilha
            .iter()
            .any(|t| self.tela(&t.id).is_some_and(|d| d.pausa_jogo))
    }

    /// Chave do elemento com foco na tela interativa.
    pub fn foco(&self) -> Option<String> {
        self.pilha.iter().rev().find_map(|t| {
            let d = self.tela(&t.id)?;
            (d.tipo != TipoTela::Hud).then(|| t.foco.clone()).flatten()
        })
    }

    /// Põe o foco num elemento (chave ou id) da tela interativa.
    pub fn definir_foco(&mut self, chave: &str) {
        let idx = self
            .pilha
            .iter()
            .rposition(|t| self.tela(&t.id).is_some_and(|d| d.tipo != TipoTela::Hud));
        if let Some(i) = idx {
            self.pilha[i].foco = Some(chave.to_string());
        }
    }

    // ------------------------------------------------------------------ layout e desenho

    /// Escala para o tamanho de tela.
    pub fn escala(tamanho: (u32, u32)) -> f32 {
        layout::escala_para(tamanho)
    }

    fn ambiente<'a>(
        &'a self,
        dados: &'a dyn UiData,
        iniciais: &'a BTreeMap<String, Value>,
    ) -> Ambiente<'a> {
        Ambiente {
            dados,
            tema: &self.tema,
            telas: &self.telas,
            locais: &self.locais,
            iniciais,
            paginas: &self.paginas,
        }
    }

    /// Layout de todas as telas abertas no tamanho dado (pixels).
    pub fn layout(&self, tamanho: (u32, u32), dados: &dyn UiData) -> UiLayout {
        self.medidor.novo_quadro();
        let s = layout::escala_para(tamanho);
        let telas = self
            .pilha
            .iter()
            .filter_map(|t| self.tela(&t.id))
            .map(|t| {
                layout::layout_tela(
                    t,
                    tamanho,
                    self.medidor.as_ref(),
                    &self.cache,
                    self.ambiente(dados, &t.iniciais),
                )
            })
            .collect();
        UiLayout {
            tamanho,
            escala: s,
            virtual_: (tamanho.0 as f32 / s, tamanho.1 as f32 / s),
            telas,
        }
    }

    /// Layout de uma tela qualquer (aberta ou não), sem foco.
    pub fn layout_tela(
        &self,
        id: &str,
        tamanho: (u32, u32),
        dados: &dyn UiData,
    ) -> Option<LayoutTela> {
        self.medidor.novo_quadro();
        let t = self.tela(id)?;
        Some(layout::layout_tela(
            t,
            tamanho,
            self.medidor.as_ref(),
            &self.cache,
            self.ambiente(dados, &t.iniciais),
        ))
    }

    fn interativa(&self, lay: &UiLayout) -> Option<usize> {
        (0..lay.telas.len())
            .rev()
            .find(|&i| match lay.telas[i].tipo {
                TipoTela::Menu | TipoTela::Modal => true,
                TipoTela::Sobreposicao => !lay.telas[i].focaveis.is_empty(),
                TipoTela::Hud => false,
            })
    }

    /// Lista de desenho genérica (retângulos, textos, imagens) para quem não usa egui.
    pub fn desenhar(&self, tamanho: (u32, u32), dados: &dyn UiData) -> UiDrawList {
        let lay = self.layout(tamanho, dados);
        let inter = self.interativa(&lay);
        let focos: Vec<Option<String>> = self
            .pilha
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if Some(i) == inter {
                    t.foco.clone().or_else(|| self.foco_padrao(&lay.telas[i]))
                } else {
                    None
                }
            })
            .collect();
        draw::gerar(&lay, &focos, self.medidor.as_ref())
    }

    fn foco_padrao(&self, t: &LayoutTela) -> Option<String> {
        let def = self.tela(&t.id)?;
        if !def.foco_inicial.is_empty()
            && t.focaveis
                .iter()
                .any(|&i| t.caixas[i].chave == def.foco_inicial)
        {
            return Some(def.foco_inicial.clone());
        }
        t.focaveis.first().map(|&i| t.caixas[i].chave.clone())
    }

    // ------------------------------------------------------------------ entrada

    /// Processa a entrada de um quadro e devolve os comandos emitidos. `dt` (s) alimenta a
    /// repetição do analógico; `tamanho` (pixels) é o da tela onde a UI é desenhada.
    pub fn update(
        &mut self,
        input: &UiInput,
        dt: f32,
        tamanho: (u32, u32),
        dados: &dyn UiData,
    ) -> Vec<UiCommand> {
        let mut cmds = Vec::new();
        let lay = self.layout(tamanho, dados);
        let Some(ti) = self.interativa(&lay) else {
            self.repeticao = (None, 0.0);
            return cmds;
        };
        let lt = &lay.telas[ti];
        // foco válido
        let atual = self.pilha[ti].foco.clone();
        let valido = atual
            .as_ref()
            .and_then(|k| lt.focaveis.iter().position(|&i| &lt.caixas[i].chave == k));
        let mut pos = match valido {
            Some(p) => Some(p),
            None => {
                let f = self.foco_padrao(lt);
                self.pilha[ti].foco = f.clone();
                f.and_then(|k| lt.focaveis.iter().position(|&i| lt.caixas[i].chave == k))
            }
        };
        // remapeamento em andamento: só "voltar" (cancela) vale
        if dados.controles().and_then(|c| c.capturando()).is_some() {
            if input.voltar {
                cmds.push(UiCommand::CancelarRemapeamento);
            }
            return cmds;
        }
        // analógico com repetição
        let mut dirs: Vec<Dir> = Vec::new();
        let (ex, ey) = input.eixo;
        let dir_eixo = if ey.abs() >= ex.abs() && ey.abs() > 0.5 {
            Some(if ey < 0.0 { Dir::Cima } else { Dir::Baixo })
        } else if ex.abs() > 0.5 {
            Some(if ex < 0.0 {
                Dir::Esquerda
            } else {
                Dir::Direita
            })
        } else {
            None
        };
        match dir_eixo {
            Some(d) if self.repeticao.0 != Some(d) => {
                dirs.push(d);
                self.repeticao = (Some(d), 0.0);
            }
            Some(d) => {
                self.repeticao.1 += dt;
                if self.repeticao.1 >= 0.35 {
                    dirs.push(d);
                    self.repeticao.1 = 0.35 - 0.12;
                }
            }
            None => self.repeticao = (None, 0.0),
        }
        if input.cima {
            dirs.push(Dir::Cima);
        }
        if input.baixo {
            dirs.push(Dir::Baixo);
        }
        if input.esquerda {
            dirs.push(Dir::Esquerda);
        }
        if input.direita {
            dirs.push(Dir::Direita);
        }
        // ponteiro
        if let Some(p) = input.ponteiro {
            let alvo = lt
                .focaveis
                .iter()
                .enumerate()
                .rev()
                .find(|(_, i)| {
                    let c = &lt.caixas[**i];
                    !c.oculta && c.rect.contem(p.x, p.y)
                })
                .map(|(k, _)| k);
            let mexeu = self.ultimo_ponteiro.replace((p.x, p.y)) != Some((p.x, p.y));
            if let Some(k) = alvo
                && (mexeu || p.clicou || p.pressionado)
            {
                pos = Some(k);
                self.pilha[ti].foco = Some(lt.caixas[lt.focaveis[k]].chave.clone());
                if p.clicou {
                    let cx = &lt.caixas[lt.focaveis[k]];
                    if let Some(Comportamento::Slider {
                        ligacao,
                        minimo,
                        maximo,
                        ..
                    }) = &cx.comportamento
                    {
                        let f = ((p.x - cx.interno.x - cx.interno.w * 0.45)
                            / (cx.interno.w * 0.37))
                            .clamp(0.0, 1.0);
                        self.emitir_numero(ligacao, minimo + (maximo - minimo) * f, &mut cmds);
                    } else if let Some(c @ Comportamento::Seletor { .. }) = &cx.comportamento {
                        // na seta da esquerda, a opção anterior; no resto da linha, a próxima
                        let x = (p.x - cx.interno.x) / cx.interno.w.max(1.0);
                        self.ajustar(c, !(0.5..0.625).contains(&x), &mut cmds);
                    } else if let Some(c) = cx.comportamento.clone() {
                        self.ativar(&c, dados, &mut cmds);
                    }
                }
            }
        }
        for d in dirs {
            let Some(k) = pos else {
                break;
            };
            let cx = &lt.caixas[lt.focaveis[k]];
            let horizontal = matches!(d, Dir::Esquerda | Dir::Direita);
            // sliders, alternadores e seletores usam ←/→; no limite (ou já no estado pedido)
            // o foco segue para o vizinho, o que permite atravessar colunas
            if horizontal
                && let Some(c) = &cx.comportamento
                && c.horizontal()
                && self.ajustar(c, d == Dir::Direita, &mut cmds)
            {
                continue;
            }
            if let Some(n) = mover(lt, k, d) {
                pos = Some(n);
                self.pilha[ti].foco = Some(lt.caixas[lt.focaveis[n]].chave.clone());
            }
        }
        if (input.proximo || input.anterior)
            && let Some(k) = pos
        {
            let n = lt.focaveis.len();
            let passo = if input.proximo { 1 } else { n - 1 };
            let mut novo = (k + passo) % n;
            while novo != k && so_ponteiro(&lt.caixas[lt.focaveis[novo]]) {
                novo = (novo + passo) % n;
            }
            pos = Some(novo);
            self.pilha[ti].foco = Some(lt.caixas[lt.focaveis[novo]].chave.clone());
        }
        // a página da lista acompanha o foco
        if let Some(k) = pos
            && let Some((lista, pagina)) = lt.caixas[lt.focaveis[k]].pagina.clone()
        {
            self.paginas.insert(lista, pagina);
        }
        if input.confirmar
            && let Some(k) = pos
            && let Some(c) = lt.caixas[lt.focaveis[k]].comportamento.clone()
        {
            self.ativar(&c, dados, &mut cmds);
        }
        if input.voltar {
            let a = self
                .tela(&lt.id)
                .map(|t| t.acao_voltar())
                .unwrap_or(Acao::Nenhuma);
            self.executar(&a, dados, &mut cmds);
        }
        cmds
    }

    fn emitir_numero(&self, l: &LigacaoNumero, v: f32, cmds: &mut Vec<UiCommand>) {
        match l {
            LigacaoNumero::Volume(c) => cmds.push(UiCommand::DefinirVolume {
                canal: *c,
                valor: ((v.clamp(0.0, 1.0) as f64 * 1e4).round() / 1e4) as f32,
            }),
            LigacaoNumero::EscalaResolucao => {
                cmds.push(UiCommand::Jogo(ComandoJogo::DefinirEscala(v)));
            }
            LigacaoNumero::Sensibilidade => {
                cmds.push(UiCommand::Jogo(ComandoJogo::DefinirSensibilidade(v)));
            }
            LigacaoNumero::Variavel(n) => cmds.push(UiCommand::DefinirVariavel {
                nome: n.clone(),
                valor: Value::Float(((v as f64) * 1e4).round() / 1e4),
            }),
            LigacaoNumero::Nenhuma => {}
        }
    }

    fn emitir_texto(l: &LigacaoTexto, v: &str, cmds: &mut Vec<UiCommand>) {
        match l {
            LigacaoTexto::Qualidade => cmds.push(UiCommand::DefinirQualidade(v.to_string())),
            LigacaoTexto::PlacaVideo => {
                cmds.push(UiCommand::Jogo(ComandoJogo::EscolherPlaca(v.to_string())))
            }
            LigacaoTexto::Variavel(n) => cmds.push(UiCommand::DefinirVariavel {
                nome: n.clone(),
                valor: Value::Text(v.to_string()),
            }),
            LigacaoTexto::Opcao(n) => cmds.push(UiCommand::EmitirEvento {
                tipo: "opcao".into(),
                dados: Value::Map(
                    [
                        ("nome".to_string(), Value::Text(n.clone())),
                        ("valor".to_string(), Value::Text(v.to_string())),
                    ]
                    .into(),
                ),
            }),
            LigacaoTexto::Nenhuma => {}
        }
    }

    fn emitir_bool(l: LigacaoBool, variavel: &str, v: bool, cmds: &mut Vec<UiCommand>) {
        cmds.push(match l {
            LigacaoBool::Variavel => UiCommand::DefinirVariavel {
                nome: variavel.to_string(),
                valor: Value::Bool(v),
            },
            LigacaoBool::TelaCheia => UiCommand::Jogo(ComandoJogo::DefinirTelaCheia(v)),
            LigacaoBool::SincroniaVertical => UiCommand::Jogo(ComandoJogo::DefinirSincronia(v)),
            LigacaoBool::InverterY => UiCommand::Jogo(ComandoJogo::DefinirInverterY(v)),
        });
    }

    /// Ajusta o valor; `false` se já estava no limite (nada a fazer).
    fn ajustar(&self, c: &Comportamento, mais: bool, cmds: &mut Vec<UiCommand>) -> bool {
        match c {
            Comportamento::Slider {
                ligacao,
                minimo,
                maximo,
                passo,
                valor,
            } => {
                let v = if mais { valor + passo } else { valor - passo };
                let v = ((v / passo).round() * passo).clamp(*minimo, *maximo);
                if (v - valor).abs() < passo * 0.01 {
                    return false;
                }
                self.emitir_numero(ligacao, v, cmds);
                true
            }
            Comportamento::Alternador {
                ligacao,
                variavel,
                ligado,
            } => {
                if *ligado == mais {
                    return false;
                }
                Self::emitir_bool(*ligacao, variavel, mais, cmds);
                true
            }
            Comportamento::Seletor {
                ligacao,
                opcoes,
                atual,
            } => {
                // com uma opção só não há o que trocar
                if opcoes.len() < 2 {
                    return false;
                }
                let n = opcoes.len();
                let novo = if mais {
                    (atual + 1) % n
                } else {
                    (atual + n - 1) % n
                };
                Self::emitir_texto(ligacao, &opcoes[novo], cmds);
                true
            }
            _ => false,
        }
    }

    fn ativar(&mut self, c: &Comportamento, dados: &dyn UiData, cmds: &mut Vec<UiCommand>) {
        match c {
            Comportamento::Acao(a) => self.executar(a, dados, cmds),
            Comportamento::Alternador {
                ligacao,
                variavel,
                ligado,
            } => Self::emitir_bool(*ligacao, variavel, !ligado, cmds),
            Comportamento::Pagina { lista, pagina, .. } => {
                self.paginas.insert(lista.clone(), *pagina);
            }
            Comportamento::Seletor { .. } => {
                self.ajustar(c, true, cmds);
            }
            Comportamento::Slider { .. } => {}
            Comportamento::Controle { acao, indice } => cmds.push(UiCommand::Remapear {
                acao: acao.clone(),
                indice: *indice,
            }),
            Comportamento::Item { id, usar } => {
                if *usar {
                    cmds.push(UiCommand::UsarItem(id.clone()));
                }
            }
            Comportamento::OpcaoDialogo(i) => cmds.push(UiCommand::EscolherOpcaoDialogo(*i)),
        }
    }

    /// Executa uma ação: as de pilha mudam o runtime e todas viram comandos.
    pub fn executar(&mut self, a: &Acao, dados: &dyn UiData, cmds: &mut Vec<UiCommand>) {
        match a {
            Acao::Nenhuma => {}
            Acao::AbrirTela(id) => {
                if self.abrir(id).is_ok() {
                    cmds.push(UiCommand::AbrirTela(id.clone()));
                }
            }
            Acao::FecharTela => {
                if self.fechar().is_some() {
                    cmds.push(UiCommand::FecharTela);
                }
            }
            Acao::Voltar => {
                if self.pilha.len() > 1 {
                    self.pilha.pop();
                    cmds.push(UiCommand::Voltar);
                }
            }
            Acao::Continuar => {
                // fecha a pausa e os submenus abertos por cima dela
                let ultima_pausa = self
                    .pilha
                    .iter()
                    .position(|t| self.tela(&t.id).is_some_and(|d| d.pausa_jogo));
                match ultima_pausa {
                    Some(i) => self.pilha.truncate(i),
                    None => {
                        self.pilha.pop();
                    }
                }
                cmds.push(UiCommand::Continuar);
            }
            Acao::AbrirSeExistir(id) => {
                if self.tela(id).is_some() {
                    self.executar(&Acao::AbrirTela(id.clone()), dados, cmds);
                }
            }
            Acao::DefinirLocal(n, v) => {
                self.locais.insert(n.clone(), v.clone());
            }
            Acao::Jogo(c) => cmds.push(UiCommand::Jogo(c.clone())),
            Acao::IniciarJogo(c) => {
                let iniciais = BTreeMap::new();
                let ctx = CtxDados {
                    amb: self.ambiente(dados, &iniciais),
                    extra: Vec::new(),
                };
                let cena = self.cache.modelo(c).render(&ctx);
                cmds.push(UiCommand::IniciarJogo(cena));
            }
            Acao::Sair => cmds.push(UiCommand::Sair),
            Acao::DefinirVariavel(n, v) => cmds.push(UiCommand::DefinirVariavel {
                nome: n.clone(),
                valor: v.clone(),
            }),
            Acao::AlternarVariavel(n) => {
                let atual = dados.variavel(n).is_some_and(|v| v.truthy());
                cmds.push(UiCommand::DefinirVariavel {
                    nome: n.clone(),
                    valor: Value::Bool(!atual),
                });
            }
            Acao::EmitirEvento(t, d) => cmds.push(UiCommand::EmitirEvento {
                tipo: t.clone(),
                dados: d.clone(),
            }),
            Acao::DefinirQualidade(q) => cmds.push(UiCommand::DefinirQualidade(q.clone())),
            Acao::Varias(v) => {
                for x in v {
                    self.executar(x, dados, cmds);
                }
            }
        }
    }

    // ------------------------------------------------------------------ recarga a quente

    /// Começa a observar a pasta carregada (notify). Sem observador,
    /// [`Self::recarregar_se_mudou`] compara datas e tamanhos a cada chamada.
    pub fn observar(&mut self) -> Result<(), UiError> {
        if self.watcher.is_some() {
            return Ok(());
        }
        let Some(pasta) = self.pasta.clone() else {
            return Err(UiError::Observador("nenhuma pasta carregada".into()));
        };
        let sujos = Arc::clone(&self.sujos);
        let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res {
                let mut s = sujos.lock().unwrap_or_else(|e| e.into_inner());
                for p in ev.paths {
                    if eh_ui(&p) {
                        s.insert(p);
                    }
                }
            }
        })
        .map_err(|e| UiError::Observador(e.to_string()))?;
        w.watch(&pasta, RecursiveMode::Recursive)
            .map_err(|e| UiError::Observador(e.to_string()))?;
        self.watcher = Some(w);
        Ok(())
    }

    /// Há um observador ativo.
    pub fn observando(&self) -> bool {
        self.watcher.is_some()
    }

    /// Marca um arquivo como alterado (o editor salvou por dentro da engine).
    pub fn marcar_alterado(&self, caminho: impl Into<PathBuf>) {
        self.sujos
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(caminho.into());
    }

    fn varrer(&self) -> BTreeSet<PathBuf> {
        let mut out = BTreeSet::new();
        let Some(pasta) = &self.pasta else {
            return out;
        };
        let mut arqs = Vec::new();
        if listar(pasta, &mut arqs).is_err() {
            return out;
        }
        let atuais: BTreeSet<PathBuf> = arqs.iter().cloned().collect();
        for p in arqs {
            if self.vistos.get(&p) != Some(&assinatura(&p)) {
                out.insert(p);
            }
        }
        for p in self.vistos.keys() {
            if !atuais.contains(p) {
                out.insert(p.clone());
            }
        }
        out
    }

    /// Recarrega o que mudou: mantém a pilha e o foco quando as telas e elementos ainda existem;
    /// arquivo com erro é rejeitado (a versão anterior continua) e volta com os diagnósticos.
    pub fn recarregar_se_mudou(&mut self) -> Vec<Recarga> {
        let mut paths: BTreeSet<PathBuf> = {
            let mut s = self.sujos.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *s)
        };
        if self.watcher.is_none() {
            paths.extend(self.varrer());
        }
        let Some(pasta) = self.pasta.clone() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for p in paths {
            let sig = assinatura(&p);
            if self.vistos.get(&p) == Some(&sig) {
                continue;
            }
            let nome = nome_relativo(&pasta, &p);
            if !p.is_file() {
                self.vistos.remove(&p);
                if self.remover_documento(&nome) {
                    out.push(Recarga {
                        arquivo: nome,
                        resultado: ResultadoRecarga::Removido,
                    });
                }
                continue;
            }
            let texto = match std::fs::read_to_string(&p) {
                Ok(t) => t,
                // arquivo ainda sendo escrito: tenta de novo na próxima chamada
                Err(_) => {
                    self.marcar_alterado(p.clone());
                    continue;
                }
            };
            self.vistos.insert(p.clone(), sig);
            let resultado = match self.carregar_texto(&nome, &texto) {
                Ok(avisos) => ResultadoRecarga::Recarregado {
                    telas: self
                        .docs
                        .get(&nome)
                        .map(|d| d.doc.telas.iter().map(|t| t.id.clone()).collect())
                        .unwrap_or_default(),
                    avisos,
                },
                Err(d) => ResultadoRecarga::Rejeitado(d),
            };
            out.push(Recarga {
                arquivo: nome,
                resultado,
            });
        }
        out
    }
}

fn assinatura(p: &Path) -> (Option<SystemTime>, u64) {
    let m = std::fs::metadata(p).ok();
    (
        m.as_ref().and_then(|m| m.modified().ok()),
        m.map(|m| m.len()).unwrap_or(0),
    )
}

/// Só o ponteiro alcança (botões de página de listas com linhas focáveis).
fn so_ponteiro(c: &Caixa) -> bool {
    matches!(
        c.comportamento,
        Some(Comportamento::Pagina { foco: false, .. })
    )
}

/// Próximo focável na direção: o mais próximo no semiplano da direção, pesando o desvio
/// lateral; sem nenhum, dá a volta (o mais distante no sentido oposto, mais alinhado). Linhas de
/// outras páginas só são alcançadas de dentro da própria lista, e antes do que vem depois dela.
fn mover(lt: &LayoutTela, k: usize, d: Dir) -> Option<usize> {
    let (dx, dy) = match d {
        Dir::Cima => (0.0, -1.0),
        Dir::Baixo => (0.0, 1.0),
        Dir::Esquerda => (-1.0, 0.0),
        Dir::Direita => (1.0, 0.0),
    };
    let caixa_atual = &lt.caixas[lt.focaveis[k]];
    let lista_atual = caixa_atual.pagina.as_ref().map(|(l, _)| l);
    let atual = caixa_atual.rect;
    let (cx, cy) = atual.centro();
    let mut best: Option<(f32, usize)> = None;
    let mut volta: Option<(f32, usize)> = None;
    // dentro da lista; vale no lugar de `best` se ela continua noutra página nesta direção
    let mut na_lista: Option<(f32, usize)> = None;
    let mut continua = false;
    for (j, &i) in lt.focaveis.iter().enumerate() {
        if j == k {
            continue;
        }
        let c = &lt.caixas[i];
        let mesma_lista = lista_atual.is_some() && c.pagina.as_ref().map(|(l, _)| l) == lista_atual;
        if so_ponteiro(c) || (c.oculta && !mesma_lista) {
            continue;
        }
        let r = c.rect;
        let (x, y) = r.centro();
        let (vx, vy) = (x - cx, y - cy);
        let along = vx * dx + vy * dy;
        // sobreposição no eixo perpendicular conta como alinhado
        let perp = if dx != 0.0 {
            let ov = atual.y.max(r.y) < atual.base().min(r.base());
            if ov { 0.0 } else { (vy).abs() }
        } else {
            let ov = atual.x.max(r.x) < atual.direita().min(r.direita());
            if ov { 0.0 } else { (vx).abs() }
        };
        if along > 1.0 {
            let score = along + 2.5 * perp;
            if mesma_lista && perp < 1.0 {
                continua |= c.oculta;
                if na_lista.is_none_or(|(b, _)| score < b) {
                    na_lista = Some((score, j));
                }
            }
            if !c.oculta && best.is_none_or(|(b, _)| score < b) {
                best = Some((score, j));
            }
        } else if along < -1.0 {
            let score = along - 2.5 * perp; // mais negativo = mais longe e alinhado
            if perp < 1.0 && volta.is_none_or(|(b, _)| score < b) {
                volta = Some((score, j));
            }
        }
    }
    if continua {
        best = na_lista;
    }
    best.or(volta).map(|(_, j)| j)
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::data::UiDadosMemoria;
    use crate::input::TeclaUi;
    use crate::text::MedidorAproximado;
    use crate::visoes::{PlacaVideoUi, ReceitaUi, SaveUi};

    const TELA: (u32, u32) = (1280, 720);

    fn com_telas(telas: &str) -> UiRuntime {
        let mut rt = UiRuntime::com_medidor(Box::new(MedidorAproximado));
        let texto = format!("(version: 1, telas: [{telas}])");
        if let Err(d) = rt.carregar_texto("teste.ui.ron", &texto) {
            panic!("documento de teste rejeitado: {d:?}");
        }
        rt
    }

    fn passo(rt: &mut UiRuntime, i: UiInput, d: &UiDadosMemoria) -> Vec<UiCommand> {
        rt.update(&i, 0.016, TELA, d)
    }

    fn tecla(rt: &mut UiRuntime, t: TeclaUi, d: &UiDadosMemoria) -> Vec<UiCommand> {
        passo(rt, UiInput::tecla(t), d)
    }

    #[test]
    fn abas_usam_estado_local_e_voltam_ao_inicial() {
        let mut rt = com_telas(
            r#"(id: "t", iniciais: {"aba": "a"}, raiz: Coluna((filhos: [
                Botao((id: "abrir_b", texto: "B", acao: DefinirLocal("aba", "b"))),
                Botao((id: "so_a", texto: "A", visivel: "ui.aba == 'a'")),
                Botao((id: "so_b", texto: "B", visivel: "ui.aba == 'b'")),
            ])))"#,
        );
        let d = UiDadosMemoria::new();
        assert!(rt.abrir("t").is_ok());
        assert!(rt.layout(TELA, &d).caixa("so_a").is_some());
        // o estado local não vira comando para o jogo
        assert!(tecla(&mut rt, TeclaUi::Enter, &d).is_empty());
        let lay = rt.layout(TELA, &d);
        assert!(lay.caixa("so_a").is_none() && lay.caixa("so_b").is_some());
        rt.fechar();
        assert!(rt.abrir("t").is_ok());
        assert!(rt.layout(TELA, &d).caixa("so_a").is_some());
    }

    #[test]
    fn trocar_a_pilha_preserva_a_aba_de_quem_continua_aberto() {
        let mut rt = com_telas(
            r#"(id: "t", iniciais: {"aba": "a"}, raiz: Botao((texto: "x"))),
               (id: "hud", tipo: Hud, raiz: Espaco(()))"#,
        );
        assert!(rt.abrir("t").is_ok());
        rt.definir_local("aba", "b");
        assert!(rt.substituir_pilha(&["hud", "t"]).is_ok());
        assert_eq!(rt.local("aba"), Some(&Value::Text("b".into())));
        assert!(rt.substituir_pilha(&["hud"]).is_ok());
        assert!(rt.substituir_pilha(&["hud", "t"]).is_ok());
        assert_eq!(rt.local("aba"), None);
    }

    #[test]
    fn pagina_acompanha_o_foco() {
        let mut rt = com_telas(
            r#"(id: "t", raiz: Coluna((filhos: [
                Lista((id: "l", fonte: Saves, altura: Fixo(336), altura_linha: 60, acao: Carregar)),
                Botao((id: "voltar", texto: "Voltar", acao: Voltar)),
            ])))"#,
        );
        let mut d = UiDadosMemoria::new();
        d.saves = (1..=6)
            .map(|i| SaveUi {
                id: format!("slot_{i}"),
                ..Default::default()
            })
            .collect();
        assert!(rt.abrir("t").is_ok());
        for _ in 0..4 {
            tecla(&mut rt, TeclaUi::Baixo, &d);
        }
        assert_eq!(rt.foco().as_deref(), Some("l#slot_5"));
        let lay = rt.layout(TELA, &d);
        assert!(lay.caixa("l#slot_5").is_some_and(|c| !c.oculta));
        assert!(lay.caixa("l#slot_1").is_some_and(|c| c.oculta));
        assert_eq!(
            tecla(&mut rt, TeclaUi::Enter, &d),
            [UiCommand::Jogo(ComandoJogo::Carregar("slot_5".into()))]
        );
        tecla(&mut rt, TeclaUi::Baixo, &d);
        tecla(&mut rt, TeclaUi::Baixo, &d);
        assert_eq!(rt.foco().as_deref(), Some("voltar"));
    }

    #[test]
    fn ponteiro_vira_a_pagina() {
        let mut rt = com_telas(
            r#"(id: "t", raiz: Lista((id: "l", fonte: Saves, altura: Fixo(336), altura_linha: 60, acao: Carregar)))"#,
        );
        let mut d = UiDadosMemoria::new();
        d.saves = (1..=6)
            .map(|i| SaveUi {
                id: format!("slot_{i}"),
                ..Default::default()
            })
            .collect();
        assert!(rt.abrir("t").is_ok());
        let centro = rt.layout(TELA, &d).caixa("l#prox").map(|c| c.rect.centro());
        let Some((x, y)) = centro else {
            panic!("sem botão de página");
        };
        assert!(passo(&mut rt, UiInput::ponteiro(x, y, true), &d).is_empty());
        let lay = rt.layout(TELA, &d);
        assert!(lay.caixa("l#slot_5").is_some_and(|c| !c.oculta));
    }

    #[test]
    fn ponteiro_parado_nao_prende_o_foco() {
        let mut rt = com_telas(
            r#"(id: "t", raiz: Coluna((filhos: [
                Botao((id: "a", texto: "A")), Botao((id: "b", texto: "B")),
            ])))"#,
        );
        let d = UiDadosMemoria::new();
        assert!(rt.abrir("t").is_ok());
        let Some((x, y)) = rt.layout(TELA, &d).caixa("a").map(|c| c.rect.centro()) else {
            panic!("sem o botão");
        };
        passo(&mut rt, UiInput::ponteiro(x, y, false), &d);
        assert_eq!(rt.foco().as_deref(), Some("a"));
        let parado = UiInput::tecla(TeclaUi::Baixo).com(UiInput::ponteiro(x, y, false));
        passo(&mut rt, parado, &d);
        passo(&mut rt, UiInput::ponteiro(x, y, false), &d);
        assert_eq!(rt.foco().as_deref(), Some("b"));
    }

    #[test]
    fn linha_indisponivel_nao_emite_comando() {
        let mut rt = com_telas(
            r#"(id: "t", raiz: Lista((id: "l", fonte: Receitas, habilitado: "item.disponivel", acao: Fabricar)))"#,
        );
        let mut d = UiDadosMemoria::new();
        d.receitas = vec![
            ReceitaUi {
                id: "corda".into(),
                motivo: Some("falta fibra".into()),
                ..Default::default()
            },
            ReceitaUi {
                id: "tocha".into(),
                disponivel: true,
                ..Default::default()
            },
        ];
        assert!(rt.abrir("t").is_ok());
        assert!(tecla(&mut rt, TeclaUi::Enter, &d).is_empty());
        tecla(&mut rt, TeclaUi::Baixo, &d);
        assert_eq!(
            tecla(&mut rt, TeclaUi::Enter, &d),
            [UiCommand::Jogo(ComandoJogo::FabricarReceita(
                "tocha".into()
            ))]
        );
    }

    #[test]
    fn opcoes_de_video_emitem_comandos() {
        let mut rt = com_telas(
            r#"(id: "t", raiz: Coluna((filhos: [
                Seletor((id: "placa", ligacao: PlacaVideo)),
                Slider((id: "escala", ligacao: EscalaResolucao, minimo: 0.5, maximo: 1.0, passo: 0.25)),
                Alternador((id: "cheia", ligacao: TelaCheia)),
            ])))"#,
        );
        let mut d = UiDadosMemoria::new();
        d.placas_video = vec![PlacaVideoUi {
            id: "gpu0".into(),
            nome: "Placa Zero".into(),
        }];
        assert!(rt.abrir("t").is_ok());
        assert_eq!(
            tecla(&mut rt, TeclaUi::Direita, &d),
            [UiCommand::Jogo(ComandoJogo::EscolherPlaca("gpu0".into()))]
        );
        tecla(&mut rt, TeclaUi::Baixo, &d);
        assert_eq!(
            tecla(&mut rt, TeclaUi::Esquerda, &d),
            [UiCommand::Jogo(ComandoJogo::DefinirEscala(0.75))]
        );
        tecla(&mut rt, TeclaUi::Baixo, &d);
        assert_eq!(
            tecla(&mut rt, TeclaUi::Enter, &d),
            [UiCommand::Jogo(ComandoJogo::DefinirTelaCheia(true))]
        );
    }

    /// A margem do botão do tema é larga; na opção do diálogo, sobra altura para a letra do tamanho pedido.
    #[test]
    fn opcao_do_dialogo_nao_encolhe_a_letra() {
        let mut rt = com_telas(
            r#"(id: "d", tipo: Sobreposicao, raiz: CaixaDeDialogo((id: "c", ancora: Base, largura: Fracao(0.72))))"#,
        );
        assert!(rt.abrir("d").is_ok());
        for tamanho in [(1280, 720), (1920, 1080)] {
            let l = rt.layout(tamanho, &dados_completos());
            let c = l
                .telas
                .iter()
                .flat_map(|t| &t.caixas)
                .find(|c| c.chave.ends_with("#op0"))
                .expect("opção");
            let letra = c.estilo.tamanho_fonte * l.escala * 1.2;
            assert!(c.interno.h >= letra, "{:?} para {letra} px", c.interno);
        }
    }

    #[test]
    fn cena_inicial_vem_do_tema_ou_da_variavel() {
        let mut rt = com_telas(
            r#"(id: "t", raiz: Botao((texto: "Jogar", acao: Varias([
                AbrirSeExistir("nao_existe"), IniciarJogo("${tema.cena_inicial}"),
            ]))))"#,
        );
        let mut d = UiDadosMemoria::new();
        assert!(rt.abrir("t").is_ok());
        assert_eq!(
            tecla(&mut rt, TeclaUi::Enter, &d),
            [UiCommand::IniciarJogo(String::new())]
        );
        d.vars.set("ui_cena_inicial", "cenas/pista.scene.ron");
        assert_eq!(
            tecla(&mut rt, TeclaUi::Enter, &d),
            [UiCommand::IniciarJogo("cenas/pista.scene.ron".into())]
        );
    }

    /// Dados com tudo ligado, para as telas do modelo aparecerem completas.
    pub(crate) fn dados_completos() -> UiDadosMemoria {
        use crate::data::{Dialogo, Interacao, ItemInventario, Objetivo};
        use crate::visoes::*;
        let mut d = UiDadosMemoria::new();
        d.vars
            .set("projeto", "O Vale das Marés e a Travessia do Farol Antigo");
        d.vars.set("jogando", true);
        d.vars.set("tem_save", true);
        d.vars.set("ouro", 135);
        d.vars.set("chaves", 2);
        d.vars.set("folego", 40.0);
        d.objetivo = Some(Objetivo {
            id: "farol".into(),
            titulo: "Acenda o farol antes da maré".into(),
            descricao: "O óleo está no porão do armazém, do outro lado da ponte.".into(),
            concluido: false,
            progresso: Some((1.0, 3.0)),
        });
        d.objetivos = d.objetivo.iter().cloned().collect();
        d.interacao = Some(Interacao {
            texto: "Abrir o portão do armazém".into(),
            acao: "interagir".into(),
        });
        d.dialogo = Some(Dialogo {
            falante: "Barqueira".into(),
            texto: "O rio subiu dois palmos desde ontem. Se quiser atravessar, é agora.".into(),
            opcoes: vec!["Atravesse comigo.".into(), "Vou esperar.".into()],
            retrato: String::new(),
        });
        d.combate = Some(CombateUi {
            vida: 18.0,
            vida_max: 100.0,
            arma: "besta".into(),
            arma_nome: "Besta de repetição".into(),
            pente: Some(6),
            reserva: Some(48),
            recarga: Some(0.4),
            invulneravel: true,
            armas: vec!["besta".into(), "machado_de_lenha".into()],
        });
        d.necessidades = ["Fome", "Sede", "Sono", "Calor"]
            .into_iter()
            .enumerate()
            .map(|(i, n)| NecessidadeUi {
                id: n.to_lowercase(),
                nome: n.into(),
                valor: 20.0 * (i as f32 + 0.5),
                maximo: 100.0,
            })
            .collect();
        d.corrida = Some(CorridaUi {
            id: "praia".into(),
            voltas: 3,
            contagem_s: 2.5,
            tempo_s: 95.2,
            corredores: (1..=16)
                .map(|i| CorredorUi {
                    entidade: format!("carro_{i}"),
                    posicao: i,
                    volta: 2,
                    melhor_volta_s: Some(41.5),
                    jogador: i == 3,
                    ..Default::default()
                })
                .collect(),
        });
        d.minimapa = Some(MinimapaUi {
            alcance: 60.0,
            marcas: vec![MarcaMapa {
                posicao: (500.0, 20.0),
                tipo: TipoMarca::Objetivo,
                cor: String::new(),
            }],
            ..Default::default()
        });
        let receita = |i: u32| ReceitaUi {
            id: format!("receita_{i}"),
            nome: format!("Tocha de resina número {i}"),
            descricao: "2 galhos, 1 pano e 3 resinas de pinheiro".into(),
            disponivel: i.is_multiple_of(2),
            motivo: (!i.is_multiple_of(2)).then(|| "Faltam 2 resinas de pinheiro".to_string()),
            ..Default::default()
        };
        d.receitas = (0..12).map(receita).collect();
        d.construcoes = (0..3).map(receita).collect();
        d.inventarios.insert(
            "jogador".into(),
            (0..30)
                .map(|i| ItemInventario {
                    id: format!("item_{i}"),
                    nome: format!("Corda trançada {i}"),
                    quantidade: i + 1,
                    ..Default::default()
                })
                .collect(),
        );
        d.loja = Some(LojaUi {
            id: "emporio".into(),
            nome: "Empório do Cais Velho".into(),
            saldo: 135,
            ofertas: (0..12)
                .map(|i| OfertaUi {
                    item: format!("item_{i}"),
                    nome: format!("Corda trançada {i}"),
                    compra: Some(20 * i),
                    venda: Some(5 * i),
                    estoque: (i % 3 != 0).then(|| i % 3 - 1),
                    ..Default::default()
                })
                .collect(),
        });
        d.resultado = Some(ResultadoUi {
            venceu: true,
            motivo: "O farol guiou todos os barcos de volta ao porto durante a tempestade".into(),
            tempo_s: 754.0,
            mortes: 3,
            tem_proxima: true,
        });
        d.saves = (1..=9)
            .map(|i| SaveUi {
                id: format!("slot_{i}"),
                nome: format!("Espaço {i}"),
                data: "23/12/2026 14:05".into(),
                cena: "cenas/travessia_do_rio.scene.ron".into(),
                tempo_s: 3600.0,
                motivo: None,
            })
            .collect();
        d.placas_video = vec![PlacaVideoUi {
            id: "0".into(),
            nome: "Fabricante Modelo Muito Comprido 9900 XT Super (Vulkan)".into(),
        }];
        for (acao, b) in [("interagir", "E"), ("pular", "Espaço"), ("pausa", "E")] {
            d.bindings.insert((acao.into(), 0), b.into());
        }
        d
    }

    /// Telas do modelo, cada uma com cada aba: (tela, variável local e valor).
    const CASOS: &[(&str, Option<(&str, &str)>)] = &[
        ("menu_principal", None),
        ("pausa", None),
        ("opcoes", Some(("aba_opcoes", "video"))),
        ("opcoes", Some(("aba_opcoes", "som"))),
        ("opcoes", Some(("aba_opcoes", "controles"))),
        ("hud", None),
        ("inventario", None),
        ("fabricacao", Some(("aba_fabricacao", "receitas"))),
        ("fabricacao", Some(("aba_fabricacao", "construcoes"))),
        ("loja", Some(("aba_loja", "comprar"))),
        ("loja", Some(("aba_loja", "vender"))),
        ("dialogo", None),
        ("saves", None),
        ("vitoria", None),
        ("derrota", None),
        ("placar", None),
    ];

    fn modelo() -> UiRuntime {
        let mut rt = UiRuntime::com_medidor(Box::new(MedidorAproximado));
        let pasta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto/ui");
        if let Err(e) = rt.carregar_pasta(&pasta) {
            panic!("telas do modelo: {e}");
        }
        rt
    }

    fn abrir_caso(rt: &mut UiRuntime, tela: &str, aba: Option<(&str, &str)>) {
        assert!(rt.substituir_pilha(&[]).is_ok());
        assert!(rt.abrir(tela).is_ok(), "{tela}");
        if let Some((nome, valor)) = aba {
            rt.definir_local(nome, valor);
        }
    }

    #[test]
    fn telas_do_modelo_carregam_sem_avisos() {
        let rt = modelo();
        assert_eq!(rt.diagnosticos(), Vec::new());
        let telas = rt.telas();
        for (tela, _) in CASOS {
            assert!(telas.iter().any(|t| t == tela), "falta a tela {tela}");
        }
        for t in &telas {
            assert!(CASOS.iter().any(|(c, _)| c == t), "tela {t} sem caso");
        }
    }

    #[test]
    fn telas_do_modelo_cabem_e_os_textos_nao_estouram() {
        let mut rt = modelo();
        let d = dados_completos();
        for (tela, aba) in CASOS {
            for tam in [(1280, 720), (1920, 1080), (3840, 2160)] {
                abrir_caso(&mut rt, tela, *aba);
                let (w, h) = (tam.0 as f32 + 1.0, tam.1 as f32 + 1.0);
                for c in rt.layout(tam, &d).telas.iter().flat_map(|t| &t.caixas) {
                    let r = c.rect;
                    assert!(
                        c.oculta
                            || (r.x >= -1.0 && r.y >= -1.0 && r.direita() <= w && r.base() <= h),
                        "{tela} {aba:?} {tam:?}: {} fora da tela: {r:?}",
                        c.chave
                    );
                }
                for cmd in rt.desenhar(tam, &d).comandos {
                    let draw::UiDrawCmd::Texto {
                        rect,
                        texto,
                        tamanho,
                        fonte,
                        quebrar: false,
                        ..
                    } = cmd
                    else {
                        continue;
                    };
                    let (lw, _) = MedidorAproximado.medir(&texto, tamanho, fonte, None);
                    assert!(
                        lw <= rect.w + 1.0 && tamanho <= rect.h + 1.0,
                        "{tela} {aba:?} {tam:?}: \"{texto}\" não cabe"
                    );
                }
            }
        }
    }

    #[test]
    fn todo_elemento_e_alcancado_por_direcoes_e_por_tab() {
        let mut rt = modelo();
        let d = dados_completos();
        for (tela, aba) in CASOS {
            if *tela == "hud" {
                continue;
            }
            abrir_caso(&mut rt, tela, *aba);
            passo(&mut rt, UiInput::nada(), &d);
            let inicio = rt.foco();
            let lay = rt.layout(TELA, &d);
            let lt = &lay.telas[0];
            // setas de verdade: cada uma refaz o desenho, e é assim que a página de uma lista vira
            let mut vistos: BTreeSet<String> = inicio.into_iter().collect();
            let mut fila: Vec<String> = vistos.iter().cloned().collect();
            while let Some(k) = fila.pop() {
                for seta in [
                    TeclaUi::Cima,
                    TeclaUi::Baixo,
                    TeclaUi::Esquerda,
                    TeclaUi::Direita,
                ] {
                    rt.definir_foco(&k);
                    tecla(&mut rt, seta, &d);
                    if let Some(n) = rt.foco()
                        && vistos.insert(n.clone())
                    {
                        fila.push(n);
                    }
                }
            }
            for c in lt.focaveis.iter().map(|&i| &lt.caixas[i]) {
                assert!(
                    so_ponteiro(c) || vistos.contains(&c.chave),
                    "{tela} {aba:?}: {} inalcançável pelas direções",
                    c.chave
                );
            }
            let total = lt
                .focaveis
                .iter()
                .filter(|&&i| !so_ponteiro(&lt.caixas[i]))
                .count();
            let mut por_tab = BTreeSet::new();
            for _ in 0..total {
                tecla(&mut rt, TeclaUi::Tab, &d);
                por_tab.extend(rt.foco());
            }
            assert_eq!(
                por_tab.len(),
                total,
                "{tela} {aba:?}: Tab não passa por tudo"
            );
        }
    }
}
