//! Layout: mede e posiciona os widgets em unidades virtuais (referência 1920 × 1080) e converte
//! para pixels com escala uniforme pela menor razão (`min(L/1920, A/1080)`); a sobra de uma tela
//! mais larga (ou mais alta) vira espaço extra para as âncoras. Áreas seguras recuam as bordas.

use crate::data::{ComandoJogo, UiData};
use crate::expr::{self, Contexto, Expr, Modelo};
use crate::format::*;
use crate::text::MedidorTexto;
use crate::theme::{Cor, EstiloResolvido, TemaResolvido};
use crate::visoes::{self, MarcaMapa, TipoMarca};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use world::Value;

/// Retângulo (pixels na saída do layout; unidades virtuais dentro dele).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Retangulo {
    /// Esquerda.
    pub x: f32,
    /// Topo.
    pub y: f32,
    /// Largura.
    pub w: f32,
    /// Altura.
    pub h: f32,
}

impl Retangulo {
    /// Novo retângulo.
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Centro.
    pub fn centro(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }

    /// Contém o ponto.
    pub fn contem(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// Recuo igual nos quatro lados.
    pub fn encolher(&self, m: f32) -> Retangulo {
        let m = m.min(self.w * 0.5).min(self.h * 0.5).max(0.0);
        Retangulo::new(self.x + m, self.y + m, self.w - 2.0 * m, self.h - 2.0 * m)
    }

    /// Borda direita.
    pub fn direita(&self) -> f32 {
        self.x + self.w
    }

    /// Borda de baixo.
    pub fn base(&self) -> f32 {
        self.y + self.h
    }
}

/// O que acontece ao interagir com um elemento focável.
#[derive(Clone, Debug, PartialEq)]
pub enum Comportamento {
    /// Executa a ação ao confirmar.
    Acao(Acao),
    /// Slider: esquerda/direita ajustam.
    Slider {
        /// Ligação.
        ligacao: LigacaoNumero,
        /// Mínimo.
        minimo: f32,
        /// Máximo.
        maximo: f32,
        /// Passo.
        passo: f32,
        /// Valor atual.
        valor: f32,
    },
    /// Alternador: confirmar inverte; esquerda/direita desligam/ligam.
    Alternador {
        /// Ligação.
        ligacao: LigacaoBool,
        /// Variável.
        variavel: String,
        /// Estado atual.
        ligado: bool,
    },
    /// Seletor de opções.
    Seletor {
        /// Ligação.
        ligacao: LigacaoTexto,
        /// Opções.
        opcoes: Vec<String>,
        /// Índice atual.
        atual: usize,
    },
    /// Remapeamento de controle.
    Controle {
        /// Ação.
        acao: String,
        /// Índice do binding.
        indice: u32,
    },
    /// Item de inventário.
    Item {
        /// Id do item.
        id: String,
        /// Confirmar usa o item.
        usar: bool,
    },
    /// Opção do diálogo.
    OpcaoDialogo(usize),
    /// Vai para uma página da lista.
    Pagina {
        /// Lista (chave das páginas no runtime).
        lista: String,
        /// Página de destino.
        pagina: usize,
        /// Alcançável por teclado e controle (nas listas de linhas focáveis basta andar por
        /// elas, e o botão fica só para o ponteiro).
        foco: bool,
    },
}

impl Comportamento {
    /// Consome esquerda/direita (em vez de mover o foco).
    pub fn horizontal(&self) -> bool {
        matches!(
            self,
            Comportamento::Slider { .. }
                | Comportamento::Alternador { .. }
                | Comportamento::Seletor { .. }
        )
    }
}

/// Conteúdo de uma caixa (o que desenhar).
#[derive(Clone, Debug, PartialEq)]
pub enum Conteudo {
    /// Só o fundo do estilo.
    Fundo {
        /// Cor de fundo.
        cor: Cor,
    },
    /// Texto.
    Texto {
        /// Texto já montado.
        texto: String,
        /// Tamanho, pixels.
        tamanho: f32,
        /// Alinhamento.
        alinhamento: AlinhamentoTexto,
        /// Quebra linhas.
        quebrar: bool,
        /// Cor.
        cor: Cor,
    },
    /// Botão.
    Botao {
        /// Rótulo.
        texto: String,
        /// Ícone.
        icone: String,
        /// Alinhamento do rótulo.
        alinhamento: AlinhamentoTexto,
        /// Marcado como escolhido (aba aberta).
        selecionado: bool,
        /// Sem função agora (apagado).
        desabilitado: bool,
    },
    /// Barra.
    Barra {
        /// Fração preenchida.
        fracao: f32,
        /// Texto por cima.
        texto: String,
        /// Cor do preenchimento.
        cor: Cor,
    },
    /// Imagem.
    Imagem {
        /// Caminho relativo à pasta `ui/`.
        caminho: String,
        /// Tinta.
        cor: Cor,
        /// Ajuste.
        ajuste: Ajuste,
    },
    /// Slider.
    Slider {
        /// Rótulo.
        rotulo: String,
        /// Fração.
        fracao: f32,
        /// Valor em texto.
        texto_valor: String,
    },
    /// Alternador.
    Alternador {
        /// Rótulo.
        rotulo: String,
        /// Ligado.
        ligado: bool,
        /// Texto do estado.
        texto: String,
    },
    /// Seletor.
    Seletor {
        /// Rótulo.
        rotulo: String,
        /// Opção atual.
        valor: String,
    },
    /// Remapeamento.
    Controle {
        /// Rótulo.
        rotulo: String,
        /// Binding atual.
        binding: String,
        /// Esperando a tecla.
        capturando: bool,
        /// Aviso de conflito.
        conflito: Option<String>,
    },
    /// Item de inventário.
    Item {
        /// Nome.
        nome: String,
        /// Quantidade.
        quantidade: u32,
        /// Ícone.
        icone: String,
        /// Mostra a quantidade.
        mostrar_quantidade: bool,
    },
    /// Linha de lista.
    Linha {
        /// Texto principal.
        titulo: String,
        /// Texto menor embaixo.
        detalhe: String,
        /// Texto à direita.
        direita: String,
        /// Fração preenchida ao fundo e a cor.
        barra: Option<(f32, Cor)>,
        /// Nome e imagem do ícone.
        icone: Option<(String, String)>,
        /// Destacada.
        destaque: bool,
        /// Ação indisponível.
        apagada: bool,
    },
    /// Minimapa.
    Minimapa {
        /// Redondo.
        redondo: bool,
        /// Para onde aponta a seta do jogador, radianos no sentido horário a partir do alto.
        seta: f32,
        /// Tamanho das marcas, pixels.
        tamanho_marca: f32,
        /// Marcas.
        marcas: Vec<MarcaTela>,
    },
    /// Ícone de item.
    Icone {
        /// Nome (para a inicial).
        nome: String,
        /// Imagem.
        icone: String,
        /// Quantidade a mostrar.
        quantidade: Option<u32>,
    },
    /// Mira.
    Mira {
        /// Forma.
        forma: FormaMira,
        /// Cor.
        cor: Cor,
        /// Vão ou raio, pixels.
        abertura: f32,
        /// Comprimento dos traços, pixels.
        comprimento: f32,
        /// Espessura, pixels.
        espessura: f32,
    },
}

/// Marca do minimapa pronta para desenhar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarcaTela {
    /// Posição em relação ao centro, com 1 na borda (x para a direita, y para baixo).
    pub pos: (f32, f32),
    /// Tipo.
    pub tipo: TipoMarca,
    /// Cor.
    pub cor: Cor,
}

/// Elemento posicionado.
#[derive(Clone, Debug, PartialEq)]
pub struct Caixa {
    /// Chave estável (id do widget ou caminho na árvore; itens dinâmicos com `#`).
    pub chave: String,
    /// Retângulo externo, pixels.
    pub rect: Retangulo,
    /// Retângulo externo em unidades virtuais (independente da resolução).
    pub rect_virtual: Retangulo,
    /// Retângulo interno (sem o preenchimento), pixels.
    pub interno: Retangulo,
    /// Conteúdo.
    pub conteudo: Conteudo,
    /// Estilo efetivo (medidas em unidades virtuais).
    pub estilo: EstiloResolvido,
    /// Comportamento (focável quando presente).
    pub comportamento: Option<Comportamento>,
    /// Está noutra página da lista: não é desenhada nem recebe o ponteiro, mas o foco chega
    /// nela (e a página acompanha).
    pub oculta: bool,
    /// Lista e página a que pertence.
    pub pagina: Option<(String, usize)>,
}

/// Layout de uma tela.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutTela {
    /// Id da tela.
    pub id: String,
    /// Tipo.
    pub tipo: TipoTela,
    /// Fundo de tela cheia.
    pub fundo: Option<Cor>,
    /// Caixas em ordem de desenho (pai antes dos filhos).
    pub caixas: Vec<Caixa>,
    /// Índices das caixas focáveis, em ordem do documento.
    pub focaveis: Vec<usize>,
}

impl LayoutTela {
    /// Caixa pela chave.
    pub fn caixa(&self, chave: &str) -> Option<&Caixa> {
        self.caixas.iter().find(|c| c.chave == chave)
    }
}

/// Layout de todas as telas da pilha.
#[derive(Clone, Debug, PartialEq)]
pub struct UiLayout {
    /// Tamanho da tela, pixels.
    pub tamanho: (u32, u32),
    /// Escala (pixels por unidade virtual).
    pub escala: f32,
    /// Tamanho da tela em unidades virtuais.
    pub virtual_: (f32, f32),
    /// Telas, de baixo para cima.
    pub telas: Vec<LayoutTela>,
}

impl UiLayout {
    /// Layout da tela pelo id.
    pub fn tela(&self, id: &str) -> Option<&LayoutTela> {
        self.telas.iter().find(|t| t.id == id)
    }

    /// Caixa pela chave em qualquer tela (a de cima primeiro).
    pub fn caixa(&self, chave: &str) -> Option<&Caixa> {
        self.telas.iter().rev().find_map(|t| t.caixa(chave))
    }
}

/// Escala uniforme para o tamanho de tela.
pub fn escala_para(tamanho: (u32, u32)) -> f32 {
    (tamanho.0 as f32 / REF_LARGURA)
        .min(tamanho.1 as f32 / REF_ALTURA)
        .max(1e-3)
}

