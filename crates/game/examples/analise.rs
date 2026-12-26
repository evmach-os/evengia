//! Análise estática de uma fase com problemas de propósito: objetivo que exige item nunca dado,
//! ciclo de dependências (direto e por condição), dependência inexistente, objetivo sem como
//! completar, variável que nunca muda, condição impossível, condições contraditórias,
//! referências quebradas, vitória inalcançável e falta de derrota. A análise aponta cada um com
//! o local exato. Depois, a fase corrigida (ainda sem derrota) recebe a derrota por operações de
//! jogo em JSON — as mesmas que a `api`, o MCP e a construção assistida mandam dentro de
//! `SceneOp::Jogo`, inclusive os atalhos `AddRule`/`AddTrigger` do SDK C# — e passa limpa; a
//! operação inversa desfaz.
//!
//! `cargo run -p game --example analise`

use game::{ContextoAnalise, GameRules, Gravidade, analyze_with};
use std::collections::BTreeSet;
use world::SceneGame;

const QUEBRADA: &str = r#"(
    jogador: Some("player"),
    variaveis: {"portao": false},
    objetivos: [
        (id: "chave", titulo: "Pegue a chave", concluir: Some("has('player', 'chave')")),
        (id: "b", titulo: "B", depende_de: ["c"], concluir: Some("time() > 1")),
        (id: "c", titulo: "C", depende_de: ["b"], concluir: Some("time() > 2")),
        (id: "d", titulo: "D", concluir: Some("objective('e') == 'done'")),
        (id: "e", titulo: "E", concluir: Some("objective('d') == 'done'")),
        (id: "orfao", titulo: "Órfão", depende_de: ["inexistente"], concluir: Some("time() > 3")),
        (id: "vazio", titulo: "Sem como completar"),
        (id: "portao", titulo: "Abra o portão", concluir: Some("var('portao') == true")),
        (id: "impossivel", titulo: "Antes do começo", concluir: Some("time() < 0 or random() > 1")),
        (id: "contradicao", titulo: "Contradição", concluir: Some("var('ouro') > 5 and var('ouro') < 3")),
        (id: "ok1", titulo: "Espere 5 s", concluir: Some("time() > 5")),
        (id: "ok2", titulo: "Fale com o velho", depende_de: ["ok1"]),
        (id: "extra", titulo: "Opcional quebrado", opcional: true, depende_de: ["vazio"]),
    ],
    interacoes: [
        (id: "falar", tipo: Falar, entidade: Some("velho"), efeitos: [ConcluirObjetivo(id: "ok2"), SomarVar(nome: "ouro", delta: 1.0)]),
        (id: "fantasma", tipo: Usar, entidade: Some("fantasma"), efeitos: [IniciarDialogo(id: "sumido")]),
    ],
    dialogos: [
        (id: "conversa", nos: [(id: "a", texto: "Oi", proximo: Some("z"))]),
    ],
    maquinas: [
        (id: "m", inicial: "x", estados: [(id: "x", transicoes: [(para: "y", condicao: Some("time() > 1")), (para: "w")])]),
    ],
    vitoria: [
        (id: "fuga", condicoes: ["objective('b') == 'done'", "alive('player')"]),
        (id: "rica", condicoes: ["objective('ok2') == 'done' and objective('ok2') == 'failed'"]),
    ],
)"#;

const CORRIGIDA: &str = r#"(
    jogador: Some("player"),
    objetivos: [
        (id: "chave", titulo: "Pegue a chave", concluir: Some("has('player', 'chave')")),
        (id: "b", titulo: "B", depende_de: ["chave"], concluir: Some("time() > 1")),
        (id: "c", titulo: "C", depende_de: ["b"], concluir: Some("time() > 2")),
        (id: "ok1", titulo: "Espere 5 s", concluir: Some("time() > 5")),
        (id: "ok2", titulo: "Fale com o velho", depende_de: ["ok1"]),
    ],
    interacoes: [
        (id: "pegar", tipo: Pegar, entidade: Some("chave_mundo"), efeitos: [DarItem(item: "chave")]),
        (id: "falar", tipo: Falar, entidade: Some("velho"), efeitos: [ConcluirObjetivo(id: "ok2"), IniciarDialogo(id: "conversa")]),
    ],
    dialogos: [
        (id: "conversa", nos: [(id: "a", texto: "Oi", proximo: Some("b")), (id: "b", texto: "Tchau")]),
    ],
    vitoria: [(id: "fuga", condicoes: ["objectives_done()", "alive('player')"])],
)"#;

