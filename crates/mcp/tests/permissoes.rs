//! Permissões, modo autônomo, fuga da pasta e desfazer de arquivos pelo caminho real das chamadas.

use std::path::PathBuf;
use std::sync::Arc;

use mcp::{
    BoxFuture, Catalogo, ConfirmDecision, ConfirmHandler, ConfirmRequest, Consentimento, Decisao,
    McpConfig, McpServer, OrigemRegra, Permissao, Risco, ToolDef, ToolGroup, ToolOutput,
    ToolProvider,
};
use serde_json::{Value, json};

struct Banco {
    base: PathBuf,
    projeto: PathBuf,
    servidor: McpServer,
}

fn banco(nome: &str) -> Banco {
    let base = std::env::temp_dir().join(format!("evengia-mcp-{nome}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let projeto = base.join("projeto");
    std::fs::create_dir_all(&projeto).unwrap();
    std::fs::write(base.join("segredo.txt"), "segredo").unwrap();
    let mut cfg = McpConfig::new(&projeto);
    cfg.dados_usuario = Some(base.join("dados"));
    let servidor = McpServer::new(cfg).unwrap().with_provider(Extras);
    Banco {
        base,
        projeto,
        servidor,
    }
}

/// Uma ferramenta de cada risco, no grupo que pede confirmação.
struct Extras;

impl ToolProvider for Extras {
    fn nome(&self) -> &str {
        "extras"
    }

    fn ferramentas(&self) -> Vec<ToolDef> {
        let f = |nome: &str| {
            ToolDef::new(
                nome,
                ToolGroup::Execucao,
                nome,
                nome,
                json!({ "type": "object" }),
                |_a, _c| async { Ok(ToolOutput::texto("rodou")) },
            )
        };
        vec![
            f("comum"),
            f("livre").com_risco(|_| Risco::Livre),
            f("fora").com_risco(|_| Risco::ForaDoProjeto),
        ]
    }
}

struct Usuario(bool);

impl ConfirmHandler for Usuario {
    fn confirmar(&self, _p: ConfirmRequest) -> BoxFuture<'static, ConfirmDecision> {
        let sim = self.0;
        Box::pin(async move {
            if sim {
                ConfirmDecision::Aprovar
            } else {
                ConfirmDecision::Recusar {
                    motivo: "não".into(),
                }
            }
        })
    }
}

async fn chamar(b: &Banco, nome: &str, args: Value) -> Result<ToolOutput, mcp::ToolError> {
    Catalogo::novo(&b.servidor, "teste")
        .chamar(nome, args, |_| {})
        .await
}

#[tokio::test]
async fn modo_autonomo_libera_grupos_mas_nao_sai_do_projeto() {
    let b = banco("autonomo");
    for f in ["comum", "livre", "fora"] {
        assert!(chamar(&b, f, json!({})).await.unwrap_err().recusa, "{f}");
    }
    b.servidor.consentimento().definir_autonomo(true).unwrap();
    assert!(chamar(&b, "comum", json!({})).await.is_ok());
    assert!(chamar(&b, "livre", json!({})).await.is_ok());
    assert!(chamar(&b, "fora", json!({})).await.unwrap_err().recusa);
    b.servidor.definir_confirmacao(Arc::new(Usuario(true)));
    assert!(chamar(&b, "fora", json!({})).await.is_ok());
    // o que o usuário bloqueou pelo nome continua bloqueado
    b.servidor
        .permissoes()
        .definir_ferramenta("comum", Some(Permissao::Bloquear))
        .unwrap();
    assert!(chamar(&b, "comum", json!({})).await.is_err());
    // somente leitura vale mais que o modo autônomo
    b.servidor
        .permissoes()
        .definir_somente_leitura(true)
        .unwrap();
    assert!(chamar(&b, "livre", json!({})).await.is_err());
}

#[tokio::test]
async fn codigo_livre_e_confirmado_mesmo_com_o_grupo_liberado() {
    let b = banco("livre");
    b.servidor
        .permissoes()
        .definir_grupo(ToolGroup::Execucao, Permissao::Permitir)
        .unwrap();
    assert!(chamar(&b, "comum", json!({})).await.is_ok());
    assert!(chamar(&b, "livre", json!({})).await.unwrap_err().recusa);
    b.servidor.definir_confirmacao(Arc::new(Usuario(false)));
    assert!(chamar(&b, "livre", json!({})).await.unwrap_err().recusa);
}

#[test]
fn risco_nao_desfaz_bloqueio() {
    let d = Decisao::Bloquear(OrigemRegra::SomenteLeitura);
    for r in [Risco::Nenhum, Risco::Livre, Risco::ForaDoProjeto] {
        assert_eq!(r.aplicar(d.clone(), true), d);
    }
}

#[tokio::test]
async fn a_ia_nao_alcanca_o_consentimento_nem_a_pasta_de_fora() {
    let b = banco("fuga");
    b.servidor.consentimento().definir_autonomo(true).unwrap();
    let consentimento = b.servidor.consentimento().arquivo().to_path_buf();
    let fora = b.base.join("segredo.txt");
    let alvos = [
        "../segredo.txt".to_string(),
        "a/../../segredo.txt".to_string(),
        "..\\segredo.txt".to_string(),
        fora.display().to_string(),
        consentimento.display().to_string(),
        ".evengia/mcp-permissoes.ron".to_string(),
        ".mcp.json".to_string(),
    ];
    for a in &alvos {
        let r = chamar(
            &b,
            "arquivo_escrever",
            json!({ "caminho": a, "conteudo": "x" }),
        )
        .await;
        assert!(r.is_err(), "{a}");
        let r = chamar(&b, "arquivo_remover", json!({ "caminho": a })).await;
        assert!(r.is_err(), "{a}");
    }
    for a in &alvos[..5] {
        let r = chamar(&b, "arquivo_ler", json!({ "caminho": a })).await;
        assert!(r.is_err(), "{a}");
    }
    assert_eq!(std::fs::read_to_string(fora).unwrap(), "segredo");
    assert!(b.servidor.consentimento().autonomo());
}

#[cfg(windows)]
#[tokio::test]
async fn juncao_para_fora_e_recusada() {
    let b = banco("juncao");
    let alvo = b.base.join("fora");
    std::fs::create_dir_all(&alvo).unwrap();
    // junção de pasta não exige privilégio de administrador
    let ok = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(b.projeto.join("atalho"))
        .arg(&alvo)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let r = chamar(
        &b,
        "arquivo_escrever",
        json!({ "caminho": "atalho/x.txt", "conteudo": "x" }),
    )
    .await;
    assert!(r.is_err());
    assert!(!alvo.join("x.txt").exists());
}

#[tokio::test]
async fn edicoes_de_arquivo_entram_no_desfazer() {
    let b = banco("desfazer");
    let p = b.projeto.join("a.cs");
    let e = json!({ "caminho": "a.cs", "conteudo": "um\n" });
    chamar(&b, "arquivo_escrever", e).await.unwrap();
    let e = json!({ "caminho": "a.cs", "antigo": "um", "novo": "dois" });
    chamar(&b, "arquivo_editar", e).await.unwrap();
    // uma edição que falha não entra
    let e = json!({ "caminho": "a.cs", "antigo": "nada", "novo": "x" });
    assert!(chamar(&b, "arquivo_editar", e).await.is_err());
    let d = b.servidor.desfazer();
    assert_eq!(d.listar().len(), 2);
    d.desfazer(false).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "um\n");
    d.desfazer(false).unwrap();
    assert!(!p.exists());
}

