//! O que a interface lê do jogo: um retrato do estado, tirado do quadro publicado pela engine
//! ([`EstadoJogo::ler`]), e o [`UiData`] em cima dele ([`DadosUi`]): variáveis de
//! jogo (com as preferências do jogador e as variáveis do runtime como reserva), objetivo atual
//! e lista, inventário do jogador, interação disponível com o binding atual, diálogo ativo,
//! volumes, controles e qualidade.

use crate::controles::Controles;
use crate::leitura::Publicado;
use crate::opcoes::Opcoes;
use crate::saves::InfoSave;
use api::QuadroJogo;
use audio::SomDePasso;
use game::{
    DialogView, GameRules, InteractionView, JogoNoMundo, LojaView, ObjectiveStatus, Outcome, Pilha,
    ReceitaView, runtime::StatusObjetivo,
};
use glam::Vec3;
use render::QualityPreset;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;
use ui::{
    CanalVolume, CombateUi, ConstrucaoUi, ControlsBackend, CorredorUi, CorridaUi, Dialogo,
    Interacao, ItemInventario, LojaUi, MarcaMapa, MinimapaUi, NecessidadeUi, Objetivo, OfertaUi,
    PlacaVideoUi, ReceitaUi, ResultadoUi, SaveUi, TipoMarca, UiData, Value,
};
use world::{QuadroMundo, ValueMap, World};

/// Retrato do jogo num quadro.
#[derive(Clone, Debug, Default)]
pub struct EstadoJogo {
    /// Variáveis de jogo.
    pub vars: Arc<ValueMap>,
    /// Objetivos.
    pub objetivos: Vec<ObjectiveStatus>,
    /// Resultado da partida.
    pub outcome: Outcome,
    /// A cena tem regra de vitória.
    pub tem_vitoria: bool,
    /// Entidade do jogador.
    pub jogador: Option<String>,
    /// O jogador tem corpo articulado (anda pela marcha simulada).
    pub jogador_com_corpo: bool,
    /// Inventários conhecidos (do jogador e das entidades que têm itens).
    pub inventarios: BTreeMap<String, Vec<ItemInventario>>,
    /// Interação mais próxima disponível para o jogador.
    pub interacao: Option<InteractionView>,
    /// Diálogo ativo.
    pub dialogo: Option<DialogView>,
    /// Nome para exibir de quem fala no diálogo.
    pub falante_nome: String,
    /// Retrato de quem fala (caminho relativo à pasta `ui/`).
    pub retrato: String,
    /// Tempo simulado, s.
    pub tempo_s: f64,
    /// Passo.
    pub passo: u64,
    /// Último checkpoint gravado pelo jogo.
    pub ultimo_checkpoint: Option<String>,
    /// Estado da música pedido pelo jogo.
    pub musica: String,
    /// Cena aberta.
    pub cena: String,
    /// Cena 2D.
    pub dim_2d: bool,
    /// Combate do jogador.
    pub combate: Option<CombateUi>,
    /// Necessidades do jogador.
    pub necessidades: Vec<NecessidadeUi>,
    /// Corrida de que o jogador participa (ou a primeira).
    pub corrida: Option<CorridaUi>,
    /// Em volta do jogador.
    pub minimapa: Option<MinimapaUi>,
    /// Construções.
    pub construcoes: Vec<ConstrucaoUi>,
    /// Pesos do rosto e expressão de quem está falando agora (se tiver corpo).
    pub rosto: Option<(BTreeMap<String, f32>, String)>,
}

/// Regras da cena que a interface e o som usam e que não mudam durante o jogo.
#[derive(Clone, Debug, Default)]
pub struct Fixos {
    /// Itens (nome e descrição).
    pub itens: Vec<game::ItemDef>,
    /// A cena tem regra de vitória.
    pub tem_vitoria: bool,
    /// Loja quando só há uma (a tela `loja` sem dizer qual).
    pub loja: Option<String>,
    /// Construções que o jogador pode erguer: id, nome e o que gasta.
    pub construcoes: Vec<(String, String, Vec<Pilha>)>,
    /// Som de passo por material.
    pub passos: Vec<(String, SomDePasso)>,
    /// Arquivos e receitas de som citados, para carregar antes da hora.
    pub sons: Vec<String>,
}

