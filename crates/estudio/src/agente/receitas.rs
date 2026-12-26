//! O pedido de uma peça, lido do jeito que a pessoa falou: "uma mesa rústica de 2 metros com 3 gavetas",
//! "mais baixinha", "tira duas prateleiras". A engine reconhece a peça, as medidas, a cor e o material; o
//! modelo só completa o que sobrar ("para 8 pessoas"). As receitas vêm do add-on do Blender.

use super::internas::sem_acento;
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// As receitas que o add-on sabe montar (`receitas.json`).
#[derive(Clone, Debug, Default, Deserialize)]
pub(super) struct Livro {
    pub receitas: Vec<Receita>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Receita {
    pub nome: String,
    palavras: Vec<String>,
    em_ingles: Vec<String>,
    pub material: String,
    pub tecido: bool,
    pub medidas: Vec<Medida>,
}

#[derive(Clone, Debug, Deserialize)]
pub(super) struct Medida {
    pub nome: String,
    tipo: String,
    pub minimo: f64,
    pub comum: f64,
    pub maximo: f64,
    pub sobre: String,
}

impl Medida {
    pub fn quantas(&self) -> bool {
        self.tipo == "quantas"
    }
}

/// Mudança numa medida.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Troca {
    Valor(f64),
    Fator(f64),
    Soma(f64),
}

/// Cor dita: uma cor, ou clarear e escurecer a que está lá.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Cor {
    Hex(String),
    Fator(f64),
}

/// O que se entendeu de um pedido.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Lido {
    pub medidas: Vec<(String, Troca)>,
    pub estilo: Option<&'static str>,
    pub material: Option<&'static str>,
    pub cor: Option<Cor>,
    pub cor_do_tecido: Option<Cor>,
    /// Palavras com sentido que ninguém entendeu: aí vale perguntar ao modelo.
    pub sobrou: Vec<String>,
}

impl Lido {
    pub fn vazio(&self) -> bool {
        self.medidas.is_empty()
            && self.estilo.is_none()
            && self.material.is_none()
            && self.cor.is_none()
            && self.cor_do_tecido.is_none()
    }
}

/// Palavras de um texto, sem acento e sem pontuação; número e unidade colados saem separados.
fn palavras(t: &str) -> Vec<String> {
    let mut v = Vec::new();
    for p in sem_acento(t).split_whitespace() {
        let p = p.trim_matches(|c: char| !c.is_alphanumeric() && c != '#');
        let fim = p
            .find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.'))
            .unwrap_or(p.len());
        if fim > 0 && fim < p.len() && p[..fim].contains(|c: char| c.is_ascii_digit()) {
            v.push(p[..fim].to_string());
            v.push(p[fim..].to_string());
        } else if !p.is_empty() {
            v.push(p.to_string());
        }
    }
    v
}

fn plural_de(p: &str, base: &str) -> bool {
    p == base
        || p.strip_prefix(base).is_some_and(|f| f == "s" || f == "es")
        || base
            .strip_suffix("ao")
            .is_some_and(|b| p == format!("{b}oes"))
        || base
            .strip_suffix("il")
            .is_some_and(|b| p == format!("{b}is"))
        || base
            .strip_suffix('l')
            .is_some_and(|b| p.strip_prefix(b).is_some_and(|f| f == "is") && base.len() > 3)
}

/// Depois destas, a palavra é um lugar ou um complemento, e não a coisa pedida.
const LIGA: &[&str] = &[
    "da", "do", "das", "dos", "na", "no", "nas", "nos", "de", "pela", "pelo", "com", "ao", "sobre",
    "sob", "ate", "dessa", "desse", "desta", "deste", "nessa", "nesse", "nesta", "neste", "sem",
];
/// Antes de uma peça que já existe.
const DEFINE: &[&str] = &[
    "a", "o", "as", "os", "essa", "esse", "esta", "este", "aquela", "aquele", "minha", "meu", "da",
    "do", "das", "dos", "na", "no", "dessa", "desse", "desta", "deste", "nessa", "nesse",
];
/// Começos de pedido de coisa nova.
const FAZER: &[&str] = &[
    "faz",
    "faca",
    "fazer",
    "faze",
    "cria",
    "crie",
    "criar",
    "monta",
    "monte",
    "montar",
    "modela",
    "modele",
    "modelar",
    "constroi",
    "construa",
    "construir",
    "quero",
    "queria",
    "preciso",
    "gera",
    "gere",
    "gerar",
    "desenha",
    "desenhe",
    "coloca",
    "coloque",
    "colocar",
    "poe",
    "ponha",
    "bota",
    "bote",
    "botar",
    "adiciona",
    "adicione",
    "adicionar",
    "acrescenta",
    "acrescente",
];
/// Pedidos que mexem numa peça que já existe.
const MEXER: &[&str] = &[
    "tira", "tire", "tirar", "remove", "remova", "retira", "retire", "deixa", "deixe", "deixar",
    "muda", "mude", "mudar", "troca", "troque", "trocar", "pinta", "pinte", "pintar", "aumenta",
    "aumente", "diminui", "diminua",
];
const POR_NO_JOGO: &[&str] = &[
    "coloca", "coloque", "colocar", "poe", "ponha", "bota", "bote", "botar", "traz", "traga",
    "trazer", "leva", "leve", "levar", "manda", "mande", "mandar", "importa", "importe",
    "importar", "adiciona", "adicione",
];
/// Coisas que usam o nome de uma peça e não são ela.
const NAO_E: &[(&str, &[&str])] = &[
    ("mesa", &["sinuca", "bilhar", "som", "ping", "pebolim"]),
    ("banco", &["dados", "dinheiro", "carro"]),
    (
        "caixa",
        &[
            "agua",
            "d'agua",
            "som",
            "correio",
            "eletronico",
            "registradora",
            "preta",
            "ferramentas",
        ],
    ),
    ("placa", &["video", "carro", "transito", "solar", "captura"]),
    ("escada", &["rolante", "mao", "corda", "caracol"]),
    ("cadeira", &["rodas", "balanco", "dentista"]),
    ("cama", &["elastica", "gato"]),
    ("grade", &["programacao", "horarios"]),
    ("porta", &["malas", "retrato", "copos", "avioes"]),
];

impl Livro {
    pub fn ler(v: &Value) -> Self {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }

    pub fn receita(&self, nome: &str) -> Option<&Receita> {
        self.receitas.iter().find(|r| r.nome == nome)
    }

    /// Peças citadas, na ordem: (receita, posição da palavra). Conta também "guarda roupa", em duas.
    fn citadas(&self, p: &[String]) -> Vec<(&Receita, usize)> {
        (0..p.len())
            .filter_map(|i| {
                let duas = p.get(i + 1).map(|b| format!("{} {b}", p[i]));
                let r = self.receitas.iter().find(|r| {
                    r.palavras.iter().any(|b| {
                        plural_de(&p[i], b) || duas.as_ref().is_some_and(|d| plural_de(d, b))
                    })
                })?;
                let outra = NAO_E.iter().any(|(n, l)| {
                    plural_de(&p[i], n)
                        && p[i + 1..].iter().take(2).any(|x| l.contains(&x.as_str()))
                });
                (!outra).then_some((r, i))
            })
            .collect()
    }

