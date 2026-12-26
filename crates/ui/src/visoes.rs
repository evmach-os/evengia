//! Visões do jogo que a interface mostra (combate, necessidades, corrida, minimapa, loja...).
//!
//! São tipos próprios da UI, espelho das visões do crate `game`: a UI não depende dele. Quem
//! implementa [`crate::UiData`] faz a cópia campo a campo.

use serde::{Deserialize, Serialize};
use world::{Value, ValueMap};

/// Combate do jogador.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CombateUi {
    /// Vida.
    pub vida: f32,
    /// Vida máxima.
    pub vida_max: f32,
    /// Id da arma empunhada (vazio = nenhuma).
    pub arma: String,
    /// Nome da arma.
    pub arma_nome: String,
    /// Tiros no pente (`None` = não gasta munição).
    pub pente: Option<u32>,
    /// Munição na reserva (`None` = infinita).
    pub reserva: Option<u32>,
    /// Andamento da recarga, 0..1 (`None` = não está recarregando).
    pub recarga: Option<f32>,
    /// Não sofre dano agora.
    pub invulneravel: bool,
    /// Armas disponíveis, na ordem de troca.
    pub armas: Vec<String>,
}

/// Necessidade (fome, sede, sono...).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NecessidadeUi {
    /// Id.
    pub id: String,
    /// Nome para exibir.
    pub nome: String,
    /// Valor.
    pub valor: f32,
    /// Máximo.
    pub maximo: f32,
}

/// Corredor de uma corrida.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorredorUi {
    /// Entidade.
    pub entidade: String,
    /// Nome para exibir (vazio = a entidade).
    pub nome: String,
    /// Posição (1 = primeiro).
    pub posicao: u32,
    /// Volta atual (1..).
    pub volta: u32,
    /// Melhor volta, s.
    pub melhor_volta_s: Option<f64>,
    /// Tempo final, s (`None` = ainda correndo).
    pub chegada_s: Option<f64>,
    /// É o jogador.
    pub jogador: bool,
}

/// Corrida em andamento.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorridaUi {
    /// Id.
    pub id: String,
    /// Voltas da corrida.
    pub voltas: u32,
    /// Contagem regressiva restante, s (0 = largou).
    pub contagem_s: f64,
    /// Tempo desde a largada, s.
    pub tempo_s: f64,
    /// Corredores, do primeiro ao último.
    pub corredores: Vec<CorredorUi>,
}

impl CorridaUi {
    /// Situação do jogador na corrida.
    pub fn do_jogador(&self) -> Option<&CorredorUi> {
        self.corredores.iter().find(|c| c.jogador)
    }
}

/// Tipo de marca do minimapa (forma e cor padrão).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TipoMarca {
    /// Ponto qualquer.
    #[default]
    Ponto,
    /// Aliado.
    Aliado,
    /// Inimigo.
    Inimigo,
    /// Objetivo (fora do alcance, fica preso na borda do mapa).
    Objetivo,
    /// Item no chão.
    Item,
    /// Loja ou personagem com quem negociar.
    Loja,
    /// Veículo ou corredor.
    Veiculo,
}

/// Marca do minimapa.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarcaMapa {
    /// Posição no plano do mapa, no mundo: `(x, z)` em 3D, `(x, -y)` em 2D.
    pub posicao: (f32, f32),
    /// Tipo.
    pub tipo: TipoMarca,
    /// Cor (`#hex` ou nome do tema; vazio = a do tipo).
    pub cor: String,
}

/// Minimapa em volta do jogador.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MinimapaUi {
    /// Centro do mapa (o jogador), no mesmo plano das marcas.
    pub centro: (f32, f32),
    /// Para onde o jogador olha, radianos em torno de +Y: 0 = −Z (alto do mapa), positivo =
    /// anti-horário visto de cima (o ângulo de `Quat::from_rotation_y`).
    pub guinada: f32,
    /// Distância do centro à borda, m.
    pub alcance: f32,
    /// Marcas.
    pub marcas: Vec<MarcaMapa>,
}