#[test]
fn projeto_copiado_nao_leva_o_modo_autonomo() {
    let b = banco("copia");
    b.servidor.consentimento().definir_autonomo(true).unwrap();
    let copia = b.base.join("copia");
    std::fs::create_dir_all(&copia).unwrap();
    assert!(!Consentimento::em(&b.base.join("dados"), &copia).autonomo());
}

#[tokio::test]
async fn catalogo_mostra_so_o_que_pode_rodar_e_encerra_a_sessao() {
    let b = banco("catalogo");
    b.servidor
        .permissoes()
        .definir_ferramenta("comum", Some(Permissao::Bloquear))
        .unwrap();
    let antes = b.servidor.sessoes_ativas();
    {
        let c = Catalogo::novo(&b.servidor, "Assistente");
        let nomes: Vec<String> = c.ferramentas().into_iter().map(|f| f.nome).collect();
        assert!(nomes.contains(&"arquivo_ler".into()) && !nomes.contains(&"comum".into()));
        c.chamar("mcp_permissoes", Value::Null, |_| {})
            .await
            .unwrap();
        assert_eq!(b.servidor.historico_recente(1)[0].autor, "Assistente");
        assert!(c.chamar("nao_existe", json!({}), |_| {}).await.is_err());
    }
    assert_eq!(b.servidor.sessoes_ativas(), antes);
}

