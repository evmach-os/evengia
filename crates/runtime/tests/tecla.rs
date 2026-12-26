//! A tecla no jogo de verdade: abre o `evengia-runtime`, aperta as teclas do jogador e confere o efeito no
//! estado do jogo. Partidas gravadas mandam a ação direto à simulação e não passam pela janela; um
//! comando dado duas vezes por aperto só aparece aqui.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use runtime::controle::{
    AcaoMenu, Cliente, ENV_CHAVE, EntradaJogo, EstadoJogo, EstadoRoteiro, FaseRoteiro,
    PassoRoteiro, Pedido, RoteiroJogo, nova_chave,
};

const MANIFESTO: &str = r#"(
    version: 1,
    nome: "Teclas",
    versao_engine: "0.1.0",
    formatos: (cena: 2, material: 1, snapshot: 1, replay: 2, ui: 1, corpo: 1, pacote: 1),
    cena_inicial: "cenas/teclas.scene.ron",
)
"#;

/// Uma alavanca que liga e desliga, uma moeda para pegar e uma loja, uma de cada vez ao alcance.
const CENA: &str = r#"(
    version: 2,
    nome: "Teclas",
    dim: D3,
    seed: 1,
    entidades: [
        (id: "chao", transform: (translation: (0.0, -0.5, 0.0), scale: (20.0, 1.0, 20.0)), kind: Modelo((caminho: "forma:caixa", material: "pedra", fisica: Some((tipo: Estatico))))),
        (id: "jogador", transform: (translation: (0.0, 0.05, 0.0)), tags: ["jogador"], kind: Modelo((caminho: "forma:capsula", material: "carne", personagem: Some((altura: 1.8))))),
        (id: "alavanca", transform: (translation: (0.8, 0.5, 0.0), scale: (0.2, 0.2, 0.2)), kind: Modelo((caminho: "forma:caixa"))),
        (id: "moeda", transform: (translation: (0.0, 0.5, 0.9), scale: (0.2, 0.2, 0.2)), kind: Modelo((caminho: "forma:caixa"))),
        (id: "vendedor", transform: (translation: (-0.9, 0.5, 0.0), scale: (0.4, 1.0, 0.4)), kind: Modelo((caminho: "forma:caixa"))),
        (id: "cam", kind: Camera((id: "cam", name: "Câmera", mode: ThirdPerson(target: "jogador", distance: 4.5, height: 1.6, min_distance: 0.8, spring: 10.0, yaw: 0.0, pitch: -12.0), fov_deg: 62.0, near: 0.05, far: 400.0))),
        (id: "sol", kind: Luz((tipo: Sol))),
    ],
    camera_ativa: Some("cam"),
    variaveis: {"ligada": false, "puxadas": 0, "coletas": 0},
    game: (
        jogador: Some("jogador"),
        itens: [(id: "ouro", nome: "Ouro", empilha: 99), (id: "flecha", nome: "Flechas", empilha: 99)],
        inventarios: {"jogador": [(item: "ouro", quantidade: 10)]},
        lojas: [(id: "banca", nome: "Banca", moeda: "ouro", entidade: Some("vendedor"), ofertas: [(item: "flecha", compra: Some(2))])],
        interacoes: [
            (id: "ligar", tipo: Usar, rotulo: "Ligar", entidade: Some("alavanca"), alcance: 3.0, condicao: Some("var('ligada') == false and var('puxadas') == 0"),
             efeitos: [DefinirVar(nome: "ligada", valor: true), SomarVar(nome: "puxadas", delta: 1.0)]),
            (id: "desligar", tipo: Usar, rotulo: "Desligar", entidade: Some("alavanca"), alcance: 3.0, condicao: Some("var('ligada') == true"),
             efeitos: [DefinirVar(nome: "ligada", valor: false), SomarVar(nome: "puxadas", delta: 1.0)]),
            (id: "pegar", tipo: Pegar, rotulo: "Pegar", entidade: Some("moeda"), alcance: 3.0, condicao: Some("var('puxadas') == 2 and var('coletas') < 3"),
             efeitos: [DarItem(item: "ouro", quantidade: 1), SomarVar(nome: "coletas", delta: 1.0)]),
            (id: "comprar", tipo: Falar, rotulo: "Comprar", entidade: Some("vendedor"), alcance: 3.0, condicao: Some("var('coletas') >= 3"),
             efeitos: [MostrarTela(tela: "loja", dados: {"loja": "banca"})]),
        ],
    ),
)
"#;

struct Jogo {
    filho: Child,
    cliente: Cliente,
    pasta: PathBuf,
}