    /// A peça nova que o pedido quer: a coisa, e não o lugar dela ("um cachorro na cadeira" não é cadeira).
    pub fn nova(&self, pedido: &str) -> Option<&Receita> {
        let p = palavras(pedido);
        // "Tira uma prateleira", "troca a cor": mexe no que existe.
        if p.iter().any(|x| MEXER.contains(&x.as_str())) {
            return None;
        }
        let pede = |x: &String| FAZER.contains(&x.as_str()) || ["um", "uma"].contains(&x.as_str());
        if !p.iter().any(pede) && p.first().and_then(|x| inteiro(x)).is_none() {
            return None;
        }
        // Regra do jogo não é peça: "quando o jogador abrir uma porta".
        if p.iter()
            .any(|x| ["quando", "se", "sempre"].contains(&x.as_str()))
        {
            return None;
        }
        let (r, i) = self.citadas(&p).into_iter().next()?;
        // Outra coisa pedida antes: "uma lâmpada em cima de uma mesa".
        let coisa_antes = p[..i].iter().enumerate().any(|(k, x)| {
            ["um", "uma", "uns", "umas"].contains(&x.as_str()) && k + 1 < i && !solta(&p[k + 1])
        });
        let antes = i.checked_sub(1).map(|k| p[k].as_str()).unwrap_or("");
        let lugar = LIGA.contains(&antes) || DEFINE.contains(&antes);
        (!coisa_antes && !lugar).then_some(r)
    }

    /// As partes de um pedido: "uma mesa e duas cadeiras", "faz um banco e traz para o jogo".
    pub fn dividir(&self, pedido: &str) -> Vec<String> {
        pedacos(self, pedido)
    }

    /// O pedido fala mesmo de uma peça desta receita: pelo nome, por uma parte dela ou, logo depois de
    /// mexer nela, sem citar outra coisa. `conhecidas`: nomes da cena, que servem de lugar.
    pub fn fala_dela(
        &self,
        r: &Receita,
        pedido: &str,
        recente: bool,
        conhecidas: &[String],
    ) -> bool {
        let p = palavras(pedido);
        // "Perto da casa" cita a casa como lugar; em "deixa a casa maior", ela é a coisa.
        let lugar = depois_do_lugar(pedido);
        let citada = self.citadas(&p).iter().any(|(x, _)| x.nome == r.nome);
        let parte = recente
            && p.iter()
                .any(|x| da_peca(x).is_some() || r.contada(x).is_some());
        citada
            || parte
            || recente
                && r.ler(pedido, false)
                    .sobrou
                    .iter()
                    .all(|x| conhecidas.contains(x) && lugar.contains(x))
    }

    /// "Põe uma porta no armário", "mais uma porta": parte de uma peça que existe, e não peça nova.
    pub fn e_parte_dela(&self, r: &Receita, pedido: &str) -> bool {
        let p = palavras(pedido);
        let v = self.citadas(&p);
        let Some((_, i)) = v.first() else {
            return false;
        };
        let definida = v
            .iter()
            .any(|(x, k)| x.nome == r.nome && *k > 0 && DEFINE.contains(&p[k - 1].as_str()));
        r.contada(&p[*i]).is_some() && (definida || p.iter().any(|x| x == "mais"))
    }

    /// Receita citada em qualquer lugar do pedido.
    pub fn citada(&self, pedido: &str) -> Option<&Receita> {
        self.citadas(&palavras(pedido)).first().map(|(r, _)| *r)
    }

    /// Receita da coisa descrita em inglês pelo modelo: o núcleo, e não o complemento.
    pub fn em_ingles(&self, objeto: &str) -> Option<&Receita> {
        let p = palavras(objeto);
        let fim = p
            .iter()
            .position(|x| ["with", "of", "for", "made", "in", "and", "on"].contains(&x.as_str()))
            .unwrap_or(p.len());
        let nucleo = p[..fim].last()?;
        self.receitas
            .iter()
            .find(|r| r.em_ingles.iter().any(|b| plural_de(nucleo, b)))
    }

    /// Entre as peças que existem (nome, receita), a de que o pedido fala. `ultima` é a que se mexeu por último.
    pub fn qual<'a>(
        &self,
        pedido: &str,
        pecas: &'a [(String, String)],
        ultima: Option<&'a str>,
    ) -> Option<&'a str> {
        let p = palavras(pedido);
        // O nome inteiro, como "mesa_2" ou "mesa 2".
        let junto = p.join("_");
        let pelo_nome = pecas
            .iter()
            .filter(|(n, _)| n.contains('_') && junto.contains(&super::atalhos::simples(n)))
            .max_by_key(|(n, _)| n.len());
        if let Some((n, _)) = pelo_nome {
            return Some(n);
        }
        let dono = |r: &str| {
            pecas
                .iter()
                .any(|(n, x)| Some(n.as_str()) == ultima && x == r)
        };
        // "tira a porta do armário": quem tem portas é o armário.
        for (r, _) in self.citadas(&p).into_iter().rev() {
            if dono(&r.nome) {
                return ultima;
            }
            if let Some((n, _)) = pecas.iter().rev().find(|(_, x)| *x == r.nome) {
                return Some(n);
            }
        }
        ultima
    }
}

/// Pedaço de um pedido com várias coisas.
fn pedacos(l: &Livro, pedido: &str) -> Vec<String> {
    let brutas: Vec<&str> = pedido.split_whitespace().collect();
    let p: Vec<String> = brutas
        .iter()
        .map(|x| palavras(x).into_iter().next().unwrap_or_default())
        .collect();
    let mut cortes = vec![0];
    let mut atual = None;
    for i in 0..p.len() {
        if atual.is_none() {
            atual = l.citadas(&p[i..=i]).first().map(|(r, _)| *r);
        }
        let virgula = i > 0 && brutas[i - 1].ends_with([',', ';', '.', '!']);
        let comeco = if p[i] == "e" || p[i] == "depois" {
            i + 1
        } else {
            i
        };
        if i == 0 || comeco >= p.len() || !(virgula || comeco > i) {
            continue;
        }
        let verbo = |x: &str| FAZER.contains(&x) || POR_NO_JOGO.contains(&x);
        let mut k = comeco;
        while k < p.len() && (verbo(&p[k]) || ["depois", "tambem", "e"].contains(&p[k].as_str())) {
            k += 1;
        }
        // "e uma cadeira": outra peça, se não for parte da de agora ("e uma porta" no armário).
        let outra = inteiro(p.get(k).map_or("", String::as_str)).is_some()
            && p[k + 1..].iter().take(2).any(|x| {
                l.citadas(std::slice::from_ref(x))
                    .first()
                    .is_some_and(|(r, _)| {
                        atual.is_none_or(|a: &Receita| a.nome != r.nome && a.contada(x).is_none())
                    })
            });
        let conta_na_atual = p[k..]
            .iter()
            .take(3)
            .any(|x| atual.is_some_and(|a: &Receita| a.contada(x).is_some()));
        if outra || k > comeco && !conta_na_atual {
            cortes.push(i);
            atual = None;
        }
    }
    cortes.push(p.len());
    cortes
        .windows(2)
        .map(|c| {
            let mut v = &brutas[c[0]..c[1]];
            while v
                .first()
                .is_some_and(|x| ["e", "depois"].contains(&x.to_lowercase().as_str()))
            {
                v = &v[1..];
            }
            v.join(" ")
        })
        .filter(|x| !x.is_empty())
        .collect()
}

/// Palavra que descreve, e não a coisa: "uma bela mesa", "uma grande caixa".
fn solta(p: &str) -> bool {
    [
        "bela", "belo", "bonita", "bonito", "boa", "bom", "nova", "novo", "outra", "outro",
        "velha", "velho", "simples", "linda", "lindo", "bem",
    ]
    .contains(&p)
        || tamanho(p).is_some()
}

/// A pessoa mandou fazer por imagem.
pub(super) fn por_imagem(pedido: &str) -> bool {
    let t = sem_acento(pedido);
    if com_referencia(pedido) {
        return false;
    }
    [
        "por imagem",
        "pela imagem",
        "com imagem",
        "de uma imagem",
        "da imagem",
        "por foto",
        "por ia",
    ]
    .iter()
    .any(|p| t.contains(p))
}

/// Os dois jeitos de fazer um móvel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Jeito {
    /// De uma imagem, com o gerador bom: aparência única, sem mudar por medida.
    Bonita,
    /// Por receita: leve, na medida e fácil de mudar.
    Leve,
}

