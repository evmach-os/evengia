//! Mapeamento de controles: conjunto padrão (teclado + mouse e controle nas mesmas ações),
//! remapeamento com conflito avisado na hora, troca de lugar, tipo incompatível, ações extras
//! da fase sem mexer nas globais, persistência das escolhas do jogador e releitura, entrada
//! bruta → valores por quadro → `InputEvent::Acao`, e as mesmas ações para um agente.
//!
//! `cargo run -p game --example controles`

use game::input::{Binding, ErroControles, Modificador};
use game::{ActionDef, ActionMap, InputState, RawInput, TipoAcao};
use glam::Vec2;
use world::InputEvent;

fn mostrar_acao(m: &ActionMap, nome: &str) {
    if let Some(a) = m.action(nome) {
        let l: Vec<String> = a.ligacoes.iter().map(Binding::descricao).collect();
        println!("    {:<16} [{}] {}", a.nome, a.contexto, l.join(" | "));
    }
}

fn eventos(evs: &[InputEvent]) -> String {
    evs.iter()
        .map(|e| match e {
            InputEvent::Acao {
                acao, valor, eixo, ..
            } => format!("{acao}={valor:.2}({:.2},{:.2})", eixo.x, eixo.y),
            outro => format!("{outro:?}"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut m = ActionMap::padrao();
    m.projeto = "Exemplo Controles".into();
    println!("== conjunto padrão ({} ações) ==", m.actions().len());
    for a in m.actions() {
        mostrar_acao(&m, &a.nome);
    }
    println!("  conflitos no padrão: {}", m.conflicts().len());

    println!("\n== remapeamento ==");
    match m.remap("pular", 0, Binding::tecla("E")) {
        Err(ErroControles::Conflito(c)) => println!("  pular ← E: recusado: {c}"),
        outro => println!("  pular ← E: inesperado {outro:?}"),
    }
    m.remap("pular", 0, Binding::tecla("f"))?;
    println!("  pular ← F: ok");
    mostrar_acao(&m, "pular");
    m.remap("confirmar", 0, Binding::tecla("e"))?;
    println!("  confirmar (menu) ← E: ok, contexto diferente de 'interagir' (jogo)");
    m.remap(
        "inventario",
        2,
        Binding::Tecla {
            tecla: "i".into(),
            mods: vec![Modificador::Shift],
            escala: 1.0,
        },
    )?;
    println!("  inventario ganha Shift+I como terceira ligação (I sozinha continua)");
    mostrar_acao(&m, "inventario");
    let perdeu = m.remap_swap("atacar", 0, Binding::mouse("direito"))?;
    println!("  atacar ← mouse direito com troca: quem perdeu = {perdeu:?}");
    mostrar_acao(&m, "atacar");
    mostrar_acao(&m, "mirar");
    match m.remap("andar", 0, Binding::tecla("x")) {
        Err(e) => println!("  andar ← X: recusado: {e}"),
        Ok(()) => println!("  andar ← X: aceito?!"),
    }
    match m.remap("voar", 0, Binding::tecla("v")) {
        Err(e) => println!("  voar ← V: recusado: {e}"),
        Ok(()) => println!("  voar ← V: aceito?!"),
    }

    println!("\n== ações extras da fase ==");
    let extras = vec![
        ActionDef::new(
            "assobiar",
            TipoAcao::Botao,
            "Assobiar",
            vec![Binding::tecla("q")],
        ),
        ActionDef::new(
            "lanterna",
            TipoAcao::Botao,
            "Lanterna",
            vec![Binding::tecla("f")],
        ),
        ActionDef::new(
            "andar",
            TipoAcao::Eixo2D,
            "tentativa de sobrescrever",
            vec![],
        ),
        ActionDef::new(
            "zoom",
            TipoAcao::Eixo1D,
            "Zoom do mapa",
            vec![
                Binding::EixoMouse {
                    eixo: game::input::EixoMouse::Roda,
                    escala: 1.0,
                },
                Binding::Composto1D {
                    negativo: "menos".into(),
                    positivo: "mais".into(),
                },
            ],
        ),
    ];
    for aviso in m.set_phase_actions(&extras) {
        println!("  aviso: {aviso}");
    }
    println!(
        "  ações da fase: {:?}; globais continuam {} (andar intacta: {})",
        m.phase_actions()
            .iter()
            .map(|a| &a.nome)
            .collect::<Vec<_>>(),
        m.global_actions().len(),
        m.bindings("andar").len() == 2
    );
    m.remap("lanterna", 0, Binding::tecla("l"))?;
    println!("  jogador remapeia lanterna ← L: ok");

    println!("\n== persistência ==");
    if let Some(p) = ActionMap::player_path(&m.projeto) {
        println!("  caminho padrão das escolhas: {}", p.display());
    }
    let pasta = std::env::temp_dir().join("evengia_exemplo_controles");
    let arquivo = pasta.join("controles.ron");
    let salvo = m.save_player(Some(&arquivo))?;
    let texto = std::fs::read_to_string(&salvo)?;
    println!(
        "  gravado em {} ({} bytes, {} ações com escolha)",
        salvo.display(),
        texto.len(),
        m.player_choices().len()
    );
    for linha in texto.lines().take(8) {
        println!("    | {linha}");
    }
    let mut releitura = ActionMap::padrao();
    releitura.projeto = m.projeto.clone();
    releitura.set_phase_actions(&extras);
    let avisos = releitura.load_player(Some(&arquivo))?;
    let iguais = m
        .actions()
        .iter()
        .all(|a| releitura.bindings(&a.nome) == a.ligacoes);
    println!("  releitura: avisos {avisos:?}; todas as ligações iguais = {iguais}");
    let proj = m.to_project_ron()?;
    let volta = ActionMap::from_ron_str("x", &proj, "controles.ron")?;
    println!(
        "  controles.ron do projeto: {} linhas, ida e volta igual = {}",
        proj.lines().count(),
        volta.global_actions() == m.global_actions()
    );
    std::fs::remove_dir_all(&pasta).ok();

    println!("\n== entrada bruta → ações ==");
    let mut st = InputState::new();
    let mut raw = RawInput::new().com_teclas(&["w", "d"]);
    println!("  W+D: {}", eventos(&st.events(&m, &raw, "jogo", "player")));
    println!(
        "  (mesmo quadro de novo, nada mudou): {:?}",
        st.events(&m, &raw, "jogo", "player").len()
    );
    raw.soltar("w");
    raw.soltar("d");
    raw.eixo("lx", 0.1);
    raw.eixo("ly", 0.9);
    raw.mouse_delta = Vec2::new(12.0, -4.0);
    raw.controle_botoes.insert("sul".into());
    raw.eixo("rt", 0.8);
    println!(
        "  alavanca (0.1, 0.9) + mouse (12,-4) + sul + RT 0.8: {}",
        eventos(&st.events(&m, &raw, "jogo", "player"))
    );
    raw.mouse_delta = Vec2::ZERO;
    raw.controle_botoes.clear();
    raw.controle_eixos.clear();
    raw.pressionar("shift_esq");
    raw.pressionar("i");
    let valores = st.update(&m, &raw, "jogo");
    let ativos: Vec<String> = valores
        .iter()
        .filter(|v| v.ativo)
        .map(|v| {
            format!(
                "{}{}",
                v.acao,
                if v.pressionou { "(pressionou)" } else { "" }
            )
        })
        .collect();
    println!("  Shift+I: ativos {ativos:?}");
    raw.teclas.clear();
    raw.pressionar("e");
    println!(
        "  contexto menu, E (remapeada para confirmar): {}",
        eventos(&st.events(&m, &raw, "menu", "ui"))
    );
    println!(
        "  contexto jogo, mesma tecla E: {}",
        eventos(&st.events(&m, &raw, "jogo", "player"))
    );

    println!("\n== agente usa as mesmas ações ==");
    for (acao, valor, eixo) in [
        ("pular", 0.7, Vec2::ZERO),
        ("andar", 0.0, Vec2::new(3.0, 4.0)),
        ("zoom", -2.5, Vec2::ZERO),
    ] {
        let ev = m.acao_para("npc", acao, valor, eixo)?;
        println!("  {acao}({valor}, {eixo:?}) → {}", eventos(&[ev]));
    }
    match m.acao_para("npc", "teletransportar", 1.0, Vec2::ZERO) {
        Err(e) => println!("  teletransportar → {e}"),
        Ok(_) => println!("  teletransportar → aceito?!"),
    }
    Ok(())
}
