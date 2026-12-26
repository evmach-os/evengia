//! O registro nos programas de IA instalados nesta máquina, com a configuração numa pasta temporária: nada
//! da configuração do usuário é lido nem mudado, e nenhum modelo é usado. Programa que não está
//! instalado é pulado, e o teste diz.

use std::path::{Path, PathBuf};
use std::process::Command;

use mcp::registro::{Ligacao, Programa, conferir};

struct Pasta(PathBuf);

impl Pasta {
    fn nova(nome: &str) -> Self {
        let p =
            std::env::temp_dir().join(format!("evengia-programas-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("projeto")).unwrap();
        Self(p)
    }
}

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ligacao(projeto: &Path) -> Ligacao {
    Ligacao::Stdio {
        comando: env!("CARGO_BIN_EXE_evengia-mcp").into(),
        args: vec!["--projeto".into(), projeto.display().to_string()],
    }
}

/// Roda o programa com a pasta de configuração temporária.
fn rodar(p: Programa, base: &Path, args: &[&str]) -> Option<String> {
    let Some(exe) = p.executavel() else {
        eprintln!("{} não está instalado: pulado", p.nome());
        return None;
    };
    let s = Command::new(exe)
        .args(args)
        .env(p.variavel(), base)
        .current_dir(base.join("projeto"))
        .output()
        .unwrap();
    let t = format!(
        "{}\n{}",
        String::from_utf8_lossy(&s.stdout),
        String::from_utf8_lossy(&s.stderr)
    );
    assert!(s.status.success(), "{} {args:?}: {t}", p.nome());
    Some(t)
}

#[test]
fn servidor_registrado_responde() {
    let b = Pasta::nova("conferir");
    let n = conferir(&ligacao(&b.0.join("projeto"))).unwrap();
    assert!(n > 3, "{n} ferramentas");
    let e = conferir(&Ligacao::Stdio {
        comando: "nao-existe-mesmo".into(),
        args: vec![],
    });
    assert!(e.is_err());
}

#[test]
fn claude_code_le_e_liga() {
    let b = Pasta::nova("claude");
    let p = Programa::Claude;
    let arquivo = p.arquivo_em(&b.0);
    // sem confiar na pasta, ele mostra o servidor mas não o abre
    let pasta = b.0.join("projeto").display().to_string().replace('\\', "/");
    let base = serde_json::json!({
        "hasCompletedOnboarding": true,
        "projects": { pasta: { "hasTrustDialogAccepted": true } }
    });
    std::fs::write(&arquivo, serde_json::to_string_pretty(&base).unwrap()).unwrap();
    p.registrar(&arquivo, &ligacao(&b.0.join("projeto")))
        .unwrap();
    let Some(t) = rodar(p, &b.0, &["mcp", "get", "evengia"]) else {
        return;
    };
    assert!(t.contains("evengia-mcp") && t.contains("Connected"), "{t}");
    p.remover(&arquivo).unwrap();
    let t = rodar(p, &b.0, &["mcp", "list"]).unwrap();
    assert!(!t.contains("evengia-mcp"), "{t}");
}

/// Quantas ferramentas da Evengia o Codex vê: o servidor de aplicativo dele abre os servidores MCP e os
/// lista, sem conversa nem modelo.
fn ferramentas_no_codex(base: &Path) -> usize {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let p = Programa::Codex;
    let mut c = Command::new(p.executavel().unwrap())
        .arg("app-server")
        .env(p.variavel(), base)
        .current_dir(base.join("projeto"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut entrada = c.stdin.take().unwrap();
    for m in [
        serde_json::json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "evengia", "title": "Evengia", "version": "1" }, "capabilities": { "experimentalApi": true } } }),
        serde_json::json!({ "method": "initialized" }),
        serde_json::json!({ "id": 2, "method": "mcpServerStatus/list", "params": {} }),
    ] {
        writeln!(entrada, "{m}").unwrap();
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let saida = c.stdout.take().unwrap();
    std::thread::spawn(move || {
        for l in BufReader::new(saida).lines().map_while(Result::ok) {
            let v: serde_json::Value = serde_json::from_str(&l).unwrap_or_default();
            if v["id"] == 2 {
                let _ = tx.send(v);
                break;
            }
        }
    });
    let r = rx.recv_timeout(std::time::Duration::from_secs(60));
    let _ = c.kill();
    let _ = c.wait();
    let r = r.expect("o Codex não respondeu");
    r["result"]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["name"] == "evengia")
        .and_then(|s| s["tools"].as_object())
        .map_or(0, |t| t.len())
}

#[test]
fn codex_le() {
    let b = Pasta::nova("codex");
    let p = Programa::Codex;
    let arquivo = p.arquivo_em(&b.0);
    std::fs::write(&arquivo, "# minha configuração\nmodel = \"x\"\n").unwrap();
    p.registrar(&arquivo, &ligacao(&b.0.join("projeto")))
        .unwrap();
    let Some(t) = rodar(p, &b.0, &["mcp", "list", "--json"]) else {
        return;
    };
    assert!(t.contains("evengia-mcp"), "{t}");
    let t = rodar(p, &b.0, &["mcp", "get", "evengia"]).unwrap();
    assert!(t.contains("evengia-mcp") && t.contains("900"), "{t}");
    let n = ferramentas_no_codex(&b.0);
    assert!(n > 3, "o Codex viu {n} ferramentas");
    // o próprio Codex remove o que registramos, e nós o que ele registra
    rodar(p, &b.0, &["mcp", "remove", "evengia"]).unwrap();
    assert_eq!(p.ler(&arquivo).unwrap(), None);
    rodar(p, &b.0, &["mcp", "add", "evengia", "--", "x", "--y"]).unwrap();
    assert!(p.ler(&arquivo).unwrap().is_some());
    p.remover(&arquivo).unwrap();
    let t = std::fs::read_to_string(&arquivo).unwrap();
    assert!(
        t.contains("# minha configuração") && !t.contains("evengia"),
        "{t}"
    );
}

#[test]
fn grok_le_e_liga() {
    let b = Pasta::nova("grok");
    let p = Programa::Grok;
    let arquivo = p.arquivo_em(&b.0);
    p.registrar(&arquivo, &ligacao(&b.0.join("projeto")))
        .unwrap();
    let Some(t) = rodar(p, &b.0, &["mcp", "list", "--json"]) else {
        return;
    };
    assert!(t.contains("evengia-mcp"), "{t}");
    rodar(p, &b.0, &["mcp", "doctor", "evengia"]).unwrap();
}
