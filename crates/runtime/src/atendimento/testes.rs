use super::*;
use runtime::controle::{
    Cliente, ErroControle, FaseRoteiro, LogJogo, PassoRoteiro, RoteiroJogo, SequenciaJogo,
    ValorAvaliado, nova_chave,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Jogo de mentira: cada quadro dura 1/60 s e a leitura do mundo sai em todo quadro.
#[derive(Default)]
struct Simulado {
    quadro: u64,
    leitura: u64,
    carregando: bool,
    resultado: String,
    regra: bool,
    condicoes: BTreeMap<String, Result<bool, String>>,
    apertadas: Vec<EntradaQuadro>,
    menus: Vec<AcaoMenu>,
    botoes: Vec<String>,
    sem_print: bool,
    log: Vec<api::LogLine>,
    fechado: bool,
}

impl JogoControlado for Simulado {
    fn agora(&self) -> f64 {
        self.quadro as f64 / 60.0
    }
    fn quadro(&self) -> u64 {
        self.quadro
    }
    fn pronto(&self) -> Result<(), String> {
        if self.carregando {
            Err("o jogo ainda está carregando".into())
        } else {
            Ok(())
        }
    }
    fn estado(&self) -> EstadoJogo {
        EstadoJogo {
            quadro: self.quadro,
            carregando: self.carregando,
            resultado: self.resultado.clone(),
            ..EstadoJogo::default()
        }
    }
    fn interface(&self) -> EstadoInterface {
        EstadoInterface {
            telas: vec!["menu".into()],
            ..EstadoInterface::default()
        }
    }
    fn apertar(&mut self, e: EntradaQuadro) {
        self.apertadas.push(e);
    }
    fn menu(&mut self, a: &AcaoMenu) -> Result<(), String> {
        if let AcaoMenu::Acionar(b) = a
            && !self.botoes.contains(b)
        {
            return Err(format!("'{b}' não está na tela"));
        }
        self.menus.push(a.clone());
        Ok(())
    }
    fn pedir_print(&mut self) -> PrintEmCurso {
        let (tx, rx) = crossbeam_channel::bounded(1);
        if !self.sem_print {
            let _ = tx.send(Ok(PrintJogo {
                largura: 4,
                altura: 2,
                png: "iVBO".into(),
                quadro: self.quadro + 1,
            }));
        }
        rx
    }
    fn pedir_quadro(&mut self, destino: DestinoDeQuadros) {
        let cor = egui::Color32::from_rgb(self.quadro as u8, 2, 3);
        let _ = destino.send((
            self.quadro + 1,
            Arc::new(egui::ColorImage::filled([4, 2], cor)),
        ));
    }
    fn fora_da_tela(&mut self, quadros: u32) -> Result<MedidaForaDaTela, String> {
        Ok(MedidaForaDaTela {
            quadros,
            ..MedidaForaDaTela::default()
        })
    }
    fn desempenho(&mut self, _reiniciar: bool) -> DesempenhoJogo {
        DesempenhoJogo {
            quadros: self.quadro,
            ..DesempenhoJogo::default()
        }
    }
    fn scripts(&self) -> api::ScriptStatus {
        api::ScriptStatus::default()
    }
    fn linhas_log(&self) -> Vec<api::LogLine> {
        self.log.clone()
    }
    fn leitura(&self) -> u64 {
        self.leitura
    }
    fn condicao(&self, texto: &str) -> Option<Result<bool, String>> {
        self.condicoes.get(texto).cloned()
    }
    fn mundo(&self, x: &[String], de: Option<&str>) -> Option<Result<MundoJogo, String>> {
        // ocupado quase sempre, como um jogo com passo pesado
        self.quadro.is_multiple_of(7).then(|| {
            Ok(MundoJogo {
                passo: self.quadro,
                inventario: de.into(),
                valores: x
                    .iter()
                    .map(|t| ValorAvaliado {
                        valor: t.len().into(),
                        ..ValorAvaliado::default()
                    })
                    .collect(),
                ..MundoJogo::default()
            })
        })
    }
    fn tem_regra_de_vitoria(&self) -> bool {
        self.regra
    }
    fn conferir_acao(&self, nome: &str) -> Result<(), String> {
        if nome == "pular" {
            Ok(())
        } else {
            Err(format!("a ação '{nome}' não existe"))
        }
    }
    fn fechar(&mut self) {
        self.fechado = true;
    }
}

impl Simulado {
    fn passar(&mut self) {
        self.quadro += 1;
        self.leitura += 1;
    }
}

fn canal() -> (Atendimento, u16, String) {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let p = std::env::temp_dir().join(format!(
        "evengia-atendimento-{}-{n}.json",
        std::process::id()
    ));
    let chave = nova_chave().unwrap();
    let s = Servidor::abrir(&p, &chave, || {}).unwrap();
    let porta = s.porta();
    (Atendimento::new(s), porta, chave)
}

/// Roda `cliente` numa thread e o jogo simulado nesta, até o cliente terminar.
fn conversar<T: Send + 'static>(
    jogo: &mut Simulado,
    cliente: impl FnOnce(&mut Cliente) -> T + Send + 'static,
) -> T {
    let (mut a, porta, chave) = canal();
    let t = std::thread::spawn(move || cliente(&mut Cliente::conectar(porta, &chave).unwrap()));
    while !t.is_finished() {
        jogo.passar();
        a.quadro(jogo);
        std::thread::sleep(Duration::from_micros(200));
    }
    t.join().unwrap()
}

