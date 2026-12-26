//! Sessão contra um add-on de mentira: ligação, convite, prazo, cancelamento e queda. Não abre o
//! Blender.

use blender::{Blender, ErroBlender, Evento, Modo, OP_PYTHON, Opcoes};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Falso {
    leitor: BufReader<TcpStream>,
    escrita: TcpStream,
    chave: String,
    aceito: Value,
}

impl Falso {
    fn tentar(convite: &str) -> Result<Self, String> {
        let (endereco, codigo) = convite.rsplit_once(':').unwrap();
        let s = TcpStream::connect(endereco).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut f = Self {
            leitor: BufReader::new(s.try_clone().unwrap()),
            escrita: s,
            chave: String::new(),
            aceito: Value::Null,
        };
        f.bruto(&json!({ "tipo": "ola", "protocolo": 1, "convite": codigo, "versao": "5.3.0" }));
        let r = f.ler();
        if r["tipo"] != "aceito" {
            return Err(r["motivo"].as_str().unwrap_or("fechou").to_string());
        }
        f.chave = r["chave"].as_str().unwrap().to_string();
        f.aceito = r;
        Ok(f)
    }

    fn bruto(&mut self, v: &Value) {
        writeln!(self.escrita, "{v}").unwrap();
    }

    fn enviar(&mut self, mut v: Value) {
        v["chave"] = json!(self.chave);
        self.bruto(&v);
    }

    fn ler(&mut self) -> Value {
        let mut l = String::new();
        self.leitor.read_line(&mut l).unwrap();
        serde_json::from_str(&l).unwrap_or(Value::Null)
    }
}

fn sessao() -> Blender {
    let raiz = std::env::temp_dir().join("evengia-blender-teste");
    Blender::novo(Opcoes {
        // garante que nenhum teste abra o Blender instalado
        executavel: Some(PathBuf::from("Z:/nao/existe/blender.exe")),
        ..Opcoes::do_projeto(raiz)
    })
    .unwrap()
}

fn ate(mut f: impl FnMut() -> bool) {
    let fim = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < fim, "demorou demais");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn convite_vale_uma_vez() {
    let b = sessao();
    let c = b.convite().unwrap();
    let errado = format!("{}:{}", c.rsplit_once(':').unwrap().0, "0".repeat(32));
    assert!(Falso::tentar(&errado).is_err());
    let f = Falso::tentar(&c).unwrap();
    assert_eq!(f.aceito["python"], false);
    ate(|| b.conectado());
    assert_eq!(b.estado().modo, Some(Modo::Visivel));
    assert_eq!(b.estado().versao, "5.3.0");
    assert!(Falso::tentar(&c).is_err());
    assert_eq!(b.convite(), Err(ErroBlender::JaConectado));
}

#[test]
fn pedido_progresso_e_resposta() {
    let b = sessao();
    let mut f = Falso::tentar(&b.convite().unwrap()).unwrap();
    ate(|| b.conectado());
    let addon = std::thread::spawn(move || {
        let p = f.ler();
        assert_eq!(
            (p["tipo"].as_str(), p["op"].as_str()),
            (Some("pedido"), Some("malha.criar"))
        );
        assert_eq!(p["chave"], json!(f.chave));
        let id = p["id"].clone();
        f.enviar(json!({ "tipo": "progresso", "id": id, "fracao": 0.5, "texto": "meio" }));
        std::thread::sleep(Duration::from_millis(50));
        f.enviar(
            json!({ "tipo": "resposta", "id": id, "ok": true, "resultado": { "nome": "Cubo" } }),
        );
        let p = f.ler();
        f.enviar(json!({ "tipo": "resposta", "id": p["id"], "ok": false,
            "erro": { "codigo": "malha", "mensagem": "sem faces" } }));
        f.enviar(
            json!({ "tipo": "evento", "evento": "atualizado", "dados": { "arquivo": "a.glb" } }),
        );
        f
    });
    let id = b.iniciar("malha.criar", json!({ "tipo": "cubo" })).unwrap();
    let mut vistos = Vec::new();
    let r = b
        .aguardar_com(id, Duration::from_secs(10), |t| {
            vistos.push(t.texto.clone());
            true
        })
        .unwrap();
    assert_eq!(r["nome"], "Cubo");
    assert!(vistos.contains(&"meio".to_string()), "{vistos:?}");
    assert!(b.tarefa(id).is_none());
    let e = b.executar("malha.limpar", json!({})).unwrap_err();
    assert_eq!(e.to_string(), "sem faces [malha]");
    let _f = addon.join().unwrap();
    ate(|| {
        b.eventos().contains(&Evento::Atualizado {
            arquivo: "a.glb".into(),
        })
    });
}

