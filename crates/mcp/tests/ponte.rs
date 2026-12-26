//! A ponte entre o cliente e o editor: espera o editor abrir, acompanha a troca de projeto e nunca repete
//! uma chamada que pode ter sido feita.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use mcp::bridge::{OpcoesPonte, Seguir, executar_ponte};
use mcp::editor::AnuncioDoUsuario;
use mcp::http::HttpServer;
use mcp::launcher::{SEM_EDITOR, servidor_de_espera};
use mcp::{McpConfig, McpServer, ToolDef, ToolGroup, ToolOutput, ToolProvider};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};

struct Base(PathBuf);

impl Base {
    fn nova(nome: &str) -> Self {
        let p = std::env::temp_dir().join(format!("evengia-ponte-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    fn projeto(&self, nome: &str) -> PathBuf {
        let p = self.0.join(nome);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("quem.txt"), nome).unwrap();
        p
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Conta chamadas; `demorar` segura a resposta.
struct Contador(Arc<AtomicUsize>);

impl ToolProvider for Contador {
    fn nome(&self) -> &str {
        "contador"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        let n = self.0.clone();
        vec![
            ToolDef::new(
                "demorar",
                ToolGroup::Leitura,
                "Demorar",
                "Conta e demora.",
                json!({ "type": "object", "properties": {} }),
                move |_a, _c| {
                    let n = n.clone();
                    async move {
                        n.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_secs(20)).await;
                        Ok(ToolOutput::texto("fim"))
                    }
                },
            )
            .somente_leitura(),
        ]
    }
}

struct Editor {
    http: HttpServer,
    _anuncio: AnuncioDoUsuario,
}

async fn abrir_editor(base: &Base, projeto: &Path, chamadas: &Arc<AtomicUsize>) -> Editor {
    let mut cfg = McpConfig::new(projeto).modo("editor");
    cfg.dados_usuario = Some(base.0.join("dados"));
    let s = McpServer::new(cfg).unwrap();
    s.adicionar_provedor(Arc::new(Contador(chamadas.clone())))
        .unwrap();
    let http = HttpServer::iniciar(s, "127.0.0.1:0".parse().unwrap())
        .await
        .unwrap();
    let _anuncio =
        AnuncioDoUsuario::publicar(&base.0.join("editores"), projeto, http.endereco()).unwrap();
    Editor { http, _anuncio }
}

struct Cliente {
    entrada: DuplexStream,
    saida: BufReader<DuplexStream>,
    n: u64,
    notas: Vec<Value>,
}

impl Cliente {
    fn ligar(base: &Base) -> Self {
        let (entrada, leitor) = tokio::io::duplex(1 << 20);
        let (escritor, saida) = tokio::io::duplex(1 << 20);
        let vazio = base.0.join("vazio");
        std::fs::create_dir_all(&vazio).unwrap();
        let opcoes = OpcoesPonte {
            seguir: Seguir::Qualquer,
            editores: base.0.join("editores"),
            local: servidor_de_espera(vazio, Vec::new),
            perfis: None,
            sem_editor: Some(SEM_EDITOR.into()),
        };
        tokio::spawn(async move { executar_ponte(opcoes, leitor, escritor).await.unwrap() });
        Self {
            entrada,
            saida: BufReader::new(saida),
            n: 0,
            notas: Vec::new(),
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
        let id = self.n;
        self.enviar(json!({ "jsonrpc": "2.0", "id": id, "method": metodo, "params": params }))
            .await;
        self.receber(id).await
    }

    async fn receber(&mut self, id: u64) -> Value {
        let mut linha = String::new();
        loop {
            linha.clear();
            let n = tokio::time::timeout(Duration::from_secs(60), self.saida.read_line(&mut linha))
                .await
                .expect("sem resposta")
                .unwrap();
            assert!(n > 0, "a ponte fechou");
            let v: Value = serde_json::from_str(&linha).unwrap();
            if v["id"] == id {
                return v;
            }
            self.notas.push(v);
        }
    }

    async fn inicializar(&mut self) -> Value {
        let r = self
            .pedir(
                "initialize",
                json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "teste", "version": "1" } }),
            )
            .await;
        self.enviar(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await;
        r
    }

    /// Resposta com o `quem.txt` do projeto que atende.
    async fn quem(&mut self) -> String {
        let r = self
            .pedir(
                "tools/call",
                json!({ "name": "arquivo_ler", "arguments": { "caminho": "quem.txt" } }),
            )
            .await;
        r.to_string()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn segue_o_editor_que_abre_e_troca_de_projeto() {
    let base = Base::nova("segue");
    let n = Arc::new(AtomicUsize::new(0));
    let mut c = Cliente::ligar(&base);
    let i = c.inicializar().await;
    assert!(i["result"]["instructions"].is_string(), "{i}");
    // sem editor: a lista já é a completa, as chamadas explicam o que falta e o guia funciona
    let l = c.pedir("tools/list", json!({})).await;
    assert!(l["result"]["tools"].as_array().unwrap().len() > 100);
    let r = c
        .pedir("tools/call", json!({ "name": "cena_ler", "arguments": {} }))
        .await;
    assert_eq!(r["result"]["isError"], true);
    assert!(r.to_string().contains("abrir o editor"), "{r}");
    let r = c
        .pedir("tools/call", json!({ "name": "guia", "arguments": {} }))
        .await;
    assert_eq!(r["result"]["isError"], false, "{r}");

    let a = abrir_editor(&base, &base.projeto("jogo_a"), &n).await;
    tokio::time::sleep(Duration::from_millis(1700)).await;
    assert!(c.quem().await.contains("jogo_a"));
    assert!(
        c.notas
            .iter()
            .any(|v| v["method"] == "notifications/tools/list_changed")
    );

    // troca de projeto: o servidor cai, o processo continua vivo e volta noutra porta
    a.http.encerrar().await.unwrap();
    drop(a._anuncio);
    let pedido = c.n + 1;
    c.n = pedido;
    c.enviar(json!({ "jsonrpc": "2.0", "id": pedido, "method": "tools/call", "params": { "name": "arquivo_ler", "arguments": { "caminho": "quem.txt" } } }))
        .await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let _b = abrir_editor(&base, &base.projeto("jogo_b"), &n).await;
    let r = c.receber(pedido).await;
    assert!(r.to_string().contains("jogo_b"), "{r}");
    assert!(c.quem().await.contains("jogo_b"));
}

#[tokio::test(flavor = "multi_thread")]
async fn chamada_interrompida_nao_se_repete() {
    let base = Base::nova("repete");
    let n = Arc::new(AtomicUsize::new(0));
    let a = abrir_editor(&base, &base.projeto("jogo_a"), &n).await;
    let mut c = Cliente::ligar(&base);
    c.inicializar().await;
    let id = c.n + 1;
    c.n = id;
    c.enviar(json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": "demorar", "arguments": {} } }))
        .await;
    while n.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    a.http.encerrar().await.unwrap();
    drop(a._anuncio);
    let _b = abrir_editor(&base, &base.projeto("jogo_b"), &n).await;
    let r = c.receber(id).await;
    assert!(r.to_string().contains("antes de repetir"), "{r}");
    assert_eq!(n.load(Ordering::SeqCst), 1);
    assert!(c.quem().await.contains("jogo_b"));
}