/// O jeito que a pessoa pediu, se pediu.
pub(super) fn jeito(pedido: &str) -> Option<Jeito> {
    let p = palavras(pedido);
    let comeca = |l: &[&str]| p.iter().any(|x| l.iter().any(|b| x.starts_with(b)));
    if comeca(&["leve"]) && !comeca(&["leve-", "levemente"]) && !p.iter().any(|x| x == "jogo")
        || sem_acento(pedido).contains("facil de mudar")
        || comeca(&["receita"])
    {
        Some(Jeito::Leve)
    } else if por_imagem(pedido)
        || comeca(&["unica", "unico", "detalhad", "realista", "caprichad"])
        // "uma mesa bonita" é só jeito de falar; "a bonita" e "mais bonita" escolhem.
        || p.windows(2).any(|w| {
            ["a", "o", "mais"].contains(&w[0].as_str()) && ["bonita", "bonito"].contains(&w[1].as_str())
        })
    {
        Some(Jeito::Bonita)
    } else {
        None
    }
}

/// A pessoa quer a receita preenchida olhando uma imagem gerada antes (experiência).
pub(super) fn com_referencia(pedido: &str) -> bool {
    sem_acento(pedido).contains("referencia")
}

/// O pedido leva a peça para a cena: "coloca", "traz para o jogo".
pub(super) fn quer_no_jogo(pedido: &str) -> bool {
    let p = palavras(pedido);
    let tem = |l: &[&str]| p.iter().any(|x| l.contains(&x.as_str()));
    let lugar = tem(&["jogo", "cena", "fase", "mundo", "mapa"]);
    // "perto da casa" já é um lugar do jogo; "coloca uma gaveta" não é.
    let perto = tem(&["perto", "lado", "frente", "atras"]);
    tem(POR_NO_JOGO) && (lugar || perto) || lugar && tem(&["la", "agora", "pro", "para", "pra"])
}

/// Coloca coisa nova sem dizer onde: "coloca um poste".
pub(super) fn colocar(pedido: &str) -> bool {
    palavras(pedido)
        .iter()
        .any(|x| POR_NO_JOGO.contains(&x.as_str()))
}

/// Palavras depois de "perto", "ao lado", "na frente": o que serve de referência no jogo.
pub(super) fn depois_do_lugar(pedido: &str) -> Vec<String> {
    let p = palavras(pedido);
    let i = p.iter().position(|x| {
        [
            "perto", "lado", "frente", "atras", "direita", "esquerda", "junto",
        ]
        .contains(&x.as_str())
    });
    i.map_or(Vec::new(), |i| p[i + 1..].to_vec())
}

/// Lado dito, no jogo.
pub(super) fn lado(pedido: &str) -> &'static str {
    let p = palavras(pedido);
    let tem = |x: &str| p.iter().any(|y| y == x);
    if tem("esquerda") {
        "esquerda"
    } else if tem("frente") {
        "frente"
    } else if tem("atras") {
        "atras"
    } else {
        "direita"
    }
}

/// O que as medidas de uma peça medem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Eixo {
    Altura,
    Largura,
    Comprimento,
    Fundo,
    Grossura,
    Tudo,
}

/// Adjetivo de tamanho: eixo e se cresce.
fn tamanho(p: &str) -> Option<(Eixo, bool)> {
    let radicais: &[(&str, Eixo, bool)] = &[
        ("alt", Eixo::Altura, true),
        ("baix", Eixo::Altura, false),
        ("larg", Eixo::Largura, true),
        ("estreit", Eixo::Largura, false),
        ("comprid", Eixo::Comprimento, true),
        ("curt", Eixo::Comprimento, false),
        ("fund", Eixo::Fundo, true),
        ("ras", Eixo::Fundo, false),
        ("gross", Eixo::Grossura, true),
        ("fin", Eixo::Grossura, false),
        ("pequen", Eixo::Tudo, false),
        ("enorm", Eixo::Tudo, true),
    ];
    const FINS: &[&str] = &[
        "o", "a", "os", "as", "e", "es", "ao", "ona", "inho", "inha", "inhos", "inhas", "issimo",
        "issima",
    ];
    match p {
        "maior" | "maiores" | "grande" | "grandes" | "grandao" | "grandona" | "gigante" => {
            return Some((Eixo::Tudo, true));
        }
        "menor" | "menores" | "mini" | "miudo" | "miuda" => return Some((Eixo::Tudo, false)),
        "aumenta" | "aumente" | "aumentar" => return Some((Eixo::Tudo, true)),
        "diminui" | "diminua" | "diminuir" => return Some((Eixo::Tudo, false)),
        _ => {}
    }
    radicais
        .iter()
        .find(|(r, ..)| p.strip_prefix(r).is_some_and(|f| FINS.contains(&f)))
        .map(|(_, e, s)| (*e, *s))
}

/// Nome de medida: "altura", "largura".
fn substantivo(p: &str) -> Option<Eixo> {
    Some(match p {
        "altura" => Eixo::Altura,
        "largura" => Eixo::Largura,
        "comprimento" | "extensao" => Eixo::Comprimento,
        "profundidade" => Eixo::Fundo,
        "grossura" | "espessura" => Eixo::Grossura,
        "diametro" => Eixo::Largura,
        _ => return None,
    })
}

/// Parte citada, que escolhe entre medidas parecidas.
fn da_peca(p: &str) -> Option<&'static str> {
    [
        ("perna", "pernas"),
        ("pe", "pernas"),
        ("encosto", "encosto"),
        ("cabeceira", "cabeceira"),
        ("assento", "assento"),
        ("painel", "painel"),
        ("degrau", "degrau"),
    ]
    .iter()
    .find(|(b, _)| plural_de(p, b))
    .map(|(_, n)| *n)
}

impl Receita {
    fn medida(&self, nome: &str) -> Option<&Medida> {
        self.medidas.iter().find(|m| m.nome == nome)
    }

    /// Altura da peça nas medidas comuns, m.
    pub fn altura_comum(&self) -> f64 {
        let c = |n: &str| self.medida(n).map(|m| m.comum);
        let assento = c("altura_do_assento").zip(c("altura_do_encosto"));
        c("altura")
            .or_else(|| assento.map(|(a, b)| a + b))
            .or_else(|| c("degraus").zip(c("altura_do_degrau")).map(|(n, d)| n * d))
            .unwrap_or(1.0)
    }

    /// A peça em inglês, para gerar a imagem dela.
    pub fn descrever_em_ingles(&self, estilo: &str, material: &str) -> String {
        let estilo = match estilo {
            "rustico" => "rustic ",
            "moderno" => "modern ",
            _ => "",
        };
        let material = match material {
            "metal" => "metal",
            "pedra" => "stone",
            "tecido" => "wooden upholstered",
            _ => "wooden",
        };
        let coisa = self.em_ingles.first().map_or("object", String::as_str);
        format!("a {estilo}{material} {coisa}")
    }

    /// O pedido mexe numa parte ou numa quantidade, o que só a receita sabe fazer.
    pub fn so_por_receita(&self, l: &Lido) -> bool {
        let tudo = self
            .medidas
            .iter()
            .filter(|m| !m.quantas() && !m.nome.starts_with("grossura"));
        !l.medidas.is_empty() && l.medidas.len() < tudo.count().max(2) || l.material.is_some()
    }