const LIMITE: Duration = Duration::from_secs(10);

#[test]
fn avaliar_espera_a_simulacao_dar_vez() {
    let mut jogo = Simulado::default();
    let (m, muitas) = conversar(&mut jogo, |c| {
        let m: MundoJogo = c
            .pedir(
                Pedido::Avaliar {
                    expressoes: vec!["a".into(), "abc".into()],
                    inventario_de: Some("jogador".into()),
                },
                LIMITE,
            )
            .unwrap();
        let muitas = c.pedir::<MundoJogo>(
            Pedido::Avaliar {
                expressoes: vec!["a".into(); 65],
                inventario_de: None,
            },
            LIMITE,
        );
        (m, muitas.is_err())
    });
    assert_eq!(m.passo % 7, 0);
    assert_eq!(m.inventario, "jogador");
    let v: Vec<_> = m.valores.iter().map(|x| x.valor.clone()).collect();
    assert_eq!(v, [1, 3]);
    assert!(muitas);
    let e = conversar(
        &mut Simulado {
            carregando: true,
            ..Simulado::default()
        },
        |c| {
            c.pedir::<MundoJogo>(
                Pedido::Avaliar {
                    expressoes: vec![],
                    inventario_de: None,
                },
                LIMITE,
            )
            .unwrap_err()
            .to_string()
        },
    );
    assert!(e.contains("carregando"), "{e}");
}

#[test]
fn sequencia_grava_quadros_seguidos_sem_compactar() {
    let arq = std::env::temp_dir().join(format!("evengia-seq-{}.rgba", std::process::id()));
    let a2 = arq.clone();
    let s: SequenciaJogo = conversar(&mut Simulado::default(), move |c| {
        for (quadros, arquivo) in [
            (0, a2.clone()),
            (3, "solto.rgba".into()),
            (3, a2.with_extension("txt")),
        ] {
            let arquivo = arquivo.display().to_string();
            let r: Result<SequenciaJogo, _> =
                c.pedir(Pedido::Sequencia { quadros, arquivo }, LIMITE);
            assert!(r.is_err());
        }
        let arquivo = a2.display().to_string();
        c.pedir(
            Pedido::Sequencia {
                quadros: 5,
                arquivo,
            },
            LIMITE,
        )
        .unwrap()
    });
    let b = std::fs::read(&arq).unwrap();
    let _ = std::fs::remove_file(&arq);
    assert_eq!((s.largura, s.altura, s.quadros.len()), (4, 2, 5));
    assert!(
        s.quadros.windows(2).all(|p| p[1] == p[0] + 1),
        "{:?}",
        s.quadros
    );
    assert_eq!(b.len(), 4 * 2 * 4 * 5);
    for (i, q) in s.quadros.iter().enumerate() {
        assert_eq!(b[i * 32..i * 32 + 4], [(*q - 1) as u8, 2, 3, 255]);
    }
}

