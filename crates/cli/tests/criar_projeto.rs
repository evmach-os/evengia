//! O primeiro projeto de um programa de IA de fora, com o `evengia-mcp` de verdade por stdio e sem editor: o que
//! passa sem confirmação, o que é recusado e o que continua pedindo. A pasta de teste fica em `target/tmp`,
//! porque a temporária do sistema está dentro de `AppData`, onde um projeto não nasce sozinho.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Area(PathBuf);

impl Area {
    fn nova(nome: &str) -> Self {
        let p = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("criar-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        for d in [
            "trabalho",
            "dados",
            "casa/AppData/Roaming",
            "casa/AppData/Local",
        ] {
            std::fs::create_dir_all(p.join(d)).unwrap();
        }
        Self(p)
    }

    fn trabalho(&self) -> PathBuf {
        self.0.join("trabalho")
    }
}

impl Drop for Area {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Mcp {
    processo: Child,
    entrada: ChildStdin,
    saida: BufReader<ChildStdout>,
    id: u64,
}

impl Mcp {
    fn abrir(a: &Area, pasta: &Path) -> Self {
        let mut processo = Command::new(env!("CARGO_BIN_EXE_evengia-mcp"))
            .args(["--headless", "--sem-render", "--projeto"])
            .arg(pasta)
            .env("EVENGIA_DADOS", a.0.join("dados"))
            .env("USERPROFILE", a.0.join("casa"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let entrada = processo.stdin.take().unwrap();
        let saida = BufReader::new(processo.stdout.take().unwrap());
        let mut m = Self {
            processo,
            entrada,
            saida,
            id: 0,
        };
        m.pedir(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "teste", "version": "1" } }),
        );
        writeln!(
            m.entrada,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        m
    }

    fn pedir(&mut self, metodo: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        let p = json!({ "jsonrpc": "2.0", "id": id, "method": metodo, "params": params });
        writeln!(self.entrada, "{p}").unwrap();
        loop {
            let mut l = String::new();
            assert!(
                self.saida.read_line(&mut l).unwrap() > 0,
                "o servidor fechou"
            );
            let v: Value = serde_json::from_str(&l).unwrap();
            if v["id"] == id && v.get("method").is_none() {
                return v["result"].clone();
            }
        }
    }

    /// O texto da resposta; `Err` se a ferramenta falhou ou foi recusada.
    fn chamar(&mut self, nome: &str, args: Value) -> Result<String, String> {
        let r = self.pedir("tools/call", json!({ "name": nome, "arguments": args }));
        let t = r["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if r["isError"] == true { Err(t) } else { Ok(t) }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.processo.kill();
        let _ = self.processo.wait();
    }
}

/// Arquivos de `p`, sem o que o próprio servidor guarda em `.evengia`.
fn arquivos(p: &Path) -> Vec<String> {
    let mut v = Vec::new();
    let mut pilha = vec![p.to_path_buf()];
    while let Some(d) = pilha.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.file_name() == ".evengia" {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                pilha.push(e.path());
            }
            v.push(e.path().display().to_string());
        }
    }
    v.sort();
    v
}

const PERMISSOES: &str = ".evengia/mcp-permissoes.ron";

#[test]
fn cria_na_pasta_vazia_e_so_isso_fica_livre() {
    let a = Area::nova("vazia");
    let t = a.trabalho();
    let mut m = Mcp::abrir(&a, &t);
    let antes = std::fs::read_to_string(t.join(PERMISSOES)).unwrap();
    let r = m
        .chamar("projeto_criar", json!({ "nome": "Primeiro" }))
        .unwrap();
    // diz o que criou e onde
    assert!(
        r.contains("trabalho") && r.contains("arquivos novos"),
        "{r}"
    );
    assert!(t.join("projeto.evengia.ron").is_file());
    let info = m.chamar("projeto_info", json!({})).unwrap();
    assert!(info.contains("Primeiro"), "{info}");
    // a exceção não mexe no arquivo nem mostra o grupo liberado
    assert_eq!(std::fs::read_to_string(t.join(PERMISSOES)).unwrap(), antes);
    let p = m.chamar("mcp_permissoes", json!({})).unwrap();
    assert!(p.contains("IA e projeto: confirmar"), "{p}");
    // o resto pede confirmação como sempre, e não há editor para dá-la
    for (nome, args) in [
        ("jogo_abrir", json!({})),
        ("jogo_exportar", json!({})),
        ("arquivo_remover", json!({ "caminho": "CLAUDE.md" })),
        ("projeto_abrir", json!({ "pasta": "." })),
        ("asset_som", json!({ "nome": "x", "descricao": "x" })),
        // agora há projeto: criar outro, ou de novo aqui, também pergunta
        ("projeto_criar", json!({ "nome": "Outro" })),
        (
            "projeto_criar",
            json!({ "nome": "Outro", "pasta": "outro" }),
        ),
    ] {
        let e = m.chamar(nome, args.clone()).expect_err(nome);
        assert!(e.contains("confirma"), "{nome} {args}: {e}");
    }
    assert!(t.join("CLAUDE.md").is_file());
}

