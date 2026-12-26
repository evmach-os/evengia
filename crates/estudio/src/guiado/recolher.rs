//! Joguinho de recolher objetos: o cenário de um modelo de jogo com regras, painel e partidas próprios.
//! Nada do modelo de origem sobra na tela (fome, noites, missões): só o que este jogo usa.

use super::{Cores, Objetos, pintar, regra, rgb};
use game::rules::{Effect, GameRules};
use glam::Vec3;
use serde_json::{Value, json};
use world::scene::EntityKind;
use world::{Scene, Value as Valor};

/// Onde fica um objeto e por onde se chega a ele.
struct Lugar {
    ponto: [f32; 3],
    /// Desvios entre o caminho principal e o ponto, no plano (x, z).
    por: &'static [[f32; 2]],
}

const fn no(ponto: [f32; 3]) -> Lugar {
    Lugar { ponto, por: &[] }
}

/// Um cenário pronto e os lugares dele aonde o jogador chega andando.
pub(super) struct Cenario {
    pub id: &'static str,
    /// Para o modelo escolher e escrever sem inventar.
    pub sobre: &'static str,
    /// Modelo de jogo de onde vem.
    pub genero: &'static str,
    pub cena: &'static str,
    /// Etiquetas e começos de id do que sai: inimigos, portões dos enigmas.
    tirar: &'static [&'static str],
    /// Na ordem do caminho.
    lugares: &'static [Lugar],
    /// Degraus que levam ao lugar alto: x, z e altura.
    degraus: &'static [[f32; 3]],
    /// Corredor em x, por onde se passa de uma parte a outra. `None`: campo aberto.
    corredor: Option<f32>,
}

impl Cenario {
    /// Quantos objetos: pelo menos seis, para o jogo não acabar em segundos.
    pub fn quantos(&self, pedidos: u32) -> u32 {
        pedidos.max(6).min(self.lugares.len() as u32)
    }
}

pub(super) const CENARIOS: [Cenario; 2] = [
    Cenario {
        id: "represa",
        sobre: "represa antiga: três salas de pedra em fila, tanque de água, silos, passarelas",
        genero: "quebra-cabeca-particulas",
        cena: "cenas/fase1.scene.ron",
        tirar: &["portao_", "zelador", "placa_", "altar_"],
        lugares: &[
            // No alto da escada, à esquerda de quem começa.
            Lugar {
                ponto: [-3.5, 0.9, 0.7],
                por: &[[-3.5, 3.4]],
            },
            // Atrás do tanque: do começo não se vê.
            no([3.2, 0.0, -6.7]),
            no([3.7, 0.0, -12.3]),
            no([-3.5, 0.0, -12.5]),
            no([-1.0, 0.0, -19.0]),
            no([-2.0, 0.0, -25.6]),
            no([-3.5, 0.0, -31.0]),
            no([0.0, 0.0, -35.0]),
        ],
        degraus: &[[-3.5, 2.4, 0.3], [-3.5, 1.7, 0.6], [-3.5, 0.7, 0.9]],
        corredor: Some(0.0),
    },
    Cenario {
        id: "ilha",
        sobre: "ilha com praia, árvores, pedras, um poço e um acampamento",
        genero: "aventura-sobrevivencia",
        cena: "cenas/ilha.scene.ron",
        tirar: &["bandido", "molde_"],
        lugares: &[
            no([3.0, 0.0, 12.2]),
            no([-6.0, 0.0, 11.2]),
            no([-13.7, 0.0, 5.6]),
            no([-15.0, 0.0, -7.7]),
            no([-12.0, 0.0, -13.7]),
            no([-5.0, 0.0, -12.7]),
            no([4.0, 0.0, -1.6]),
            no([12.0, 0.0, 8.7]),
        ],
        degraus: &[],
        corredor: None,
    },
];

/// O que o modelo decidiu para este jogo.
pub(super) struct Escolhas<'a> {
    pub cores: &'a Cores,
    pub objetos: &'a Objetos,
    /// Arquivo ou forma do objeto.
    pub modelo: &'a str,
    pub abertura: &'a str,
    pub vitoria: &'a str,
    pub derrota: &'a str,
}

/// Arquivos do jogo montado: caminho e conteúdo.
pub(super) struct Montado {
    pub arquivos: Vec<(String, String)>,
}

/// Material do facho que marca cada objeto.
const FACHO: &str = "assets/facho.visual.ron";