/// Cache de expressões e modelos já lidos.
#[derive(Debug, Default)]
pub(crate) struct CacheExpr {
    exprs: Mutex<BTreeMap<String, Option<Arc<Expr>>>>,
    modelos: Mutex<BTreeMap<String, Arc<Modelo>>>,
}

impl CacheExpr {
    pub fn expr(&self, s: &str) -> Option<Arc<Expr>> {
        let mut m = self.exprs.lock().unwrap_or_else(|e| e.into_inner());
        m.entry(s.to_string())
            .or_insert_with(|| expr::parse(s).ok().map(Arc::new))
            .clone()
    }

    pub fn modelo(&self, s: &str) -> Arc<Modelo> {
        let mut m = self.modelos.lock().unwrap_or_else(|e| e.into_inner());
        m.entry(s.to_string())
            .or_insert_with(|| Arc::new(Modelo::parse(s).unwrap_or_else(|_| Modelo::fixo(s))))
            .clone()
    }

    pub fn limpar(&self) {
        self.exprs.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.modelos
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

/// O que as expressões enxergam: jogo, tema, telas e estado local.
#[derive(Clone, Copy)]
pub(crate) struct Ambiente<'a> {
    pub dados: &'a dyn UiData,
    pub tema: &'a TemaResolvido,
    /// Telas que existem.
    pub telas: &'a BTreeMap<String, (String, usize)>,
    /// Estado local mudado pelas ações `DefinirLocal`.
    pub locais: &'a BTreeMap<String, Value>,
    /// Estado local inicial da tela.
    pub iniciais: &'a BTreeMap<String, Value>,
    /// Página atual das listas.
    pub paginas: &'a BTreeMap<String, usize>,
}

/// Contexto de avaliação: os dados do jogo e valores do widget (`valor`, `binding`, `item`).
pub(crate) struct CtxDados<'a> {
    pub amb: Ambiente<'a>,
    pub extra: Vec<(&'static str, Value)>,
}

impl Contexto for CtxDados<'_> {
    fn resolver(&self, c: &[String]) -> Option<Value> {
        let raiz = c.first()?.as_str();
        let resto = &c[1..];
        let sub = |v: Value| {
            if resto.is_empty() {
                Some(v)
            } else {
                v.get_path(&resto.join("."))
            }
        };
        if let Some((_, v)) = self.extra.iter().find(|(k, _)| *k == raiz) {
            return sub(v.clone());
        }
        let campo = resto.first().map(String::as_str).unwrap_or("");
        let d = self.amb.dados;
        match raiz {
            "ui" => {
                let v = self
                    .amb
                    .locais
                    .get(campo)
                    .or_else(|| self.amb.iniciais.get(campo))?;
                if resto.len() == 1 {
                    Some(v.clone())
                } else {
                    v.get_path(&resto[1..].join("."))
                }
            }
            "tela" => Some(Value::Bool(self.amb.telas.contains_key(campo))),
            "tema" => d.variavel(&format!("ui_{campo}")).or_else(|| {
                self.amb
                    .tema
                    .texto(campo)
                    .map(|t| Value::Text(t.to_string()))
            }),
            "combate" => sub(visoes::valor_combate(d.combate().as_ref())),
            "necessidades" => sub(visoes::valor_necessidades(&d.necessidades())),
            "corrida" => sub(visoes::valor_corrida(d.corrida().as_ref())),
            "minimapa" => sub(visoes::valor_minimapa(d.minimapa().as_ref())),
            "receitas" => sub(visoes::valor_receitas(&d.receitas())),
            "construcoes" => sub(visoes::valor_receitas(&d.construcoes())),
            "loja" => sub(visoes::valor_loja(d.loja().as_ref())),
            "resultado" => sub(visoes::valor_resultado(d.resultado().as_ref())),
            "placar" => (campo == "quantidade").then(|| Value::Int(d.placar().len() as i64)),
            "saves" => (campo == "quantidade").then(|| Value::Int(d.saves().len() as i64)),
            "video" => Some(match campo {
                "placa" => Value::Text(d.placa_video()),
                "placas" => Value::Int(d.placas_video().len() as i64),
                "escala" => Value::Float(d.escala_resolucao() as f64),
                "tela_cheia" => Value::Bool(d.tela_cheia()),
                "sincronia" => Value::Bool(d.sincronia_vertical()),
                _ => return None,
            }),
            "entrada" => Some(match campo {
                "sensibilidade" => Value::Float(d.sensibilidade() as f64),
                "inverter_y" => Value::Bool(d.inverter_y()),
                _ => return None,
            }),
            "var" => {
                let v = d.variavel(campo)?;
                if resto.len() == 1 {
                    Some(v)
                } else {
                    v.get_path(&resto[1..].join("."))
                }
            }
            "objetivo" => {
                let o = d.objetivo_atual();
                if campo == "ativo" {
                    return Some(Value::Bool(o.is_some()));
                }
                let o = o?;
                Some(match campo {
                    "" | "titulo" => Value::Text(o.titulo),
                    "descricao" => Value::Text(o.descricao),
                    "id" => Value::Text(o.id),
                    "concluido" => Value::Bool(o.concluido),
                    "progresso" => {
                        let (a, b) = o.progresso?;
                        Value::Float(if b > 0.0 { (a / b) as f64 } else { 0.0 })
                    }
                    "progresso_atual" => Value::Float(o.progresso?.0 as f64),
                    "progresso_total" => Value::Float(o.progresso?.1 as f64),
                    _ => return None,
                })
            }
            "objetivos" => {
                let l = d.objetivos();
                Some(match campo {
                    "" | "quantidade" => Value::Int(l.len() as i64),
                    "concluidos" => Value::Int(l.iter().filter(|o| o.concluido).count() as i64),
                    _ => return None,
                })
            }
            "interacao" => {
                let i = d.interacao();
                Some(match campo {
                    "" | "disponivel" => Value::Bool(i.is_some()),
                    "texto" => Value::Text(i?.texto),
                    "acao" => Value::Text(i?.acao),
                    _ => return None,
                })
            }
            "dialogo" => {
                let g = d.dialogo();
                Some(match campo {
                    "" | "ativo" => Value::Bool(g.is_some()),
                    "falante" => Value::Text(g?.falante),
                    "texto" => Value::Text(g?.texto),
                    "opcoes" => Value::Int(g?.opcoes.len() as i64),
                    _ => return None,
                })
            }
            "volume" => CanalVolume::from_nome(campo).map(|c| Value::Float(d.volume(c) as f64)),
            "qualidade" => Some(Value::Text(d.qualidade())),
            "resolucao" => {
                let (w, h) = d.resolucao();
                match campo {
                    "largura" => Some(Value::Int(w as i64)),
                    "altura" => Some(Value::Int(h as i64)),
                    _ => None,
                }
            }
            "inventario" => {
                let inv = d.inventario(campo);
                match resto.get(1).map(String::as_str) {
                    None => Some(Value::Int(inv.iter().map(|i| i.quantidade as i64).sum())),
                    Some("quantidade") => Some(Value::Int(inv.len() as i64)),
                    Some(item) => Some(Value::Int(
                        inv.iter()
                            .filter(|i| i.id == item)
                            .map(|i| i.quantidade as i64)
                            .sum(),
                    )),
                }
            }
            _ => None,
        }
    }
}

/// Contexto do layout.
pub(crate) struct Lc<'a> {
    pub tema: &'a TemaResolvido,
    pub dados: &'a dyn UiData,
    pub med: &'a dyn MedidorTexto,
    pub cache: &'a CacheExpr,
    pub amb: Ambiente<'a>,
    pub tela: &'a str,
    pub s: f32,
}

/// Altura reservada aos botões de página, unidades virtuais.
const ALTURA_RODAPE: f32 = 56.0;

/// Divisão de uma lista em páginas.
struct Paginas {
    /// Chave das páginas no runtime.
    lista: String,
    atual: usize,
    total: usize,
    /// Linhas por página.
    por_pagina: usize,
}

/// Linha de lista antes de virar texto.
struct Registro {
    id: String,
    icone: String,
    item: Value,
}

impl Registro {
    fn new(id: &str, icone: &str, item: Value) -> Self {
        Self {
            id: id.to_string(),
            icone: icone.to_string(),
            item,
        }
    }
}

fn eixo(t: Tamanho, conteudo: f32, disp: f32) -> f32 {
    match t {
        Tamanho::Auto | Tamanho::Preencher => conteudo,
        Tamanho::Fixo(v) => v.max(0.0),
        Tamanho::Fracao(f) => (f * disp).max(0.0),
    }
}