#[tokio::test]
async fn livro_de_gastos_fica_fora_do_alcance_mesmo_dentro_do_projeto() {
    let base = std::env::temp_dir().join(format!("evengia-mcp-livro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    // o pior caso: o projeto é uma pasta acima dos dados do usuário
    let mut cfg = McpConfig::new(&base);
    cfg.dados_usuario = Some(base.join("dados/ia"));
    let servidor = McpServer::new(cfg).unwrap();
    let c = servidor.consentimento();
    c.definir_autonomo(true).unwrap();
    c.definir_teto(mcp::Teto {
        usd: 1.0,
        tokens: Some(10),
    })
    .unwrap();
    let antes = std::fs::read(c.arquivo()).unwrap();
    let nome = c
        .arquivo()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let cat = Catalogo::novo(&servidor, "teste");
    for (f, a) in [
        (
            "arquivo_escrever",
            json!({ "caminho": format!("dados/ia/{nome}"), "conteudo": "x" }),
        ),
        (
            "arquivo_escrever",
            json!({ "caminho": format!("DADOS/IA/{nome}"), "conteudo": "x" }),
        ),
        (
            "arquivo_editar",
            json!({ "caminho": format!("dados/ia/{nome}"), "antigo": "1", "novo": "9" }),
        ),
        (
            "arquivo_remover",
            json!({ "caminho": format!("dados/ia/{nome}") }),
        ),
        (
            "arquivo_remover",
            json!({ "caminho": "dados", "recursivo": true }),
        ),
    ] {
        assert!(cat.chamar(f, a.clone(), |_| {}).await.is_err(), "{f} {a}");
    }
    assert_eq!(std::fs::read(c.arquivo()).unwrap(), antes);
}

#[tokio::test]
async fn chave_da_api_nao_se_le() {
    let b = banco("chave");
    std::fs::create_dir_all(b.projeto.join(".evengia/controle")).unwrap();
    for a in ["api.json", "api-12.json", "controle/x.json"] {
        std::fs::write(b.projeto.join(".evengia").join(a), "{}").unwrap();
    }
    std::fs::write(b.projeto.join(".evengia/outro.txt"), "ok").unwrap();
    for a in [
        ".evengia/api.json",
        ".evengia/API.JSON",
        "./.evengia/x/../api-12.json",
        ".evengia/controle/x.json",
    ] {
        let r = chamar(&b, "arquivo_ler", json!({ "caminho": a })).await;
        assert!(r.is_err(), "{a}");
    }
    let r = chamar(
        &b,
        "arquivo_ler",
        json!({ "caminho": ".evengia/outro.txt" }),
    )
    .await;
    assert!(r.is_ok());
}

#[test]
fn nenhuma_ferramenta_muda_teto_ou_modo_autonomo() {
    let b = banco("nomes");
    for f in b.servidor.ferramentas() {
        for proibido in ["teto", "autonomo", "aceite", "consentimento"] {
            assert!(!f.nome.contains(proibido), "{}", f.nome);
        }
    }
}
