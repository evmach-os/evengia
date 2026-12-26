//! O que cada programa de IA exige de um servidor MCP: Claude Code, Codex e Grok diferem na revisão do
//! protocolo, nos nomes, nos esquemas, no tamanho do texto e das imagens e no que ignoram. Aqui um
//! cliente imita cada um; com os programas de verdade, ver `crates/cli/tests/programas_ia.rs`.

use std::path::PathBuf;

use base64::Engine as _;
use mcp::launcher::servidor_de_espera;
use mcp::{Content, McpConfig, McpServer, ToolDef, ToolGroup, ToolOutput, ToolProvider};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

/// O que se sabe de cada cliente.
struct Perfil {
    /// `clientInfo.name`.
    nome: &'static str,
    /// Revisão que pede.
    versao: &'static str,
    /// Texto que mostra ao modelo antes de cortar, bytes.
    texto_max: usize,
    /// Maior nome de ferramenta com o prefixo `mcp__evengia__`.
    nome_max: usize,
}

const PERFIS: [Perfil; 3] = [
    Perfil {
        nome: "claude-code",
        versao: "2025-11-25",
        texto_max: 50_000,
        nome_max: 128,
    },
    Perfil {
        nome: "codex-mcp-client",
        versao: "2025-06-18",
        texto_max: 50_000,
        nome_max: 64,
    },
    Perfil {
        nome: "grok-shell",
        versao: "2025-06-18",
        texto_max: 20_000,
        nome_max: 64,
    },
];

struct Falso;

fn png(l: u32, a: u32) -> Vec<u8> {
    let mut b = Vec::new();
    let mut e = png::Encoder::new(&mut b, l, a);
    e.set_color(png::ColorType::Rgb);
    let mut w = e.write_header().unwrap();
    let mut s = 7u32;
    let dados: Vec<u8> = (0..l * a * 3)
        .map(|_| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 24) as u8
        })
        .collect();
    w.write_image_data(&dados).unwrap();
    w.finish().unwrap();
    b
}

impl ToolProvider for Falso {
    fn nome(&self) -> &str {
        "falso"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        let esquema = || {
            json!({ "type": "object", "properties": {
                "posicao": { "type": "array", "items": { "type": "number" } },
                "valor": { "description": "livre" }
            }, "additionalProperties": false })
        };
        vec![
            ToolDef::new(
                "falso_imagem",
                ToolGroup::Leitura,
                "",
                "",
                esquema(),
                |_a, _c| async {
                    let mut o = ToolOutput::texto_e_json("print", json!({ "passos": [1, 2] }));
                    o.conteudo.push(Content::png(&png(1920, 1080)));
                    Ok(o)
                },
            )
            .somente_leitura(),
            ToolDef::new(
                "falso_texto",
                ToolGroup::Leitura,
                "",
                "",
                esquema(),
                |_a, _c| async {
                    let t = "ação ".repeat(40_000);
                    Ok(ToolOutput::texto_e_json(t.clone(), json!({ "t": t })))
                },
            )
            .somente_leitura(),
            ToolDef::new(
                "falso_eco",
                ToolGroup::Leitura,
                "",
                "",
                esquema(),
                |a, _c| async move { Ok(ToolOutput::texto(a.to_string())) },
            )
            .somente_leitura(),
        ]
    }
}

struct Cliente {
    entrada: DuplexStream,
    saida: BufReader<DuplexStream>,
    n: u64,
}