#[test]
fn prazo_pede_cancelamento() {
    let b = sessao();
    let mut f = Falso::tentar(&b.convite().unwrap()).unwrap();
    ate(|| b.conectado());
    let addon = std::thread::spawn(move || {
        let p = f.ler();
        let c = f.ler();
        assert_eq!((&c["tipo"], &c["id"]), (&json!("cancelar"), &p["id"]));
        f.enviar(json!({ "tipo": "resposta", "id": p["id"], "ok": false,
            "erro": { "codigo": "cancelada", "mensagem": "" } }));
        f
    });
    let e = b
        .executar_em("malha.lenta", json!({}), Duration::from_millis(100))
        .unwrap_err();
    assert!(matches!(e, ErroBlender::Prazo { .. }), "{e}");
    addon.join().unwrap();
}

#[test]
fn queda_falha_a_operacao_em_curso() {
    let b = sessao();
    let mut f = Falso::tentar(&b.convite().unwrap()).unwrap();
    ate(|| b.conectado());
    let addon = std::thread::spawn(move || {
        f.ler();
    });
    let e = b.executar("malha.criar", json!({})).unwrap_err();
    assert!(matches!(e, ErroBlender::Caiu(_)), "{e}");
    addon.join().unwrap();
    assert!(!b.conectado());
    // a próxima operação tenta abrir outro: aqui, o executável não existe
    let e = b.executar("malha.criar", json!({})).unwrap_err();
    assert!(matches!(e, ErroBlender::Es { .. }), "{e}");
    // e um convite novo liga de novo
    let _f = Falso::tentar(&b.convite().unwrap()).unwrap();
    ate(|| b.conectado());
}

#[test]
fn chave_errada_derruba() {
    let b = sessao();
    let mut f = Falso::tentar(&b.convite().unwrap()).unwrap();
    ate(|| b.conectado());
    f.bruto(&json!({ "tipo": "evento", "chave": "outra", "evento": "x" }));
    ate(|| !b.conectado());
}

#[test]
fn python_so_com_permissao() {
    let b = sessao();
    let mut f = Falso::tentar(&b.convite().unwrap()).unwrap();
    ate(|| b.conectado());
    assert_eq!(
        b.iniciar(OP_PYTHON, json!({ "codigo": "1" })),
        Err(ErroBlender::SemPermissao)
    );
    b.permitir_python(true);
    let p = f.ler();
    assert_eq!(
        (&p["tipo"], &p["python"]),
        (&json!("permissoes"), &json!(true))
    );
    b.iniciar(OP_PYTHON, json!({ "codigo": "1" })).unwrap();
    assert_eq!(f.ler()["op"], OP_PYTHON);
}

#[test]
fn catalogo_do_addon() {
    let c = blender::catalogo(None).unwrap();
    for op in [
        "malha.criar",
        "malha.booleana",
        "malha.limpar",
        "armadura.ajustar",
        "animacao.gerar",
        "render.previa",
        "render.imagem",
        "arquivo.converter",
        "arquivo.exportar",
        "jogo.abrir",
        OP_PYTHON,
    ] {
        assert!(c.iter().any(|o| o.nome == op), "falta {op}");
    }
}
