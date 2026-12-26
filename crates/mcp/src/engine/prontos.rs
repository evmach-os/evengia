//! `jogo_pronto`: inimigo que patrulha e ataca, aliado que defende um posto, porta que abre, música de cada
//! momento e contador na tela. Monta os
//! elementos de regra que os modelos de jogo usam (som, arma, combatente, inimigo, interação), com os números
//! já jogados neles; nada aqui é regra nova.

use std::collections::BTreeSet;

use glam::{Quat, Vec3};
use serde_json::{Value, json};

use super::util::*;
use super::{Ctx, ferramenta};
use crate::tool::{Content, ToolContext, ToolDef, ToolError, ToolGroup, ToolOutput, ToolResult};

/// Abaixo desta largura a navegação dos inimigos não atravessa um vão; a do jogador, sim.
const VAO_DOS_INIMIGOS: f32 = 1.8;

/// Verdadeira desde que um inimigo de `jogo_pronto` percebeu o jogador.
const EM_LUTA: &str = "alerta";
/// Regras de música de um projeto que ainda não tem; o mesmo nome que o chat usa.
const MUSICA_NOVA: &str = "audio/fundo.music.ron";
/// Linha do `ui/hud.ui.ron` dos modelos em que entram os contadores.
const LUGAR_DOS_CONTADORES: &str = "// contadores do jogo:";
/// Momento, como quem pede o chama, e o estado de música da engine.
const MOMENTOS: [(&str, audio::EstadoMusica); 6] = [
    ("menu", audio::EstadoMusica::Menu),
    ("exploracao", audio::EstadoMusica::Exploracao),
    ("perigo", audio::EstadoMusica::Perigo),
    ("luta", audio::EstadoMusica::Combate),
    ("vitoria", audio::EstadoMusica::Vitoria),
    ("derrota", audio::EstadoMusica::Derrota),
];

/// O que já existe nas regras da cena, para não repetir id nem trocar o que é do autor.
struct JaExiste {
    sons: BTreeSet<String>,
    armas: BTreeSet<String>,
    itens: BTreeSet<String>,
    interacoes: BTreeSet<String>,
    entidades: BTreeSet<String>,
    jogador_luta: bool,
}

async fn o_que_ha(c: &Ctx) -> Result<JaExiste, ToolError> {
    c.ler(|e| {
        let s = e.scene();
        let jogadores: Vec<&str> = s
            .entidades
            .iter()
            .filter(|x| x.tags.iter().any(|t| t == "jogador"))
            .map(|x| x.id.as_str())
            .collect();
        let g = &s.game;
        Ok(JaExiste {
            sons: g.sons.iter().map(|x| x.id.clone()).collect(),
            armas: g.armas.iter().map(|x| x.id.clone()).collect(),
            itens: g.itens.iter().map(|x| x.id.clone()).collect(),
            interacoes: g.interacoes.iter().map(|x| x.id.clone()).collect(),
            entidades: s.entidades.iter().map(|x| x.id.clone()).collect(),
            jogador_luta: g.combatentes.iter().any(|x| {
                x.tag.as_deref() == Some("jogador")
                    || x.entidade
                        .as_deref()
                        .is_some_and(|q| q == "@jogador" || jogadores.contains(&q))
            }),
        })
    })
    .await
}

fn som(ha: &JaExiste, ops: &mut Vec<Value>, id: &str, sintese: &str) {
    if !ha.sons.contains(id) {
        ops.push(json!({ "Som": { "id": id, "sintese": sintese } }));
    }
}

/// Golpe de perto: preparo, janela em que acerta, espera.
fn arma_de_perto(id: &str, dano: f64, alcance: f64, preparo: f64, cadencia: f64) -> Value {
    json!({ "Arma": {
        "id": id, "nome": id, "dano": dano, "tipo_dano": "corte", "empurrao": 1.0, "cadencia_s": cadencia,
        "modo": { "CorpoACorpo": { "alcance": alcance, "arco_graus": 100.0, "preparo_s": preparo, "janela_s": 0.2 } },
        "clipe": "atacar", "som": "golpe", "som_acerto": "acerto"
    } })
}