impl Cliente {
    fn ligar(s: McpServer) -> Self {
        let (entrada, leitor) = tokio::io::duplex(1 << 20);
        let (escritor, saida) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move { s.serve_io(leitor, escritor).await.unwrap() });
        Self {
            entrada,
            saida: BufReader::new(saida),
            n: 0,
        }
    }

    async fn enviar(&mut self, v: Value) {
        self.entrada
            .write_all(format!("{v}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn pedir(&mut self, metodo: &str, params: Value) -> Value {
        self.n += 1;
        self.enviar(json!({ "jsonrpc": "2.0", "id": self.n, "method": metodo, "params": params }))
            .await;
        loop {
            let mut linha = String::new();
            assert!(self.saida.read_line(&mut linha).await.unwrap() > 0);
            let v: Value = serde_json::from_str(&linha).unwrap();
            if v["id"] == self.n {
                return v;
            }
        }
    }

    /// Só o que o cliente sabe fazer: nada de elicitação, amostragem ou raízes.
    async fn inicializar(&mut self, p: &Perfil) -> Value {
        let r = self
            .pedir(
                "initialize",
                json!({ "protocolVersion": p.versao, "capabilities": {}, "clientInfo": { "name": p.nome, "version": "1" } }),
            )
            .await;
        self.enviar(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await;
        r["result"].clone()
    }

    async fn chamar(&mut self, nome: &str, args: Value) -> Value {
        self.pedir("tools/call", json!({ "name": nome, "arguments": args }))
            .await["result"]
            .clone()
    }
}

fn pasta(nome: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!(
        "evengia-conformidade-{nome}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&p).unwrap();
    p
}

/// O que os esquemas usam e algum cliente não entende.
fn conferir_esquema(caminho: &str, e: &Value, erros: &mut Vec<String>) {
    for k in [
        "$ref",
        "$defs",
        "definitions",
        "patternProperties",
        "not",
        "if",
    ] {
        if e.get(k).is_some() {
            erros.push(format!("{caminho}: usa `{k}`"));
        }
    }
    if e["type"] == "array" && e.get("items").is_none() {
        erros.push(format!("{caminho}: lista sem `items`"));
    }
    for (k, v) in e["properties"].as_object().into_iter().flatten() {
        conferir_esquema(&format!("{caminho}.{k}"), v, erros);
    }
    if let Some(i) = e.get("items").filter(|i| i.is_object()) {
        conferir_esquema(&format!("{caminho}[]"), i, erros);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lista_serve_aos_tres() {
    let p = pasta("lista");
    for perfil in &PERFIS {
        let s = servidor_de_espera(p.clone(), Vec::new)().await.unwrap();
        let mut c = Cliente::ligar(s);
        let i = c.inicializar(perfil).await;
        assert_eq!(i["protocolVersion"], perfil.versao);
        // o Claude Code corta as instruções em 2 KB
        let instrucoes = i["instructions"].as_str().unwrap();
        assert!(instrucoes.len() <= 2048, "{} bytes", instrucoes.len());
        // o Codex só garante os primeiros 512 caracteres
        let comeco: String = instrucoes.chars().take(512).collect();
        assert!(comeco.contains("`guia`"), "{comeco}");
        let l = c.pedir("tools/list", json!({})).await["result"].clone();
        assert!(l.get("nextCursor").is_none(), "nem todos paginam");
        let mut erros = Vec::new();
        for t in l["tools"].as_array().unwrap() {
            let nome = t["name"].as_str().unwrap();
            let valido = nome
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
            if !valido
                || nome.contains("__")
                || nome.len() + "mcp__evengia__".len() > perfil.nome_max
            {
                erros.push(format!("nome: {nome}"));
            }
            if t["description"].as_str().unwrap().len() > 2048 {
                erros.push(format!("{nome}: descrição longa"));
            }
            if t["inputSchema"]["type"] != "object" {
                erros.push(format!("{nome}: a raiz do esquema não é objeto"));
            }
            // a API do Claude não aceita estes na raiz
            for k in ["anyOf", "oneOf", "allOf"] {
                if t["inputSchema"].get(k).is_some() {
                    erros.push(format!("{nome}: `{k}` na raiz do esquema"));
                }
            }
            conferir_esquema(nome, &t["inputSchema"], &mut erros);
        }
        assert!(erros.is_empty(), "{}:\n{}", perfil.nome, erros.join("\n"));
        // o que não anunciamos responde erro, e a sessão continua
        for m in ["resources/list", "prompts/list"] {
            assert!(c.pedir(m, json!({})).await["error"].is_object());
        }
        assert!(c.pedir("ping", json!({})).await["result"].is_object());
    }
    let _ = std::fs::remove_dir_all(p);
}

#[tokio::test(flavor = "multi_thread")]
async fn resultados_cabem_em_cada_um() {
    let p = pasta("resultados");
    for perfil in &PERFIS {
        let mut cfg = McpConfig::new(&p);
        cfg.dados_usuario = Some(p.join("dados"));
        let s = McpServer::new(cfg).unwrap().with_provider(Falso);
        let mut c = Cliente::ligar(s);
        c.inicializar(perfil).await;

        let r = c.chamar("falso_imagem", json!({})).await;
        // o Codex mostra só `structuredContent` quando ele existe: junto de imagem, não pode existir
        assert!(r.get("structuredContent").is_none(), "{}", perfil.nome);
        let blocos = r["content"].as_array().unwrap();
        let img = blocos.iter().find(|b| b["type"] == "image").unwrap();
        assert!(["image/png", "image/jpeg"].contains(&img["mimeType"].as_str().unwrap()));
        let dados = img["data"].as_str().unwrap();
        assert!(dados.len() < 5 * 1024 * 1024);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(dados)
            .unwrap();
        assert!(!bytes.is_empty());
        assert!(
            blocos
                .iter()
                .any(|b| b["text"].as_str().is_some_and(|t| t.contains("passos")))
        );

        let r = c.chamar("falso_texto", json!({})).await;
        assert!(
            r.to_string().len() < perfil.texto_max + 1000,
            "{}",
            perfil.nome
        );
        assert!(
            r["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("(cortado:")
        );

        // modelos que mandam texto onde o esquema pede outra coisa
        let r = c
            .chamar(
                "falso_eco",
                json!({ "posicao": "[1, 2, 3]", "valor": "{\"x\": 1}" }),
            )
            .await;
        let eco: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(eco, json!({ "posicao": [1, 2, 3], "valor": { "x": 1 } }));
        let r = c.chamar("falso_eco", json!("{\"posicao\": [4]}")).await;
        assert!(r["content"][0]["text"].as_str().unwrap().contains("[4]"));

        // erro de argumento é resultado, não erro de protocolo: o modelo lê e corrige
        let r = c.chamar("falso_eco", json!({ "outro": 1 })).await;
        assert_eq!(r["isError"], true);
        assert!(
            r["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("campo desconhecido")
        );
    }
    let _ = std::fs::remove_dir_all(p);
}

#[tokio::test(flavor = "multi_thread")]
async fn revisao_futura_e_antiga() {
    let p = pasta("revisao");
    for (pedida, aceita) in [("2027-01-01", "2025-11-25"), ("2024-11-05", "2024-11-05")] {
        let mut cfg = McpConfig::new(&p);
        cfg.dados_usuario = Some(p.join("dados"));
        let mut c = Cliente::ligar(McpServer::new(cfg).unwrap().with_provider(Falso));
        let perfil = Perfil {
            versao: pedida,
            ..PERFIS[0]
        };
        assert_eq!(c.inicializar(&perfil).await["protocolVersion"], aceita);
        assert_eq!(c.chamar("falso_eco", json!({})).await["isError"], false);
    }
    let _ = std::fs::remove_dir_all(p);
}

/// A lista vai inteira para o contexto do modelo nos programas que não buscam ferramentas. Quem passar do
/// teto encurta descrições ou tira a ferramenta do perfil; não aumenta o teto.
#[tokio::test(flavor = "multi_thread")]
async fn lista_de_cada_perfil_cabe_no_contexto() {
    let p = pasta("tamanho");
    let mut erros = Vec::new();
    for (perfil, quantas_max, bytes_max) in [
        ("essencial", 32, 30_000),
        ("cena", 64, 64_000),
        ("jogo", 64, 50_000),
        ("assets", 64, 50_000),
        ("tudo", 140, 125_000),
    ] {
        let s = servidor_de_espera(p.clone(), Vec::new)().await.unwrap();
        let mut c = Cliente::ligar(s);
        c.pedir(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "x", "version": "1" }, "_meta": { "evengia/perfil": perfil } }),
        )
        .await;
        c.enviar(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await;
        let l = c.pedir("tools/list", json!({})).await["result"]["tools"].clone();
        let (n, bytes) = (l.as_array().unwrap().len(), l.to_string().len());
        eprintln!("{perfil}: {n} ferramentas, {bytes} bytes");
        if n < 10 || n > quantas_max || bytes > bytes_max {
            erros.push(format!(
                "{perfil}: {n} ferramentas (até {quantas_max}), {bytes} bytes (até {bytes_max})"
            ));
        }
    }
    assert!(erros.is_empty(), "{}", erros.join("\n"));
    let _ = std::fs::remove_dir_all(p);
}

#[tokio::test(flavor = "multi_thread")]
async fn perfil_encurta_a_lista_e_nada_fica_fora_de_alcance() {
    let p = pasta("perfil");
    let s = servidor_de_espera(p.clone(), Vec::new)().await.unwrap();
    s.adicionar_provedor(std::sync::Arc::new(Falso)).unwrap();
    let mut c = Cliente::ligar(s);
    c.pedir(
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "x", "version": "1" }, "_meta": { "evengia/perfil": "essencial" } }),
    )
    .await;
    c.enviar(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;
    let l = c.pedir("tools/list", json!({})).await.to_string();
    assert!(l.contains("\"cena_ler\"") && l.contains("\"ferramenta_usar\""));
    assert!(!l.contains("\"luz_criar\"") && !l.contains("\"falso_eco\""));
    let r = c
        .chamar(
            "ferramenta_usar",
            json!({ "nome": "falso_eco", "argumentos": { "posicao": [1] } }),
        )
        .await;
    assert_eq!(r["content"][0]["text"], "{\"posicao\":[1]}");
    let r = c.chamar("guia", json!({ "topico": "ferramentas" })).await;
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("`luz_criar`")
    );
    let r = c
        .chamar("guia", json!({ "topico": "ferramentas luz_criar" }))
        .await;
    assert!(
        r["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Exemplo:")
    );
    let r = c
        .chamar("ferramenta_usar", json!({ "nome": "ferramenta_usar" }))
        .await;
    assert_eq!(r["isError"], true);
    let _ = std::fs::remove_dir_all(p);
}