    /// A medida de um eixo, na parte citada se houver uma.
    fn do_eixo(&self, eixo: Eixo, parte: Option<&str>) -> Option<&Medida> {
        let comeco = match eixo {
            Eixo::Altura => "altura",
            Eixo::Largura => "largura",
            Eixo::Comprimento => "comprimento",
            Eixo::Fundo => "profundidade",
            Eixo::Grossura => "grossura",
            Eixo::Tudo => return None,
        };
        let certas = || self.medidas.iter().filter(|m| m.nome.starts_with(comeco));
        if let Some(m) = parte.and_then(|x| certas().find(|m| m.nome.contains(x))) {
            return Some(m);
        }
        // Perna mais alta é a peça mais alta; o encosto só muda se for citado.
        let achada = certas()
            .find(|m| m.nome == comeco)
            .or_else(|| certas().find(|m| m.nome == "altura_do_assento"))
            .or_else(|| certas().next());
        achada.or_else(|| match eixo {
            Eixo::Largura => self
                .medida("comprimento")
                .or_else(|| self.medida("diametro")),
            Eixo::Comprimento => self.medida("largura"),
            Eixo::Fundo => self.medida("comprimento"),
            _ => None,
        })
    }

    /// "de 2 metros", sem dizer do quê: a medida que se costuma falar primeiro.
    fn principal(&self) -> Option<&Medida> {
        let nome = match self.nome.as_str() {
            "poste" | "barril" | "porta" | "estante" => "altura",
            "cerca" => "comprimento",
            _ => "largura",
        };
        self.medida(nome)
    }

    /// Medida contada por uma palavra: "gavetas", "degraus".
    fn contada(&self, p: &str) -> Option<&Medida> {
        let nome = [
            ("gaveta", "gavetas"),
            ("gavetinha", "gavetas"),
            ("prateleira", "prateleiras"),
            ("porta", "portas"),
            ("degrau", "degraus"),
            ("vidro", "vidros"),
            ("aro", "aros"),
            ("folha", "folhas"),
            ("lampada", "lampadas"),
            ("lanterna", "lampadas"),
            ("poste", "postes"),
            ("corrimao", "corrimao"),
        ]
        .iter()
        .find(|(b, _)| plural_de(p, b))
        .map(|(_, n)| *n)?;
        self.medida(nome).filter(|m| m.quantas())
    }

    /// A palavra é o próprio nome da peça.
    fn e_o_nome(&self, p: &str) -> bool {
        self.palavras
            .iter()
            .any(|b| plural_de(p, b) || b.split([' ', '-']).any(|x| x == p))
    }

    /// Lê um pedido sobre esta peça. `nova`: criar (os adjetivos partem do comum) ou mudar.
    pub fn ler(&self, pedido: &str, nova: bool) -> Lido {
        let p = palavras(pedido);
        let mut usada = vec![false; p.len()];
        let mut l = Lido::default();
        self.contagens(&p, &mut usada, nova, &mut l);
        self.comprimentos(&p, &mut usada, &mut l);
        self.adjetivos(&p, &mut usada, nova, &mut l);
        self.aparencia(&p, &mut usada, &mut l);
        l.sobrou = p
            .iter()
            .zip(&usada)
            .filter(|(x, u)| !**u && !comum(x) && !self.e_o_nome(x) && da_peca(x).is_none())
            .map(|(x, _)| x.clone())
            .collect();
        l
    }

    fn contagens(&self, p: &[String], usada: &mut [bool], nova: bool, l: &mut Lido) {
        for i in 0..p.len() {
            let Some(m) = self.contada(&p[i]) else {
                continue;
            };
            if l.medidas.iter().any(|(n, _)| *n == m.nome) {
                continue;
            }
            let antes = |k: usize| i.checked_sub(k).map(|j| p[j].as_str()).unwrap_or("");
            let mut n = inteiro(antes(1));
            // "mais duas gavetas", "duas gavetas a mais"
            let mut recuo: usize = if n.is_some() { 2 } else { 1 };
            if n.is_none() && ["as", "os", "essas", "outras", "outra", "outro"].contains(&antes(1))
            {
                n = inteiro(antes(2)).or((antes(1).starts_with("outr")).then_some(1.0));
                recuo = 2;
            }
            // "Uma prateleira" é a peça inteira, e não uma estante de uma tábua só.
            if nova && n == Some(1.0) && self.e_o_nome(&p[i]) {
                continue;
            }
            let ha = |lista: &[&str]| p[..i].iter().any(|x| lista.contains(&x.as_str()));
            let depois = |x: &str| p[i + 1..].iter().take(3).any(|y| y == x);
            let tirar = ha(&[
                "tira", "tire", "tirar", "remove", "remova", "retira", "retire", "menos", "apaga",
            ]) || depois("menos");
            let por = ha(&[
                "mais",
                "poe",
                "ponha",
                "coloca",
                "coloque",
                "acrescenta",
                "acrescente",
                "adiciona",
                "adicione",
                "bota",
                "bote",
                "outra",
                "outro",
                "outras",
            ]) || depois("mais");
            let plural = p[i].ends_with('s');
            let troca = if antes(1) == "sem" {
                Troca::Valor(0.0)
            } else if nova {
                match n {
                    Some(n) => Troca::Valor(n),
                    None if antes(1) == "com" => {
                        Troca::Valor(m.comum.max(if plural { 2.0 } else { 1.0 }))
                    }
                    None => continue,
                }
            } else if tirar {
                match n {
                    Some(n) => Troca::Soma(-n),
                    // "tira as gavetas" são todas; "tira uma gaveta" já veio com número.
                    None if plural && antes(1) != "menos" => Troca::Valor(m.minimo),
                    None => Troca::Soma(-1.0),
                }
            } else if por {
                Troca::Soma(n.unwrap_or(1.0))
            } else {
                match n {
                    Some(n) => Troca::Valor(n),
                    None => continue,
                }
            };
            usada[i] = true;
            if n.is_some() {
                usada[i - (recuo - 1).max(1)] = true;
            }
            l.medidas.push((m.nome.clone(), troca));
        }
    }

    fn comprimentos(&self, p: &[String], usada: &mut [bool], l: &mut Lido) {
        let mut i = 0;
        while i < p.len() {
            let Some((valor, fim)) = metros(p, i).filter(|_| !usada[i]) else {
                i += 1;
                continue;
            };
            // "2 metros de largura", "80 cm de alto"
            let depois = (fim..(fim + 3).min(p.len())).find_map(|k| {
                (k == fim || p[k - 1] == "de" || p[k - 1] == "da" || p[k - 1] == "do")
                    .then(|| substantivo(&p[k]).or(tamanho(&p[k]).map(|t| t.0)))
                    .flatten()
                    .map(|e| (e, k))
            });
            // "largura de 2 metros", "com altura 90 cm"
            let antes = (i.saturating_sub(5)..i)
                .rev()
                .filter(|k| !usada[*k])
                .find_map(|k| substantivo(&p[k]).map(|e| (e, k)));
            let achado = depois.or(antes);
            let perto = achado.map_or(i, |(_, k)| k);
            let parte = p[perto.saturating_sub(3)..(perto + 4).min(p.len())]
                .iter()
                .find_map(|x| da_peca(x));
            let medida = match achado {
                Some((e, k)) => {
                    usada[k] = true;
                    self.do_eixo(e, parte)
                        .map(|m| (m.nome.clone(), valor))
                        .or_else(|| self.pelos_degraus(e, valor))
                }
                None => self.principal().map(|m| (m.nome.clone(), valor)),
            };
            usada[i..fim].fill(true);
            if let Some((nome, v)) = medida
                && !l.medidas.iter().any(|(n, _)| *n == nome)
            {
                l.medidas.push((nome, Troca::Valor(v)));
            }
            i = fim;
        }
    }

    /// Escada "de 3 metros de altura": a altura dela é a soma dos degraus.
    fn pelos_degraus(&self, e: Eixo, valor: f64) -> Option<(String, f64)> {
        let degrau = self.medida("altura_do_degrau")?.comum;
        (e == Eixo::Altura).then(|| ("degraus".to_string(), (valor / degrau).round()))
    }

