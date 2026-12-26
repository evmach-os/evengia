//! Dados de jogo de exemplo compartilhados pelos exemplos da UI.

#![allow(dead_code)]

use std::path::PathBuf;
use ui::{Dialogo, Interacao, ItemInventario, Objetivo, UiDadosMemoria};

/// Pasta `ui/` do modelo de projeto.
pub fn pasta_template() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("templates")
        .join("projeto")
        .join("ui")
}

/// Estado de jogo de exemplo (variáveis, objetivo, inventário, bindings).
pub fn dados_exemplo() -> UiDadosMemoria {
    let mut d = UiDadosMemoria::new();
    d.vars.set("vida", 72.0);
    d.vars.set("vida_max", 100.0);
    d.vars.set("folego", 64.0);
    d.vars.set("chaves", 0);
    d.vars.set("ouro", 135);
    d.vars.set("tem_save", false);
    d.vars.set("legendas", true);
    d.vars.set("inverter_y", false);
    d.vars.set("sensibilidade", 1.0);
    d.vars.set("tempo_jogo", 754.4);
    d.vars.set("motivo_derrota", "Afogado no rio gelado.");
    d.objetivo = Some(Objetivo {
        id: "ponte".into(),
        titulo: "Atravesse o rio".into(),
        descricao: "A ponte caiu: procure outro caminho antes que a água suba.".into(),
        concluido: false,
        progresso: None,
    });
    d.objetivos = vec![
        Objetivo {
            id: "lenha".into(),
            titulo: "Junte lenha".into(),
            descricao: String::new(),
            concluido: true,
            progresso: Some((5.0, 5.0)),
        },
        d.objetivo.clone().unwrap_or_default(),
        Objetivo {
            id: "farol".into(),
            titulo: "Acenda o farol".into(),
            descricao: String::new(),
            concluido: false,
            progresso: Some((0.0, 1.0)),
        },
    ];
    let item = |id: &str, nome: &str, q: u32| ItemInventario {
        id: id.into(),
        nome: nome.into(),
        quantidade: q,
        icone: String::new(),
        descricao: String::new(),
    };
    d.inventarios.insert(
        "jogador".into(),
        vec![
            item("tocha", "Tocha", 2),
            item("corda", "Corda", 1),
            item("pao", "Pão", 4),
            item("chave_ferro", "Chave de ferro", 1),
            item("pederneira", "Pederneira", 1),
            item("ervas", "Ervas", 7),
            item("mapa", "Mapa do vale", 1),
            item("cantil", "Cantil", 1),
        ],
    );
    for (acao, i, b) in [
        ("andar_frente", 0, "W"),
        ("andar_tras", 0, "S"),
        ("pular", 0, "Espaço"),
        ("interagir", 0, "E"),
        ("interagir", 1, "F"),
        ("inventario", 0, "Tab"),
        ("pausa", 0, "Esc"),
    ] {
        d.bindings.insert((acao.to_string(), i), b.to_string());
    }
    d
}

/// Dados com interação, diálogo e vida baixa (HUD completo).
pub fn dados_hud() -> UiDadosMemoria {
    let mut d = dados_exemplo();
    d.vars.set("vida", 24.0);
    d.vars.set("chaves", 2);
    d.interacao = Some(Interacao {
        texto: "Abrir portão".into(),
        acao: "interagir".into(),
    });
    d.dialogo = Some(Dialogo {
        falante: "Barqueira".into(),
        texto: "O rio subiu dois palmos desde ontem. Se quiser atravessar, vai ter que ser agora — ou esperar a água baixar.".into(),
        opcoes: vec![
            "Atravesse comigo agora.".into(),
            "Quanto custa a travessia?".into(),
            "Vou esperar.".into(),
        ],
        retrato: String::new(),
    });
    d
}
