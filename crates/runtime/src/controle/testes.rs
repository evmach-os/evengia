use super::*;
use std::time::Duration;

fn pasta(nome: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("evengia-controle-{nome}-{}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p.join("anuncio.json")
}

#[test]
fn conversa_com_a_chave_certa() {
    let arq = pasta("ok");
    let chave = nova_chave().unwrap();
    let s = Servidor::abrir(&arq, &chave, || {}).unwrap();
    let a = Cliente::ler_anuncio(&arq).unwrap();
    assert_eq!(a.porta, s.porta());
    let jogo = std::thread::spawn(move || {
        let mut atendidos = 0;
        while atendidos < 2 {
            let Some(p) = s.proximo() else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            atendidos += 1;
            match p.pedido.clone() {
                Pedido::Estado => p.responder(&EstadoJogo {
                    quadro: 7,
                    ..EstadoJogo::default()
                }),
                _ => p.recusar("não sei"),
            }
        }
        s
    });
    let mut c = Cliente::conectar(a.porta, &chave).unwrap();
    let limite = Duration::from_secs(5);
    let e: EstadoJogo = c.pedir(Pedido::Estado, limite).unwrap();
    assert_eq!(e.quadro, 7);
    let r = c.pedir::<PrintJogo>(Pedido::Print, limite);
    assert!(matches!(r, Err(ErroControle::Jogo(m)) if m == "não sei"));
    drop(jogo.join().unwrap());
    assert!(!arq.exists(), "o anúncio some com o jogo");
}

#[test]
fn chave_errada_nao_entra() {
    let arq = pasta("chave");
    let s = Servidor::abrir(&arq, &nova_chave().unwrap(), || {}).unwrap();
    assert!(Cliente::conectar(s.porta(), &nova_chave().unwrap()).is_err());
    assert!(Cliente::conectar(s.porta(), "").is_err());
    assert!(s.proximo().is_none());
}

#[test]
fn chave_curta_e_recusada_pelo_jogo() {
    assert!(Servidor::abrir(&pasta("curta"), "123", || {}).is_err());
}

#[test]
fn pedidos_sobrevivem_ao_json() {
    let r = RoteiroJogo {
        passos: vec![
            PassoRoteiro::Menu(AcaoMenu::Acionar("jogar".into())),
            PassoRoteiro::Entrada(EntradaJogo {
                teclas: vec!["w".into()],
                quadros: 60,
                ..EntradaJogo::default()
            }),
            PassoRoteiro::Esperar {
                condicao: "alive(\"jogador\")".into(),
                limite_s: 5.0,
            },
            PassoRoteiro::Print("fim".into()),
        ],
        vitoria: "objective(\"sair\") == \"done\"".into(),
        ..RoteiroJogo::default()
    };
    let q = Requisicao {
        id: 3,
        pedido: Pedido::RoteiroIniciar { roteiro: r },
    };
    let t = serde_json::to_string(&q).unwrap();
    assert_eq!(serde_json::from_str::<Requisicao>(&t).unwrap(), q);
}

#[test]
fn entrada_fora_dos_limites_e_recusada() {
    let e = EntradaJogo::default();
    assert!(e.validar().is_ok());
    for ruim in [
        EntradaJogo {
            quadros: 0,
            ..e.clone()
        },
        EntradaJogo {
            ponteiro: Some((1.5, 0.0)),
            ..e.clone()
        },
        EntradaJogo {
            mouse: Some((f32::NAN, 0.0)),
            ..e.clone()
        },
    ] {
        assert!(ruim.validar().is_err());
    }
}

#[test]
fn pagina_web_nao_fala_com_o_jogo() {
    use std::io::{Read, Write};
    let arq = pasta("web");
    let s = Servidor::abrir(&arq, &nova_chave().unwrap(), || {}).unwrap();
    let mut c = std::net::TcpStream::connect(("127.0.0.1", s.porta())).unwrap();
    // o que um navegador manda: a primeira linha não é a saudação, e a conexão cai sem resposta
    let _ = c.write_all(
        b"POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: https://exemplo.com\r\n\r\n{\"id\":1}\n",
    );
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut b = Vec::new();
    let _ = c.read_to_end(&mut b);
    assert!(b.is_empty());
    assert!(s.proximo().is_none());
}

#[test]
fn jogo_sem_dono_e_percebido() {
    let (arq, chave) = (
        std::env::temp_dir().join(format!("evengia-dono-{}.json", std::process::id())),
        nova_chave().unwrap(),
    );
    let s = Servidor::abrir(&arq, &chave, || {}).unwrap();
    let curta = Duration::from_millis(300);
    let p = s.presenca();
    let c = Cliente::conectar(s.porta(), &chave).unwrap();
    assert_eq!(p.ausente_ha(), Duration::ZERO);
    // com cliente e dono vivo, espera; o dono é este processo
    let (p2, fim) = (p.clone(), std::sync::mpsc::channel());
    std::thread::spawn(move || {
        let _ = fim
            .0
            .send(esperar_abandono(&p2, Some(std::process::id()), curta));
    });
    assert!(fim.1.recv_timeout(curta * 3).is_err());
    drop(c);
    assert!(fim.1.recv_timeout(curta * 20).unwrap().contains("desligou"));
    // dono que terminou, mesmo com um cliente ligado
    let mut filho = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--list")
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let pid = filho.id();
    let _c = Cliente::conectar(s.porta(), &chave).unwrap();
    let t = std::thread::spawn(move || esperar_abandono(&p, Some(pid), curta));
    filho.wait().unwrap();
    assert!(t.join().unwrap().contains("terminou"));
}