    fn adjetivos(&self, p: &[String], usada: &mut [bool], nova: bool, l: &mut Lido) {
        for i in 0..p.len() {
            let Some((eixo, cresce)) = tamanho(&p[i]).filter(|_| !usada[i]) else {
                continue;
            };
            let antes = |k: usize| i.checked_sub(k).map(|j| p[j].as_str()).unwrap_or("");
            // "a prateleira de baixo", "no alto": lugar, e não tamanho.
            if ["de", "em", "no", "do", "pra", "para", "por"].contains(&antes(1)) {
                continue;
            }
            usada[i] = true;
            let vizinhas = || p[i.saturating_sub(4)..(i + 5).min(p.len())].iter();
            let tem = |lista: &[&str]| vizinhas().any(|x| lista.contains(&x.as_str()));
            let cresce = cresce != (antes(1) == "menos");
            let forte = tem(&["bem", "muito", "bastante", "super", "gigante", "enorme"]);
            let fraco = tem(&["pouco", "pouquinho", "tiquinho", "levemente"]);
            let mut f: f64 = if tem(&["dobro"]) {
                2.0
            } else if p[i] == "gigante" || p[i].starts_with("enorm") {
                2.2
            } else if fraco {
                1.12
            } else if forte {
                1.5
            } else {
                1.25
            };
            if !cresce {
                f = 1.0 / f;
            }
            let parte = p[i.saturating_sub(3)..(i + 4).min(p.len())]
                .iter()
                .find_map(|x| da_peca(x));
            let alvos: Vec<&Medida> = match eixo {
                Eixo::Tudo => {
                    let citada = parte.map(|x| {
                        self.medidas
                            .iter()
                            .filter(|m| !m.quantas() && m.nome.contains(x))
                            .collect::<Vec<_>>()
                    });
                    citada.filter(|v| !v.is_empty()).unwrap_or_else(|| {
                        self.medidas
                            .iter()
                            .filter(|m| !m.quantas() && !m.nome.starts_with("grossura"))
                            .collect()
                    })
                }
                e => self.do_eixo(e, parte).into_iter().collect(),
            };
            if alvos.is_empty() && eixo == Eixo::Altura && self.medida("degraus").is_some() {
                l.medidas.push(("degraus".into(), Troca::Fator(f)));
            }
            for m in alvos {
                if l.medidas.iter().any(|(n, _)| *n == m.nome) {
                    continue;
                }
                let t = if nova {
                    Troca::Valor(((m.comum * f).clamp(m.minimo, m.maximo) * 100.0).round() / 100.0)
                } else {
                    Troca::Fator(f)
                };
                l.medidas.push((m.nome.clone(), t));
            }
        }
        // Tamanhos de cama têm nome.
        if self.nome == "cama" && !l.medidas.iter().any(|(n, _)| n == "largura") {
            let largura = [
                ("solteiro", 0.9),
                ("casal", 1.4),
                ("queen", 1.6),
                ("king", 1.9),
            ];
            for (i, x) in p.iter().enumerate() {
                if let Some((_, v)) = largura.iter().find(|(n, _)| n == x) {
                    usada[i] = true;
                    l.medidas.push(("largura".into(), Troca::Valor(*v)));
                    break;
                }
            }
        }
    }

    fn aparencia(&self, p: &[String], usada: &mut [bool], l: &mut Lido) {
        for i in 0..p.len() {
            let x = p[i].as_str();
            // A que a palavra se refere: "aros de ferro", "colcha azul".
            let de_quem = p[i.saturating_sub(2)..i]
                .iter()
                .rev()
                .find(|y| !["de", "em", "cor", "bem", "mais"].contains(&y.as_str()))
                .map_or("", String::as_str);
            if let Some(e) = estilo(x) {
                l.estilo.get_or_insert(e);
                usada[i] = true;
            } else if let Some(m) = material(x) {
                usada[i] = true;
                let detalhe = [
                    "aro",
                    "puxador",
                    "macaneta",
                    "dobradica",
                    "prego",
                    "corrente",
                    "faixa",
                    "lampada",
                ]
                .iter()
                .any(|b| plural_de(de_quem, b));
                if !detalhe && (m != "tecido" || self.tecido && self.nome != "cama") {
                    l.material.get_or_insert(m);
                }
                if x == "marmore" && l.cor.is_none() {
                    l.cor = Some(Cor::Hex("#E6E3DC".into()));
                }
            } else if let Some(c) = cor(p, i) {
                usada[i] = true;
                if let Some(u) = usada.get_mut(i + 1)
                    && p.get(i + 1).is_some_and(|y| tom(y).is_some())
                {
                    *u = true;
                }
                let no_tecido = self.tecido
                    && [
                        "colcha",
                        "almofada",
                        "tecido",
                        "estofado",
                        "estofamento",
                        "lencol",
                        "coberta",
                        "cobertor",
                    ]
                    .iter()
                    .any(|b| plural_de(de_quem, b));
                if no_tecido {
                    l.cor_do_tecido.get_or_insert(Cor::Hex(c));
                } else {
                    l.cor.get_or_insert(Cor::Hex(c));
                }
            } else if let Some(f) = tom(x).filter(|_| !usada[i]) {
                usada[i] = true;
                l.cor.get_or_insert(Cor::Fator(f));
            }
        }
    }
}

fn estilo(x: &str) -> Option<&'static str> {
    let comeca = |l: &[&str]| l.iter().any(|b| x.starts_with(b));
    if comeca(&[
        "rustic", "velh", "antig", "medieva", "castelo", "tosc", "taverna", "fazenda",
    ]) {
        Some("rustico")
    } else if comeca(&["modern", "minimalist", "futurist"]) {
        Some("moderno")
    } else if x == "simples" || x == "simplesinha" || x == "basica" || x == "basico" {
        Some("simples")
    } else {
        None
    }
}

fn material(x: &str) -> Option<&'static str> {
    Some(match x {
        "madeira" | "pinho" | "carvalho" | "mogno" | "tabuas" => "madeira",
        "metal" | "ferro" | "aco" | "aluminio" | "bronze" | "metalica" | "metalico" => "metal",
        "pedra" | "pedras" | "marmore" | "granito" | "concreto" => "pedra",
        "tecido" | "estofada" | "estofado" | "veludo" | "couro" | "acolchoada" | "acolchoado" => {
            "tecido"
        }
        _ => return None,
    })
}

/// "claro", "mais escuro": quanto a cor muda.
fn tom(x: &str) -> Option<f64> {
    match x {
        "claro" | "clara" | "clarinho" | "clarinha" | "clareia" | "clareie" => Some(1.35),
        "escuro" | "escura" | "escurinho" | "escurinha" | "escurece" | "escureca" => Some(0.65),
        _ => None,
    }
}

/// Cor dita na palavra `i`, com o tom que vem depois.
fn cor(p: &[String], i: usize) -> Option<String> {
    let x = p[i].as_str();
    if x.len() == 7 && x.starts_with('#') && x[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return Some(x.to_uppercase());
    }
    let base = match x {
        "marrom" | "castanho" | "castanha" => "#6E4527",
        "caramelo" => "#A9713A",
        "preto" | "preta" => "#262626",
        "branco" | "branca" => "#EFECE5",
        "cinza" => "#85888C",
        "vermelho" | "vermelha" => "#B0302A",
        "vinho" => "#6B1F2E",
        "azul" => "#2F62A6",
        "turquesa" => "#2FA3A3",
        "verde" => "#3F7D44",
        "amarelo" | "amarela" => "#E0B436",
        "laranja" => "#D9742B",
        "rosa" => "#DB8AA6",
        "roxo" | "roxa" | "lilas" => "#7A559E",
        "bege" | "creme" => "#D6C29C",
        "dourado" | "dourada" => "#C79A3A",
        "prateado" | "prateada" => "#B6BABF",
        _ => return None,
    };
    Some(match p.get(i + 1).and_then(|y| tom(y)) {
        Some(f) => tingir(base, f),
        None => base.into(),
    })
}