impl MinimapaUi {
    /// Posição de um ponto do mundo no mapa: x para a direita e y para baixo, com 1 na borda.
    /// Com `girar`, a frente do jogador fica no alto.
    pub fn projetar(&self, ponto: (f32, f32), girar: bool) -> (f32, f32) {
        let alcance = self.alcance.max(1e-3);
        let dx = (ponto.0 - self.centro.0) / alcance;
        let dz = (ponto.1 - self.centro.1) / alcance;
        if girar {
            let (s, c) = self.guinada.sin_cos();
            (dx * c - dz * s, dx * s + dz * c)
        } else {
            (dx, dz)
        }
    }
}

/// Receita de fabricação.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReceitaUi {
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// Descrição (ingredientes, por exemplo).
    pub descricao: String,
    /// Ícone (relativo à pasta `ui/`; vazio = inicial do nome).
    pub icone: String,
    /// Dá para fazer agora.
    pub disponivel: bool,
    /// Por que não.
    pub motivo: Option<String>,
}

/// Construção que o jogador pode erguer (mesmos campos de uma receita).
pub type ConstrucaoUi = ReceitaUi;

/// Oferta de uma loja.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OfertaUi {
    /// Id do item.
    pub item: String,
    /// Nome do item.
    pub nome: String,
    /// Ícone (relativo à pasta `ui/`).
    pub icone: String,
    /// Preço para o jogador comprar (`None` = não vende).
    pub compra: Option<u32>,
    /// Preço que a loja paga (`None` = não compra).
    pub venda: Option<u32>,
    /// Estoque (`None` = infinito).
    pub estoque: Option<u32>,
}

/// Loja aberta.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LojaUi {
    /// Id.
    pub id: String,
    /// Nome.
    pub nome: String,
    /// Dinheiro do jogador.
    pub saldo: u32,
    /// Ofertas.
    pub ofertas: Vec<OfertaUi>,
}

/// Fim da fase.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultadoUi {
    /// Venceu (senão, perdeu).
    pub venceu: bool,
    /// Motivo.
    pub motivo: String,
    /// Tempo de jogo, s.
    pub tempo_s: f64,
    /// Mortes do jogador.
    pub mortes: u32,
    /// Há outra fase depois desta: sem ela, o botão "Próxima fase" só levaria ao menu.
    pub tem_proxima: bool,
}

/// Linha do placar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinhaPlacar {
    /// Posição (1 = primeiro).
    pub posicao: u32,
    /// Nome.
    pub nome: String,
    /// Resultado já em texto (pontos, tempo...).
    pub valor: String,
    /// É o jogador (linha destacada).
    pub jogador: bool,
}

/// Placa de vídeo.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacaVideoUi {
    /// Id (vai no comando de escolha).
    pub id: String,
    /// Nome para exibir.
    pub nome: String,
}

/// Jogo salvo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveUi {
    /// Id (`"rapido"`, `"slot_1"`): vai no comando de carregar.
    pub id: String,
    /// Nome para exibir.
    pub nome: String,
    /// Data e hora já em texto.
    pub data: String,
    /// Cena.
    pub cena: String,
    /// Tempo de jogo, s.
    pub tempo_s: f64,
    /// Por que o save não abre nesta versão (`None` = abre). Na lista: `item.incompativel` e
    /// `item.motivo`.
    pub motivo: Option<String>,
}

/// Tempo como `m:ss`, com centésimos (`m:ss,cc`) se pedido.
pub fn texto_tempo(segundos: f64, centesimos: bool) -> String {
    let s = if segundos.is_finite() {
        segundos.max(0.0)
    } else {
        0.0
    };
    if centesimos {
        let c = (s * 100.0).round() as u64;
        format!("{}:{:02},{:02}", c / 6000, c / 100 % 60, c % 100)
    } else {
        let t = s.floor() as u64;
        format!("{}:{:02}", t / 60, t % 60)
    }
}

// ---------------------------------------------------------------- valores para as expressões

/// Monta um mapa só com os campos presentes.
fn mapa<const N: usize>(campos: [(&str, Option<Value>); N]) -> Value {
    let mut m = ValueMap::new();
    for (k, v) in campos {
        if let Some(v) = v {
            m.insert(k.to_string(), v);
        }
    }
    Value::Map(m)
}