/// Roteiro que vence pelo teclado no jogo de verdade.
pub(super) const TECLADO: &str = "testes/vencer_teclado.roteiro.json";

/// Os `n` lugares, espalhados pelo caminho. O primeiro entra sempre: é o que se vê do começo.
fn escolhidos(c: &Cenario, n: usize) -> Vec<&'static Lugar> {
    let todos = c.lugares.len();
    let n = n.clamp(1, todos);
    (0..n)
        .map(|i| &c.lugares[if n == 1 { 0 } else { i * (todos - 1) / (n - 1) }])
        .collect()
}

/// Pontos de passagem até cada objeto, em ordem. No corredor, volta ao meio antes de trocar de sala: as portas
/// ficam nele.
fn rota(c: &Cenario, inicio: Vec3, l: &[&Lugar]) -> Vec<Vec<Vec3>> {
    let chao = |x: f32, z: f32| Vec3::new(x, inicio.y, z);
    let mut volta: Vec<Vec3> = vec![inicio];
    l.iter()
        .map(|l| {
            let alvo = Vec3::from_array(l.ponto);
            let mut ida = Vec::new();
            if let Some(x) = c.corredor {
                // Sai por onde entrou.
                ida.extend(volta.iter().skip(1).copied());
                let z = l.por.first().map_or(alvo.z, |p| p[1]);
                ida.push(chao(x, z));
                volta = vec![alvo];
                volta.extend(l.por.iter().rev().map(|p| chao(p[0], p[1])));
                volta.push(chao(x, z));
            }
            ida.extend(l.por.iter().map(|p| chao(p[0], p[1])));
            ida.push(alvo);
            ida.dedup_by(|a, b| a.distance(*b) < 0.05);
            ida
        })
        .collect()
}