impl Drop for Jogo {
    fn drop(&mut self) {
        let _ = self
            .cliente
            .pedir::<EstadoJogo>(Pedido::Fechar, Duration::from_secs(5));
        let fim = Instant::now() + Duration::from_secs(10);
        while Instant::now() < fim && matches!(self.filho.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.filho.kill();
        let _ = self.filho.wait();
        let _ = std::fs::remove_dir_all(&self.pasta);
    }
}

fn escrever(pasta: &Path, rel: &str, texto: &str) {
    let p = pasta.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, texto).unwrap();
}

fn abrir(nome: &str, extras: &[&str]) -> Jogo {
    let pasta = std::env::temp_dir().join(format!("evengia-{nome}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&pasta);
    let projeto = pasta.join("projeto");
    escrever(&projeto, "projeto.evengia.ron", MANIFESTO);
    for cena in ["teclas", "inicial", "outra"] {
        escrever(&projeto, &format!("cenas/{cena}.scene.ron"), CENA);
    }
    let anuncio = pasta.join("anuncio.json");
    let chave = nova_chave().unwrap();
    let mut filho = Command::new(env!("CARGO_BIN_EXE_evengia-runtime"))
        .arg("--projeto")
        .arg(&projeto)
        .arg("--controle")
        .arg(&anuncio)
        .arg("--pid-dono")
        .arg(std::process::id().to_string())
        .args([
            "--janela",
            "480x270",
            "--sem-scripts",
            "--qualidade",
            "baixa",
        ])
        .args(extras)
        // nada do jogador de verdade entra nem sai
        .arg("--dados-jogador")
        .arg(pasta.join("jogador"))
        .arg("--saves")
        .arg(pasta.join("saves"))
        .env(ENV_CHAVE, &chave)
        .env("EVENGIA_SEM_SOM", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let fim = Instant::now() + Duration::from_secs(120);
    let porta = loop {
        if let Some(a) = Cliente::ler_anuncio(&anuncio) {
            break a.porta;
        }
        assert!(
            matches!(filho.try_wait(), Ok(None)) && Instant::now() < fim,
            "o jogo não abriu"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut cliente = Cliente::conectar(porta, &chave).unwrap();
    loop {
        let e: EstadoJogo = cliente
            .pedir(Pedido::Estado, Duration::from_secs(20))
            .unwrap();
        assert!(e.erro.is_empty(), "{}", e.erro);
        if !e.carregando && !e.cena.is_empty() {
            break;
        }
        assert!(Instant::now() < fim, "o jogo não carregou");
        std::thread::sleep(Duration::from_millis(100));
    }
    Jogo {
        filho,
        cliente,
        pasta,
    }
}

fn tecla(t: &str) -> PassoRoteiro {
    PassoRoteiro::Entrada(EntradaJogo {
        teclas: vec![t.into()],
        quadros: 6,
        pausa: 25,
        ..EntradaJogo::default()
    })
}

fn esperar(c: &str) -> PassoRoteiro {
    PassoRoteiro::Esperar {
        condicao: c.into(),
        limite_s: 20.0,
    }
}

fn conferir(c: &str) -> PassoRoteiro {
    PassoRoteiro::Conferir { condicao: c.into() }
}

impl Jogo {
    fn estado(&mut self) -> EstadoJogo {
        self.cliente
            .pedir(Pedido::Estado, Duration::from_secs(20))
            .unwrap()
    }

    fn rodar(&mut self, passos: Vec<PassoRoteiro>) {
        // vence quando chega ao fim dos passos
        let roteiro = RoteiroJogo {
            passos,
            limite_s: 90.0,
            falhar_com_erros: true,
            ..RoteiroJogo::default()
        };
        let mut e: EstadoRoteiro = self
            .cliente
            .pedir(Pedido::RoteiroIniciar { roteiro }, Duration::from_secs(20))
            .unwrap();
        while e.fase == FaseRoteiro::Rodando {
            std::thread::sleep(Duration::from_millis(100));
            e = self
                .cliente
                .pedir(Pedido::RoteiroEstado, Duration::from_secs(20))
                .unwrap();
        }
        assert_eq!(
            e.fase,
            FaseRoteiro::Vitoria,
            "passo {}: {} {:?}",
            e.passo,
            e.motivo,
            e.erros
        );
    }
}

#[test]
fn cada_aperto_vale_por_um() {
    let mut j = abrir("tecla", &[]);
    j.rodar(vec![
        PassoRoteiro::Menu(AcaoMenu::Acionar("Novo jogo".into())),
        esperar("time() > 0.5"),
        // alavanca: em dobro, voltaria ao estado anterior
        tecla("e"),
        conferir("var('ligada') == true and var('puxadas') == 1"),
        tecla("e"),
        conferir("var('ligada') == false and var('puxadas') == 2"),
        // coleta
        tecla("e"),
        conferir("quantity('jogador', 'ouro') == 11"),
        tecla("e"),
        tecla("e"),
        conferir("quantity('jogador', 'ouro') == 13"),
    ]);
    let e = j.estado();
    assert_eq!((e.apertos_interagir, e.interacoes_feitas), (5, 5));
    assert_eq!(e.interacao, "comprar");
    // loja: abre com a tecla e compra pela lista, com o teclado
    j.rodar(vec![
        tecla("e"),
        tecla("seta_baixo"),
        tecla("enter"),
        conferir("quantity('jogador', 'flecha') == 1 and quantity('jogador', 'ouro') == 11"),
    ]);
    let e = j.estado();
    assert_eq!((e.apertos_interagir, e.interacoes_feitas), (6, 6));
    assert!(e.telas.iter().any(|t| t == "loja"), "{:?}", e.telas);
}

/// Um quadro apertada e um solta, duas vezes: a tela ainda não mostrou o efeito do primeiro toque.
#[test]
fn dois_toques_rapidos_valem_dois() {
    let mut j = abrir("rapido", &[]);
    let toque = |pausa| {
        PassoRoteiro::Entrada(EntradaJogo {
            teclas: vec!["e".into()],
            quadros: 1,
            pausa,
            ..EntradaJogo::default()
        })
    };
    j.rodar(vec![
        PassoRoteiro::Menu(AcaoMenu::Acionar("Novo jogo".into())),
        esperar("time() > 0.5"),
        toque(1),
        toque(40),
        conferir("var('ligada') == false and var('puxadas') == 2"),
    ]);
    let e = j.estado();
    assert_eq!((e.apertos_interagir, e.interacoes_feitas), (2, 2));
}

/// Passo de 100 ms, como numa máquina que não acompanha: no segundo aperto, 0,2 s depois, a tela ainda pode
/// oferecer "Ligar" numa alavanca que já ligou.
#[test]
fn passo_lento_nao_engole_o_segundo_aperto() {
    let mut j = abrir("lento", &["--ritmo", "fixo:100"]);
    let aperto = |pausa| {
        PassoRoteiro::Entrada(EntradaJogo {
            teclas: vec!["e".into()],
            quadros: 6,
            pausa,
            ..EntradaJogo::default()
        })
    };
    j.rodar(vec![
        PassoRoteiro::Menu(AcaoMenu::Acionar("Novo jogo".into())),
        esperar("time() > 0.5"),
        aperto(6),
        aperto(60),
        conferir("var('ligada') == false and var('puxadas') == 2"),
        // um aperto, uma coleta
        aperto(60),
        conferir("var('coletas') == 1 and var('puxadas') == 2"),
    ]);
    let e = j.estado();
    assert_eq!((e.apertos_interagir, e.interacoes_feitas), (3, 3));
}

#[test]
fn cena_pedida_abre_direto_e_vale_para_o_novo_jogo() {
    let outra = "cenas/outra.scene.ron";
    let mut j = abrir("cena", &["--cena", outra]);
    let e = j.estado();
    assert!(
        e.cena == outra && !e.telas.iter().any(|t| t.contains("menu")),
        "{} {:?}",
        e.cena,
        e.telas
    );
    // o tema manda o "Novo jogo" para `cenas/inicial.scene.ron`, que existe
    j.rodar(vec![
        esperar("time() > 0.5"),
        PassoRoteiro::Menu(AcaoMenu::Voltar),
        PassoRoteiro::Menu(AcaoMenu::Acionar("Menu principal".into())),
    ]);
    let fim = Instant::now() + Duration::from_secs(30);
    while !j.estado().telas.iter().any(|t| t == "menu_principal") {
        assert!(Instant::now() < fim, "{:?}", j.estado().telas);
        std::thread::sleep(Duration::from_millis(100));
    }
    j.rodar(vec![
        PassoRoteiro::Menu(AcaoMenu::Acionar("Novo jogo".into())),
        esperar("time() > 0.5"),
    ]);
    assert_eq!(j.estado().cena, outra);
}

/// O exportador procura esta marca no arquivo: sem uso, o ligador a jogava fora.
#[test]
fn o_executavel_diz_como_foi_compilado() {
    let b = std::fs::read(env!("CARGO_BIN_EXE_evengia-runtime")).unwrap();
    let tem = |perfil: &str| {
        let m = format!("evengia-runtime:perfil:{perfil};");
        b.windows(m.len()).any(|w| w == m.as_bytes())
    };
    assert_eq!(tem("desenvolvimento"), cfg!(debug_assertions));
    assert_eq!(tem("lancamento"), !cfg!(debug_assertions));
}