fn txt(s: &str) -> Option<Value> {
    Some(Value::Text(s.to_string()))
}

fn int(v: impl Into<i64>) -> Option<Value> {
    Some(Value::Int(v.into()))
}

fn real(v: f64) -> Option<Value> {
    Some(Value::Float(v))
}

fn boo(v: bool) -> Option<Value> {
    Some(Value::Bool(v))
}

fn qtd(n: usize) -> Option<Value> {
    Some(Value::Int(n as i64))
}

fn fracao(v: f32, maximo: f32) -> f64 {
    if maximo > 0.0 {
        (v / maximo).clamp(0.0, 1.0) as f64
    } else {
        0.0
    }
}

pub(crate) fn valor_combate(c: Option<&CombateUi>) -> Value {
    let Some(c) = c else {
        return mapa([("ativo", boo(false))]);
    };
    mapa([
        ("ativo", boo(true)),
        ("vida", real(c.vida as f64)),
        ("vida_max", real(c.vida_max as f64)),
        ("fracao", real(fracao(c.vida, c.vida_max))),
        ("arma", txt(&c.arma)),
        (
            "arma_nome",
            txt(if c.arma_nome.is_empty() {
                &c.arma
            } else {
                &c.arma_nome
            }),
        ),
        ("tem_arma", boo(!c.arma.is_empty())),
        ("usa_municao", boo(c.pente.is_some())),
        ("pente", c.pente.and_then(int)),
        ("reserva", c.reserva.and_then(int)),
        ("reserva_infinita", boo(c.reserva.is_none())),
        ("recarregando", boo(c.recarga.is_some())),
        ("recarga", c.recarga.and_then(|r| real(r as f64))),
        ("invulneravel", boo(c.invulneravel)),
        ("armas", qtd(c.armas.len())),
    ])
}

pub(crate) fn valor_necessidades(l: &[NecessidadeUi]) -> Value {
    let mut m = ValueMap::new();
    for n in l {
        m.insert(n.id.clone(), valor_necessidade(n));
    }
    m.insert("quantidade".to_string(), Value::Int(l.len() as i64));
    Value::Map(m)
}

pub(crate) fn valor_necessidade(n: &NecessidadeUi) -> Value {
    mapa([
        ("id", txt(&n.id)),
        ("nome", txt(if n.nome.is_empty() { &n.id } else { &n.nome })),
        ("valor", real(n.valor as f64)),
        ("maximo", real(n.maximo as f64)),
        ("fracao", real(fracao(n.valor, n.maximo))),
    ])
}

pub(crate) fn valor_corrida(c: Option<&CorridaUi>) -> Value {
    let Some(c) = c else {
        return mapa([("ativa", boo(false))]);
    };
    let j = c.do_jogador();
    mapa([
        ("ativa", boo(true)),
        ("id", txt(&c.id)),
        ("voltas", int(c.voltas)),
        ("contagem", real(c.contagem_s)),
        ("largou", boo(c.contagem_s <= 0.0)),
        ("tempo", real(c.tempo_s)),
        ("corredores", qtd(c.corredores.len())),
        ("posicao", j.and_then(|j| int(j.posicao))),
        ("volta", j.and_then(|j| int(j.volta.min(c.voltas.max(1))))),
        (
            "melhor_volta",
            j.and_then(|j| j.melhor_volta_s).and_then(real),
        ),
        ("chegada", j.and_then(|j| j.chegada_s).and_then(real)),
        ("terminou", boo(j.is_some_and(|j| j.chegada_s.is_some()))),
    ])
}

pub(crate) fn valor_corredor(c: &CorredorUi) -> Value {
    mapa([
        ("id", txt(&c.entidade)),
        ("nome", txt(nome_corredor(c))),
        ("posicao", int(c.posicao)),
        ("volta", int(c.volta)),
        ("melhor_volta", c.melhor_volta_s.and_then(real)),
        ("chegada", c.chegada_s.and_then(real)),
        ("terminou", boo(c.chegada_s.is_some())),
        ("jogador", boo(c.jogador)),
    ])
}

fn nome_corredor(c: &CorredorUi) -> &str {
    if c.nome.is_empty() {
        &c.entidade
    } else {
        &c.nome
    }
}