impl Fixos {
    /// Das regras do jogo.
    pub fn das_regras(r: &GameRules) -> Self {
        let passos = r
            .passos
            .sons
            .iter()
            .filter_map(|(material, id)| {
                let d = r.sons.iter().find(|s| s.id == *id)?;
                let som = SomDePasso {
                    arquivos: d.arquivos.clone(),
                    sintese: d.sintese.clone(),
                    volume: d.volume,
                    variacao_tom: d.variacao_tom,
                };
                Some((material.clone(), som))
            })
            .collect();
        Self {
            itens: r.itens.clone(),
            tem_vitoria: !r.vitoria.is_empty(),
            loja: match r.lojas.as_slice() {
                [so] => Some(so.id.clone()),
                _ => None,
            },
            construcoes: r
                .construcoes
                .iter()
                .map(|c| (c.id.clone(), c.nome.clone(), c.gasta.clone()))
                .collect(),
            passos,
            sons: r
                .sons
                .iter()
                .flat_map(|s| {
                    s.arquivos
                        .iter()
                        .chain((!s.sintese.is_empty()).then_some(&s.sintese))
                })
                .cloned()
                .collect(),
        }
    }

    fn item(&self, id: &str) -> Option<&game::ItemDef> {
        self.itens.iter().find(|i| i.id == id)
    }

    fn nome_do_item(&self, id: &str) -> String {
        self.item(id)
            .map(|d| d.nome.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.to_string())
    }
}

/// O que as telas de fabricação e de loja mostram (só o mundo sabe; ver
/// [`crate::leitura::Comandos`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vitrines {
    /// Receitas do jogador.
    pub receitas: Vec<ReceitaView>,
    /// Loja aberta.
    pub loja: Option<LojaView>,
}

impl Vitrines {
    /// Lê para o jogador; `loja` = a que a tela mostra.
    pub fn ler(w: &World<GameRules>, jogador: &str, loja: Option<&str>) -> Self {
        let Some(rt) = w.game_runtime() else {
            return Self::default();
        };
        Self {
            receitas: rt.recipes_view(w, jogador),
            loja: loja.and_then(|l| rt.shop_view(w, l, jogador)),
        }
    }
}

/// Cache de ícones e retratos (existência de arquivos na pasta `ui/`).
#[derive(Debug, Default)]
pub struct CacheImagens {
    achados: BTreeMap<String, String>,
}

impl CacheImagens {
    /// Primeiro arquivo que existe entre `pastas/<nome>.png` (relativo à pasta `ui/`).
    fn achar(&mut self, pasta_ui: Option<&Path>, pastas: &[&str], nome: &str) -> String {
        let chave = format!("{}|{nome}", pastas.join(","));
        if let Some(v) = self.achados.get(&chave) {
            return v.clone();
        }
        let mut achado = String::new();
        if let Some(ui) = pasta_ui
            && !nome.is_empty()
            && nome
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            for p in pastas {
                let rel = format!("{p}/{nome}.png");
                if ui.join(&rel).is_file() {
                    achado = rel;
                    break;
                }
            }
        }
        self.achados.insert(chave, achado.clone());
        achado
    }

    /// Esquece o que foi achado (a pasta `ui/` mudou).
    pub fn limpar(&mut self) {
        self.achados.clear();
    }
}

