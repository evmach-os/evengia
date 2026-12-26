//! Os modelos de jogo como a pessoa os joga: abre o `evengia-runtime`, pelo menu ou direto na fase (o "Jogar
//! em janela" do editor), aperta a tecla de andar e vê se o personagem sai do lugar. As partidas gravadas
//! dos modelos mandam a ação direto à simulação e não passam pela tela, pelo mapa de teclas nem pelo menu.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use runtime::controle::{
    AcaoMenu, Cliente, ENV_CHAVE, EntradaJogo, EstadoJogo, EstadoRoteiro, FaseRoteiro, MundoJogo,
    PassoRoteiro, Pedido, RoteiroJogo, nova_chave,
};

const PRAZO: Duration = Duration::from_secs(20);

/// Um jogo por vez: juntos, disputam a placa e atrasam a simulação um do outro.
static VEZ: Mutex<()> = Mutex::new(());

struct Jogo {
    filho: Child,
    cliente: Cliente,
    pasta: PathBuf,
    _vez: MutexGuard<'static, ()>,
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

fn modelos() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/jogos")
}

impl Jogo {
    /// Abre um projeto criado do modelo (vazio = o projeto novo); sem `cena`, para no menu.
    fn abrir(modelo: &str, cena: Option<&str>) -> Self {
        Self::abrir_mudado(modelo, cena, |_| {})
    }