#[test]
fn atende_os_pedidos_simples() {
    let mut j = Simulado {
        botoes: vec!["Jogar".into()],
        log: vec![api::LogLine {
            horario_ms: 1,
            nivel: api::LogLevel::Error,
            origem: "world".into(),
            mensagem: "quebrou".into(),
        }],
        ..Simulado::default()
    };
    conversar(&mut j, |c| {
        let e: EstadoJogo = c.pedir(Pedido::Estado, LIMITE).unwrap();
        assert!(e.quadro > 0);
        let ver = Pedido::Menu {
            acao: AcaoMenu::Ver,
        };
        let i: EstadoInterface = c.pedir(ver, LIMITE).unwrap();
        assert_eq!(i.telas, ["menu"]);
        let acionar = |b: &str| Pedido::Menu {
            acao: AcaoMenu::Acionar(b.into()),
        };
        c.pedir::<EstadoInterface>(acionar("Jogar"), LIMITE)
            .unwrap();
        let r = c.pedir::<EstadoInterface>(acionar("Nada"), LIMITE);
        assert!(matches!(r, Err(ErroControle::Jogo(m)) if m.contains("Nada")));
        let img: PrintJogo = c.pedir(Pedido::Print, LIMITE).unwrap();
        assert_eq!((img.largura, img.altura), (4, 2));
        let e: runtime::controle::ErrosJogo = c.pedir(Pedido::Erros, LIMITE).unwrap();
        assert_eq!(e.erros[0].mensagem, "quebrou");
        let log = Pedido::Log {
            desde: 0,
            nivel: "warn".into(),
            limite: 0,
        };
        let l: LogJogo = c.pedir(log, LIMITE).unwrap();
        assert_eq!((l.linhas.len(), l.ultimo), (1, 1));
        let d: DesempenhoJogo = c
            .pedir(Pedido::Desempenho { reiniciar: true }, LIMITE)
            .unwrap();
        assert!(d.quadros > 0);
        c.pedir::<EstadoJogo>(Pedido::Fechar, LIMITE).unwrap();
    });
    assert_eq!(j.menus, [AcaoMenu::Acionar("Jogar".into())]);
    assert!(j.fechado);
}

#[test]
fn entrada_responde_so_depois_de_soltar() {
    let mut j = Simulado::default();
    let quadro = conversar(&mut j, |c| {
        let passos = vec![EntradaJogo {
            teclas: vec!["w".into()],
            quadros: 5,
            ..EntradaJogo::default()
        }];
        c.pedir::<EstadoJogo>(Pedido::Entrada { passos }, LIMITE)
            .unwrap()
            .quadro
    });
    assert_eq!(j.apertadas.len(), 6);
    assert!(j.apertadas[5].dados.teclas.is_empty());
    assert!(quadro >= 6);
}

#[test]
fn carregando_so_atende_o_que_da() {
    let mut j = Simulado {
        carregando: true,
        ..Simulado::default()
    };
    conversar(&mut j, |c| {
        assert!(
            c.pedir::<EstadoJogo>(Pedido::Estado, LIMITE)
                .unwrap()
                .carregando
        );
        let p = Pedido::Entrada {
            passos: vec![EntradaJogo::default()],
        };
        let r = c.pedir::<EstadoJogo>(p, LIMITE);
        assert!(matches!(r, Err(ErroControle::Jogo(m)) if m.contains("carregando")));
    });
}

