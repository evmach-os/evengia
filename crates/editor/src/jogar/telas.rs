//! Conversões do estado do jogo para as telas: combate, necessidades, corrida, minimapa,
//! construções, receitas e loja.

use api::QuadroJogo;
use game::{GameRules, JogoNoMundo, LojaView, ReceitaView};
use glam::Vec3;
use ui::{
    CombateUi, ConstrucaoUi, CorredorUi, CorridaUi, LojaUi, MarcaMapa, MinimapaUi, NecessidadeUi,
    OfertaUi, ReceitaUi, TipoMarca,
};
use world::World;
use world::quadro::{EntidadeQuadro, QuadroMundo};

/// Distância do centro à borda do minimapa, m.
const ALCANCE_MAPA: f32 = 60.0;

/// O que as telas além do HUD mostram.
#[derive(Clone, Debug, Default)]
pub struct Telas {
    /// Combate do jogador.
    pub combate: Option<CombateUi>,
    /// Necessidades do jogador.
    pub necessidades: Vec<NecessidadeUi>,
    /// Corrida.
    pub corrida: Option<CorridaUi>,
    /// Minimapa.
    pub minimapa: Option<MinimapaUi>,
    /// Construções.
    pub construcoes: Vec<ConstrucaoUi>,
}

fn nome_do_item(r: &GameRules, id: &str) -> String {
    r.itens
        .iter()
        .find(|i| i.id == id)
        .map(|i| i.nome.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.to_string())
}

impl Telas {
    /// Do quadro publicado.
    pub fn ler(q: &QuadroMundo, j: &QuadroJogo, regras: &GameRules) -> Self {
        Self {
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
            corrida: corrida(q, j),
            minimapa: j.jogador.as_deref().and_then(|j| minimapa(q, j)),
            construcoes: construcoes(j, regras),
        }
    }
}

fn corrida(q: &QuadroMundo, j: &QuadroJogo) -> Option<CorridaUi> {
    let eu = |e: &str| j.jogador.as_deref() == Some(e);
    let c = j
        .corridas
        .iter()
        .find(|c| c.corredores.iter().any(|x| eu(&x.entidade)))
        .or(j.corridas.first())?;
    let nome = |id: &str| {
        q.entidades
            .get(id)
            .map(|e| e.nome.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| id.to_string())
    };
    let mut corredores: Vec<CorredorUi> = c
        .corredores
        .iter()
        .map(|x| CorredorUi {
            entidade: x.entidade.clone(),
            nome: nome(&x.entidade),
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

fn marca(e: &EntidadeQuadro) -> Option<TipoMarca> {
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

fn construcoes(j: &QuadroJogo, r: &GameRules) -> Vec<ConstrucaoUi> {
    let mochila = j.jogador.as_ref().and_then(|e| j.inventarios.get(e));
    let tenho = |item: &str| -> u32 {
        mochila
            .into_iter()
            .flatten()
            .filter(|p| p.item == item)
            .map(|p| p.quantidade)
            .sum()
    };
    r.construcoes
        .iter()
        .map(|c| {
            let falta = c.gasta.iter().find(|p| tenho(&p.item) < p.quantidade);
            ConstrucaoUi {
                id: c.id.clone(),
                nome: if c.nome.is_empty() { &c.id } else { &c.nome }.clone(),
                descricao: c
                    .gasta
                    .iter()
                    .map(|p| format!("{} {}", p.quantidade, nome_do_item(r, &p.item)))
                    .collect::<Vec<_>>()
                    .join(", "),
                icone: String::new(),
                disponivel: falta.is_none(),
                motivo: falta.map(|p| format!("Falta {}", nome_do_item(r, &p.item))),
            }
        })
        .collect()
}

/// Receitas e loja: só o mundo sabe, então só são lidas com uma tela aberta.
#[derive(Clone, Debug, Default)]
pub struct Vitrines {
    receitas: Vec<ReceitaView>,
    loja: Option<LojaView>,
}

impl Vitrines {
    /// Lê para o jogador. `loja` = a que a tela mostra; sem ela, a única da cena.
    pub fn ler(w: &World<GameRules>, jogador: &str, loja: Option<&str>) -> Self {
        let Some(rt) = w.game_runtime() else {
            return Self::default();
        };
        let unica = match w.game.lojas.as_slice() {
            [l] => Some(l.id.as_str()),
            _ => None,
        };
        Self {
            receitas: rt.recipes_view(w, jogador),
            loja: loja.or(unica).and_then(|l| rt.shop_view(w, l, jogador)),
        }
    }

    /// Receitas.
    pub fn receitas(&self) -> Vec<ReceitaUi> {
        self.receitas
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

    /// Loja aberta.
    pub fn loja(&self) -> Option<LojaUi> {
        self.loja.as_ref().map(|l| LojaUi {
            id: l.id.clone(),
            nome: l.nome.clone(),
            saldo: l.saldo,
            ofertas: l
                .ofertas
                .iter()
                .map(|o| OfertaUi {
                    item: o.item.clone(),
                    nome: if o.nome.is_empty() { &o.item } else { &o.nome }.clone(),
                    icone: String::new(),
                    compra: o.compra,
                    venda: o.venda,
                    estoque: o.estoque,
                })
                .collect(),
        })
    }
}