    /// O mesmo, com o projeto mudado antes de o jogo abrir.
    fn abrir_mudado(modelo: &str, cena: Option<&str>, mudar: impl Fn(&Path)) -> Self {
        let vez = VEZ.lock().unwrap_or_else(PoisonError::into_inner);
        let nome = cena.map_or("menu".into(), |c| c.replace(['/', '.'], "-"));
        let pasta =
            std::env::temp_dir().join(format!("evengia-{modelo}-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pasta);
        let projeto = pasta.join("projeto");
        if modelo.is_empty() {
            world::Project::create(&projeto, "Projeto novo").unwrap();
        } else {
            copiar(&modelos().join(modelo), &projeto);
        }
        mudar(&projeto);
        let anuncio = pasta.join("anuncio.json");
        let chave = nova_chave().unwrap();
        let mut c = Command::new(env!("CARGO_BIN_EXE_evengia-runtime"));
        c.arg("--projeto")
            .arg(&projeto)
            .arg("--controle")
            .arg(&anuncio)
            .arg("--pid-dono")
            .arg(std::process::id().to_string())
            .args(["--controle-discreto", "--janela", "480x270"])
            .args(["--sem-scripts", "--qualidade", "baixa"])
            .arg("--dados-jogador")
            .arg(pasta.join("jogador"))
            .arg("--saves")
            .arg(pasta.join("saves"));
        if let Some(cena) = cena {
            c.arg("--cena").arg(cena);
        }
        let mut filho = c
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
                "{modelo}: o jogo não abriu"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        let cliente = Cliente::conectar(porta, &chave).unwrap();
        let mut j = Self {
            filho,
            cliente,
            pasta,
            _vez: vez,
        };
        loop {
            let e: EstadoJogo = j.cliente.pedir(Pedido::Estado, PRAZO).unwrap();
            assert!(e.erro.is_empty(), "{modelo}: {}", e.erro);
            if !e.carregando && !e.cena.is_empty() {
                break;
            }
            assert!(Instant::now() < fim, "{modelo}: o jogo não carregou");
            std::thread::sleep(Duration::from_millis(100));
        }
        j
    }

    /// Cumpre os passos. A fase não precisa ser vencida.
    fn rodar(&mut self, passos: Vec<PassoRoteiro>) {
        let quantos = passos.len();
        let roteiro = RoteiroJogo {
            passos,
            limite_s: 90.0,
            ..RoteiroJogo::default()
        };
        let mut e: EstadoRoteiro = self
            .cliente
            .pedir(Pedido::RoteiroIniciar { roteiro }, PRAZO)
            .unwrap();
        while e.fase == FaseRoteiro::Rodando && (e.passo as usize) < quantos {
            std::thread::sleep(Duration::from_millis(100));
            e = self.cliente.pedir(Pedido::RoteiroEstado, PRAZO).unwrap();
        }
        let ok = matches!(e.fase, FaseRoteiro::Rodando | FaseRoteiro::Vitoria);
        assert!(ok, "passo {}: {}", e.passo, e.motivo);
        if e.fase == FaseRoteiro::Rodando {
            let _: EstadoRoteiro = self.cliente.pedir(Pedido::RoteiroCancelar, PRAZO).unwrap();
        }
    }

    fn valor(&mut self, expressao: &str) -> f64 {
        let fim = Instant::now() + PRAZO;
        loop {
            let r: Result<MundoJogo, _> = self.cliente.pedir(
                Pedido::Avaliar {
                    expressoes: vec![expressao.into()],
                    inventario_de: None,
                },
                PRAZO,
            );
            match r {
                Ok(m) => {
                    let v = &m.valores[0];
                    return v.valor.as_f64().unwrap_or_else(|| panic!("{v:?}"));
                }
                // máquina ocupada: a simulação não deu vez à leitura
                Err(_) if Instant::now() < fim => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => panic!("{expressao}: {e:?}"),
            }
        }
    }

    /// Posição do jogador no chão, m.
    fn lugar(&mut self) -> (f64, f64) {
        (
            self.valor("pos('jogador').x"),
            self.valor("pos('jogador').z"),
        )
    }

    /// Segura W e diz quanto o jogador andou, m.
    fn andar(&mut self) -> f64 {
        self.rodar(vec![PassoRoteiro::Esperar {
            condicao: "time() > 6.5".into(),
            limite_s: 60.0,
        }]);
        let a = self.lugar();
        self.rodar(vec![PassoRoteiro::Entrada(EntradaJogo {
            teclas: vec!["w".into()],
            quadros: 90,
            pausa: 10,
            ..EntradaJogo::default()
        })]);
        let b = self.lugar();
        (a.0 - b.0).hypot(a.1 - b.1)
    }
}

fn copiar(de: &Path, para: &Path) {
    std::fs::create_dir_all(para).unwrap();
    for e in std::fs::read_dir(de).unwrap() {
        let e = e.unwrap();
        let alvo = para.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            if e.file_name() != ".evengia" {
                copiar(&e.path(), &alvo);
            }
        } else {
            std::fs::copy(e.path(), alvo).unwrap();
        }
    }
}

fn nomes(pasta: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(pasta)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

#[test]
fn w_move_o_personagem_em_toda_fase_de_todo_modelo() {
    let mut parados = Vec::new();
    let mut fases = 0;
    let modelos_de_jogo = nomes(&modelos());
    assert!(modelos_de_jogo.len() >= 5, "{modelos_de_jogo:?}");
    for modelo in modelos_de_jogo {
        let mut conferir = |j: &mut Jogo, como: &str| {
            let d = j.andar();
            if d < 1.0 {
                let e: EstadoJogo = j.cliente.pedir(Pedido::Estado, PRAZO).unwrap();
                parados.push(format!("{modelo} ({como}): {d:.2} m, telas {:?}", e.telas));
            }
        };
        let mut j = Jogo::abrir(&modelo, None);
        j.rodar(vec![PassoRoteiro::Menu(AcaoMenu::Acionar("jogar".into()))]);
        conferir(&mut j, "pelo menu");
        drop(j);
        for cena in nomes(&modelos().join(&modelo).join("cenas")) {
            if !cena.ends_with(".scene.ron") || cena == "menu.scene.ron" {
                continue;
            }
            let mut j = Jogo::abrir(&modelo, Some(&format!("cenas/{cena}")));
            conferir(&mut j, &cena);
            fases += 1;
        }
    }
    assert!(parados.is_empty(), "{parados:#?}");
    assert!(fases >= 9, "{fases}");
}

/// O "Jogar em janela" do Studio pede a cena aberta. Com a do menu aberta, tem de aparecer o menu, e o
/// "Novo jogo" dele leva à fase, com quem andar.
#[test]
fn pedir_a_cena_do_menu_mostra_o_menu_e_novo_jogo_abre_a_fase() {
    let mut falhas = Vec::new();
    let modelos_de_jogo = nomes(&modelos());
    assert!(modelos_de_jogo.len() >= 5, "{modelos_de_jogo:?}");
    for modelo in modelos_de_jogo {
        let mut j = Jogo::abrir(&modelo, Some("cenas/menu.scene.ron"));
        // tempo de sobra para uma partida que começasse sozinha
        std::thread::sleep(Duration::from_secs(2));
        let e: EstadoJogo = j.cliente.pedir(Pedido::Estado, PRAZO).unwrap();
        if e.telas.last().is_none_or(|t| t != "menu_principal") {
            falhas.push(format!("{modelo}: sem menu, telas {:?}", e.telas));
            continue;
        }
        j.rodar(vec![PassoRoteiro::Menu(AcaoMenu::Acionar("jogar".into()))]);
        let d = j.andar();
        let e: EstadoJogo = j.cliente.pedir(Pedido::Estado, PRAZO).unwrap();
        if d < 1.0 || e.cena.contains("menu") {
            falhas.push(format!("{modelo}: andou {d:.2} m em {}", e.cena));
        }
    }
    assert!(falhas.is_empty(), "{falhas:#?}");
}

/// Projeto novo, sem modelo: tem quem andar, e a tecla de pular tira o personagem do chão.
#[test]
fn o_protagonista_do_projeto_novo_anda_e_pula() {
    for cena in [None, Some("cenas/inicial.scene.ron")] {
        let mut j = Jogo::abrir("", cena);
        if cena.is_none() {
            j.rodar(vec![PassoRoteiro::Menu(AcaoMenu::Acionar("jogar".into()))]);
        }
        let d = j.andar();
        assert!(d > 1.0, "{cena:?}: andou {d:.2} m");
        j.rodar(vec![
            PassoRoteiro::Entrada(EntradaJogo {
                teclas: vec!["espaco".into()],
                quadros: 4,
                pausa: 0,
                ..EntradaJogo::default()
            }),
            PassoRoteiro::Esperar {
                condicao: "pos('jogador').y > 0.5".into(),
                limite_s: 3.0,
            },
        ]);
    }
}

/// Espaço confirma a fala e também pula: a tecla que a fechou só vale no jogo depois de solta.
#[test]
fn a_tecla_que_fecha_a_fala_nao_faz_pular() {
    let falar = |projeto: &Path| {
        let cena = projeto.join("cenas/inicial.scene.ron");
        let t = std::fs::read_to_string(&cena).unwrap();
        let com = t.replace(
            "variaveis: {\"chaves\"",
            r#"game: (
        gatilhos: [(id: "fala", volume: Esfera(centro: (0.0, 1.0, 8.0), raio: 2.0), uma_vez: true, ao_entrar: [IniciarDialogo(id: "oi")])],
        dialogos: [(id: "oi", nos: [(id: "a", falante: "jogador", texto: "Vamos?", opcoes: [(texto: "Vamos.")])])],
    ),
    variaveis: {"chaves""#,
        );
        assert_ne!(t, com);
        std::fs::write(cena, com).unwrap();
    };
    let mut j = Jogo::abrir_mudado("", Some("cenas/inicial.scene.ron"), falar);
    let esperar = |c: &str| PassoRoteiro::Esperar {
        condicao: c.into(),
        limite_s: 20.0,
    };
    let espaco = |quadros| {
        PassoRoteiro::Entrada(EntradaJogo {
            teclas: vec!["espaco".into()],
            quadros,
            pausa: 5,
            ..EntradaJogo::default()
        })
    };
    j.rodar(vec![esperar("dialog() == 'oi' and time() > 1.0")]);
    let mut e: EstadoRoteiro = j
        .cliente
        .pedir(
            Pedido::RoteiroIniciar {
                roteiro: RoteiroJogo {
                    passos: vec![espaco(60)],
                    limite_s: 30.0,
                    ..RoteiroJogo::default()
                },
            },
            PRAZO,
        )
        .unwrap();
    let mut alto = 0.0f64;
    while e.fase == FaseRoteiro::Rodando && e.passo < 1 {
        alto = alto.max(j.valor("pos('jogador').y"));
        e = j.cliente.pedir(Pedido::RoteiroEstado, PRAZO).unwrap();
    }
    j.rodar(vec![esperar("dialog() == ''")]);
    assert!(alto < 0.2, "pulou {alto:.2} m ao fechar a fala");
    // solta e apertada de novo, pula
    j.rodar(vec![espaco(4), esperar("pos('jogador').y > 0.5")]);
}