impl EstadoJogo {
    /// Lê o estado do jogo do que a engine publicou. `extras` = entidades com inventário vistas
    /// nos eventos; `falante` = quem está falando agora (para o rosto).
    pub fn ler(
        p: &Publicado,
        fixos: &Fixos,
        pasta_ui: Option<&Path>,
        imagens: &mut CacheImagens,
        extras: &BTreeSet<String>,
        falante: Option<&str>,
    ) -> Self {
        let q = &p.par.atual;
        let vazio = QuadroJogo::default();
        let j = QuadroJogo::de(q).unwrap_or(&vazio);
        let mut inventarios: BTreeMap<String, Vec<ItemInventario>> =
            extras.iter().map(|e| (e.clone(), Vec::new())).collect();
        for (dono, pilhas) in &j.inventarios {
            let itens = pilhas
                .iter()
                .filter(|p| p.quantidade > 0)
                .map(|p| ItemInventario {
                    nome: fixos.nome_do_item(&p.item),
                    descricao: fixos
                        .item(&p.item)
                        .map(|d| d.descricao.clone())
                        .unwrap_or_default(),
                    icone: imagens.achar(pasta_ui, &["itens", "icones", "imagens"], &p.item),
                    quantidade: p.quantidade,
                    id: p.item.clone(),
                })
                .collect();
            inventarios.insert(dono.clone(), itens);
        }
        let (falante_nome, retrato) = match &j.dialogo {
            Some(d) => (
                p.nome(&d.falante),
                imagens.achar(pasta_ui, &["retratos", "imagens"], &d.falante),
            ),
            None => (String::new(), String::new()),
        };
        Self {
            vars: j.vars.clone(),
            objetivos: j.objetivos.clone(),
            outcome: j.resultado.clone(),
            tem_vitoria: fixos.tem_vitoria,
            jogador_com_corpo: j.jogador_com_corpo,
            jogador: j.jogador.clone(),
            inventarios,
            interacao: api::acoes::melhor_interacao(&j.interacoes).cloned(),
            dialogo: j.dialogo.clone(),
            falante_nome,
            retrato,
            tempo_s: q.tempo_s,
            passo: q.passo,
            ultimo_checkpoint: j.ultimo_checkpoint.clone(),
            musica: j.musica.clone(),
            cena: j.cena.clone(),
            dim_2d: q.dim == sim_core::Dim::D2,
            combate: j.combate.as_ref().map(|c| CombateUi {
                vida: c.vida,
                vida_max: c.vida_max,
                arma: c.arma.clone(),
                arma_nome: c.arma_nome.clone(),
                pente: c.pente,
                reserva: c.reserva,
                recarga: c.recarga,
                invulneravel: c.invulneravel,
                armas: c.armas.clone(),
            }),
            necessidades: j
                .necessidades
                .iter()
                .map(|n| NecessidadeUi {
                    id: n.id.clone(),
                    nome: n.nome.clone(),
                    valor: n.valor,
                    maximo: n.maximo,
                })
                .collect(),
            corrida: corrida(p, j),
            minimapa: j.jogador.as_deref().and_then(|j| minimapa(q, j)),
            construcoes: construcoes(fixos, j, pasta_ui, imagens),
            rosto: falante.and_then(|f| j.rostos.get(f).cloned()),
        }
    }
}

fn corrida(p: &Publicado, j: &QuadroJogo) -> Option<CorridaUi> {
    let eu = |e: &str| j.jogador.as_deref() == Some(e);
    let c = j
        .corridas
        .iter()
        .find(|c| c.corredores.iter().any(|x| eu(&x.entidade)))
        .or(j.corridas.first())?;
    let mut corredores: Vec<CorredorUi> = c
        .corredores
        .iter()
        .map(|x| CorredorUi {
            entidade: x.entidade.clone(),
            nome: p.nome(&x.entidade),
            posicao: x.posicao,
            volta: x.volta,
            melhor_volta_s: x.melhor_volta_s,
            chegada_s: x.chegada_s,
            jogador: eu(&x.entidade),
        })
        .collect();
    corredores.sort_by_key(|x| x.posicao);
    Some(CorridaUi {
        id: c.id.clone(),
        voltas: c.voltas,
        contagem_s: c.contagem_s,
        tempo_s: c.tempo_s,
        corredores,
    })
}

/// Distância do centro à borda do minimapa, m.
const ALCANCE_MAPA: f32 = 60.0;