#[test]
fn cria_em_subpasta_nova_com_as_permissoes_de_sempre() {
    let a = Area::nova("subpasta");
    let t = a.trabalho();
    std::fs::write(t.join("notas.txt"), "minhas").unwrap();
    let mut m = Mcp::abrir(&a, &t);
    let r = m
        .chamar("projeto_criar", json!({ "nome": "Vale", "pasta": "vale" }))
        .unwrap();
    let novo = t.join("vale");
    assert!(r.contains("vale") && r.contains("projeto_abrir"), "{r}");
    assert!(novo.join("projeto.evengia.ron").is_file());
    let p = std::fs::read_to_string(novo.join(PERMISSOES)).unwrap();
    assert!(
        p.contains("execucao: confirmar") && p.contains("ia_projeto: confirmar"),
        "{p}"
    );
    assert_eq!(
        std::fs::read_to_string(t.join("notas.txt")).unwrap(),
        "minhas"
    );
    // a exceção é para o primeiro: o seguinte pergunta, na subpasta e na própria pasta
    let antes = arquivos(&t);
    for args in [
        json!({ "nome": "Outro", "pasta": "outro" }),
        json!({ "nome": "Outro" }),
    ] {
        let e = m.chamar("projeto_criar", args).unwrap_err();
        assert!(e.contains("confirma"), "{e}");
    }
    assert_eq!(arquivos(&t), antes);
}

/// O motivo da exceção não tira do usuário o que ele já tinha liberado.
#[test]
fn quem_ja_liberou_continua_podendo() {
    let a = Area::nova("liberado");
    let casa = a.0.join("casa");
    drop(Mcp::abrir(&a, &casa));
    let arquivo = casa.join(PERMISSOES);
    let p = std::fs::read_to_string(&arquivo).unwrap();
    std::fs::write(
        &arquivo,
        p.replace("sem_editor: recusar", "sem_editor: permitir"),
    )
    .unwrap();
    // na pasta do usuário a exceção não vale, mas ele mandou aprovar tudo sem editor
    Mcp::abrir(&a, &casa)
        .chamar("projeto_criar", json!({ "nome": "x" }))
        .unwrap();
    assert!(casa.join("projeto.evengia.ron").is_file());
}

#[test]
fn caminho_que_sai_da_pasta_e_recusado() {
    let a = Area::nova("sai");
    let t = a.trabalho();
    std::fs::create_dir(a.0.join("fora")).unwrap();
    let mut ruins = vec![
        "..".to_string(),
        "../fora/x".into(),
        "x/../../fora/y".into(),
        a.0.join("fora").join("z").display().to_string(),
    ];
    if cfg!(windows) {
        ruins.extend([
            format!("\\\\?\\{}", a.0.join("fora").join("w").display()),
            "\\\\localhost\\C$\\evengia-nao-existe".into(),
            "C:solta".into(),
        ]);
        let ok = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            // com `/` no caminho, o mklink o lê como opção
            .args(
                [t.join("atalho"), a.0.join("fora")]
                    .map(|p| p.display().to_string().replace('/', "\\")),
            )
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok);
        ruins.push("atalho/x".into());
    }
    let mut m = Mcp::abrir(&a, &t);
    for p in ruins {
        let e = m
            .chamar("projeto_criar", json!({ "nome": "x", "pasta": p }))
            .expect_err(&p);
        // diz o motivo e o que fazer
        assert!(e.contains("fora da pasta de trabalho"), "{p}: {e}");
        assert!(e.contains("subpasta nova"), "{p}: {e}");
    }
    assert!(arquivos(&a.0.join("fora")).is_empty());
}