#[test]
fn print_que_a_janela_nao_entrega_vira_erro() {
    let mut j = Simulado {
        sem_print: true,
        ..Simulado::default()
    };
    let r = conversar(&mut j, |c| c.pedir::<PrintJogo>(Pedido::Print, LIMITE));
    assert!(matches!(r, Err(ErroControle::Jogo(m)) if m == SEM_PRINT));
}

#[test]
fn fechar_responde_quem_esperava() {
    let (mut a, porta, chave) = canal();
    let t = std::thread::spawn(move || {
        let mut c = Cliente::conectar(porta, &chave).unwrap();
        let passos = vec![EntradaJogo {
            quadros: 30_000,
            ..EntradaJogo::default()
        }];
        c.pedir::<EstadoJogo>(Pedido::Entrada { passos }, LIMITE)
    });
    let mut j = Simulado::default();
    while !a.comandando() {
        j.passar();
        a.quadro(&mut j);
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(a);
    assert!(matches!(t.join().unwrap(), Err(ErroControle::Jogo(_))));
}

/// Roda um roteiro até o fim, mexendo no jogo a cada quadro.
fn rodar(r: RoteiroJogo, j: &mut Simulado, mut a_cada: impl FnMut(&mut Simulado)) -> EstadoRoteiro {
    let mut m = Roteiro::new(r, j.agora(), j.leitura()).unwrap();
    for _ in 0..100_000 {
        j.passar();
        a_cada(j);
        if m.quadro(j, None) {
            return m.estado(j.agora());
        }
    }
    panic!("o roteiro não terminou");
}

fn esperar(c: &str, limite_s: f32) -> PassoRoteiro {
    PassoRoteiro::Esperar {
        condicao: c.into(),
        limite_s,
    }
}

const PORTA: &str = "var(\"porta\") == 1";

#[test]
fn roteiro_vence_pela_condicao_no_meio_dos_passos() {
    let r = RoteiroJogo {
        passos: vec![esperar("time() > 9999", 60.0)],
        vitoria: PORTA.into(),
        ..RoteiroJogo::default()
    };
    let e = rodar(r, &mut Simulado::default(), |j| {
        j.condicoes.insert(PORTA.into(), Ok(j.quadro > 30));
    });
    assert_eq!(e.fase, FaseRoteiro::Vitoria);
    assert!(e.segundos < 1.0);
}

/// A condição pode já valer por baixo da tela de carregamento, e a tecla apertada ali não valeria.
#[test]
fn roteiro_espera_a_tela_de_carregamento_abrir() {
    let mut j = Simulado {
        carregando: true,
        condicoes: BTreeMap::from([(PORTA.into(), Ok(true))]),
        ..Simulado::default()
    };
    let r = RoteiroJogo {
        passos: vec![
            esperar(PORTA, 0.5),
            PassoRoteiro::Entrada(EntradaJogo::default()),
        ],
        ..RoteiroJogo::default()
    };
    let e = rodar(r, &mut j, |j| {
        assert!(j.quadro > 120 || j.apertadas.is_empty());
        j.carregando = j.quadro <= 120;
    });
    assert_eq!(e.fase, FaseRoteiro::Vitoria, "{}", e.motivo);
    assert!(!j.apertadas.is_empty());
}

#[test]
fn roteiro_usa_o_resultado_do_jogo() {
    for (resultado, fase) in [
        ("vitoria", FaseRoteiro::Vitoria),
        ("derrota", FaseRoteiro::Falha),
    ] {
        let mut j = Simulado {
            regra: true,
            ..Simulado::default()
        };
        let e = rodar(RoteiroJogo::default(), &mut j, |j| {
            if j.quadro == 20 {
                j.resultado = resultado.into();
            }
        });
        assert_eq!(e.fase, fase, "{}", e.motivo);
        assert_eq!(e.resultado, resultado);
    }
}

#[test]
fn resultado_de_antes_do_roteiro_nao_conta() {
    let mut j = Simulado {
        regra: true,
        resultado: "vitoria".into(),
        ..Simulado::default()
    };
    let r = RoteiroJogo {
        limite_s: 1.0,
        ..RoteiroJogo::default()
    };
    assert_eq!(rodar(r, &mut j, |_| {}).fase, FaseRoteiro::Tempo);
}

#[test]
fn sem_regra_de_vitoria_vence_no_fim_dos_passos() {
    let r = RoteiroJogo {
        passos: vec![
            PassoRoteiro::Menu(AcaoMenu::Acionar("Jogar".into())),
            PassoRoteiro::Print("fim".into()),
        ],
        ..RoteiroJogo::default()
    };
    // o botão só aparece depois
    let e = rodar(r, &mut Simulado::default(), |j| {
        if j.quadro == 60 {
            j.botoes.push("Jogar".into());
        }
    });
    assert_eq!(e.fase, FaseRoteiro::Vitoria, "{}", e.motivo);
    assert_eq!(e.prints[0].0, "fim");
}

#[test]
fn espera_estourada_falha_com_o_erro_da_condicao() {
    let c = "alive(\"chefe\")";
    let r = RoteiroJogo {
        passos: vec![esperar(c, 0.5)],
        ..RoteiroJogo::default()
    };
    let e = rodar(r, &mut Simulado::default(), |j| {
        j.condicoes
            .insert(c.into(), Err("a entidade 'chefe' não existe".into()));
    });
    assert_eq!(e.fase, FaseRoteiro::Falha);
    assert!(e.motivo.contains("chefe' não existe"), "{}", e.motivo);
}

#[test]
fn conferir_falso_falha_na_hora() {
    let r = RoteiroJogo {
        passos: vec![PassoRoteiro::Conferir {
            condicao: PORTA.into(),
        }],
        ..RoteiroJogo::default()
    };
    let e = rodar(r, &mut Simulado::default(), |j| {
        j.condicoes.insert(PORTA.into(), Ok(false));
    });
    assert_eq!((e.fase, e.passo), (FaseRoteiro::Falha, 0));
}

#[test]
fn condicao_velha_nao_vale_para_o_passo_novo() {
    // a leitura do mundo parou: o valor guardado é de antes do passo
    let mut j = Simulado::default();
    j.condicoes.insert(PORTA.into(), Ok(true));
    let r = RoteiroJogo {
        passos: vec![esperar(PORTA, 1.0)],
        ..RoteiroJogo::default()
    };
    let mut m = Roteiro::new(r, 0.0, 0).unwrap();
    for _ in 0..30 {
        j.quadro += 1;
        assert!(!m.quadro(&mut j, None));
    }
    // a leitura que já estava na fila também não conta
    j.leitura += 1;
    assert!(!m.quadro(&mut j, None) && m.estado(j.agora()).passo == 0);
    j.leitura += 1;
    m.quadro(&mut j, None);
    assert_eq!(m.estado(j.agora()).passo, 1);
}

#[test]
fn roteiro_invalido_e_recusado() {
    let com = |passos: Vec<PassoRoteiro>, vitoria: &str| RoteiroJogo {
        passos,
        vitoria: vitoria.into(),
        ..RoteiroJogo::default()
    };
    assert!(Roteiro::new(com(vec![], "alve(\"x\")"), 0.0, 0).is_err());
    assert!(Roteiro::new(com(vec![esperar("time() >", 1.0)], ""), 0.0, 0).is_err());
    assert!(Roteiro::new(com(vec![esperar("time() > 1", 0.0)], ""), 0.0, 0).is_err());
}

#[test]
fn erro_no_jogo_encerra_o_roteiro() {
    let mut j = Simulado::default();
    let mut m = Roteiro::new(RoteiroJogo::default(), 0.0, 0).unwrap();
    assert!(m.quadro(&mut j, Some("NullReferenceException".into())));
    let e = m.estado(0.0);
    assert_eq!(e.fase, FaseRoteiro::Falha);
    assert!(e.motivo.contains("NullReference"));
}

#[test]
fn passos_cumpridos_sem_vitoria_diz_o_que_faltou() {
    let r = RoteiroJogo {
        passos: vec![PassoRoteiro::Menu(AcaoMenu::Ver)],
        limite_s: 0.5,
        ..RoteiroJogo::default()
    };
    let mut j = Simulado {
        regra: true,
        ..Simulado::default()
    };
    let e = rodar(r, &mut j, |_| {});
    assert_eq!(e.fase, FaseRoteiro::Tempo);
    assert!(e.motivo.contains("cumpriu todos os passos"), "{}", e.motivo);
}

#[test]
fn cancelar_pelo_canal() {
    let mut j = Simulado::default();
    conversar(&mut j, |c| {
        let r = RoteiroJogo {
            passos: vec![esperar("time() > 9999", 100.0)],
            ..RoteiroJogo::default()
        };
        let iniciar = Pedido::RoteiroIniciar { roteiro: r };
        let e: EstadoRoteiro = c.pedir(iniciar.clone(), LIMITE).unwrap();
        assert_eq!(e.fase, FaseRoteiro::Rodando);
        assert!(c.pedir::<EstadoRoteiro>(iniciar, LIMITE).is_err());
        let e: EstadoRoteiro = c.pedir(Pedido::RoteiroCancelar, LIMITE).unwrap();
        assert_eq!(e.fase, FaseRoteiro::Cancelado);
        let e: EstadoRoteiro = c.pedir(Pedido::RoteiroEstado, LIMITE).unwrap();
        assert_eq!(e.fase, FaseRoteiro::Cancelado);
    });
}

#[test]
fn o_fim_do_roteiro_traz_os_erros_de_durante() {
    let linha = |i: i64| api::LogLine {
        horario_ms: i,
        nivel: api::LogLevel::Error,
        origem: "Porta".into(),
        mensagem: format!("erro {i}"),
    };
    let mut j = Simulado {
        log: vec![linha(1)],
        ..Simulado::default()
    };
    let (mut a, porta, chave) = canal();
    let t = std::thread::spawn(move || {
        let mut c = Cliente::conectar(porta, &chave).unwrap();
        let roteiro = RoteiroJogo {
            passos: vec![esperar(PORTA, 100.0)],
            falhar_com_erros: true,
            ..RoteiroJogo::default()
        };
        c.pedir::<EstadoRoteiro>(Pedido::RoteiroIniciar { roteiro }, LIMITE)
            .unwrap();
        loop {
            let e: EstadoRoteiro = c.pedir(Pedido::RoteiroEstado, LIMITE).unwrap();
            if e.fase != FaseRoteiro::Rodando {
                return e;
            }
        }
    });
    while !t.is_finished() {
        j.passar();
        a.quadro(&mut j);
        if a.comandando() && j.log.len() == 1 {
            j.log.push(linha(2));
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    let e = t.join().unwrap();
    assert_eq!(
        (e.fase, e.erros),
        (FaseRoteiro::Falha, vec!["erro 2".to_string()])
    );
}

#[test]
fn acao_nomeada_e_conferida() {
    let mut j = Simulado::default();
    let acao = |n: &str| Pedido::Entrada {
        passos: vec![EntradaJogo {
            acoes: BTreeMap::from([(n.to_string(), 1.0)]),
            ..EntradaJogo::default()
        }],
    };
    let (boa, ruim) = (acao("pular"), acao("voar"));
    conversar(&mut j, move |c| {
        c.pedir::<EstadoJogo>(boa, LIMITE).unwrap();
        assert!(c.pedir::<EstadoJogo>(ruim, LIMITE).is_err());
    });
    assert_eq!(j.apertadas[0].dados.acoes["pular"], 1.0);
}