/// Tipo da marca pelas etiquetas da entidade.
fn marca(e: &world::quadro::EntidadeQuadro) -> Option<TipoMarca> {
    let tipo = e.tags.iter().find_map(|t| {
        Some(match t.as_str() {
            "objetivo" => TipoMarca::Objetivo,
            "inimigo" => TipoMarca::Inimigo,
            "aliado" => TipoMarca::Aliado,
            "loja" => TipoMarca::Loja,
            "item" => TipoMarca::Item,
            "veiculo" => TipoMarca::Veiculo,
            _ => return None,
        })
    });
    let veiculo = e.modelo.as_ref().is_some_and(|m| m.veiculo.is_some());
    tipo.or(veiculo.then_some(TipoMarca::Veiculo))
}

fn minimapa(q: &QuadroMundo, jogador: &str) -> Option<MinimapaUi> {
    let plano = |p: Vec3| match q.dim {
        sim_core::Dim::D2 => (p.x, -p.y),
        sim_core::Dim::D3 => (p.x, p.z),
    };
    let (_, eu) = q.entidade(jogador)?;
    let centro = plano(eu.posicao);
    let frente = eu.pose.rotation * Vec3::NEG_Z;
    let marcas = q
        .entidades
        .lista
        .iter()
        .zip(&q.estados)
        .filter(|(e, s)| s.vivo && e.id != jogador)
        .filter_map(|(e, s)| {
            let tipo = marca(e)?;
            let posicao = plano(s.posicao);
            let longe = (posicao.0 - centro.0).hypot(posicao.1 - centro.1) > ALCANCE_MAPA * 1.5;
            // o objetivo fica preso na borda; o resto some
            (tipo == TipoMarca::Objetivo || !longe).then(|| MarcaMapa {
                posicao,
                tipo,
                cor: String::new(),
            })
        })
        .collect();
    Some(MinimapaUi {
        centro,
        guinada: (-frente.x).atan2(-frente.z),
        alcance: ALCANCE_MAPA,
        marcas,
    })
}

fn construcoes(
    fixos: &Fixos,
    j: &QuadroJogo,
    pasta_ui: Option<&Path>,
    imagens: &mut CacheImagens,
) -> Vec<ConstrucaoUi> {
    let mochila = j.jogador.as_ref().and_then(|e| j.inventarios.get(e));
    let tenho = |item: &str| -> u32 {
        mochila
            .into_iter()
            .flatten()
            .filter(|p| p.item == item)
            .map(|p| p.quantidade)
            .sum()
    };
    fixos
        .construcoes
        .iter()
        .map(|(id, nome, gasta)| {
            let falta = gasta.iter().find(|p| tenho(&p.item) < p.quantidade);
            ConstrucaoUi {
                id: id.clone(),
                nome: if nome.is_empty() { id } else { nome }.clone(),
                descricao: gasta
                    .iter()
                    .map(|p| format!("{} {}", p.quantidade, fixos.nome_do_item(&p.item)))
                    .collect::<Vec<_>>()
                    .join(", "),
                icone: imagens.achar(pasta_ui, &["construcoes", "icones", "imagens"], id),
                disponivel: falta.is_none(),
                motivo: falta.map(|p| format!("Falta {}", fixos.nome_do_item(&p.item))),
            }
        })
        .collect()
}

/// Há quanto tempo, para a lista de saves.
fn ha_quanto(t: SystemTime) -> String {
    let s = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
    match s {
        0..60 => "agora há pouco".into(),
        60..3600 => format!("há {} min", s / 60),
        3600..86_400 => format!("há {} h", s / 3600),
        _ => match s / 86_400 {
            1 => "há 1 dia".into(),
            d => format!("há {d} dias"),
        },
    }
}

/// Nome de um save para exibir.
fn nome_do_save(id: &str) -> String {
    match id {
        "auto" => "Automático".into(),
        "rapido" => "Rápido".into(),
        _ => match id.strip_prefix("slot_") {
            Some(n) => format!("Espaço {n}"),
            None => id.to_string(),
        },
    }
}