#[test]
fn arquivo_que_ja_existe_recusa_tudo() {
    let a = Area::nova("existe");
    let t = a.trabalho();
    std::fs::write(t.join("CLAUDE.md"), "meu").unwrap();
    let mut m = Mcp::abrir(&a, &t);
    let antes = arquivos(&t);
    let e = m
        .chamar("projeto_criar", json!({ "nome": "x" }))
        .unwrap_err();
    assert!(
        e.contains("CLAUDE.md") && e.contains("nada foi gravado"),
        "{e}"
    );
    assert_eq!(arquivos(&t), antes);
    // trocar arquivos não faz parte da exceção
    let e = m
        .chamar(
            "projeto_criar",
            json!({ "nome": "x", "sobrescrever": true }),
        )
        .unwrap_err();
    assert!(e.contains("confirma"), "{e}");
    assert_eq!(std::fs::read_to_string(t.join("CLAUDE.md")).unwrap(), "meu");
}

#[test]
fn dentro_de_outro_projeto_e_na_pasta_do_usuario_nao() {
    let a = Area::nova("lugares");
    let t = a.trabalho();
    std::fs::write(a.0.join("projeto.evengia.ron"), "()").unwrap();
    let e = Mcp::abrir(&a, &t)
        .chamar("projeto_criar", json!({ "nome": "x" }))
        .unwrap_err();
    assert!(e.contains("dentro do projeto"), "{e}");
    std::fs::remove_file(a.0.join("projeto.evengia.ron")).unwrap();
    // raiz de disco, Windows e Arquivos de Programas ficam nos testes de `mcp::criacao_livre`: aqui o servidor
    // gravaria a pasta dele nesses lugares
    let casa = a.0.join("casa");
    let mut m = Mcp::abrir(&a, &casa);
    let e = m
        .chamar("projeto_criar", json!({ "nome": "x" }))
        .unwrap_err();
    assert!(e.contains("subpasta"), "{e}");
    m.chamar("projeto_criar", json!({ "nome": "x", "pasta": "meu_jogo" }))
        .unwrap();
    // aberto direto na pasta de dados dos programas, nem uma subpasta serve
    let dados = casa.join("AppData").join("Local");
    std::fs::create_dir_all(&dados).unwrap();
    let e = Mcp::abrir(&a, &dados)
        .chamar("projeto_criar", json!({ "nome": "x", "pasta": "x" }))
        .unwrap_err();
    assert!(e.contains("pasta do sistema"), "{e}");
    assert!(!dados.join("x").exists());
}

#[test]
fn o_que_o_usuario_travou_vence_a_excecao() {
    for (nome, de, para) in [
        ("grupo", "ia_projeto: confirmar", "ia_projeto: bloquear"),
        (
            "ferramenta",
            "ferramentas: {}",
            "ferramentas: {\"projeto_criar\": confirmar}",
        ),
        ("leitura", "somente_leitura: false", "somente_leitura: true"),
        ("quebrado", "versao: 1", "versao: ???"),
    ] {
        let a = Area::nova(nome);
        let t = a.trabalho();
        // o servidor cria o arquivo ao abrir; o usuário o muda
        drop(Mcp::abrir(&a, &t));
        let arquivo = t.join(PERMISSOES);
        let p = std::fs::read_to_string(&arquivo).unwrap();
        assert!(p.contains(de), "{p}");
        std::fs::write(&arquivo, p.replace(de, para)).unwrap();
        let mut m = Mcp::abrir(&a, &t);
        for args in [
            json!({ "nome": "x" }),
            json!({ "nome": "x", "pasta": "novo" }),
        ] {
            let e = m
                .chamar("projeto_criar", args.clone())
                .expect_err(&format!("{nome} {args}"));
            assert!(e.contains("Recusado"), "{nome} {args}: {e}");
        }
        assert!(arquivos(&t).is_empty(), "{nome}");
    }
}