pub(crate) fn valor_minimapa(m: Option<&MinimapaUi>) -> Value {
    let Some(m) = m else {
        return mapa([("ativo", boo(false))]);
    };
    mapa([
        ("ativo", boo(true)),
        ("marcas", qtd(m.marcas.len())),
        ("alcance", real(m.alcance as f64)),
        ("guinada", real(m.guinada as f64)),
    ])
}

/// Resumo de receitas ou construções.
pub(crate) fn valor_receitas(l: &[ReceitaUi]) -> Value {
    mapa([
        ("quantidade", qtd(l.len())),
        (
            "disponiveis",
            qtd(l.iter().filter(|r| r.disponivel).count()),
        ),
    ])
}

pub(crate) fn valor_receita(r: &ReceitaUi) -> Value {
    mapa([
        ("id", txt(&r.id)),
        ("nome", txt(if r.nome.is_empty() { &r.id } else { &r.nome })),
        ("descricao", txt(&r.descricao)),
        ("icone", txt(&r.icone)),
        ("disponivel", boo(r.disponivel)),
        ("motivo", r.motivo.as_deref().and_then(txt)),
    ])
}

pub(crate) fn valor_loja(l: Option<&LojaUi>) -> Value {
    let Some(l) = l else {
        return mapa([("ativa", boo(false))]);
    };
    mapa([
        ("ativa", boo(true)),
        ("id", txt(&l.id)),
        ("nome", txt(if l.nome.is_empty() { &l.id } else { &l.nome })),
        ("saldo", int(l.saldo)),
        ("ofertas", qtd(l.ofertas.len())),
    ])
}

pub(crate) fn valor_oferta(o: &OfertaUi, saldo: u32, possui: u32) -> Value {
    let esgotado = o.estoque == Some(0);
    mapa([
        ("id", txt(&o.item)),
        (
            "nome",
            txt(if o.nome.is_empty() { &o.item } else { &o.nome }),
        ),
        ("icone", txt(&o.icone)),
        ("compra", o.compra.and_then(int)),
        ("venda", o.venda.and_then(int)),
        ("estoque", o.estoque.and_then(int)),
        ("esgotado", boo(esgotado)),
        (
            "situacao",
            txt(&match o.estoque {
                Some(0) => "Esgotado".to_string(),
                Some(n) => format!("Restam {n}"),
                None => String::new(),
            }),
        ),
        ("possui", int(possui)),
        (
            "pode_comprar",
            boo(!esgotado && o.compra.is_some_and(|p| p <= saldo)),
        ),
        ("pode_vender", boo(o.venda.is_some() && possui > 0)),
    ])
}

pub(crate) fn valor_resultado(r: Option<&ResultadoUi>) -> Value {
    let Some(r) = r else {
        return mapa([("ativo", boo(false))]);
    };
    mapa([
        ("ativo", boo(true)),
        ("venceu", boo(r.venceu)),
        ("motivo", txt(&r.motivo)),
        ("tempo", real(r.tempo_s)),
        ("mortes", int(r.mortes)),
        ("tem_proxima", boo(r.tem_proxima)),
    ])
}

pub(crate) fn valor_linha_placar(l: &LinhaPlacar) -> Value {
    mapa([
        ("posicao", int(l.posicao)),
        ("nome", txt(&l.nome)),
        ("valor", txt(&l.valor)),
        ("jogador", boo(l.jogador)),
    ])
}

pub(crate) fn valor_save(s: &SaveUi) -> Value {
    mapa([
        ("id", txt(&s.id)),
        ("nome", txt(if s.nome.is_empty() { &s.id } else { &s.nome })),
        ("data", txt(&s.data)),
        ("cena", txt(&s.cena)),
        ("tempo", real(s.tempo_s)),
        ("incompativel", boo(s.motivo.is_some())),
        ("motivo", txt(s.motivo.as_deref().unwrap_or_default())),
        (
            "detalhe",
            match &s.motivo {
                Some(m) => txt(&format!("Não abre nesta versão: {m}")),
                None => txt(&format!("{}   {}", s.cena, s.data)),
            },
        ),
    ])
}

