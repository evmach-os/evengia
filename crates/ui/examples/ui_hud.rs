//! Exemplo: o HUD reage às variáveis de jogo sem nenhum script. Uma sequência de "quadros" muda
//! só os dados (vida, fôlego, chaves, objetivo, interação disponível, diálogo) e a cada quadro
//! imprime o que o HUD mostra: textos montados, fração e cor da barra, elementos que apareceram
//! ou sumiram e qual tela tem o foco.
//!
//! `cargo run -p ui --example ui_hud --release`

mod comum;

use std::collections::BTreeSet;
use ui::{Conteudo, Dialogo, Interacao, Objetivo, TeclaUi, UiInput, UiRuntime};

const TELA: (u32, u32) = (1920, 1080);

fn main() {
    let mut rt = UiRuntime::new();
    rt.carregar_pasta(comum::pasta_template())
        .expect("pasta ui/ do modelo legível");
    rt.substituir_pilha(&["hud", "dialogo"])
        .expect("telas existem");
    let mut d = comum::dados_exemplo();
    d.vars.set("vida", 100.0);
    d.vars.set("folego", 100.0);
    let mut antes: BTreeSet<String> = BTreeSet::new();

    let quadros: Vec<(&str, Box<dyn Fn(&mut ui::UiDadosMemoria)>)> = vec![
        ("início", Box::new(|_| {})),
        (
            "correndo: fôlego cai",
            Box::new(|d| {
                d.vars.set("folego", 35.0);
            }),
        ),
        (
            "tomou dano",
            Box::new(|d| {
                d.vars.set("vida", 58.0);
            }),
        ),
        (
            "vida baixa",
            Box::new(|d| {
                d.vars.set("vida", 21.0);
            }),
        ),
        (
            "pegou uma chave",
            Box::new(|d| {
                d.vars.set("chaves", 1);
            }),
        ),
        (
            "perto do portão",
            Box::new(|d| {
                d.interacao = Some(Interacao {
                    texto: "Abrir portão".into(),
                    acao: "interagir".into(),
                });
            }),
        ),
        (
            "remapeou interagir para G",
            Box::new(|d| {
                d.bindings.insert(("interagir".into(), 0), "G".into());
            }),
        ),
        (
            "objetivo novo",
            Box::new(|d| {
                d.interacao = None;
                d.objetivo = Some(Objetivo {
                    id: "farol".into(),
                    titulo: "Acenda o farol".into(),
                    descricao: "Leve a tocha até o topo antes do anoitecer.".into(),
                    concluido: false,
                    progresso: Some((1.0, 3.0)),
                });
            }),
        ),
        (
            "descansou, fôlego cheio",
            Box::new(|d| {
                d.vars.set("folego", 100.0);
                d.vars.set("vida", 90.0);
            }),
        ),
        (
            "conversa com a barqueira",
            Box::new(|d| {
                d.dialogo = Some(Dialogo {
                    falante: "Barqueira".into(),
                    texto: "Quer atravessar agora?".into(),
                    opcoes: vec!["Sim".into(), "Ainda não".into()],
                    retrato: String::new(),
                });
            }),
        ),
    ];

    for (k, (nome, mudar)) in quadros.iter().enumerate() {
        mudar(&mut d);
        let cmds = rt.update(&UiInput::nada(), 1.0 / 60.0, TELA, &d);
        let lay = rt.layout(TELA, &d);
        let mut agora = BTreeSet::new();
        let mut textos = Vec::new();
        for t in &lay.telas {
            for c in &t.caixas {
                agora.insert(c.chave.clone());
                match &c.conteudo {
                    Conteudo::Texto { texto, .. } => textos.push(format!("\"{texto}\"")),
                    Conteudo::Barra { fracao, texto, cor } => textos.push(format!(
                        "{}[{:.0}% cor #{:02X}{:02X}{:02X} \"{texto}\"]",
                        c.chave,
                        fracao * 100.0,
                        cor.0[0],
                        cor.0[1],
                        cor.0[2]
                    )),
                    Conteudo::Botao { texto, .. } => textos.push(format!("botão \"{texto}\"")),
                    _ => {}
                }
            }
        }
        let apareceu: Vec<&String> = agora
            .difference(&antes)
            .filter(|c| !c.contains('/'))
            .collect();
        let sumiu: Vec<&String> = antes
            .difference(&agora)
            .filter(|c| !c.contains('/'))
            .collect();
        println!("\nquadro {k}: {nome}");
        println!("   mostra: {}", textos.join(" · "));
        if k > 0 {
            println!("   apareceu: {apareceu:?} | sumiu: {sumiu:?}");
        }
        if let Some(f) = rt.foco() {
            println!("   foco (teclado/controle): {f}");
        }
        if !cmds.is_empty() {
            println!("   comandos: {cmds:?}");
        }
        antes = agora;
    }
    // o jogador escolhe a segunda opção do diálogo pelo teclado
    let c1 = rt.update(&UiInput::tecla(TeclaUi::Baixo), 1.0 / 60.0, TELA, &d);
    let c2 = rt.update(&UiInput::tecla(TeclaUi::Enter), 1.0 / 60.0, TELA, &d);
    println!("\nseta para baixo + Enter no diálogo → {c1:?} {c2:?}");
}