fn analisar(regras: &GameRules, entidades: &BTreeSet<String>) -> game::AnaliseFase {
    analyze_with(
        regras,
        &ContextoAnalise {
            entidades: Some(entidades.clone()),
            variaveis: Default::default(),
        },
    )
}

fn mostrar(nome: &str, regras: &GameRules, entidades: &BTreeSet<String>) -> bool {
    let a = analisar(regras, entidades);
    println!("== fase {nome} ==");
    println!(
        "  vitória alcançável: {} {:?} | derrota alcançável: {} {:?}",
        a.vitoria_alcancavel, a.vitorias, a.derrota_alcancavel, a.derrotas
    );
    println!(
        "  objetivos alcançáveis (ordem): {}",
        a.ordem_objetivos.join(" → ")
    );
    for c in &a.ciclos {
        let mut caminho = c.clone();
        caminho.push(c[0].clone());
        println!("  ciclo: {}", caminho.join(" → "));
    }
    println!(
        "  {} erro(s), {} aviso(s):",
        a.erros().count(),
        a.avisos().count()
    );
    for p in &a.problemas {
        let marca = match p.gravidade {
            Gravidade::Erro => "ERRO ",
            Gravidade::Aviso => "aviso",
        };
        let col = p.coluna.map(|c| format!(" (col {c})")).unwrap_or_default();
        println!(
            "   {marca} [{}] {}{col}\n          {}",
            p.codigo, p.local, p.mensagem
        );
    }
    if !a.objetivos_bloqueados.is_empty() {
        println!("  bloqueados:");
        for (id, motivo) in &a.objetivos_bloqueados {
            println!("    {id}: {motivo}");
        }
    }
    a.ok()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let entidades: BTreeSet<String> = ["player", "velho", "chave_mundo"]
        .into_iter()
        .map(String::from)
        .collect();
    let quebrada = GameRules::from_ron_str(QUEBRADA)?;
    let ok1 = mostrar("quebrada", &quebrada, &entidades);
    println!();
    let mut corrigida = GameRules::from_ron_str(CORRIGIDA)?;
    let ok2 = mostrar("corrigida, ainda sem derrota", &corrigida, &entidades);

    println!("\n== operações de jogo (JSON da api) ==");
    let ops = [
        r#"{"Adicionar": {"elemento": {"Derrota": {"id": "morte", "condicoes": ["dead('player')"]}}}}"#,
        r#"{"AddTrigger": {"id": "zona_perigo", "center": [0, 1, -8], "half_extents": [2, 1, 2], "filter_tag": "jogador"}}"#,
        r#"{"AddRule": {"id": "alerta", "when": "occupants('zona_perigo') > 0", "then": [{"SetVar": {"name": "alerta", "value": true}}, {"Evento": {"tipo": "alarme"}}], "once": true}}"#,
        r#"{"AddRule": {"id": "quebrada", "when": "var('x') >", "then": []}}"#,
    ];
    let mut inversas = Vec::new();
    for op in ops {
        let json: serde_json::Value = serde_json::from_str(op)?;
        match corrigida.apply_op(&json) {
            Ok(inv) => {
                println!("  ok: {op}\n      inversa: {inv}");
                inversas.push(inv);
            }
            Err(e) => println!("  recusada: {op}\n      erro: {e}"),
        }
    }
    let regra = corrigida.regras.iter().find(|r| r.id == "alerta");
    println!("  regra 'alerta' criada pelo AddRule: {regra:?}");
    let ok3 = mostrar("corrigida + derrota", &corrigida, &entidades);
    for inv in inversas.iter().rev() {
        corrigida.apply_op(inv)?;
    }
    let a = analisar(&corrigida, &entidades);
    println!(
        "\ndepois de desfazer: {} gatilho(s), {} regra(s), derrota declarada = {}, aceita = {}",
        corrigida.gatilhos.len(),
        corrigida.regras.len(),
        !corrigida.derrota.is_empty(),
        a.ok()
    );
    println!("\nquebrada aceita: {ok1}; corrigida sem derrota: {ok2}; com derrota: {ok3}");
    Ok(())
}