impl Lc<'_> {
    fn ctx(&self, extra: Vec<(&'static str, Value)>) -> CtxDados<'_> {
        CtxDados {
            amb: self.amb,
            extra,
        }
    }

    /// Condição com valores do widget; texto vazio dá `vazia`.
    fn condicao(&self, s: &str, extra: Vec<(&'static str, Value)>, vazia: bool) -> bool {
        if s.trim().is_empty() {
            return vazia;
        }
        self.cache
            .expr(s)
            .is_some_and(|e| e.verdadeira(&self.ctx(extra)))
    }

    /// Número de uma expressão (`None` = vazia ou ausente).
    fn numero(&self, s: &str, extra: Vec<(&'static str, Value)>) -> Option<f64> {
        if s.trim().is_empty() {
            return None;
        }
        self.cache.expr(s)?.avaliar(&self.ctx(extra))?.as_f64()
    }

    fn cor_da_faixa(&self, faixas: &[FaixaCor], fracao: f32, normal: Cor) -> Cor {
        faixas
            .iter()
            .find(|f| fracao <= f.ate)
            .map_or(normal, |f| self.cor_ou(&f.cor, normal))
    }

    /// Linhas de uma lista, já filtradas e limitadas.
    fn registros(&self, l: &Lista) -> Vec<Registro> {
        let d = self.dados;
        let mut v: Vec<Registro> = match &l.fonte {
            FonteLista::Placar => d
                .placar()
                .iter()
                .map(|p| Registro::new("", "", visoes::valor_linha_placar(p)))
                .collect(),
            FonteLista::Corredores => d
                .corrida()
                .iter()
                .flat_map(|c| &c.corredores)
                .map(|c| Registro::new(&c.entidade, "", visoes::valor_corredor(c)))
                .collect(),
            FonteLista::Receitas => receitas(&d.receitas()),
            FonteLista::Construcoes => receitas(&d.construcoes()),
            FonteLista::Loja => {
                let Some(loja) = d.loja() else {
                    return Vec::new();
                };
                let inv = d.inventario("jogador");
                loja.ofertas
                    .iter()
                    .map(|o| {
                        let possui = inv
                            .iter()
                            .filter(|i| i.id == o.item)
                            .map(|i| i.quantidade)
                            .sum();
                        Registro::new(
                            &o.item,
                            &o.icone,
                            visoes::valor_oferta(o, loja.saldo, possui),
                        )
                    })
                    .collect()
            }
            FonteLista::Saves => d
                .saves()
                .iter()
                .map(|s| Registro::new(&s.id, "", visoes::valor_save(s)))
                .collect(),
            FonteLista::Armas => {
                let Some(c) = d.combate() else {
                    return Vec::new();
                };
                let inv = d.inventario("jogador");
                c.armas
                    .iter()
                    .map(|a| {
                        let item = inv.iter().find(|i| i.id == *a);
                        let empunhada = *a == c.arma;
                        let nome = if empunhada && !c.arma_nome.is_empty() {
                            c.arma_nome.clone()
                        } else {
                            item.map(|i| i.nome.clone())
                                .unwrap_or_else(|| a.replace('_', " "))
                        };
                        let valor = Value::map_from([
                            ("id", Value::Text(a.clone())),
                            ("nome", Value::Text(nome)),
                            ("empunhada", Value::Bool(empunhada)),
                        ]);
                        Registro::new(a, item.map_or("", |i| i.icone.as_str()), valor)
                    })
                    .collect()
            }
            FonteLista::Necessidades => d
                .necessidades()
                .iter()
                .map(|n| Registro::new(&n.id, "", visoes::valor_necessidade(n)))
                .collect(),
            FonteLista::Objetivos => d
                .objetivos()
                .iter()
                .map(|o| {
                    let valor = Value::map_from([
                        ("id", Value::Text(o.id.clone())),
                        ("nome", Value::Text(o.titulo.clone())),
                        ("descricao", Value::Text(o.descricao.clone())),
                        ("concluido", Value::Bool(o.concluido)),
                    ]);
                    Registro::new(&o.id, "", valor)
                })
                .collect(),
            FonteLista::Inventario(entidade) => d
                .inventario(entidade)
                .iter()
                .map(|i| {
                    let valor = Value::map_from([
                        ("id", Value::Text(i.id.clone())),
                        ("nome", Value::Text(i.nome.clone())),
                        ("descricao", Value::Text(i.descricao.clone())),
                        ("quantidade", Value::Int(i.quantidade as i64)),
                    ]);
                    Registro::new(&i.id, &i.icone, valor)
                })
                .collect(),
        };
        if !l.filtro.trim().is_empty() {
            v.retain(|r| self.condicao(&l.filtro, vec![("item", r.item.clone())], true));
        }
        if l.limite > 0 {
            v.truncate(l.limite as usize);
        }
        v
    }

    /// Ação de uma linha.
    fn acao_da_linha(&self, acao: AcaoLista, id: &str) -> Option<Comportamento> {
        let id = id.to_string();
        let loja = || self.dados.loja().map(|l| l.id).unwrap_or_default();
        let cmd = match acao {
            AcaoLista::Nenhuma => return None,
            AcaoLista::Usar => return Some(Comportamento::Item { id, usar: true }),
            AcaoLista::Fabricar => ComandoJogo::FabricarReceita(id),
            AcaoLista::Comprar => ComandoJogo::Comprar {
                loja: loja(),
                item: id,
                quantidade: 1,
            },
            AcaoLista::Vender => ComandoJogo::Vender {
                loja: loja(),
                item: id,
                quantidade: 1,
            },
            AcaoLista::Construir => ComandoJogo::Construir(id),
            AcaoLista::Empunhar => ComandoJogo::EmpunharArma(id),
            AcaoLista::Carregar => ComandoJogo::Carregar(id),
            AcaoLista::Salvar => ComandoJogo::Salvar(id),
        };
        Some(Comportamento::Acao(Acao::Jogo(cmd)))
    }

    /// Divide `linhas` de altura `ch` em páginas que cabem em `altura`.
    fn paginar(&self, chave: &str, linhas: usize, altura: f32, ch: f32, esp: f32) -> Paginas {
        let passo = (ch + esp).max(1.0);
        // folga de arredondamento: a altura medida é exatamente a das linhas
        let cabem = |h: f32| (((h + esp + 0.5) / passo).floor().max(1.0)) as usize;
        let lista = format!("{}/{chave}", self.tela);
        let todas = cabem(altura);
        if linhas <= todas {
            return Paginas {
                lista,
                atual: 0,
                total: 1,
                por_pagina: todas,
            };
        }
        let por_pagina = cabem(altura - ALTURA_RODAPE);
        let total = linhas.div_ceil(por_pagina);
        let atual = self.amb.paginas.get(&lista).copied().unwrap_or(0);
        Paginas {
            atual: atual.min(total - 1),
            lista,
            total,
            por_pagina,
        }
    }

    /// Marca a caixa da linha `linha` com a página dela.
    fn na_pagina(&self, mut c: Caixa, linha: usize, p: &Paginas) -> Caixa {
        if p.total > 1 {
            let pagina = linha / p.por_pagina;
            c.oculta = pagina != p.atual;
            c.pagina = Some((p.lista.clone(), pagina));
        }
        c
    }

    /// Botões de página e "2 / 5" na base da lista.
    fn rodape(&self, chave: &str, r: Retangulo, p: &Paginas, foco: bool, out: &mut Vec<Caixa>) {
        if p.total < 2 {
            return;
        }
        let mut e = self.tema.estilo("botao", "");
        e.tamanho_fonte *= 0.8;
        let (w, h) = (72.0, ALTURA_RODAPE - 12.0);
        let y = r.base() - h;
        let meio = r.x + r.w * 0.5;
        for (nome, rotulo, x, destino) in [
            (
                "ant",
                "<",
                meio - 80.0 - w,
                (p.atual + p.total - 1) % p.total,
            ),
            ("prox", ">", meio + 80.0, (p.atual + 1) % p.total),
        ] {
            out.push(self.caixa(
                format!("{chave}#{nome}"),
                Retangulo::new(x, y, w, h),
                4.0,
                Conteudo::Botao {
                    texto: rotulo.to_string(),
                    icone: String::new(),
                    alinhamento: AlinhamentoTexto::Centro,
                    selecionado: false,
                    desabilitado: false,
                },
                e,
                Some(Comportamento::Pagina {
                    lista: p.lista.clone(),
                    pagina: destino,
                    foco,
                }),
            ));
        }
        let texto = format!("{} / {}", p.atual + 1, p.total);
        let conteudo = self.texto_caixa(
            texto,
            e.tamanho_fonte,
            AlinhamentoTexto::Centro,
            false,
            e.cor_texto,
        );
        out.push(self.caixa(
            format!("{chave}#pagina"),
            Retangulo::new(meio - 80.0, y, 160.0, h),
            4.0,
            conteudo,
            e,
            None,
        ));
    }

    /// Texto da contagem regressiva (`None` = nada a mostrar).
    fn texto_contagem(&self, c: &ContagemRegressiva) -> Option<String> {
        let falta = self.numero(&c.valor, Vec::new())?;
        if falta > 0.0 {
            return Some(format!("{}", falta.ceil() as i64));
        }
        let passou = self.numero(&c.depois, Vec::new())?;
        (!c.texto_final.is_empty() && passou >= 0.0 && passou < c.duracao_final as f64)
            .then(|| self.render(&c.texto_final, Vec::new()))
    }

    fn cor_da_marca(&self, m: &MarcaMapa, normal: Cor) -> Cor {
        let nome = match m.tipo {
            TipoMarca::Ponto | TipoMarca::Veiculo => "texto",
            TipoMarca::Aliado => "sucesso",
            TipoMarca::Inimigo => "perigo",
            TipoMarca::Objetivo => "aviso",
            TipoMarca::Item => "primaria",
            TipoMarca::Loja => "secundaria",
        };
        self.cor_ou(&m.cor, self.cor_ou(nome, normal))
    }

    pub fn visivel(&self, w: &Widget) -> bool {
        let v = w.comum().visivel;
        if v.trim().is_empty() {
            return true;
        }
        match self.cache.expr(v) {
            Some(e) => e.verdadeira(&self.ctx(Vec::new())),
            None => true,
        }
    }

    fn estilo(&self, w: &Widget) -> EstiloResolvido {
        self.tema.estilo(w.tipo(), w.comum().estilo)
    }

    fn pad(&self, w: &Widget, e: &EstiloResolvido) -> f32 {
        let p = w.comum().preenchimento;
        if p >= 0.0 { p } else { e.preenchimento }
    }

    fn render(&self, modelo: &str, extra: Vec<(&'static str, Value)>) -> String {
        self.cache.modelo(modelo).render(&self.ctx(extra))
    }

    fn cor_ou(&self, s: &str, d: Cor) -> Cor {
        self.tema.cor(s).unwrap_or(d)
    }

    fn fonte_texto(&self, tamanho: f32, e: &EstiloResolvido) -> f32 {
        if tamanho > 0.0 {
            tamanho
        } else {
            e.tamanho_fonte
        }
    }

    fn medir_texto(
        &self,
        t: &str,
        tam: f32,
        e: &EstiloResolvido,
        quebra: Option<f32>,
    ) -> (f32, f32) {
        self.med.medir(t, tam, e.fonte, quebra.map(|q| q.max(10.0)))
    }

    /// Tamanho do widget (unidades virtuais) dado o espaço disponível; (0, 0) se invisível.
    pub fn medir(&self, w: &Widget, disp: (f32, f32)) -> (f32, f32) {
        if !self.visivel(w) {
            return (0.0, 0.0);
        }
        let c = w.comum();
        let lw = match c.largura {
            Tamanho::Fixo(v) => Some(v.max(0.0)),
            Tamanho::Fracao(f) => Some((f * disp.0).max(0.0)),
            _ => None,
        };
        let lh = match c.altura {
            Tamanho::Fixo(v) => Some(v.max(0.0)),
            Tamanho::Fracao(f) => Some((f * disp.1).max(0.0)),
            _ => None,
        };
        if let (Some(a), Some(b)) = (lw, lh) {
            return (a, b);
        }
        let (cw, ch) = self.conteudo(w, (lw.unwrap_or(disp.0), lh.unwrap_or(disp.1)));
        (eixo(c.largura, cw, disp.0), eixo(c.altura, ch, disp.1))
    }

    fn conteudo(&self, w: &Widget, disp: (f32, f32)) -> (f32, f32) {
        let e = self.estilo(w);
        let pad = self.pad(w, &e);
        let inner = ((disp.0 - 2.0 * pad).max(0.0), (disp.1 - 2.0 * pad).max(0.0));
        match w {
            Widget::Painel(p) => {
                let (mut mw, mut mh) = (0.0f32, 0.0f32);
                for f in &p.filhos {
                    let (a, b) = self.medir(f, inner);
                    let d = f.comum().deslocamento;
                    mw = mw.max(a + d.0.abs());
                    mh = mh.max(b + d.1.abs());
                }
                (mw + 2.0 * pad, mh + 2.0 * pad)
            }
            Widget::Coluna(p) | Widget::Linha(p) => {
                let vertical = matches!(w, Widget::Coluna(_));
                let (mut soma, mut maior, mut n) = (0.0f32, 0.0f32, 0usize);
                for f in &p.filhos {
                    if !self.visivel(f) {
                        continue;
                    }
                    let (a, b) = self.medir(f, inner);
                    let (main, cross) = if vertical { (b, a) } else { (a, b) };
                    soma += main;
                    maior = maior.max(cross);
                    n += 1;
                }
                let main = soma + p.espacamento * n.saturating_sub(1) as f32;
                if vertical {
                    (maior + 2.0 * pad, main + 2.0 * pad)
                } else {
                    (main + 2.0 * pad, maior + 2.0 * pad)
                }
            }
            Widget::Grade(g) => {
                let n = g.colunas.max(1) as usize;
                let cw_disp = (inner.0 - g.espacamento * (n - 1) as f32) / n as f32;
                let vis: Vec<&Widget> = g.filhos.iter().filter(|f| self.visivel(f)).collect();
                let mut cw = 0.0f32;
                let mut h = 0.0f32;
                for linha in vis.chunks(n) {
                    let mut rh = 0.0f32;
                    for f in linha {
                        let (a, b) = self.medir(f, (cw_disp, inner.1));
                        cw = cw.max(a);
                        rh = rh.max(b);
                    }
                    h += rh;
                }
                let linhas = vis.len().div_ceil(n);
                let ncols = vis.len().min(n);
                (
                    cw * ncols as f32 + g.espacamento * ncols.saturating_sub(1) as f32 + 2.0 * pad,
                    h + g.espacamento * linhas.saturating_sub(1) as f32 + 2.0 * pad,
                )
            }
            Widget::Texto(t) => {
                let tam = self.fonte_texto(t.tamanho_fonte, &e);
                let txt = self.render(&t.texto, Vec::new());
                let q = t.quebrar.then_some(inner.0);
                let (a, b) = self.medir_texto(&txt, tam, &e, q);
                (a + 2.0 * pad, b + 2.0 * pad)
            }
            Widget::Botao(b) => {
                let txt = self.render(&b.texto, Vec::new());
                let (a, h) = self.medir_texto(&txt, e.tamanho_fonte, &e, None);
                let icone = if b.icone.is_empty() {
                    0.0
                } else {
                    h + pad * 0.5
                };
                (a + icone + 2.0 * pad, (h + 2.0 * pad).max(e.altura_minima))
            }
            Widget::Barra(_) => (420.0, 30.0),
            Widget::Imagem(_) => (128.0, 128.0),
            Widget::Lista(l) => {
                let n = self.registros(l).len();
                if n == 0 && l.vazio.is_empty() {
                    return (0.0, 0.0);
                }
                let n = n.max(1) as f32;
                let h = l.altura_linha * n + l.espacamento * (n - 1.0);
                (640.0, h.min(disp.1.max(l.altura_linha)))
            }
            Widget::Minimapa(_) => match self.dados.minimapa() {
                Some(_) => (260.0, 260.0),
                None => (0.0, 0.0),
            },
            Widget::IconeItem(_) => (96.0, 96.0),
            Widget::Mira(m) => {
                let lado = match m.forma {
                    FormaMira::Cruz => 2.0 * (m.abertura + m.comprimento),
                    FormaMira::Ponto => 2.0 * m.espessura,
                    FormaMira::Circulo => 2.0 * m.abertura,
                };
                (lado, lado)
            }
            Widget::ContagemRegressiva(c) => match self.texto_contagem(c) {
                Some(t) => {
                    let (a, b) = self.medir_texto(&t, e.tamanho_fonte, &e, None);
                    (a + 2.0 * pad, b + 2.0 * pad)
                }
                None => (0.0, 0.0),
            },
            Widget::Slider(_)
            | Widget::Alternador(_)
            | Widget::Seletor(_)
            | Widget::SeletorDeControle(_) => (
                720.0,
                e.altura_minima.max(e.tamanho_fonte * 1.25 + 2.0 * pad),
            ),
            Widget::ListaItens(l) => {
                let n = self.dados.inventario(&l.entidade).len();
                let cols = l.colunas.max(1) as usize;
                let linhas = n.div_ceil(cols).max(1);
                let (cw, ch) = l.tamanho_celula;
                (
                    cw * cols as f32 + l.espacamento * (cols - 1) as f32,
                    (ch * linhas as f32 + l.espacamento * (linhas - 1) as f32).min(disp.1.max(ch)),
                )
            }
            Widget::CaixaDeDialogo(d) => {
                let Some(g) = self.dados.dialogo() else {
                    return (0.0, 0.0);
                };
                let largura = disp.0.clamp(200.0, 1400.0);
                let tw = self.largura_texto_dialogo(d, &g, largura, pad);
                let mut h = pad;
                if d.mostrar_falante && !g.falante.is_empty() {
                    h += e.tamanho_fonte * 1.25 + 8.0;
                }
                h += self.medir_texto(&g.texto, e.tamanho_fonte, &e, Some(tw)).1 + 16.0;
                let nops = g.opcoes.len().max(1);
                h += nops as f32 * (e.altura_minima + 8.0);
                (largura, h + pad)
            }
            Widget::IndicadorDeInteracao(i) => {
                let Some(it) = self.dados.interacao() else {
                    return (0.0, 0.0);
                };
                let txt = self.texto_interacao(i, &it);
                let (a, b) = self.medir_texto(&txt, e.tamanho_fonte, &e, None);
                (a + 2.0 * pad, b + 2.0 * pad)
            }
            Widget::ObjetivoAtual(o) => {
                let linhas = self.linhas_objetivo(o, &e);
                if linhas.is_empty() {
                    return (0.0, 0.0);
                }
                let mut mw = 360.0f32.min(inner.0);
                let mut h = 0.0;
                let quebra = inner.0.min(760.0);
                for (t, tam, _) in &linhas {
                    let (a, b) = self.medir_texto(t, *tam, &e, Some(quebra));
                    mw = mw.max(a);
                    h += b + 4.0;
                }
                (mw + 2.0 * pad, h + 2.0 * pad)
            }
            Widget::Espaco(_) => (0.0, 0.0),
        }
    }

    fn largura_texto_dialogo(
        &self,
        d: &CaixaDeDialogo,
        g: &crate::data::Dialogo,
        largura: f32,
        pad: f32,
    ) -> f32 {
        let retrato = if d.mostrar_retrato && !g.retrato.is_empty() {
            180.0 + pad
        } else {
            0.0
        };
        (largura - 2.0 * pad - retrato).max(50.0)
    }

    fn texto_interacao(&self, i: &IndicadorDeInteracao, it: &crate::data::Interacao) -> String {
        let acao = if it.acao.is_empty() {
            &i.acao
        } else {
            &it.acao
        };
        let binding = self
            .dados
            .binding(acao, 0)
            .unwrap_or_else(|| acao.to_string());
        self.render(
            &i.formato,
            vec![
                ("binding", Value::Text(binding)),
                ("texto", Value::Text(it.texto.clone())),
            ],
        )
    }

    /// Linhas do objetivo: (texto, tamanho, cor).
    fn linhas_objetivo(&self, o: &ObjetivoAtual, e: &EstiloResolvido) -> Vec<(String, f32, Cor)> {
        let mut out = Vec::new();
        let atual = self.dados.objetivo_atual();
        if atual.is_none() && !o.mostrar_lista {
            return out;
        }
        let suave = self.tema.cor("texto_suave").unwrap_or(e.cor_texto);
        if !o.titulo.is_empty() {
            out.push((
                self.render(&o.titulo, Vec::new()).to_uppercase(),
                e.tamanho_fonte * 0.75,
                e.cor_destaque,
            ));
        }
        if let Some(a) = &atual {
            let mut t = a.titulo.clone();
            if o.mostrar_progresso
                && let Some((x, y)) = a.progresso
            {
                t.push_str(&format!(" ({}/{})", x.round() as i64, y.round() as i64));
            }
            out.push((t, e.tamanho_fonte, e.cor_texto));
            if !a.descricao.is_empty() {
                out.push((a.descricao.clone(), e.tamanho_fonte * 0.8, suave));
            }
        }
        if o.mostrar_lista {
            for ob in self.dados.objetivos() {
                if atual.as_ref().is_some_and(|a| a.id == ob.id) {
                    continue;
                }
                let texto = if ob.concluido {
                    format!("• {} (feito)", ob.titulo)
                } else {
                    format!("• {}", ob.titulo)
                };
                out.push((
                    texto,
                    e.tamanho_fonte * 0.8,
                    if ob.concluido { suave } else { e.cor_texto },
                ));
            }
        }
        out
    }

    fn px(&self, r: Retangulo) -> Retangulo {
        let x0 = (r.x * self.s).round();
        let y0 = (r.y * self.s).round();
        let x1 = ((r.x + r.w) * self.s).round();
        let y1 = ((r.y + r.h) * self.s).round();
        Retangulo::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    fn caixa(
        &self,
        chave: String,
        r: Retangulo,
        pad: f32,
        conteudo: Conteudo,
        estilo: EstiloResolvido,
        comportamento: Option<Comportamento>,
    ) -> Caixa {
        Caixa {
            chave,
            rect: self.px(r),
            rect_virtual: r,
            interno: self.px(r.encolher(pad)),
            conteudo,
            estilo,
            comportamento,
            oculta: false,
            pagina: None,
        }
    }

    fn texto_caixa(
        &self,
        texto: String,
        tam: f32,
        al: AlinhamentoTexto,
        quebrar: bool,
        cor: Cor,
    ) -> Conteudo {
        Conteudo::Texto {
            texto,
            tamanho: tam * self.s,
            alinhamento: al,
            quebrar,
            cor,
        }
    }

    /// Posiciona um filho pela âncora dentro da área.
    pub fn colocar_ancorado(
        &self,
        w: &Widget,
        area: Retangulo,
        caminho: &str,
        out: &mut Vec<Caixa>,
    ) {
        if !self.visivel(w) {
            return;
        }
        let c = w.comum();
        let (mw, mh) = self.medir(w, (area.w, area.h));
        let ww = if c.largura == Tamanho::Preencher {
            area.w
        } else {
            mw
        };
        let hh = if c.altura == Tamanho::Preencher {
            area.h
        } else {
            mh
        };
        let (fx, fy) = c.ancora.fracao();
        let x = area.x + (area.w - ww) * fx + c.deslocamento.0;
        let y = area.y + (area.h - hh) * fy + c.deslocamento.1;
        self.colocar(w, Retangulo::new(x, y, ww, hh), caminho, out);
    }

    /// Gera as caixas do widget no retângulo (unidades virtuais).
    pub fn colocar(&self, w: &Widget, r: Retangulo, caminho: &str, out: &mut Vec<Caixa>) {
        if !self.visivel(w) {
            return;
        }
        let c = w.comum();
        let chave = if c.id.is_empty() {
            format!("{}/{}", self.tela, caminho)
        } else {
            c.id.to_string()
        };
        let e = self.estilo(w);
        let pad = self.pad(w, &e);
        match w {
            Widget::Painel(p) => {
                let fundo = self.cor_ou(&p.fundo, e.cor_fundo);
                if !fundo.invisivel() || (e.borda > 0.0 && !e.cor_borda.invisivel()) {
                    out.push(self.caixa(chave, r, pad, Conteudo::Fundo { cor: fundo }, e, None));
                }
                let inner = r.encolher(pad);
                for (i, f) in p.filhos.iter().enumerate() {
                    self.colocar_ancorado(f, inner, &format!("{caminho}.{i}"), out);
                }
            }
            Widget::Coluna(p) | Widget::Linha(p) => {
                let fundo = self.cor_ou(&p.fundo, e.cor_fundo);
                if !fundo.invisivel() {
                    out.push(self.caixa(chave, r, pad, Conteudo::Fundo { cor: fundo }, e, None));
                }
                self.pilha(
                    p,
                    matches!(w, Widget::Coluna(_)),
                    r.encolher(pad),
                    caminho,
                    out,
                );
            }
            Widget::Grade(g) => {
                let inner = r.encolher(pad);
                let n = g.colunas.max(1) as usize;
                let cw = ((inner.w - g.espacamento * (n - 1) as f32) / n as f32).max(0.0);
                let vis: Vec<(usize, &Widget)> = g
                    .filhos
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| self.visivel(f))
                    .collect();
                let mut y = inner.y;
                for linha in vis.chunks(n) {
                    let rh = linha
                        .iter()
                        .map(|(_, f)| self.medir(f, (cw, inner.h)).1)
                        .fold(0.0f32, f32::max);
                    for (k, (i, f)) in linha.iter().enumerate() {
                        let x = inner.x + k as f32 * (cw + g.espacamento);
                        let (mw, mh) = self.medir(f, (cw, rh));
                        let fc = f.comum();
                        let ww = if fc.largura == Tamanho::Auto || fc.largura == Tamanho::Preencher
                        {
                            cw
                        } else {
                            mw
                        };
                        let hh = if fc.altura == Tamanho::Preencher {
                            rh
                        } else {
                            mh
                        };
                        self.colocar(
                            f,
                            Retangulo::new(x, y, ww, hh),
                            &format!("{caminho}.{i}"),
                            out,
                        );
                    }
                    y += rh + g.espacamento;
                }
            }
            Widget::Texto(t) => {
                let tam = self.fonte_texto(t.tamanho_fonte, &e);
                let txt = self.render(&t.texto, Vec::new());
                let cor = self.cor_ou(&t.cor, e.cor_texto);
                if !e.cor_fundo.invisivel() {
                    out.push(self.caixa(
                        format!("{chave}#fundo"),
                        r,
                        pad,
                        Conteudo::Fundo { cor: e.cor_fundo },
                        e,
                        None,
                    ));
                }
                let conteudo = self.texto_caixa(txt, tam, t.alinhamento, t.quebrar, cor);
                out.push(self.caixa(chave, r, pad, conteudo, e, None));
            }
            Widget::Botao(b) => {
                let txt = self.render(&b.texto, Vec::new());
                let habilitado = self.condicao(&b.habilitado, Vec::new(), true);
                out.push(self.caixa(
                    chave,
                    r,
                    pad,
                    Conteudo::Botao {
                        texto: txt,
                        icone: b.icone.clone(),
                        alinhamento: AlinhamentoTexto::Centro,
                        selecionado: self.condicao(&b.selecionado, Vec::new(), false),
                        desabilitado: !habilitado,
                    },
                    e,
                    habilitado.then(|| Comportamento::Acao(b.acao.clone())),
                ));
            }
            Widget::Barra(b) => {
                let v = self.numero(&b.valor, Vec::new()).unwrap_or(0.0);
                // sem o máximo no jogo (`var.vida_max` não definida), vale 100
                let m = self.numero(&b.maximo, Vec::new()).unwrap_or(100.0);
                let fracao = if m > 0.0 {
                    (v / m).clamp(0.0, 1.0) as f32
                } else {
                    0.0
                };
                let cor_normal = self.cor_ou(&b.cor, e.cor_destaque);
                let cor = if !b.faixas.is_empty() {
                    self.cor_da_faixa(&b.faixas, fracao, cor_normal)
                } else if fracao < b.limiar_baixo && !b.cor_baixa.is_empty() {
                    self.cor_ou(&b.cor_baixa, cor_normal)
                } else {
                    cor_normal
                };
                let texto = self.render(
                    &b.texto,
                    vec![("valor", Value::Float(v)), ("maximo", Value::Float(m))],
                );
                out.push(self.caixa(
                    chave,
                    r,
                    pad,
                    Conteudo::Barra { fracao, texto, cor },
                    e,
                    None,
                ));
            }
            Widget::Imagem(i) => {
                let cor = self.cor_ou(&i.cor, Cor::BRANCO);
                out.push(self.caixa(
                    chave,
                    r,
                    pad,
                    Conteudo::Imagem {
                        caminho: i.caminho.clone(),
                        cor,
                        ajuste: i.ajuste,
                    },
                    e,
                    None,
                ));
            }
            Widget::Slider(sl) => {
                let valor = match &sl.ligacao {
                    LigacaoNumero::Volume(cn) => self.dados.volume(*cn),
                    LigacaoNumero::Variavel(n) => self
                        .dados
                        .variavel(n)
                        .and_then(|v| v.as_f64())
                        .map_or(sl.minimo, |v| v as f32),
                    LigacaoNumero::EscalaResolucao => self.dados.escala_resolucao(),
                    LigacaoNumero::Sensibilidade => self.dados.sensibilidade(),
                    LigacaoNumero::Nenhuma => sl.minimo,
                };
                let faixa = (sl.maximo - sl.minimo).max(1e-6);
                let fracao = ((valor - sl.minimo) / faixa).clamp(0.0, 1.0);
                let texto_valor = if sl.porcentagem && sl.ligacao == LigacaoNumero::EscalaResolucao
                {
                    // a escala já é uma fração da resolução da janela
                    format!("{}%", (valor * 100.0).round() as i64)
                } else if sl.porcentagem {
                    format!("{}%", (fracao * 100.0).round() as i64)
                } else {
                    // casas decimais do passo, com vírgula
                    let casas = if sl.passo >= 1.0 {
                        0
                    } else {
                        ((-sl.passo.log10()).ceil().max(0.0) as usize).min(3)
                    };
                    format!("{valor:.casas$}").replace('.', ",")
                };
                out.push(self.caixa(
                    chave,
                    r,
                    pad,
                    Conteudo::Slider {
                        rotulo: self.render(&sl.rotulo, Vec::new()),
                        fracao,
                        texto_valor,
                    },
                    e,
                    Some(Comportamento::Slider {
                        ligacao: sl.ligacao.clone(),
                        minimo: sl.minimo,
                        maximo: sl.maximo,
                        passo: sl.passo,
                        valor,
                    }),
                ));
            }
            Widget::Alternador(a) => {
                let ligado = match a.ligacao {
                    LigacaoBool::Variavel => {
                        self.dados.variavel(&a.variavel).is_some_and(|v| v.truthy())
                    }
                    LigacaoBool::TelaCheia => self.dados.tela_cheia(),
                    LigacaoBool::SincroniaVertical => self.dados.sincronia_vertical(),
                    LigacaoBool::InverterY => self.dados.inverter_y(),
                };
                let texto = if ligado {
                    &a.texto_ligado
                } else {
                    &a.texto_desligado
                };
                out.push(self.caixa(
                    chave,
                    r,
                    pad,
                    Conteudo::Alternador {
                        rotulo: self.render(&a.rotulo, Vec::new()),
                        ligado,
                        texto: texto.clone(),
                    },
                    e,
                    Some(Comportamento::Alternador {
                        ligacao: a.ligacao,
                        variavel: a.variavel.clone(),
                        ligado,
                    }),
                ));
            }
            Widget::Seletor(sel) => {
                let placas = if sel.ligacao == LigacaoTexto::PlacaVideo {
                    self.dados.placas_video()
                } else {
                    Vec::new()
                };
                let opcoes = match &sel.ligacao {
                    // a opção vazia deixa a escolha com a engine
                    LigacaoTexto::PlacaVideo => std::iter::once(String::new())
                        .chain(placas.iter().map(|p| p.id.clone()))
                        .collect(),
                    LigacaoTexto::Qualidade if sel.opcoes.is_empty() => self.dados.qualidades(),
                    _ => sel.opcoes.clone(),
                };
                let atual_txt = match &sel.ligacao {
                    LigacaoTexto::Qualidade => Some(self.dados.qualidade()),
                    LigacaoTexto::PlacaVideo => Some(self.dados.placa_video()),
                    LigacaoTexto::Variavel(n) => self.dados.variavel(n).map(|v| expr::texto_de(&v)),
                    LigacaoTexto::Opcao(n) => self.dados.opcao(n),
                    LigacaoTexto::Nenhuma => None,
                };
                let atual = atual_txt
                    .as_ref()
                    .and_then(|t| opcoes.iter().position(|o| o == t))
                    .unwrap_or(0);
                let valor = if sel.ligacao == LigacaoTexto::PlacaVideo {
                    match atual.checked_sub(1).and_then(|i| placas.get(i)) {
                        Some(p) if !p.nome.is_empty() => p.nome.clone(),
                        Some(p) => p.id.clone(),
                        None => "Automática".to_string(),
                    }
                } else {
                    opcoes.get(atual).cloned().unwrap_or_default()
                };
                out.push(self.caixa(
                    chave,
                    r,
                    pad,
                    Conteudo::Seletor {
                        rotulo: self.render(&sel.rotulo, Vec::new()),
                        valor,
                    },
                    e,
                    Some(Comportamento::Seletor {
                        ligacao: sel.ligacao.clone(),
                        opcoes,
                        atual,
                    }),
                ));
            }
            Widget::SeletorDeControle(sc) => {
                let ctl = self.dados.controles();
                let capturando = ctl
                    .and_then(|k| k.capturando())
                    .is_some_and(|(a, i)| a == sc.acao && i == sc.indice);
                let conflito = ctl.and_then(|k| {
                    k.conflitos(&sc.acao, sc.indice)
                        .first()
                        .map(|cf| format!("também usado por \"{}\"", cf.acao))
                });
                let binding = self
                    .dados
                    .binding(&sc.acao, sc.indice)
                    .unwrap_or_else(|| "—".to_string());
                let rotulo = if sc.rotulo.is_empty() {
                    sc.acao.clone()
                } else {
                    self.render(&sc.rotulo, Vec::new())
                };
                out.push(self.caixa(
                    chave,
                    r,
                    pad,
                    Conteudo::Controle {
                        rotulo,
                        binding,
                        capturando,
                        conflito,
                    },
                    e,
                    Some(Comportamento::Controle {
                        acao: sc.acao.clone(),
                        indice: sc.indice,
                    }),
                ));
            }
            Widget::ListaItens(l) => {
                let itens = self.dados.inventario(&l.entidade);
                let cols = l.colunas.max(1) as usize;
                let (mut cw, ch) = l.tamanho_celula;
                if cols == 1 {
                    cw = r.w;
                }
                if itens.is_empty() {
                    let cor = self.tema.cor("texto_suave").unwrap_or(e.cor_texto);
                    let conteudo = self.texto_caixa(
                        l.vazio.clone(),
                        e.tamanho_fonte,
                        AlinhamentoTexto::Esquerda,
                        false,
                        cor,
                    );
                    out.push(self.caixa(
                        format!("{chave}#vazio"),
                        Retangulo::new(r.x, r.y, r.w, ch),
                        e.preenchimento,
                        conteudo,
                        e,
                        None,
                    ));
                }
                let pag = self.paginar(&chave, itens.len().div_ceil(cols), r.h, ch, l.espacamento);
                for (i, it) in itens.iter().enumerate() {
                    let col = i % cols;
                    let lin = i / cols;
                    let rc = Retangulo::new(
                        r.x + col as f32 * (cw + l.espacamento),
                        self.y_da_linha(r.y, lin, &pag, ch + l.espacamento),
                        cw,
                        ch,
                    );
                    let k = if itens[..i].iter().any(|o| o.id == it.id) {
                        format!("{chave}#{}#{i}", it.id)
                    } else {
                        format!("{chave}#{}", it.id)
                    };
                    let cx = self.caixa(
                        k,
                        rc,
                        e.preenchimento,
                        Conteudo::Item {
                            nome: it.nome.clone(),
                            quantidade: it.quantidade,
                            icone: it.icone.clone(),
                            mostrar_quantidade: l.mostrar_quantidade,
                        },
                        e,
                        Some(Comportamento::Item {
                            id: it.id.clone(),
                            usar: l.acao_item == AcaoItem::Usar,
                        }),
                    );
                    out.push(self.na_pagina(cx, lin, &pag));
                }
                self.rodape(&chave, r, &pag, false, out);
            }
            Widget::Lista(l) => self.lista(l, r, chave, e, out),
            Widget::Minimapa(m) => {
                let Some(mapa) = self.dados.minimapa() else {
                    return;
                };
                let marcas = mapa
                    .marcas
                    .iter()
                    .filter_map(|marca| {
                        let (x, y) = mapa.projetar(marca.posicao, m.girar);
                        let longe = if m.redondo {
                            x.hypot(y)
                        } else {
                            x.abs().max(y.abs())
                        };
                        if longe.is_nan() || (longe > 1.0 && marca.tipo != TipoMarca::Objetivo) {
                            return None;
                        }
                        let k = 1.0 / longe.max(1.0);
                        Some(MarcaTela {
                            pos: (x * k, y * k),
                            tipo: marca.tipo,
                            cor: self.cor_da_marca(marca, e.cor_texto),
                        })
                    })
                    .collect();
                let conteudo = Conteudo::Minimapa {
                    redondo: m.redondo,
                    // a guinada cresce no sentido anti-horário
                    seta: if m.girar { 0.0 } else { -mapa.guinada },
                    tamanho_marca: m.tamanho_marca * self.s,
                    marcas,
                };
                out.push(self.caixa(chave, r, pad, conteudo, e, None));
            }
            Widget::IconeItem(ic) => {
                let id = self.render(&ic.item, Vec::new());
                let item = self
                    .dados
                    .inventario(&ic.entidade)
                    .into_iter()
                    .find(|i| i.id == id);
                let nome = match &item {
                    Some(i) => i.nome.clone(),
                    None if ic.nome.is_empty() => id,
                    None => self.render(&ic.nome, Vec::new()),
                };
                let icone = if ic.icone.is_empty() {
                    item.as_ref().map(|i| i.icone.clone()).unwrap_or_default()
                } else {
                    ic.icone.clone()
                };
                let conteudo = Conteudo::Icone {
                    nome,
                    icone,
                    quantidade: item
                        .map(|i| i.quantidade)
                        .filter(|q| ic.mostrar_quantidade && *q > 1),
                };
                out.push(self.caixa(chave, r, pad, conteudo, e, None));
            }
            Widget::Mira(m) => {
                let conteudo = Conteudo::Mira {
                    forma: m.forma,
                    cor: self.cor_ou(&m.cor, e.cor_destaque),
                    abertura: m.abertura * self.s,
                    comprimento: m.comprimento * self.s,
                    espessura: m.espessura * self.s,
                };
                out.push(self.caixa(chave, r, pad, conteudo, e, None));
            }
            Widget::ContagemRegressiva(c) => {
                let Some(t) = self.texto_contagem(c) else {
                    return;
                };
                let conteudo = self.texto_caixa(
                    t,
                    e.tamanho_fonte,
                    AlinhamentoTexto::Centro,
                    false,
                    e.cor_texto,
                );
                out.push(self.caixa(chave, r, pad, conteudo, e, None));
            }
            Widget::CaixaDeDialogo(d) => {
                let Some(g) = self.dados.dialogo() else {
                    return;
                };
                out.push(self.caixa(
                    chave.clone(),
                    r,
                    pad,
                    Conteudo::Fundo { cor: e.cor_fundo },
                    e,
                    None,
                ));
                let inner = r.encolher(pad);
                let tw = self.largura_texto_dialogo(d, &g, r.w, pad);
                let mut x = inner.x;
                let mut y = inner.y;
                if d.mostrar_retrato && !g.retrato.is_empty() {
                    out.push(self.caixa(
                        format!("{chave}#retrato"),
                        Retangulo::new(inner.x, inner.y, 180.0, 180.0),
                        0.0,
                        Conteudo::Imagem {
                            caminho: g.retrato.clone(),
                            cor: Cor::BRANCO,
                            ajuste: Ajuste::Conter,
                        },
                        e,
                        None,
                    ));
                    x += 180.0 + pad;
                }
                if d.mostrar_falante && !g.falante.is_empty() {
                    let h = e.tamanho_fonte * 1.25;
                    let conteudo = self.texto_caixa(
                        g.falante.clone(),
                        e.tamanho_fonte,
                        AlinhamentoTexto::Esquerda,
                        false,
                        e.cor_destaque,
                    );
                    out.push(self.caixa(
                        format!("{chave}#falante"),
                        Retangulo::new(x, y, tw, h),
                        0.0,
                        conteudo,
                        e,
                        None,
                    ));
                    y += h + 8.0;
                }
                let th = self.medir_texto(&g.texto, e.tamanho_fonte, &e, Some(tw)).1;
                let conteudo = self.texto_caixa(
                    g.texto.clone(),
                    e.tamanho_fonte,
                    AlinhamentoTexto::Esquerda,
                    true,
                    e.cor_texto,
                );
                out.push(self.caixa(
                    format!("{chave}#texto"),
                    Retangulo::new(x, y, tw, th),
                    0.0,
                    conteudo,
                    e,
                    None,
                ));
                y += th + 16.0;
                let opcoes = if g.opcoes.is_empty() {
                    vec!["Continuar".to_string()]
                } else {
                    g.opcoes.clone()
                };
                let eb = self.tema.estilo("botao", "");
                for (i, op) in opcoes.iter().enumerate() {
                    let rc = Retangulo::new(x, y, tw, e.altura_minima);
                    let rotulo = if opcoes.len() > 1 {
                        format!("{}. {op}", i + 1)
                    } else {
                        op.clone()
                    };
                    let mut est = eb;
                    est.tamanho_fonte = e.tamanho_fonte * 0.9;
                    // a margem do botão comum não pode comer a altura da opção: o texto encolheria para caber
                    let folga = ((e.altura_minima - est.tamanho_fonte * 1.3) * 0.5).max(0.0);
                    out.push(self.caixa(
                        format!("{chave}#op{i}"),
                        rc,
                        eb.preenchimento.min(folga),
                        Conteudo::Botao {
                            texto: rotulo,
                            icone: String::new(),
                            alinhamento: AlinhamentoTexto::Esquerda,
                            selecionado: false,
                            desabilitado: false,
                        },
                        est,
                        Some(Comportamento::OpcaoDialogo(i)),
                    ));
                    y += e.altura_minima + 8.0;
                }
            }
            Widget::IndicadorDeInteracao(i) => {
                let Some(it) = self.dados.interacao() else {
                    return;
                };
                let txt = self.texto_interacao(i, &it);
                out.push(self.caixa(
                    format!("{chave}#fundo"),
                    r,
                    pad,
                    Conteudo::Fundo { cor: e.cor_fundo },
                    e,
                    None,
                ));
                let conteudo = self.texto_caixa(
                    txt,
                    e.tamanho_fonte,
                    AlinhamentoTexto::Centro,
                    false,
                    e.cor_texto,
                );
                out.push(self.caixa(chave, r, pad, conteudo, e, None));
            }
            Widget::ObjetivoAtual(o) => {
                let linhas = self.linhas_objetivo(o, &e);
                if linhas.is_empty() {
                    return;
                }
                out.push(self.caixa(
                    format!("{chave}#fundo"),
                    r,
                    pad,
                    Conteudo::Fundo { cor: e.cor_fundo },
                    e,
                    None,
                ));
                let inner = r.encolher(pad);
                let mut y = inner.y;
                for (k, (t, tam, cor)) in linhas.into_iter().enumerate() {
                    let h = self.medir_texto(&t, tam, &e, Some(inner.w)).1;
                    let conteudo = self.texto_caixa(t, tam, AlinhamentoTexto::Esquerda, true, cor);
                    out.push(self.caixa(
                        format!("{chave}#{k}"),
                        Retangulo::new(inner.x, y, inner.w, h),
                        0.0,
                        conteudo,
                        e,
                        None,
                    ));
                    y += h + 4.0;
                }
            }
            Widget::Espaco(_) => {}
        }
    }

    /// Topo da linha `lin`: as das outras páginas continuam a coluna para cima e para baixo da
    /// área visível, na ordem em que o foco as percorre.
    fn y_da_linha(&self, topo: f32, lin: usize, p: &Paginas, passo: f32) -> f32 {
        topo + (lin as f32 - (p.atual * p.por_pagina) as f32) * passo
    }

    fn lista(
        &self,
        l: &Lista,
        r: Retangulo,
        chave: String,
        e: EstiloResolvido,
        out: &mut Vec<Caixa>,
    ) {
        let regs = self.registros(l);
        if regs.is_empty() {
            if !l.vazio.is_empty() {
                let cor = self.tema.cor("texto_suave").unwrap_or(e.cor_texto);
                let conteudo = self.texto_caixa(
                    self.render(&l.vazio, Vec::new()),
                    e.tamanho_fonte,
                    AlinhamentoTexto::Esquerda,
                    false,
                    cor,
                );
                out.push(self.caixa(
                    format!("{chave}#vazio"),
                    Retangulo::new(r.x, r.y, r.w, l.altura_linha),
                    e.preenchimento,
                    conteudo,
                    e,
                    None,
                ));
            }
            return;
        }
        let pag = self.paginar(&chave, regs.len(), r.h, l.altura_linha, l.espacamento);
        let mut usadas = BTreeSet::new();
        for (i, reg) in regs.iter().enumerate() {
            let item = || vec![("item", reg.item.clone())];
            let mut k = format!("{chave}#{}", reg.id);
            if reg.id.is_empty() || !usadas.insert(reg.id.clone()) {
                k = format!("{k}#{i}");
            }
            let apagada = !self.condicao(&l.habilitado, item(), true);
            let barra = self.numero(&l.barra, item()).map(|f| {
                let f = f.clamp(0.0, 1.0) as f32;
                (f, self.cor_da_faixa(&l.faixas, f, e.cor_destaque))
            });
            let titulo = self.render(&l.titulo, item());
            let icone = l.icones.then(|| {
                let nome = reg.item.get_str("nome", &titulo).to_string();
                (nome, reg.icone.clone())
            });
            let conteudo = Conteudo::Linha {
                detalhe: self.render(&l.detalhe, item()),
                direita: self.render(&l.direita, item()),
                destaque: self.condicao(&l.destaque, item(), false),
                titulo,
                barra,
                icone,
                apagada,
            };
            // a linha apagada continua focável (para ler o motivo), mas não faz nada
            let comportamento = self.acao_da_linha(l.acao, &reg.id).map(|c| {
                if apagada {
                    Comportamento::Acao(Acao::Nenhuma)
                } else {
                    c
                }
            });
            let passo = l.altura_linha + l.espacamento;
            let rl = Retangulo::new(
                r.x,
                self.y_da_linha(r.y, i, &pag, passo),
                r.w,
                l.altura_linha,
            );
            let cx = self.caixa(k, rl, e.preenchimento, conteudo, e, comportamento);
            out.push(self.na_pagina(cx, i, &pag));
        }
        self.rodape(&chave, r, &pag, l.acao == AcaoLista::Nenhuma, out);
    }

    fn pilha(
        &self,
        p: &Pilha,
        vertical: bool,
        inner: Retangulo,
        caminho: &str,
        out: &mut Vec<Caixa>,
    ) {
        let vis: Vec<(usize, &Widget)> = p
            .filhos
            .iter()
            .enumerate()
            .filter(|(_, f)| self.visivel(f))
            .collect();
        if vis.is_empty() {
            return;
        }
        let (main_disp, cross_disp) = if vertical {
            (inner.h, inner.w)
        } else {
            (inner.w, inner.h)
        };
        let medidas: Vec<(f32, f32, bool)> = vis
            .iter()
            .map(|(_, f)| {
                let (a, b) = self.medir(f, (inner.w, inner.h));
                let c = f.comum();
                let flex = if vertical {
                    c.altura == Tamanho::Preencher
                } else {
                    c.largura == Tamanho::Preencher
                };
                if vertical { (b, a, flex) } else { (a, b, flex) }
            })
            .collect();
        let n = vis.len();
        let nflex = medidas.iter().filter(|m| m.2).count();
        let fixo: f32 = medidas.iter().filter(|m| !m.2).map(|m| m.0).sum::<f32>()
            + p.espacamento * (n - 1) as f32;
        let sobra = (main_disp - fixo).max(0.0);
        let flex = if nflex > 0 { sobra / nflex as f32 } else { 0.0 };
        let (mut pos, gap) = if nflex == 0 {
            match p.justificar {
                Alinhamento::Inicio => (0.0, p.espacamento),
                Alinhamento::Centro => (sobra * 0.5, p.espacamento),
                Alinhamento::Fim => (sobra, p.espacamento),
                Alinhamento::Esticar => (
                    0.0,
                    if n > 1 {
                        p.espacamento + sobra / (n - 1) as f32
                    } else {
                        p.espacamento
                    },
                ),
            }
        } else {
            (0.0, p.espacamento)
        };
        for ((i, f), (main_m, cross_m, eh_flex)) in vis.iter().zip(medidas) {
            let c = f.comum();
            let main = if eh_flex { flex } else { main_m };
            let cross_t = if vertical { c.largura } else { c.altura };
            let cross = match cross_t {
                Tamanho::Preencher => cross_disp,
                Tamanho::Auto if p.alinhamento == Alinhamento::Esticar => cross_disp,
                _ => cross_m,
            };
            let off = match p.alinhamento {
                Alinhamento::Inicio | Alinhamento::Esticar => 0.0,
                Alinhamento::Centro => (cross_disp - cross) * 0.5,
                Alinhamento::Fim => cross_disp - cross,
            };
            let (dx, dy) = c.deslocamento;
            let r = if vertical {
                Retangulo::new(inner.x + off + dx, inner.y + pos + dy, cross, main)
            } else {
                Retangulo::new(inner.x + pos + dx, inner.y + off + dy, main, cross)
            };
            self.colocar(f, r, &format!("{caminho}.{i}"), out);
            pos += main + gap;
        }
    }
}

fn receitas(l: &[crate::visoes::ReceitaUi]) -> Vec<Registro> {
    l.iter()
        .map(|r| Registro::new(&r.id, &r.icone, visoes::valor_receita(r)))
        .collect()
}

/// Layout de uma tela no tamanho dado.
pub(crate) fn layout_tela(
    tela: &Tela,
    tamanho: (u32, u32),
    med: &dyn MedidorTexto,
    cache: &CacheExpr,
    amb: Ambiente<'_>,
) -> LayoutTela {
    let tema = amb.tema;
    let s = escala_para(tamanho);
    let vw = tamanho.0 as f32 / s;
    let vh = tamanho.1 as f32 / s;
    let area = if tela.area_segura {
        let m = tema.area_segura();
        Retangulo::new(vw * m, vh * m, vw * (1.0 - 2.0 * m), vh * (1.0 - 2.0 * m))
    } else {
        Retangulo::new(0.0, 0.0, vw, vh)
    };
    let lc = Lc {
        tema,
        dados: amb.dados,
        med,
        cache,
        amb,
        tela: &tela.id,
        s,
    };
    let mut caixas = Vec::new();
    lc.colocar_ancorado(&tela.raiz, area, "0", &mut caixas);
    let focaveis = caixas
        .iter()
        .enumerate()
        .filter(|(_, c)| c.comportamento.is_some())
        .map(|(i, _)| i)
        .collect();
    LayoutTela {
        id: tela.id.clone(),
        tipo: tela.tipo,
        fundo: tema.cor(&tela.fundo),
        caixas,
        focaveis,
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::data::UiDadosMemoria;
    use crate::text::MedidorAproximado;
    use crate::visoes::{CombateUi, CorridaUi, LinhaPlacar, MinimapaUi, NecessidadeUi};

    fn layout(
        raiz: Widget,
        dados: &UiDadosMemoria,
        paginas: &BTreeMap<String, usize>,
    ) -> LayoutTela {
        let tela = Tela {
            id: "t".into(),
            area_segura: false,
            iniciais: BTreeMap::from([("aba".to_string(), Value::Text("um".into()))]),
            raiz,
            ..Tela::default()
        };
        let telas = BTreeMap::from([("t".to_string(), ("doc".to_string(), 0))]);
        let locais = BTreeMap::new();
        let tema = TemaResolvido::padrao();
        layout_tela(
            &tela,
            (1920, 1080),
            &MedidorAproximado,
            &CacheExpr::default(),
            Ambiente {
                dados,
                tema: &tema,
                telas: &telas,
                locais: &locais,
                iniciais: &tela.iniciais,
                paginas,
            },
        )
    }

    fn texto(modelo: &str, dados: &UiDadosMemoria) -> String {
        let w = Widget::Texto(Texto {
            id: "x".into(),
            texto: modelo.into(),
            ..Texto::default()
        });
        match layout(w, dados, &BTreeMap::new())
            .caixa("x")
            .map(|c| c.conteudo.clone())
        {
            Some(Conteudo::Texto { texto, .. }) => texto,
            outro => panic!("esperava texto, veio {outro:?}"),
        }
    }

    #[test]
    fn raizes_novas_nas_expressoes() {
        let mut d = UiDadosMemoria::new();
        assert_eq!(texto("${combate.ativo}|${combate.vida}", &d), "não|");
        d.combate = Some(CombateUi {
            vida: 40.0,
            vida_max: 80.0,
            pente: Some(3),
            reserva: Some(12),
            ..Default::default()
        });
        d.necessidades = vec![NecessidadeUi {
            id: "fome".into(),
            nome: "Fome".into(),
            valor: 25.0,
            maximo: 100.0,
        }];
        assert_eq!(texto("${combate.fracao:%}", &d), "50%");
        assert_eq!(texto("${combate.pente}/${combate.reserva}", &d), "3/12");
        assert_eq!(texto("${necessidades.fome.fracao:%}", &d), "25%");
        assert_eq!(texto("${tela.t} ${tela.loja}", &d), "sim não");
        assert_eq!(texto("${ui.aba}", &d), "um");
        assert_eq!(texto("${tema.moeda}", &d), "ouro");
        d.vars.set("ui_moeda", "moedas");
        assert_eq!(texto("${tema.moeda}", &d), "moedas");
        assert_eq!(
            texto("${video.escala:%} ${entrada.sensibilidade}", &d),
            "100% 1"
        );
    }

    #[test]
    fn barra_usa_a_cor_da_faixa() {
        let mut d = UiDadosMemoria::new();
        let cor = |d: &UiDadosMemoria| {
            let w = Widget::Barra(Barra {
                id: "b".into(),
                valor: "var.vida".into(),
                maximo: "var.vida_max".into(),
                cor: "#00FF00".into(),
                faixas: vec![
                    FaixaCor {
                        ate: 0.3,
                        cor: "#FF0000".into(),
                    },
                    FaixaCor {
                        ate: 0.6,
                        cor: "#FFFF00".into(),
                    },
                ],
                ..Barra::default()
            });
            match layout(w, d, &BTreeMap::new())
                .caixa("b")
                .map(|c| c.conteudo.clone())
            {
                Some(Conteudo::Barra { cor, .. }) => cor,
                outro => panic!("esperava barra, veio {outro:?}"),
            }
        };
        // sem `vida_max`, o máximo é 100
        d.vars.set("vida", 20.0);
        assert_eq!(cor(&d), Cor::rgba(255, 0, 0, 255));
        d.vars.set("vida", 60.0);
        assert_eq!(cor(&d), Cor::rgba(255, 255, 0, 255));
        d.vars.set("vida", 90.0);
        assert_eq!(cor(&d), Cor::rgba(0, 255, 0, 255));
    }

    fn placar(n: u32) -> UiDadosMemoria {
        let mut d = UiDadosMemoria::new();
        d.placar = (1..=n)
            .map(|i| LinhaPlacar {
                posicao: i,
                nome: format!("Corredor {i}"),
                valor: format!("{}", 100 - i),
                jogador: i == 2,
            })
            .collect();
        d
    }

    fn lista(altura: f32) -> Widget {
        Widget::Lista(Lista {
            id: "l".into(),
            largura: Tamanho::Fixo(600.0),
            altura: Tamanho::Fixo(altura),
            altura_linha: 60.0,
            espacamento: 10.0,
            direita: "${item.valor}".into(),
            destaque: "item.jogador".into(),
            ..Lista::default()
        })
    }

    #[test]
    fn lista_repete_os_dados() {
        let lt = layout(lista(400.0), &placar(3), &BTreeMap::new());
        assert_eq!(lt.caixas.len(), 3);
        assert!(lt.focaveis.is_empty());
        match &lt.caixas[1].conteudo {
            Conteudo::Linha {
                titulo,
                direita,
                destaque,
                ..
            } => {
                assert_eq!(titulo, "Corredor 2");
                assert_eq!(direita, "98");
                assert!(destaque);
            }
            outro => panic!("esperava linha, veio {outro:?}"),
        }
    }

    #[test]
    fn lista_comprida_vira_paginas() {
        // 336 de altura − 56 do rodapé = 4 linhas de 60 + 10
        let paginas = BTreeMap::from([("t/l".to_string(), 1)]);
        let lt = layout(lista(336.0), &placar(10), &paginas);
        let visiveis: Vec<&str> = lt
            .caixas
            .iter()
            .filter(|c| !c.oculta)
            .filter_map(|c| match &c.conteudo {
                Conteudo::Linha { titulo, .. } => Some(titulo.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            visiveis,
            ["Corredor 5", "Corredor 6", "Corredor 7", "Corredor 8"]
        );
        match lt.caixa("l#pagina").map(|c| &c.conteudo) {
            Some(Conteudo::Texto { texto, .. }) => assert_eq!(texto, "2 / 3"),
            outro => panic!("esperava o número da página, veio {outro:?}"),
        }
        let area = Retangulo::new(0.0, 0.0, 600.0, 336.0);
        for c in lt.caixas.iter().filter(|c| !c.oculta) {
            assert!(
                c.rect.y >= area.y && c.rect.base() <= area.base(),
                "{}",
                c.chave
            );
        }
        // página que deixou de existir cai na última
        let paginas = BTreeMap::from([("t/l".to_string(), 9)]);
        let lt = layout(lista(336.0), &placar(10), &paginas);
        assert!(lt.caixa("l##9").is_some_and(|c| !c.oculta));
    }

    #[test]
    fn minimapa_prende_so_o_objetivo_na_borda() {
        let mut d = UiDadosMemoria::new();
        let marca = |x: f32, tipo| MarcaMapa {
            posicao: (x, 0.0),
            tipo,
            cor: String::new(),
        };
        d.minimapa = Some(MinimapaUi {
            alcance: 50.0,
            marcas: vec![
                marca(25.0, TipoMarca::Inimigo),
                marca(80.0, TipoMarca::Inimigo),
                marca(200.0, TipoMarca::Objetivo),
            ],
            ..Default::default()
        });
        let w = || {
            Widget::Minimapa(Minimapa {
                id: "m".into(),
                ..Minimapa::default()
            })
        };
        let lt = layout(w(), &d, &BTreeMap::new());
        match lt.caixa("m").map(|c| &c.conteudo) {
            Some(Conteudo::Minimapa { marcas, .. }) => {
                assert_eq!(marcas.len(), 2);
                assert!((marcas[0].pos.0 - 0.5).abs() < 1e-5);
                assert!((marcas[1].pos.0 - 1.0).abs() < 1e-5);
            }
            outro => panic!("esperava minimapa, veio {outro:?}"),
        }
        d.minimapa = None;
        assert!(layout(w(), &d, &BTreeMap::new()).caixas.is_empty());
    }

    #[test]
    fn contagem_regressiva() {
        let mut d = UiDadosMemoria::new();
        let conta = |d: &UiDadosMemoria| {
            let w = Widget::ContagemRegressiva(ContagemRegressiva {
                id: "c".into(),
                ..ContagemRegressiva::default()
            });
            layout(w, d, &BTreeMap::new())
                .caixa("c")
                .map(|c| match &c.conteudo {
                    Conteudo::Texto { texto, .. } => texto.clone(),
                    outro => panic!("esperava texto, veio {outro:?}"),
                })
        };
        assert_eq!(conta(&d), None);
        let mut corrida = CorridaUi {
            contagem_s: 2.2,
            ..Default::default()
        };
        d.corrida = Some(corrida.clone());
        assert_eq!(conta(&d).as_deref(), Some("3"));
        corrida.contagem_s = 0.0;
        corrida.tempo_s = 0.4;
        d.corrida = Some(corrida.clone());
        assert_eq!(conta(&d).as_deref(), Some("Já!"));
        corrida.tempo_s = 5.0;
        d.corrida = Some(corrida);
        assert_eq!(conta(&d), None);
    }

    #[test]
    fn botao_desabilitado_nao_recebe_foco() {
        let w = Widget::Botao(Botao {
            id: "b".into(),
            habilitado: "var.pode".into(),
            selecionado: "ui.aba == 'um'".into(),
            ..Botao::default()
        });
        let mut d = UiDadosMemoria::new();
        let lt = layout(w.clone(), &d, &BTreeMap::new());
        assert!(lt.focaveis.is_empty());
        assert!(matches!(
            lt.caixas[0].conteudo,
            Conteudo::Botao {
                selecionado: true,
                desabilitado: true,
                ..
            }
        ));
        d.vars.set("pode", true);
        assert_eq!(layout(w, &d, &BTreeMap::new()).focaveis.len(), 1);
    }
}