/// Tira o botão "Próxima fase" da tela de vitória: este jogo tem uma fase só.
pub(super) fn sem_proxima_fase(ron: &str) -> String {
    ron.lines()
        .filter(|l| !l.contains("id: \"vitoria_proxima\""))
        .map(|l| {
            l.replace(
                "foco_inicial: \"vitoria_proxima\"",
                "foco_inicial: \"vitoria_repetir\"",
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub(super) fn montar(c: &Cenario, ron: &str, e: &Escolhas) -> Result<Montado, String> {
    let mut cena = Scene::<GameRules>::from_ron_str(ron, c.cena).map_err(|e| e.to_string())?;
    let sai = |x: &world::scene::SceneEntity| {
        c.tirar
            .iter()
            .any(|t| x.id.starts_with(t) || x.tags.iter().any(|g| g == t))
    };
    cena.entidades.retain(|x| !sai(x));
    pintar(&mut cena, e.cores);
    let (inicio, velocidade) = jogador(&cena)?;
    let lugares = escolhidos(c, e.objetos.quantidade as usize);
    let pontos: Vec<Vec3> = lugares.iter().map(|l| Vec3::from_array(l.ponto)).collect();
    let rota = rota(c, inicio, &lugares);
    let mut aqui = inicio;
    let caminho: f32 = rota
        .iter()
        .flatten()
        .map(|p| std::mem::replace(&mut aqui, *p).distance(*p))
        .sum();
    // Três vezes o caminho direto, com folga para procurar.
    let limite = (3.0 * caminho / velocidade + 30.0)
        .round()
        .clamp(90.0, 240.0);
    for (i, [x, z, h]) in c.degraus.iter().enumerate() {
        cena.entidades.push(
            serde_json::from_value(json!({
                "id": format!("degrau_{}", i + 1), "nome": "Degrau",
                "transform": { "translation": [x, h / 2.0, z], "scale": [1.6, h, if i + 1 == c.degraus.len() { 1.4 } else { 0.8 }] },
                "kind": { "Modelo": {
                    "caminho": "forma:caixa", "material": "pedra", "cor": [0.55, 0.53, 0.5, 1.0],
                    "fisica": { "tipo": "Estatico", "particulas": false },
                } },
            }))
            .map_err(|e| e.to_string())?,
        );
    }
    cena.nome.clone_from(&e.objetos.plural);
    cena.descricao = e.abertura.into();
    cena.game = regras(&cena.game, e, pontos.len(), limite)?;
    for (i, p) in pontos.iter().enumerate() {
        objeto(&mut cena, e, i + 1, pontos.len(), *p)?;
    }
    let cena = cena.to_ron_string().map_err(|e| e.to_string())?;
    let arquivo = |p: &str| p.to_string();
    Ok(Montado {
        arquivos: vec![
            (arquivo(c.cena), cena),
            (arquivo("ui/hud.ui.ron"), painel(e.objetos)),
            (arquivo(FACHO), facho(e.cores.destaque.as_str())),
            (
                arquivo("scripts/Cronometro.cs"),
                include_str!(
                    "../../../../templates/jogos/quebra-cabeca-particulas/scripts/Cronometro.cs"
                )
                .into(),
            ),
            (
                arquivo("testes/vencer.partida.ron"),
                partida_que_vence(c, &rota, limite),
            ),
            (
                arquivo("testes/perder.partida.ron"),
                format!(
                    "// Ninguém se mexe: o tempo acaba.\n(\n    version: 1,\n    cena: Some(\"{}\"),\n    espera: Derrota,\n    limite_s: {:.1},\n    passos: [Rodar(segundos: {:.1})],\n)\n",
                    c.cena,
                    limite + 20.0,
                    limite + 10.0
                ),
            ),
            (
                arquivo(TECLADO),
                teclado(inicio, velocidade, &rota).to_string(),
            ),
        ],
    })
}

/// Onde o jogador começa e a velocidade dele, m/s.
fn jogador(cena: &Scene<GameRules>) -> Result<(Vec3, f32), String> {
    let e = cena
        .entidades
        .iter()
        .find(|x| x.tags.iter().any(|t| t == "jogador"))
        .ok_or("o cenário não tem jogador")?;
    let v = match &e.kind {
        EntityKind::Modelo(m) => m.personagem.as_ref().map(|p| p.velocidade),
        _ => None,
    };
    Ok((e.transform.translation, v.unwrap_or(4.0)))
}

/// Só as regras deste jogo; do modelo ficam o jogador, os sons e a música de fundo.
fn regras(antes: &GameRules, e: &Escolhas, n: usize, limite: f32) -> Result<GameRules, String> {
    let nome = if n == 1 {
        &e.objetos.singular
    } else {
        &e.objetos.plural
    };
    let fim = |tela: &str, som: &str| json!({ "tela": tela, "musica": tela, "efeitos": [{ "TocarSom": { "som": som } }] });
    let mut g: GameRules = regra(json!({
        "objetivos": [{
            "id": "reunir_objetos",
            "titulo": format!("Ache {n} {nome}"),
            "concluir": format!("var('objetos') >= {n}"),
        }],
        "vitoria": [{
            "id": "achou_todos", "titulo": e.vitoria,
            "condicoes": [format!("var('objetos') >= {n}")], "saida": fim("vitoria", "vitoria"),
        }],
        "derrota": [
            {
                "id": "tempo", "titulo": e.derrota,
                "condicoes": [format!("time() > {limite}")], "saida": fim("derrota", "derrota"),
            },
            {
                "id": "queda", "titulo": "Você caiu",
                "condicoes": ["var('caiu') == true"], "saida": fim("derrota", "derrota"),
            },
        ],
        // Quem sai do chão do cenário cai abaixo dele.
        "gatilhos": [{
            "id": "queda", "nome": "Queda",
            "volume": { "Caixa": { "centro": [0.0, -7.0, 0.0], "meia": [200.0, 3.0, 200.0] } },
        }],
    }))?;
    if let Some(q) = g.gatilhos.first_mut() {
        q.ao_entrar = vec![Effect::DefinirVar {
            nome: "caiu".into(),
            valor: Valor::Bool(true),
        }];
    }
    if let Some(o) = g.objetivos.first_mut()
        && !e.abertura.is_empty()
    {
        o.ao_ativar = vec![falar(e.abertura.into(), 5.0)];
    }
    for (nome, valor) in [
        ("objetos", Valor::Int(0)),
        ("objetos_total", Valor::Int(n as i64)),
        ("limite_s", Valor::Float(f64::from(limite))),
        ("tempo_restante", Valor::Int(limite as i64)),
        ("caiu", Valor::Bool(false)),
    ] {
        g.variaveis.insert(nome.into(), valor);
    }
    g.jogador.clone_from(&antes.jogador);
    g.sons.clone_from(&antes.sons);
    g.movimento.clone_from(&antes.movimento);
    g.passos = antes.passos.clone();
    g.musica = antes.musica.clone();
    g.musica.regras.clear();
    Ok(g)
}

fn falar(texto: String, duracao_s: f32) -> Effect {
    Effect::Falar {
        falante: "@jogador".into(),
        texto,
        ouvinte: String::new(),
        duracao_s,
        audio: None,
    }
}

/// Um objeto a achar: grande o bastante para ver de longe, com luz, faíscas e marca no minimapa.
fn objeto(
    cena: &mut Scene<GameRules>,
    e: &Escolhas,
    i: usize,
    n: usize,
    p: Vec3,
) -> Result<(), String> {
    let cor = rgb(&e.cores.destaque).unwrap_or([1.0, 0.8, 0.2]);
    // A cor de destaque clareada: brilho escuro não aparece.
    let brilho = cor.map(|c| 0.45 + 0.55 * c);
    let id = format!("objeto_{i}");
    let forma = e.modelo.starts_with("forma:");
    let mut modelo = json!({ "caminho": e.modelo, "sem_sombra": true });
    if forma {
        modelo["cor"] = json!([brilho[0], brilho[1], brilho[2], 1.0]);
    }
    let lugar = |y: f32| json!({ "translation": [p.x, p.y + y, p.z] });
    let mut corpo = lugar(0.6);
    corpo["scale"] = json!([1.4, 1.4, 1.4]);
    // O facho tem 7 m: do outro lado do cenário ainda aparece, mesmo com o objeto pequeno na tela.
    let mut facho = lugar(3.5);
    facho["scale"] = json!([0.22, 7.0, 0.22]);
    for x in [
        json!({
            "id": id, "nome": e.objetos.singular, "transform": corpo,
            // "objetivo" prende a marca na borda do minimapa quando está longe.
            "tags": ["objeto_do_jogo", "objetivo"], "kind": { "Modelo": modelo },
        }),
        json!({
            "id": format!("{id}_luz"), "nome": "Brilho", "transform": lugar(1.6),
            "kind": { "Luz": { "tipo": "Ponto", "cor": brilho, "intensidade": 25.0, "alcance": 7.0, "sombras": false } },
        }),
        json!({
            "id": format!("{id}_facho"), "nome": "Facho", "transform": facho,
            "kind": { "Modelo": {
                "caminho": "forma:cilindro", "visuais": { "*": FACHO }, "sem_sombra": true,
            } },
        }),
        json!({
            "id": format!("{id}_brilho"), "nome": "Faíscas", "transform": lugar(0.2),
            "kind": { "Emissor": {
                "taxa": 22.0, "vida": [1.0, 2.2], "velocidade": [0.8, 1.6], "cone": 8.0, "raio": 0.45,
                "tamanho": [0.12, 0.02], "cor_inicio": [brilho[0], brilho[1], brilho[2], 0.9],
                "cor_fim": [brilho[0], brilho[1], brilho[2], 0.0], "gravidade": -0.05, "aditivo": true,
            } },
        }),
    ] {
        cena.entidades
            .push(serde_json::from_value(x).map_err(|e| e.to_string())?);
    }
    let marca = format!("tem_{id}");
    cena.game
        .variaveis
        .insert(marca.clone(), Valor::Bool(false));
    let mut g: game::rules::Gatilho = regra(json!({
        "id": format!("pegar_{id}"), "nome": e.objetos.singular,
        "volume": { "Caixa": { "centro": p + Vec3::Y, "meia": [1.3, 1.8, 1.3] } },
        "se": format!("var('{marca}') != true"),
    }))?;
    g.ao_entrar = vec![
        Effect::DefinirVar {
            nome: marca,
            valor: Valor::Bool(true),
        },
        Effect::SomarVar {
            nome: "objetos".into(),
            delta: 1.0,
        },
        Effect::TocarSom {
            som: "coleta".into(),
            entidade: String::new(),
            ponto: None,
            volume: 1.0,
            tom: 1.0,
        },
    ];
    for parte in ["", "_luz", "_facho", "_brilho"] {
        // Removido, e não escondido: a marca do minimapa vai junto.
        g.ao_entrar.push(Effect::Remover {
            entidade: format!("{id}{parte}"),
        });
    }
    g.ao_entrar.extend((1..n).map(|k| Effect::Se {
        condicao: format!("var('objetos') == {k}"),
        entao: vec![falar(
            if n - k == 1 {
                "Mais um! Só falta 1.".into()
            } else {
                format!("Achei! Faltam {}.", n - k)
            },
            2.5,
        )],
        senao: Vec::new(),
    }));
    cena.game.gatilhos.push(g);
    Ok(())
}

/// Coluna de luz fraca, que não depende da luz do cenário.
fn facho(destaque: &str) -> String {
    let [r, g, b] = rgb(destaque).unwrap_or([1.0, 0.8, 0.2]);
    format!(
        "// Facho que marca de longe o que falta pegar.\n(\n    version: 1,\n    nome: \"facho\",\n    cor_base: ({r:.3}, {g:.3}, {b:.3}, 0.28),\n    emissivo: ({r:.3}, {g:.3}, {b:.3}),\n    alfa: Mistura,\n    dois_lados: true,\n    sem_luz: true,\n)\n"
    )
}

/// Painel só com o que importa: quantos, quanto tempo, o objetivo e o mapa.
fn painel(o: &Objetos) -> String {
    let mut letras = o.plural.chars();
    let plural: String = letras
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(letras)
        .collect();
    format!(
        r#"// Painel do jogo de recolher: contagem, tempo, objetivo e minimapa.
(
    version: 1,
    telas: [
        (
            id: "hud",
            tipo: Hud,
            raiz: Painel((
                estilo: "camada",
                largura: Preencher,
                altura: Preencher,
                filhos: [
                    // O alto do meio é dos avisos ("Novo objetivo"); a base à esquerda, do retrato de quem fala.
                    Coluna((
                        ancora: TopoEsquerda,
                        espacamento: 6,
                        filhos: [
                            Texto((id: "hud_contagem", texto: "{plural}: ${{var.objetos:.0}} de ${{var.objetos_total:.0}}", estilo: "numero")),
                            Texto((id: "hud_tempo", texto: "Tempo: ${{var.tempo_restante:t}}", estilo: "secao")),
                        ],
                    )),
                    ObjetivoAtual((id: "hud_objetivo", ancora: TopoDireita, largura: Fixo(560))),
                    Minimapa((id: "hud_minimapa", ancora: BaseDireita, largura: Fixo(260), altura: Fixo(260), visivel: "minimapa.ativo")),
                ],
            )),
        ),
    ],
)
"#
    )
}

fn partida_que_vence(c: &Cenario, rota: &[Vec<Vec3>], limite: f32) -> String {
    let mut passos = Vec::new();
    for (i, trecho) in rota.iter().enumerate() {
        for p in trecho {
            // Na rota reta não precisa de navegação, e a escada não é chão para ela.
            passos.push(if c.corredor.is_some() {
                format!(
                    "        Andar(ponto: ({:?}, {:?}, {:?}), distancia: 0.35, limite_s: 30.0),",
                    p.x, p.y, p.z
                )
            } else {
                format!(
                    "        Ir(ponto: Some(({:?}, {:?}, {:?})), distancia: 0.6),",
                    p.x, p.y, p.z
                )
            });
        }
        // O último encerra o jogo: não há o que conferir depois.
        if i + 1 < rota.len() {
            passos.push(format!(
                "        Conferir(condicao: \"var('objetos') == {}\"),",
                i + 1
            ));
        }
    }
    format!(
        "// Passa por todos os objetos; a contagem é conferida a cada um.\n(\n    version: 1,\n    cena: Some(\"{}\"),\n    espera: Vitoria,\n    limite_s: {:.1},\n    passos: [\n{}\n    ],\n)\n",
        c.cena,
        limite + 20.0,
        passos.join("\n")
    )
}

/// As teclas que levam por todos os lugares, em linhas retas. A câmera começa atrás do jogador, olhando
/// para -Z.
fn teclado(inicio: Vec3, velocidade: f32, rota: &[Vec<Vec3>]) -> Value {
    let mut passos = vec![
        json!({ "print": "menu" }),
        json!({ "menu": { "acionar": "jogar" } }),
        json!({ "entrada": { "quadros": 30 } }),
        json!({ "print": "inicio" }),
    ];
    let mut aqui = inicio;
    for (i, trecho) in rota.iter().enumerate() {
        for p in trecho {
            for (d, menos, mais) in [(p.x - aqui.x, "a", "d"), (p.z - aqui.z, "w", "s")] {
                if d.abs() < 0.2 {
                    continue;
                }
                // O que se perde no arranque volta no deslize da parada: solta por um instante, para
                // parar antes de virar.
                let quadros = (d.abs() / velocidade * 60.0).round() as u32;
                let tecla = if d < 0.0 { menos } else { mais };
                passos.push(
                    json!({ "entrada": { "teclas": [tecla], "quadros": quadros, "pausa": 8 } }),
                );
            }
            aqui = *p;
        }
        if i + 1 < rota.len() {
            passos.push(json!({ "esperar": { "condicao": format!("var('objetos') == {}", i + 1), "limite_s": 2.0 } }));
            passos.push(json!({ "print": format!("pegou_{}", i + 1) }));
        }
    }
    json!({ "passos": passos, "limite_s": 240.0 })
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::path::Path;

    /// Cada cenário, montado de verdade e jogado pela engine: vence passando pelos objetos, com a contagem
    /// conferida, e perde parado.
    #[test]
    fn cada_cenario_vence_e_perde() {
        let cores = Cores {
            destaque: "#40C0FF".into(),
            chao: "#446644".into(),
            paredes: "#885533".into(),
        };
        let objetos = Objetos {
            singular: "cristal".into(),
            plural: "cristais".into(),
            quantidade: 8,
            descricao_em_ingles: "a crystal".into(),
        };
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/jogos");
        for c in &CENARIOS {
            let raiz = std::env::temp_dir().join(format!(
                "evengia-recolher-{}-{}",
                c.id,
                std::process::id()
            ));
            copiar(&base.join(c.genero), &raiz);
            for pasta in ["testes", "scripts"] {
                std::fs::remove_dir_all(raiz.join(pasta)).unwrap();
                std::fs::create_dir_all(raiz.join(pasta)).unwrap();
            }
            let ron = std::fs::read_to_string(raiz.join(c.cena)).unwrap();
            let m = montar(
                c,
                &ron,
                &Escolhas {
                    cores: &cores,
                    objetos: &objetos,
                    modelo: "forma:esfera",
                    abertura: "Preciso achar os cristais.",
                    vitoria: "Você achou todos",
                    derrota: "O tempo acabou",
                },
            )
            .unwrap();
            for (caminho, texto) in &m.arquivos {
                std::fs::write(raiz.join(caminho), texto).unwrap();
            }
            for a in agents::partida::partidas_do_projeto(&raiz) {
                let p = agents::partida::Partida::carregar(&a).unwrap();
                if let Err(e) = agents::partida::jogar(&raiz, &p) {
                    panic!("{} {}: {e}", c.id, a.display());
                }
            }
            std::fs::remove_dir_all(&raiz).ok();
        }
    }

    fn copiar(de: &Path, para: &Path) {
        std::fs::create_dir_all(para).unwrap();
        for e in std::fs::read_dir(de).unwrap().flatten() {
            let destino = para.join(e.file_name());
            if e.path().is_dir() {
                copiar(&e.path(), &destino);
            } else {
                std::fs::copy(e.path(), destino).unwrap();
            }
        }
    }

    #[test]
    fn rota_volta_ao_corredor_e_sobe_a_escada() {
        let c = &CENARIOS[0];
        assert_eq!(c.quantos(3), 6);
        assert_eq!(c.quantos(99), 8);
        for n in 1..=8 {
            assert_eq!(escolhidos(c, n).len(), n);
        }
        let inicio = Vec3::new(0.0, 0.0, 6.5);
        let r = rota(c, inicio, &escolhidos(c, 8));
        // Escada: vai ao pé dela e sobe; depois volta pelo mesmo lugar.
        let plano = |v: &[Vec3]| v.iter().map(|p| (p.x, p.z)).collect::<Vec<_>>();
        assert_eq!(plano(&r[0]), [(0.0, 3.4), (-3.5, 3.4), (-3.5, 0.7)]);
        assert_eq!(
            plano(&r[1]),
            [(-3.5, 3.4), (0.0, 3.4), (0.0, -6.7), (3.2, -6.7)]
        );
        // Só linhas retas em x ou em z: é o que as teclas fazem.
        let mut aqui = inicio;
        for p in r.iter().flatten() {
            assert!(
                (p.x - aqui.x).abs() < 0.01 || (p.z - aqui.z).abs() < 0.01,
                "{p}"
            );
            aqui = *p;
        }
    }

    #[test]
    fn vitoria_sem_proxima_fase() {
        let t = "foco_inicial: \"vitoria_proxima\",\nBotao((id: \"vitoria_proxima\", x)),\nBotao((id: \"vitoria_repetir\")),";
        assert_eq!(
            sem_proxima_fase(t),
            "foco_inicial: \"vitoria_repetir\",\nBotao((id: \"vitoria_repetir\")),\n"
        );
    }
}