/// Canal do áudio de um canal da interface.
pub fn canal_audio(c: CanalVolume) -> audio::Canal {
    match c {
        CanalVolume::Musica => audio::Canal::Musica,
        CanalVolume::Efeitos => audio::Canal::Efeitos,
        CanalVolume::Vozes => audio::Canal::Vozes,
        CanalVolume::Interface => audio::Canal::Interface,
    }
}

/// Dados da interface num quadro.
pub struct DadosUi<'a> {
    /// Estado do jogo.
    pub jogo: &'a EstadoJogo,
    /// Controles.
    pub controles: &'a Controles,
    /// Opções do jogador.
    pub opcoes: &'a Opcoes,
    /// Volumes atuais.
    pub volumes: audio::Volumes,
    /// Qualidade atual.
    pub qualidade: QualityPreset,
    /// Resolução da janela, px.
    pub resolucao: (u32, u32),
    /// Variáveis do runtime (`tem_save`, `fps`, `cena`...), depois das de jogo e das
    /// preferências.
    pub virtuais: &'a BTreeMap<String, Value>,
    /// Receitas e loja.
    pub vitrines: &'a Vitrines,
    /// Regras da cena.
    pub fixos: &'a Fixos,
    /// Jogos salvos.
    pub saves: &'a [InfoSave],
    /// Placas de vídeo disponíveis.
    pub placas: &'a [String],
    /// Tela cheia agora.
    pub tela_cheia: bool,
    /// Há uma fase depois desta.
    pub tem_proxima: bool,
}

impl std::fmt::Debug for DadosUi<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DadosUi")
            .field("qualidade", &self.qualidade)
            .field("resolucao", &self.resolucao)
            .finish_non_exhaustive()
    }
}

impl DadosUi<'_> {
    fn entidade(&self, nome: &str) -> String {
        let n = nome.trim().trim_start_matches(['@', '/']);
        match n {
            "jogador" | "player" | "" => self.jogo.jogador.clone().unwrap_or_else(|| n.to_string()),
            outro => outro.to_string(),
        }
    }
}