/// Clareia (acima de 1) ou escurece `#RRGGBB`.
pub(super) fn tingir(hex: &str, f: f64) -> String {
    let c = |i: usize| {
        let v = hex
            .get(i..i + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .map_or(128.0, f64::from);
        // Clarear anda em direção ao branco, para a cor escura também mudar.
        let v = if f > 1.0 {
            v + (255.0 - v) * (f - 1.0)
        } else {
            v * f
        };
        v.round().clamp(0.0, 255.0) as u8
    };
    format!("#{:02X}{:02X}{:02X}", c(1), c(3), c(5))
}

fn inteiro(p: &str) -> Option<f64> {
    if let Ok(n) = p.parse::<u32>() {
        return Some(f64::from(n));
    }
    let n = match p {
        "um" | "uma" => 1,
        "dois" | "duas" => 2,
        "tres" => 3,
        "quatro" => 4,
        "cinco" => 5,
        "seis" => 6,
        "sete" => 7,
        "oito" => 8,
        "nove" => 9,
        "dez" => 10,
        "onze" => 11,
        "doze" => 12,
        "quinze" => 15,
        "vinte" => 20,
        _ => return None,
    };
    Some(f64::from(n))
}

/// Comprimento a partir da palavra `i`, em metros, e onde ele acaba: "1,5 m", "um metro e meio", "80 cm".
fn metros(p: &[String], i: usize) -> Option<(f64, usize)> {
    let x = p[i].as_str();
    let metro = |k: usize| {
        p.get(k)
            .is_some_and(|u| ["m", "metro", "metros", "mt", "mts"].contains(&u.as_str()))
    };
    let centi = |k: usize| {
        p.get(k)
            .is_some_and(|u| ["cm", "centimetro", "centimetros"].contains(&u.as_str()))
    };
    if x == "meio" && metro(i + 1) {
        return Some((0.5, i + 2));
    }
    let n = x
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .or_else(|| inteiro(x))?;
    if centi(i + 1) {
        return Some((n / 100.0, i + 2));
    }
    if !metro(i + 1) {
        return None;
    }
    if p.get(i + 2).is_some_and(|e| e == "e") {
        if p.get(i + 3).is_some_and(|m| m == "meio") {
            return Some((n + 0.5, i + 4));
        }
        // "2 metros e 20"; "2 metros e 3 gavetas" não.
        if let Some(c) = p.get(i + 3).and_then(|c| c.parse::<f64>().ok())
            && (10.0..100.0).contains(&c)
        {
            return Some((n + c / 100.0, if centi(i + 4) { i + 5 } else { i + 4 }));
        }
    }
    Some((n, i + 2))
}

/// Palavra que não diz nada sobre a peça.
fn comum(p: &str) -> bool {
    p.len() < 2
        || FAZER.contains(&p)
        || LIGA.contains(&p)
        || DEFINE.contains(&p)
        || POR_NO_JOGO.contains(&p)
        || solta(p)
        || [
            "um",
            "uma",
            "uns",
            "umas",
            "me",
            "mim",
            "pra",
            "pro",
            "para",
            "por",
            "favor",
            "que",
            "ela",
            "ele",
            "deixa",
            "deixe",
            "deixar",
            "muda",
            "mude",
            "mudar",
            "troca",
            "troque",
            "trocar",
            "pinta",
            "pinte",
            "pintar",
            "fica",
            "fique",
            "ficar",
            "ter",
            "tenha",
            "tem",
            "seja",
            "ser",
            "cor",
            "mais",
            "menos",
            "tira",
            "tire",
            "tirar",
            "remove",
            "remova",
            "blender",
            "jogo",
            "cena",
            "fase",
            "agora",
            "tambem",
            "em",
            "bem",
            "muito",
            "pouco",
            "pouquinho",
            "tamanho",
            "altura",
            "largura",
            "perto",
            "lado",
            "frente",
            "atras",
            "cima",
            "direita",
            "esquerda",
            "mundo",
            "roupa",
            "guarda",
            "aqui",
            "la",
            "isso",
            "essa",
            "esse",
            "feita",
            "feito",
            "gostaria",
            "pode",
            "poderia",
            "tudo",
            "toda",
            "todo",
            "ai",
            "ok",
            "peca",
            "movel",
            "imagem",
            "referencia",
            "usando",
            "como",
            "olhando",
            "unica",
            "unico",
            "leve",
            "facil",
            "receita",
            "colcha",
            "almofada",
            "estofado",
            "lencol",
            "coberta",
            "cobertor",
            "meio",
            "metade",
            "dobro",
        ]
        .contains(&p)
}

/// Tamanho que o modelo ajuda a decidir: "para 8 pessoas", "de criança".
pub(super) fn pede_ideia_de_tamanho(sobrou: &[String]) -> bool {
    sobrou.iter().any(|x| {
        inteiro(x).is_some()
            || [
                "pessoa",
                "lugar",
                "crianca",
                "infantil",
                "adulto",
                "jantar",
                "bar",
                "escritorio",
                "centro",
                "bebe",
                "anao",
                "cavalo",
                "carro",
                "castelo",
                "gente",
                "boneca",
                "metros",
                "banquete",
                "rei",
            ]
            .iter()
            .any(|b| plural_de(x, b))
    })
}

/// Formulário curto para o modelo completar o que a leitura não entendeu.
pub(super) fn formulario(r: &Receita) -> Value {
    let nomes: Vec<&str> = r.medidas.iter().map(|m| m.nome.as_str()).collect();
    json!({
        "type": "object", "additionalProperties": false, "required": ["medidas", "estilo"],
        "properties": {
            "medidas": { "type": "array", "maxItems": 4, "items": {
                "type": "object", "additionalProperties": false, "required": ["medida", "valor"],
                "properties": {
                    "medida": { "type": "string", "enum": nomes },
                    "valor": { "type": "number", "minimum": 0, "maximum": 50 }
                }
            } },
            "estilo": { "type": "string", "enum": ["simples", "rustico", "moderno"] }
        }
    })
}

/// Formulário da peça vista numa imagem.
pub(super) fn formulario_da_imagem(r: &Receita) -> Value {
    let mut campos = Map::new();
    for m in &r.medidas {
        let tipo = if m.quantas() { "integer" } else { "number" };
        campos.insert(
            m.nome.clone(),
            json!({ "type": tipo, "minimum": m.minimo, "maximum": m.maximo }),
        );
    }
    campos.insert(
        "estilo".into(),
        json!({ "type": "string", "enum": ["simples", "rustico", "moderno"] }),
    );
    campos.insert(
        "material".into(),
        json!({ "type": "string", "enum": ["madeira", "metal", "pedra"] }),
    );
    campos.insert(
        "cor".into(),
        json!({ "type": "string", "minLength": 7, "maxLength": 7 }),
    );
    let todos: Vec<String> = campos.keys().cloned().collect();
    json!({ "type": "object", "additionalProperties": false, "required": todos, "properties": campos })
}

/// Junta o que o modelo viu; o que a pessoa disse vale mais.
pub(super) fn somar_imagem(l: &mut Lido, r: &Receita, v: &Value) {
    for m in &r.medidas {
        if let Some(x) = v[&m.nome].as_f64()
            && !l.medidas.iter().any(|(n, _)| *n == m.nome)
        {
            l.medidas.push((m.nome.clone(), Troca::Valor(x)));
        }
    }
    l.estilo = l.estilo.or_else(|| estilo(v["estilo"].as_str()?));
    l.material = l.material.or_else(|| material(v["material"].as_str()?));
    if l.cor.is_none()
        && let Some(c) = v["cor"].as_str().and_then(|c| cor(&[c.to_string()], 0))
    {
        l.cor = Some(Cor::Hex(c));
    }
}

/// As medidas da receita em linhas, para o modelo escolher valores possíveis.
pub(super) fn explicar(r: &Receita) -> String {
    r.medidas
        .iter()
        .map(|m| {
            let u = if m.quantas() { "" } else { " m" };
            format!(
                "- {}: {}; comum {}{u}, de {} a {}",
                m.nome, m.sobre, m.comum, m.minimo, m.maximo
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Medidas para `peca.montar`.
pub(super) fn valores(l: &Lido, r: &Receita) -> Value {
    let mut o = Map::new();
    for (n, t) in &l.medidas {
        let comum = r.medida(n).map_or(1.0, |m| m.comum);
        let v = match t {
            Troca::Valor(v) => *v,
            Troca::Fator(f) => comum * f,
            Troca::Soma(s) => comum + s,
        };
        o.insert(n.clone(), json!(v));
    }
    Value::Object(o)
}

/// Mudanças para `peca.mudar`.
pub(super) fn trocas(l: &Lido) -> Value {
    l.medidas
        .iter()
        .map(|(n, t)| match t {
            Troca::Valor(v) => json!({ "medida": n, "valor": v }),
            Troca::Fator(f) => json!({ "medida": n, "fator": f }),
            Troca::Soma(s) => json!({ "medida": n, "soma": s }),
        })
        .collect()
}

#[cfg(test)]
mod testes {
    use super::*;

    fn livro() -> Livro {
        let v: Value = serde_json::from_str(include_str!(
            "../../../../tools/evengia-blender/receitas.json"
        ))
        .unwrap();
        let l = Livro::ler(&v);
        assert!(l.receitas.len() >= 14);
        l
    }

    fn nova(pedido: &str) -> Option<(String, Lido)> {
        let l = livro();
        let r = l.nova(pedido)?;
        Some((r.nome.clone(), r.ler(pedido, true)))
    }

    fn muda(receita: &str, pedido: &str) -> Lido {
        livro().receita(receita).unwrap().ler(pedido, false)
    }

    fn m(nome: &str, t: Troca) -> (String, Troca) {
        (nome.into(), t)
    }

    #[test]
    fn a_coisa_pedida_e_nao_o_lugar_dela() {
        for (pedido, certo) in [
            ("faz uma mesa de madeira", Some("mesa")),
            ("me vê um guarda-roupa branco", Some("armario")),
            ("quero um guarda roupa", Some("armario")),
            (
                "coloca um poste de luz de ferro perto da casa",
                Some("poste"),
            ),
            (
                "no blender, modela uma porta velha de castelo, bem larga",
                Some("porta"),
            ),
            ("quero duas cadeiras", Some("cadeira")),
            ("faz barris de vinho", Some("barril")),
            ("faz um cachorro", None),
            ("põe um cachorro na cadeira", None),
            ("põe uma lâmpada em cima da mesa", None),
            ("põe um gato em cima de uma mesa", None),
            ("pinta a mesa de marrom", None),
            ("quando o jogador abrir uma porta, ele ganha", None),
            ("faz uma mesa de sinuca", None),
            ("cria uma caixa d'água", None),
            ("deixa as pernas mais altas", None),
            ("tira uma prateleira", None),
            ("duas cadeiras", Some("cadeira")),
        ] {
            assert_eq!(
                livro().nova(pedido).map(|r| r.nome.clone()).as_deref(),
                certo,
                "{pedido}"
            );
        }
    }

    #[test]
    fn descricao_em_ingles_acha_a_receita() {
        let l = livro();
        let r = |t: &str| l.em_ingles(t).map(|r| r.nome.clone());
        assert_eq!(r("a brown wooden table").as_deref(), Some("mesa"));
        assert_eq!(r("a bookshelf with books").as_deref(), Some("estante"));
        assert_eq!(r("a table lamp"), None);
        assert_eq!(r("a small brown dog"), None);
    }

    #[test]
    fn medidas_estilo_material_e_cor_da_fala() {
        let (r, l) =
            nova("cria uma estante de metal com 6 prateleiras, de 2 metros de altura").unwrap();
        assert_eq!(r, "estante");
        assert_eq!(l.material, Some("metal"));
        assert_eq!(
            l.medidas,
            [
                m("prateleiras", Troca::Valor(6.0)),
                m("altura", Troca::Valor(2.0))
            ]
        );
        assert!(l.sobrou.is_empty(), "{:?}", l.sobrou);

        let (_, l) =
            nova("faz uma mesa de escritório com 2 gavetas, 1 metro e meio de largura").unwrap();
        assert_eq!(
            l.medidas,
            [
                m("gavetas", Troca::Valor(2.0)),
                m("largura", Troca::Valor(1.5))
            ]
        );

        let (_, l) = nova("preciso de um guarda-roupa moderno, branco, com três portas").unwrap();
        assert_eq!(
            (l.estilo, l.medidas),
            (Some("moderno"), vec![m("portas", Troca::Valor(3.0))])
        );
        assert_eq!(l.cor, Some(Cor::Hex("#EFECE5".into())));

        let (_, l) = nova("uma cama de casal com colcha azul").unwrap();
        assert_eq!(l.medidas, [m("largura", Troca::Valor(1.4))]);
        assert_eq!(
            (l.cor, l.cor_do_tecido),
            (None, Some(Cor::Hex("#2F62A6".into())))
        );

        let (_, l) = nova("um barril de madeira com aros de ferro").unwrap();
        assert_eq!(l.material, Some("madeira"));

        let (_, l) = nova("me faz uma cerca de madeira de 4 metros").unwrap();
        assert_eq!(l.medidas, [m("comprimento", Troca::Valor(4.0))]);

        let (_, l) = nova("faz uma escada de pedra com 8 degraus").unwrap();
        assert_eq!(
            (l.material, l.medidas),
            (Some("pedra"), vec![m("degraus", Troca::Valor(8.0))])
        );

        let (_, l) = nova("uma janela de madeira com 4 vidros").unwrap();
        assert_eq!(
            (l.material, l.medidas),
            (Some("madeira"), vec![m("vidros", Troca::Valor(4.0))])
        );

        let (_, l) = nova("quero uma cadeira rústica com encosto alto").unwrap();
        assert_eq!(
            (l.estilo, l.medidas),
            (
                Some("rustico"),
                vec![m("altura_do_encosto", Troca::Valor(0.6))]
            )
        );

        let (_, l) = nova("modela uma porta velha de castelo, bem larga").unwrap();
        assert_eq!(
            (l.estilo, l.medidas),
            (Some("rustico"), vec![m("largura", Troca::Valor(1.35))])
        );
    }

    #[test]
    fn mudancas_da_fala() {
        assert_eq!(
            muda("mesa", "deixa as pernas mais altas").medidas,
            [m("altura", Troca::Fator(1.25))]
        );
        assert_eq!(
            muda("cadeira", "deixa as pernas mais altas").medidas,
            [m("altura_do_assento", Troca::Fator(1.25))]
        );
        assert_eq!(
            muda("mesa", "engrossa: quero pernas mais grossas").medidas,
            [m("grossura_das_pernas", Troca::Fator(1.25))]
        );
        assert_eq!(
            muda("cerca", "deixa ela mais baixinha").medidas,
            [m("altura", Troca::Fator(0.8))]
        );
        assert_eq!(
            muda("estante", "tira duas prateleiras").medidas,
            [m("prateleiras", Troca::Soma(-2.0))]
        );
        assert_eq!(
            muda("mesa", "mais gavetas, por favor").medidas,
            [m("gavetas", Troca::Soma(1.0))]
        );
        assert_eq!(
            muda("mesa", "põe mais duas gavetas").medidas,
            [m("gavetas", Troca::Soma(2.0))]
        );
        assert_eq!(
            muda("mesa", "tira as gavetas").medidas,
            [m("gavetas", Troca::Valor(0.0))]
        );
        assert_eq!(
            muda("mesa", "sem gavetas").medidas,
            [m("gavetas", Troca::Valor(0.0))]
        );
        assert_eq!(
            muda("mesa", "quero ela com 4 gavetas").medidas,
            [m("gavetas", Troca::Valor(4.0))]
        );
        assert_eq!(
            muda("mesa", "muda a largura para 2,20 m").medidas,
            [m("largura", Troca::Valor(2.2))]
        );
        assert_eq!(
            muda("mesa", "pinta de marrom").cor,
            Some(Cor::Hex("#6E4527".into()))
        );
        assert_eq!(
            muda("mesa", "deixa mais escura").cor,
            Some(Cor::Fator(0.65))
        );
        assert_eq!(muda("mesa", "agora de pedra").material, Some("pedra"));
        assert!(muda("mesa", "que horas são").vazio());
        assert_eq!(muda("mesa", "um pouco menor").medidas.len(), 3);
    }

    #[test]
    fn de_qual_peca_se_fala() {
        let l = livro();
        let p = |n: &str, r: &str| (n.to_string(), r.to_string());
        let v = [
            p("mesa", "mesa"),
            p("cadeira", "cadeira"),
            p("mesa_2", "mesa"),
        ];
        assert_eq!(
            l.qual("deixa mais alta", &v, Some("cadeira")),
            Some("cadeira")
        );
        assert_eq!(
            l.qual("deixa a mesa mais alta", &v, Some("cadeira")),
            Some("mesa_2")
        );
        assert_eq!(
            l.qual("deixa a mesa mais alta", &v, Some("mesa")),
            Some("mesa")
        );
        assert_eq!(
            l.qual("traz a mesa 2 para o jogo", &v, Some("mesa")),
            Some("mesa_2")
        );
        assert_eq!(l.qual("mais alta", &v, None), None);
    }

    #[test]
    fn pedido_com_varias_partes() {
        let d = |t: &str| livro().dividir(t);
        assert_eq!(d("faz uma mesa de madeira"), ["faz uma mesa de madeira"]);
        assert_eq!(
            d("faz uma mesa e duas cadeiras"),
            ["faz uma mesa", "duas cadeiras"]
        );
        assert_eq!(
            d("faz um banco e traz para o jogo"),
            ["faz um banco", "traz para o jogo"]
        );
        assert_eq!(
            d("faz uma mesa e põe um cachorro"),
            ["faz uma mesa", "põe um cachorro"]
        );
        for inteiro in [
            "faz um armário com 2 portas e 1 gaveta",
            "faz uma mesa de escritório com 2 gavetas, 1 metro e meio de largura",
            "preciso de um guarda-roupa moderno, branco, com três portas",
            "mais gavetas, por favor",
            "traz a mesa para o jogo, perto da casa",
        ] {
            assert_eq!(d(inteiro), [inteiro]);
        }
    }

    #[test]
    fn so_mexe_na_peca_de_que_se_fala() {
        let l = livro();
        let mesa = l.receita("mesa").unwrap();
        let casa = ["casa".to_string()];
        assert!(l.fala_dela(mesa, "pinta de marrom", true, &casa));
        assert!(l.fala_dela(mesa, "deixa as pernas mais altas", true, &casa));
        assert!(l.fala_dela(mesa, "deixa a mesa maior", false, &casa));
        assert!(!l.fala_dela(mesa, "pinta de marrom", false, &casa));
        assert!(!l.fala_dela(mesa, "pinta o cachorro de marrom", true, &casa));
        assert!(l.fala_dela(mesa, "traz para o jogo, perto da casa", true, &casa));
        assert!(!l.fala_dela(mesa, "deixa a casa maior", true, &casa));
        let armario = l.receita("armario").unwrap();
        assert!(l.e_parte_dela(armario, "põe uma porta no armário"));
        assert!(l.e_parte_dela(armario, "põe mais uma porta"));
        assert!(!l.e_parte_dela(armario, "faz uma porta"));
        let estante = l.receita("estante").unwrap();
        assert!(l.e_parte_dela(estante, "põe mais uma prateleira"));
        assert!(!l.e_parte_dela(estante, "faz mais uma estante"));
        assert!(!l.e_parte_dela(mesa, "faz mais uma mesa"));
    }

    #[test]
    fn bonita_e_unica_ou_leve_e_facil_de_mudar() {
        assert_eq!(jeito("faz uma mesa bonita e única"), Some(Jeito::Bonita));
        assert_eq!(jeito("faz a bonita"), Some(Jeito::Bonita));
        assert_eq!(jeito("faz uma cadeira por imagem"), Some(Jeito::Bonita));
        assert_eq!(jeito("quero a leve e fácil de mudar"), Some(Jeito::Leve));
        assert_eq!(jeito("faz uma mesa de madeira"), None);
        assert_eq!(jeito("faz uma mesa bonita"), None);
        assert_eq!(jeito("leva a mesa para o jogo"), None);
        let l = livro();
        let mesa = l.receita("mesa").unwrap();
        assert!((mesa.altura_comum() - 0.75).abs() < 1e-9);
        assert!((l.receita("cadeira").unwrap().altura_comum() - 0.94).abs() < 1e-9);
        assert_eq!(
            mesa.descrever_em_ingles("rustico", "madeira"),
            "a rustic wooden table"
        );
        assert!(mesa.so_por_receita(&mesa.ler("deixa as pernas mais altas", false)));
        assert!(mesa.so_por_receita(&mesa.ler("mais gavetas", false)));
        assert!(!mesa.so_por_receita(&mesa.ler("deixa maior", false)));
        assert!(!mesa.so_por_receita(&mesa.ler("pinta de marrom", false)));
    }

    #[test]
    fn quem_manda_e_a_pessoa() {
        assert!(por_imagem("faz uma mesa por imagem"));
        assert!(!por_imagem("faz uma mesa"));
        assert!(!por_imagem("faz uma mesa com imagem de referência"));
        assert!(com_referencia("faz uma mesa com imagem de referência"));
        assert!(quer_no_jogo("traz para o jogo"));
        assert!(quer_no_jogo("coloca um poste perto da casa"));
        assert!(!quer_no_jogo("coloca mais uma gaveta"));
        assert_eq!(
            depois_do_lugar("põe uma mesa de pedra perto da casa"),
            ["da", "casa"]
        );
        assert!(!quer_no_jogo("faz uma mesa de madeira"));
        assert!(pede_ideia_de_tamanho(&["pessoas".into()]));
    }

    #[test]
    fn o_que_a_pessoa_disse_vale_mais_que_a_imagem() {
        let l = livro();
        let mesa = l.receita("mesa").unwrap();
        let mut lido = mesa.ler("uma mesa de 2 metros", true);
        let visto = json!({ "largura": 1.1, "altura": 0.6, "estilo": "rustico", "material": "madeira", "cor": "#8a5a33" });
        somar_imagem(&mut lido, mesa, &visto);
        assert_eq!(
            lido.medidas,
            [
                m("largura", Troca::Valor(2.0)),
                m("altura", Troca::Valor(0.6))
            ]
        );
        assert_eq!(
            (lido.estilo, lido.cor),
            (Some("rustico"), Some(Cor::Hex("#8A5A33".into())))
        );
    }

    #[test]
    fn comprimentos_falados() {
        let v = |t: &str| metros(&palavras(t), 0).map(|x| x.0);
        assert_eq!(v("1,5m"), Some(1.5));
        assert_eq!(v("80cm"), Some(0.8));
        assert_eq!(v("meio metro"), Some(0.5));
        assert_eq!(v("um metro e meio"), Some(1.5));
        assert_eq!(v("2 metros e 20"), Some(2.2));
        assert_eq!(v("2 metros e 3 gavetas"), Some(2.0));
        assert_eq!(v("3 gavetas"), None);
    }
}