fn arma_de_fogo(id: &str, dano: f64) -> Value {
    json!({ "Arma": {
        "id": id, "nome": id, "dano": dano, "tipo_dano": "bala", "empurrao": 0.0, "cadencia_s": 1.2,
        "modo": { "Raio": { "alcance": 30.0, "dispersao_graus": 1.5 } },
        "clipe": "atacar", "som": "tiro", "som_acerto": "acerto"
    } })
}

fn combatente(id: &str, entidade: &str, equipe: &str, vida: f64, arma: &str) -> Value {
    json!({
        "id": id, "entidade": entidade, "equipe": equipe, "vida": vida, "armas": [arma],
        "altura": 1.75, "raio": 0.3,
        "ao_sofrer": [{ "TocarSom": { "som": "dor", "entidade": "@ator" } }],
        "ao_morrer": [{ "TocarSom": { "som": "morte", "entidade": "@ator" } }]
    })
}

async fn aplicar(c: &Ctx, descricao: &str, elementos: Vec<Value>) -> ToolResult {
    let ops: Vec<Value> = elementos
        .into_iter()
        .map(|e| json!({ "Adicionar": { "elemento": e } }))
        .collect();
    super::jogo::aplicar(c, descricao, json!({ "Lote": { "ops": ops } })).await
}

/// Coloca o modelo com os campos de `modelo_colocar` que a chamada trouxe.
async fn colocar(
    c: &Ctx,
    ctx: &ToolContext,
    a: &Value,
    modelo: &str,
    extra: Value,
) -> Result<String, ToolError> {
    let mut m = json!({ "modelo": modelo });
    for k in ["id", "nome", "posicao", "giro_graus", "tamanho", "modelo"] {
        if let Some(v) = a.get(k).filter(|v| !v.is_null()) {
            m[k] = v.clone();
        }
    }
    for (k, v) in extra.as_object().into_iter().flatten() {
        m[k] = v.clone();
    }
    let r = super::objetos::colocar_modelo(c, ctx, m).await?;
    Ok(textos(&r))
}