/// Placar de uma corrida: na ordem dos corredores, com o tempo final ou a volta atual.
pub fn placar_da_corrida(c: &CorridaUi) -> Vec<LinhaPlacar> {
    c.corredores
        .iter()
        .map(|k| LinhaPlacar {
            posicao: k.posicao,
            nome: nome_corredor(k).to_string(),
            valor: match k.chegada_s {
                Some(t) => texto_tempo(t, true),
                None => format!("volta {}/{}", k.volta.min(c.voltas.max(1)), c.voltas),
            },
            jogador: k.jogador,
        })
        .collect()
}

#[cfg(test)]
mod testes {
    use super::*;

    fn perto(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
    }

    #[test]
    fn tempo_em_texto() {
        assert_eq!(texto_tempo(83.456, true), "1:23,46");
        assert_eq!(texto_tempo(59.999, true), "1:00,00");
        assert_eq!(texto_tempo(83.9, false), "1:23");
        assert_eq!(texto_tempo(-2.0, false), "0:00");
        assert_eq!(texto_tempo(f64::NAN, true), "0:00,00");
    }

    #[test]
    fn mapa_poe_a_frente_no_alto() {
        let m = MinimapaUi {
            centro: (10.0, 5.0),
            guinada: std::f32::consts::FRAC_PI_2,
            alcance: 20.0,
            marcas: Vec::new(),
        };
        // girado +90°, o jogador olha para −X: o que está lá fica no alto do mapa
        assert!(perto(m.projetar((0.0, 5.0), true), (0.0, -0.5)));
        // sem girar, −X fica à esquerda e +Z embaixo
        assert!(perto(m.projetar((0.0, 5.0), false), (-0.5, 0.0)));
        assert!(perto(m.projetar((10.0, 15.0), false), (0.0, 0.5)));
    }

    #[test]
    fn combate_ausente_so_diz_que_nao_ha() {
        let v = valor_combate(None);
        assert_eq!(v.get("ativo"), Some(&Value::Bool(false)));
        assert_eq!(v.get("vida"), None);
        let v = valor_combate(Some(&CombateUi {
            vida: 30.0,
            vida_max: 120.0,
            arma: "arco".into(),
            pente: Some(7),
            ..Default::default()
        }));
        assert_eq!(v.get("fracao"), Some(&Value::Float(0.25)));
        assert_eq!(v.get("arma_nome"), Some(&Value::Text("arco".into())));
        assert_eq!(v.get("pente"), Some(&Value::Int(7)));
        assert_eq!(v.get("reserva"), None);
        assert_eq!(v.get("reserva_infinita"), Some(&Value::Bool(true)));
    }

    #[test]
    fn oferta_diz_o_que_da_para_fazer() {
        let o = OfertaUi {
            item: "pao".into(),
            compra: Some(5),
            venda: Some(2),
            estoque: Some(3),
            ..Default::default()
        };
        let v = valor_oferta(&o, 4, 1);
        assert_eq!(v.get("pode_comprar"), Some(&Value::Bool(false)));
        assert_eq!(v.get("pode_vender"), Some(&Value::Bool(true)));
        let v = valor_oferta(
            &OfertaUi {
                estoque: Some(0),
                ..o
            },
            100,
            0,
        );
        assert_eq!(v.get("pode_comprar"), Some(&Value::Bool(false)));
        assert_eq!(v.get("pode_vender"), Some(&Value::Bool(false)));
    }

    #[test]
    fn placar_sai_da_corrida() {
        let c = CorridaUi {
            voltas: 3,
            corredores: vec![
                CorredorUi {
                    entidade: "rival".into(),
                    posicao: 1,
                    volta: 4,
                    chegada_s: Some(90.5),
                    ..Default::default()
                },
                CorredorUi {
                    entidade: "carro".into(),
                    nome: "Você".into(),
                    posicao: 2,
                    volta: 3,
                    jogador: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let p = placar_da_corrida(&c);
        assert_eq!(p[0].nome, "rival");
        assert_eq!(p[0].valor, "1:30,50");
        assert_eq!(p[1].valor, "volta 3/3");
        assert!(p[1].jogador);
    }
}