impl UiData for DadosUi<'_> {
    fn variavel(&self, nome: &str) -> Option<Value> {
        self.jogo
            .vars
            .get(nome)
            .cloned()
            .or_else(|| self.opcoes.preferencias.get(nome).cloned())
            .or_else(|| self.virtuais.get(nome).cloned())
    }

    fn opcao(&self, nome: &str) -> Option<String> {
        self.opcoes.texto(nome)
    }

    fn objetivo_atual(&self) -> Option<Objetivo> {
        let ativos = self
            .jogo
            .objetivos
            .iter()
            .filter(|o| !o.oculto && o.status == StatusObjetivo::Active);
        let o = ativos
            .clone()
            .find(|o| !o.opcional)
            .or_else(|| ativos.clone().next())?;
        Some(Objetivo {
            id: o.id.clone(),
            titulo: o.titulo.clone(),
            descricao: o.descricao.clone(),
            concluido: false,
            progresso: None,
        })
    }

    fn objetivos(&self) -> Vec<Objetivo> {
        self.jogo
            .objetivos
            .iter()
            .filter(|o| !o.oculto)
            .map(|o| Objetivo {
                id: o.id.clone(),
                titulo: o.titulo.clone(),
                descricao: o.descricao.clone(),
                concluido: o.status == StatusObjetivo::Done,
                progresso: None,
            })
            .collect()
    }

    fn inventario(&self, entidade: &str) -> Vec<ItemInventario> {
        self.jogo
            .inventarios
            .get(&self.entidade(entidade))
            .cloned()
            .unwrap_or_default()
    }

    fn interacao(&self) -> Option<Interacao> {
        if self.jogo.dialogo.is_some() {
            return None;
        }
        self.jogo.interacao.as_ref().map(|i| Interacao {
            texto: if i.rotulo.is_empty() {
                i.id.clone()
            } else {
                i.rotulo.clone()
            },
            acao: "interagir".into(),
        })
    }

    fn dialogo(&self) -> Option<Dialogo> {
        self.jogo.dialogo.as_ref().map(|d| Dialogo {
            falante: self.jogo.falante_nome.clone(),
            texto: d.texto.clone(),
            opcoes: d.opcoes.iter().map(|o| o.texto.clone()).collect(),
            retrato: self.jogo.retrato.clone(),
        })
    }

    fn volume(&self, canal: CanalVolume) -> f32 {
        self.volumes.canal(canal_audio(canal))
    }

    fn binding(&self, acao: &str, indice: u32) -> Option<String> {
        self.controles.binding_para_mostrar(acao, indice)
    }

    fn controles(&self) -> Option<&dyn ControlsBackend> {
        Some(self.controles)
    }

    fn resolucao(&self) -> (u32, u32) {
        self.resolucao
    }

    fn qualidade(&self) -> String {
        self.qualidade.nome().to_string()
    }

    fn qualidades(&self) -> Vec<String> {
        QualityPreset::ALL
            .iter()
            .map(|q| q.nome().to_string())
            .collect()
    }

    fn combate(&self) -> Option<CombateUi> {
        self.jogo.combate.clone()
    }

    fn necessidades(&self) -> Vec<NecessidadeUi> {
        self.jogo.necessidades.clone()
    }

    fn corrida(&self) -> Option<CorridaUi> {
        self.jogo.corrida.clone()
    }

    fn minimapa(&self) -> Option<MinimapaUi> {
        self.jogo.minimapa.clone()
    }

    fn receitas(&self) -> Vec<ReceitaUi> {
        self.vitrines
            .receitas
            .iter()
            .map(|r| ReceitaUi {
                id: r.id.clone(),
                nome: r.nome.clone(),
                descricao: String::new(),
                icone: String::new(),
                disponivel: r.disponivel,
                motivo: r.motivo.clone(),
            })
            .collect()
    }

    fn loja(&self) -> Option<LojaUi> {
        self.vitrines.loja.as_ref().map(|l| LojaUi {
            id: l.id.clone(),
            nome: l.nome.clone(),
            saldo: l.saldo,
            ofertas: l
                .ofertas
                .iter()
                .map(|o| OfertaUi {
                    item: o.item.clone(),
                    nome: if o.nome.is_empty() {
                        self.fixos.nome_do_item(&o.item)
                    } else {
                        o.nome.clone()
                    },
                    icone: String::new(),
                    compra: o.compra,
                    venda: o.venda,
                    estoque: o.estoque,
                })
                .collect(),
        })
    }

    fn construcoes(&self) -> Vec<ConstrucaoUi> {
        self.jogo.construcoes.clone()
    }

    fn resultado(&self) -> Option<ResultadoUi> {
        let (venceu, fim) = match &self.jogo.outcome {
            Outcome::Jogando => return None,
            Outcome::Venceu(f) => (true, f),
            Outcome::Perdeu(f) => (false, f),
        };
        Some(ResultadoUi {
            venceu,
            motivo: fim.motivo.clone(),
            tempo_s: fim.tempo_s,
            mortes: self
                .jogo
                .vars
                .get("mortes")
                .and_then(Value::as_i64)
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            tem_proxima: self.tem_proxima,
        })
    }

    fn saves(&self) -> Vec<SaveUi> {
        self.saves
            .iter()
            .map(|s| SaveUi {
                id: s.nome.clone(),
                nome: nome_do_save(&s.nome),
                data: ha_quanto(s.modificado),
                cena: s.cena.clone(),
                tempo_s: s.tempo_s,
                motivo: s.incompativel.clone(),
            })
            .collect()
    }

    fn placas_video(&self) -> Vec<PlacaVideoUi> {
        self.placas
            .iter()
            .map(|n| PlacaVideoUi {
                id: n.clone(),
                nome: n.clone(),
            })
            .collect()
    }

    fn tela_cheia(&self) -> bool {
        self.tela_cheia
    }
}