fn textos(r: &ToolOutput) -> String {
    r.conteudo
        .iter()
        .filter_map(|c| match c {
            Content::Text { text } => Some(text.as_str()),
            Content::Image { .. } => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Inimigo e aliado são a mesma regra: muda a equipe e quem ele procura.
async fn lutador(c: &Ctx, ctx: &ToolContext, a: &Value, id: &str, aliado: bool) -> ToolResult {
    let ha = o_que_ha(c).await?;
    let fogo = texto_opcional(a, "arma") == Some("fogo");
    let modelo = match (aliado, fogo) {
        (true, false) => "kit:sobrevivente",
        (true, true) => "kit:soldada",
        (false, false) => "kit:bandido_espada",
        (false, true) => "kit:bandido_rifle",
    };
    let (etiqueta, alvo, equipe) = if aliado {
        ("aliado", "inimigo", "jogador")
    } else {
        ("inimigo", "jogador", "inimigos")
    };
    let colocado = colocar(
        c,
        ctx,
        a,
        modelo,
        json!({ "tags": [etiqueta], "personagem": {} }),
    )
    .await?;

    let mut ops = Vec::new();
    for (s, sintese) in [
        ("golpe", "espada"),
        ("acerto", "soco"),
        ("dor", "ferido"),
        ("morte", "morte"),
    ] {
        som(&ha, &mut ops, s, sintese);
    }
    if fogo {
        som(&ha, &mut ops, "tiro", "tiro");
    }
    if !ha.jogador_luta {
        if !ha.armas.contains("espada") {
            ops.push(arma_de_perto("espada", 25.0, 1.6, 0.16, 0.55));
        }
        let mut j = combatente("jogador_luta", "@jogador", "jogador", 100.0, "espada");
        // cercado, ele ainda consegue sair
        j["invulneravel_s"] = json!(0.4);
        ops.push(json!({ "Combatente": j }));
    }
    let arma = format!("arma_{id}");
    let dano = numero_ou(a, "dano", 9.0);
    ops.push(if fogo {
        arma_de_fogo(&arma, dano)
    } else {
        arma_de_perto(&arma, dano, numero_ou(a, "alcance", 1.3), 0.35, 1.0)
    });
    let vida = numero_ou(a, "vida", if aliado { 100.0 } else { 60.0 });
    let mut luta = combatente(&format!("luta_{id}"), id, equipe, vida, &arma);
    if let Some(saque) = a.get("saque").and_then(Value::as_array) {
        for item in saque.iter().filter_map(|s| s["item"].as_str()) {
            if !ha.itens.contains(item) {
                ops.push(json!({ "Item": { "id": item, "nome": item, "empilha": 999 } }));
            }
        }
        luta["saque"] = json!(saque);
    }
    ops.push(json!({ "Combatente": luta }));
    let mut i = json!({
        "id": format!("ia_{id}"), "entidade": id, "alvo": alvo,
        "patrulha": a.get("patrulha").cloned().unwrap_or(json!([])),
        "visao": numero_ou(a, "visao", 13.0), "velocidade": numero_ou(a, "velocidade", 1.5),
        "intervalo_s": 0.7, "limite": numero_ou(a, "limite", 26.0)
    });
    if fogo {
        i["distancia_ataque"] = json!(numero_ou(a, "alcance", 12.0));
        i["distancia_minima"] = json!(5.0);
        i["erro_graus"] = json!(3.0);
    }
    if !aliado {
        // a música de luta espera por esta variável, a mesma dos modelos de ação
        i["ao_perceber"] = json!([{ "DefinirVar": { "nome": EM_LUTA, "valor": true } }]);
    }
    if let Some(g) = texto_opcional(a, "grupo") {
        i["grupo"] = json!(g);
        i["aviso"] = json!(12.0);
    }
    ops.push(json!({ "Inimigo": i }));
    let regras = aplicar(c, &format!("regras de '{id}'"), ops).await?;
    let papel = if aliado {
        "Aliado: defende este posto, ataca quem tem a etiqueta `inimigo` e volta. Não segue o jogador; para isso, C# (`csharp AiApi`)."
    } else {
        "Inimigo: patrulha, vê, persegue e ataca o jogador, que luta com a ação `atacar`. Contas: `count_alive('inimigo')`; morreu: `dead('<id>')`."
    };
    let jogador = if ha.jogador_luta {
        ""
    } else {
        "\nO jogador não lutava: ganhou vida 100 e uma espada (regra `jogador_luta`)."
    };
    Ok(ToolOutput::texto(format!(
        "{papel}{jogador}\n{colocado}\n{}",
        textos(&regras)
    )))
}

async fn porta(c: &Ctx, ctx: &ToolContext, a: &Value, id: &str) -> ToolResult {
    let ha = o_que_ha(c).await?;
    if let Some(i) = [format!("abrir_{id}"), format!("fechar_{id}")]
        .iter()
        .find(|i| ha.interacoes.contains(*i))
    {
        return Err(ToolError::new(format!(
            "a interação `{i}` já existe na cena"
        )));
    }
    let largura = match (a.get("largura").and_then(Value::as_f64), a.get("tamanho")) {
        (Some(l), _) => l as f32,
        (None, Some(t)) if !t.is_null() => vec3_de(t, "tamanho")?.x,
        // a porta do kit
        _ => 1.14,
    };
    if largura <= 0.0 {
        return Err(ToolError::new("`largura` deve ser positiva"));
    }
    let colocado = colocar(
        c,
        ctx,
        a,
        "kit:porta_rustico",
        json!({ "fisica": { "tipo": "Cinematico" } }),
    )
    .await?;
    let id2 = id.to_string();
    let (fechada, giro) = c
        .ler(move |e| {
            let t = e
                .scene()
                .entidades
                .iter()
                .find(|x| x.id == id2)
                .map(|x| x.transform);
            Ok(t.map_or((Vec3::ZERO, Quat::IDENTITY), |t| {
                (t.translation, t.rotation)
            }))
        })
        .await?;
    let aberta = if texto_opcional(a, "abre_para") == Some("cima") {
        fechada + Vec3::Y * numero_ou(a, "altura", 2.4) as f32
    } else {
        fechada + giro * Vec3::X * largura
    };
    let var = format!("{id}_aberta");
    let mover = |para: Vec3, valor: bool| {
        json!([
            { "DefinirVar": { "nome": var, "valor": valor } },
            { "TocarSom": { "som": "som_porta", "entidade": id } },
            { "Deslizar": { "entidade": id, "ponto": vec3_json(para), "segundos": 0.8 } }
        ])
    };
    let mut ops = Vec::new();
    som(&ha, &mut ops, "som_porta", "porta");
    let extra = texto_opcional(a, "condicao").map_or(String::new(), |x| format!(" and ({x})"));
    let interacao = |nome: &str, tipo: Value, rotulo: &str, condicao: String, efeitos: Value| {
        json!({ "Interacao": {
            "id": nome, "tipo": tipo, "rotulo": rotulo, "entidade": id, "alcance": 2.2,
            "condicao": condicao, "efeitos": efeitos
        } })
    };
    ops.push(interacao(
        &format!("abrir_{id}"),
        json!("Abrir"),
        texto_opcional(a, "rotulo").unwrap_or("Abrir a porta"),
        format!("var('{var}') != true{extra}"),
        mover(aberta, true),
    ));
    if booleano(a, "fecha", true) {
        ops.push(interacao(
            &format!("fechar_{id}"),
            json!({ "Personalizada": "fechar" }),
            "Fechar a porta",
            format!("var('{var}') == true"),
            mover(fechada, false),
        ));
    }
    let regras = aplicar(c, &format!("regras de '{id}'"), ops).await?;
    let vao = if largura < VAO_DOS_INIMIGOS {
        format!(
            "\nATENÇÃO: por um vão de {largura:.1} m o jogador passa, mas inimigos e aliados não: para eles, {VAO_DOS_INIMIGOS} m ou mais."
        )
    } else {
        String::new()
    };
    Ok(ToolOutput::texto(format!(
        "Porta: a ação `interagir` abre e fecha; ela desliza, não gira. Aberta: `var('{var}') == true`.{vao}\n{colocado}\n{}",
        textos(&regras)
    )))
}

/// As regras de música do projeto e onde ficam. O jogo usa um arquivo só, o primeiro nesta ordem: procurar do
/// mesmo jeito que ele (`audio::quadro`) evita gravar um segundo, que ficaria sem efeito.
fn regras_de_musica(c: &Ctx) -> Result<(String, audio::MusicRules), ToolError> {
    let pasta = c.sandbox.raiz().join("audio");
    let ordem = |p: &std::path::Path| {
        let n = p.file_name()?.to_string_lossy().to_lowercase();
        if n.ends_with(".music.ron") {
            Some(0)
        } else if n == "musica.ron" {
            Some(1)
        } else if n.ends_with(".rules.ron") {
            Some(2)
        } else {
            None
        }
    };
    let mut achados: Vec<(i32, std::path::PathBuf)> = walkdir::WalkDir::new(&pasta)
        .max_depth(3)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| Some((ordem(e.path())?, e.into_path())))
        .collect();
    achados.sort();
    for (_, p) in achados {
        let Ok(t) = std::fs::read_to_string(&p) else {
            continue;
        };
        // `*.rules.ron` também é o nome das transições de material
        if t.contains("faixas") && t.contains("estados") {
            let r = audio::MusicRules::de_ron(&t, &p).map_err(|e| {
                ToolError::new(format!("as regras de música do projeto têm erro: {e}"))
            })?;
            return Ok((c.sandbox.relativo(&p), r));
        }
    }
    let novas = audio::MusicRules::de_ron("(version: 1, faixas: {}, estados: {})", &pasta)
        .map_err(|e| ToolError::new(e.to_string()))?;
    Ok((MUSICA_NOVA.into(), novas))
}

async fn musica(c: &Ctx, ctx: &ToolContext, a: &Value) -> ToolResult {
    let pedidas = a
        .get("faixas")
        .and_then(Value::as_object)
        .filter(|f| !f.is_empty())
        .ok_or_else(|| {
            ToolError::new(
                "diga as `faixas`: {\"exploracao\": \"audio/vila.wav\", \"luta\": \"audio/luta.wav\"}. `som_sintetizar` cria o arquivo",
            )
        })?;
    let (onde, mut regras) = regras_de_musica(c)?;
    // a faixa é lida a partir da pasta das regras, que pode ser uma subpasta de `audio/`
    let subir = "../".repeat(onde.matches('/').count().saturating_sub(1));
    let mut feitas = Vec::new();
    for (momento, arquivo) in pedidas {
        let Some((_, estado)) = MOMENTOS.iter().find(|(m, _)| m == momento) else {
            let ha: Vec<&str> = MOMENTOS.iter().map(|(m, _)| *m).collect();
            return Err(ToolError::new(format!(
                "não há o momento `{momento}`; há: {}",
                ha.join(", ")
            )));
        };
        let arquivo = arquivo
            .as_str()
            .ok_or_else(|| ToolError::new(format!("`faixas.{momento}` é o caminho do som")))?;
        let real = c.sandbox.resolver(arquivo)?;
        let rel = c.sandbox.relativo(&real);
        let Some(em_audio) = rel.strip_prefix("audio/").filter(|_| real.is_file()) else {
            return Err(ToolError::new(format!(
                "`{arquivo}` não é um som em `audio/`; `som_sintetizar` e `asset_importar` gravam lá"
            )));
        };
        let faixa: audio::FaixaDef =
            serde_json::from_value(json!({ "arquivo": format!("{subir}{em_audio}") }))
                .map_err(|e| ToolError::new(e.to_string()))?;
        let regra: audio::EstadoDef = serde_json::from_value(json!({ "faixa": momento }))
            .map_err(|e| ToolError::new(e.to_string()))?;
        regras.faixas.insert(momento.clone(), faixa);
        regras.estados.insert(*estado, regra);
        feitas.push(format!("{momento}: `{rel}`"));
    }
    regras
        .validar()
        .map_err(|e| ToolError::new(e.to_string()))?;
    let texto = regras
        .para_ron()
        .map_err(|e| ToolError::new(e.to_string()))?;
    super::criacao::gravar(ctx, &onde, texto.as_bytes(), "música do jogo")?;
    let mut t = format!("Música em `{onde}`. {}.", feitas.join("; "));
    if pedidas.contains_key("luta") {
        let ja = c
            .ler(|e| {
                let m = &e.scene().game.musica.regras;
                Ok(m.iter().any(|r| {
                    audio::EstadoMusica::de_nome(&r.estado) == Some(audio::EstadoMusica::Combate)
                }))
            })
            .await?;
        if !ja {
            let regra = json!({ "RegraMusica": {
                "id": "luta", "estado": "combate", "prioridade": 2, "sair_apos_s": 3.0,
                "condicao": format!("var('{EM_LUTA}') == true and count_alive('inimigo') > 0")
            } });
            aplicar(c, "música de luta", vec![regra]).await?;
        }
        t.push_str(" A de luta entra quando um inimigo de `jogo_pronto` percebe o jogador e sai quando não resta nenhum; salve a cena.");
    }
    if pedidas.contains_key("perigo") {
        t.push_str(" A de perigo precisa de uma condição: `jogo_elemento` `RegraMusica` com `estado: \"perigo\"`.");
    }
    Ok(ToolOutput::texto(t))
}

/// Texto que muda durante o jogo, embaixo da vida: junto dela, não a cobre em nenhum tamanho de tela.
fn contador(c: &Ctx, ctx: &ToolContext, a: &Value, id: &str) -> ToolResult {
    let rotulo = texto_opcional(a, "texto").ok_or_else(|| {
        ToolError::new(
            "diga o `texto`, como `Cristais ${var.cristais:.0}/4` ou `Tempo ${var.tempo:t}`",
        )
    })?;
    let hud = "ui/hud.ui.ron";
    let real = c.sandbox.resolver_escrita(hud)?;
    let atual = std::fs::read_to_string(&real).unwrap_or_default();
    let chave = format!("contador_{id}");
    if atual.contains(&format!("\"{chave}\"")) {
        return Err(ToolError::new(format!(
            "o contador `{id}` já existe em `{hud}`; mude o texto com `arquivo_editar`"
        )));
    }
    let Some(i) = atual.find(LUGAR_DOS_CONTADORES) else {
        return Err(ToolError::new(format!(
            "`{hud}` não tem a linha `{LUGAR_DOS_CONTADORES}`. Ponha-a na coluna da vida, antes de um `Texto`, ou escreva a tela com `ui_escrever`"
        )));
    };
    let fim = atual[i..].find('\n').map_or(atual.len(), |n| i + n + 1);
    let inicio = atual[..i].rfind('\n').map_or(0, |n| n + 1);
    let recuo = &atual[inicio..i];
    let linha = format!("{recuo}Texto((id: {chave:?}, texto: {rotulo:?})),\n");
    let novo = format!("{}{linha}{}", &atual[..fim], &atual[fim..]);
    let erros: Vec<String> = ui::validate::validar_texto(&novo, hud)
        .iter()
        .filter(|d| d.is_error())
        .map(ToString::to_string)
        .collect();
    if !erros.is_empty() {
        return Err(ToolError::new(format!(
            "o texto não serve, e nada foi gravado:\n{}",
            erros.join("\n")
        )));
    }
    super::criacao::gravar(ctx, hud, novo.as_bytes(), &format!("contador {id}"))?;
    Ok(ToolOutput::texto(format!(
        "Contador `{id}` embaixo da vida, em `{hud}`: {rotulo}"
    )))
}

pub(super) fn ferramentas(c: &Ctx) -> Vec<ToolDef> {
    vec![
        ferramenta(
            c,
            "jogo_pronto",
            ToolGroup::Jogo,
            "Inimigo, aliado, porta, música ou contador",
            "Coloca na cena algo que já funciona: `inimigo` que patrulha, vê, persegue e ataca o jogador; `aliado` que defende um posto e ataca os inimigos (não segue o jogador); `porta` que abre e fecha com a ação interagir; `musica` de cada momento; `contador` na tela, embaixo da vida. Dá ao jogador vida e espada, se ele ainda não luta. Ajuste fino: `jogo_elemento`, `guia` `formatos 5.4`.",
            objeto(
                json!({
                    "tipo": { "type": "string", "enum": ["inimigo", "aliado", "porta", "musica", "contador"] },
                    "id": { "type": "string" },
                    "nome": { "type": "string" },
                    "modelo": { "type": "string", "description": "Padrão: uma peça do kit que combina." },
                    "posicao": esquema_vec3("Onde a base encosta, m."),
                    "giro_graus": { "type": "number" },
                    "patrulha": { "type": "array", "items": esquema_vec3("Ponto, m."), "description": "Vazia: guarda o lugar." },
                    "arma": { "type": "string", "enum": ["perto", "fogo"], "description": "Padrão: perto." },
                    "vida": { "type": "number", "exclusiveMinimum": 0, "description": "Padrão: inimigo 60, aliado 100." },
                    "dano": { "type": "number", "minimum": 0, "description": "Padrão: 9." },
                    "alcance": { "type": "number", "exclusiveMinimum": 0, "description": "Do ataque, m (padrão: perto 1,3; fogo 12)." },
                    "visao": { "type": "number", "exclusiveMinimum": 0, "description": "Metros (padrão: 13)." },
                    "velocidade": { "type": "number", "exclusiveMinimum": 0, "description": "Multiplicador ao perseguir (padrão: 1,5)." },
                    "limite": { "type": "number", "minimum": 0, "description": "Não persegue além disto do posto, m (padrão: 26)." },
                    "grupo": { "type": "string", "description": "Quem percebe avisa os do mesmo grupo." },
                    "saque": { "type": "array", "items": { "type": "object" }, "description": "Vai para quem o matar: [{\"item\": \"moeda\", \"quantidade\": 5}]." },
                    "tamanho": esquema_vec3("Porta de forma pronta (`modelo: \"caixa\"`), m."),
                    "largura": { "type": "number", "description": "Porta: quanto desliza, m (padrão: a largura dela)." },
                    "altura": { "type": "number", "description": "Porta que abre para cima: quanto sobe, m." },
                    "abre_para": { "type": "string", "enum": ["lado", "cima"] },
                    "condicao": { "type": "string", "description": "Porta: só abre se valer, como `has('@ator', 'chave')`." },
                    "rotulo": { "type": "string" },
                    "fecha": { "type": "boolean", "description": "Porta: também se fecha (padrão: true)." },
                    "faixas": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Música: momento → som em `audio/`. Momentos: `menu`, `exploracao`, `perigo`, `luta`, `vitoria`, `derrota`." },
                    "texto": { "type": "string", "description": "Contador: `Cristais ${var.cristais:.0}/4`; `:t` mostra minutos e segundos." }
                }),
                &["tipo"],
                false,
            ),
            |c, a, ctx| async move {
                let tipo = texto(&a, "tipo")?;
                // campo de outro tipo não pode passar calado
                let vale: &[&str] = match tipo {
                    "porta" => &[
                        "id", "nome", "modelo", "posicao", "giro_graus", "tamanho", "largura", "altura", "abre_para",
                        "condicao", "rotulo", "fecha",
                    ],
                    "musica" => &["faixas"],
                    "contador" => &["id", "texto"],
                    _ => &[
                        "id", "nome", "modelo", "posicao", "giro_graus", "patrulha", "arma", "vida", "dano", "alcance",
                        "visao", "velocidade", "limite", "grupo", "saque",
                    ],
                };
                if let Some(k) = a
                    .as_object()
                    .into_iter()
                    .flat_map(|o| o.keys())
                    .find(|k| *k != "tipo" && !vale.contains(&k.as_str()))
                {
                    return Err(ToolError::new(format!("`{k}` não vale para `{tipo}`; valem: {}", vale.join(", "))));
                }
                if tipo == "musica" {
                    return musica(&c, &ctx, &a).await;
                }
                let id = texto(&a, "id")?.to_string();
                if tipo == "contador" {
                    return contador(&c, &ctx, &a, &id);
                }
                if a.get("posicao").is_none_or(Value::is_null) {
                    return Err(ToolError::new(format!("diga a `posicao` de `{id}`: [x, y, z], em metros")));
                }
                if o_que_ha(&c).await?.entidades.contains(&id) {
                    return Err(ToolError::new(format!("já há `{id}` na cena; use outro `id`")));
                }
                match tipo {
                    "porta" => porta(&c, &ctx, &a, &id).await,
                    t => lutador(&c, &ctx, &a, &id, t == "aliado").await,
                }
            },
        )
        .aditiva(),
    ]
}
