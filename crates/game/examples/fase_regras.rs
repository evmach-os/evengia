//! Fase de regras (3D) lida de `examples/dados/fase_vila.scene.ron`: o jogador anda por ações
//! nomeadas (tecla W → `andar`), conversa com o velho (diálogo com opção que muda variável),
//! pega a chave, abre a porta (objetivo com dependência), abre o baú (prefab com regras
//! próprias) e vence ao chegar à saída. Imprime a sequência de eventos, o resultado e confere
//! que o estado do jogo volta inteiro de um snapshot.
//!
//! `cargo run -p game --example fase_regras`

#[path = "comum/mod.rs"]
mod comum;

use comum::{aplicar, opcoes, passos, pos};
use game::{ActionMap, GameRules, InputState, JogoNoMundo, RawInput};
use std::path::Path;
use world::scene::{ValidationContext, validate_scene};
use world::{PrefabLibrary, Scene, World, WorldOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/dados");
    let arquivo = raiz.join("fase_vila.scene.ron");
    let texto = std::fs::read_to_string(&arquivo)?;
    let cena: Scene<GameRules> = Scene::from_ron_str(&texto, "fase_vila.scene.ron")?;
    println!(
        "cena '{}' carregada: {} entidades, {} gatilhos, {} objetivos, {} diálogos, {} roteiros",
        cena.nome,
        cena.entidades.len(),
        cena.game.gatilhos.len(),
        cena.game.objetivos.len(),
        cena.game.dialogos.len(),
        cena.game.roteiros.len()
    );
    let mut lib = PrefabLibrary::<GameRules>::new(Some(&raiz));
    let mut ctx = ValidationContext::new("fase_vila.scene.ron")
        .with_root(&raiz)
        .with_prefabs(&mut lib);
    let diags = validate_scene(&cena, Some(&texto), &mut ctx);
    println!(
        "validação da cena (com os ids de dentro dos prefabs): {} diagnóstico(s)",
        diags.len()
    );
    for d in &diags {
        println!("  {d}");
    }
    let mut errada = cena.clone();
    errada.game.regras[1].quando = Some("exists('bau1/tampa') and exists('bau1/bau')".into());
    for (nome, com_lib) in [("sem biblioteca", false), ("com biblioteca", true)] {
        let mut lib2 = PrefabLibrary::<GameRules>::new(Some(&raiz));
        let mut c2 = ValidationContext::new("errada.scene.ron").with_root(&raiz);
        if com_lib {
            c2 = c2.with_prefabs(&mut lib2);
        }
        let d2 = validate_scene(&errada, None, &mut c2);
        println!(
            "  referência 'bau1/tampa' ({nome}): {}",
            if d2.is_empty() {
                "aceita pela raiz 'bau1'".to_string()
            } else {
                d2.iter()
                    .map(|d| d.mensagem.clone())
                    .collect::<Vec<_>>()
                    .join("; ")
            }
        );
    }

    let mut opts: WorldOptions<GameRules> = opcoes();
    opts.raiz = Some(raiz.clone());
    opts.cena_caminho = Some("fase_vila.scene.ron".into());
    let mut w = World::from_scene(cena, opts)?;
    println!("extensões do mundo: {:?}", w.extension_names());
    let analise = game::analyze_world(&w);
    println!(
        "análise estática (regras combinadas):\n{}",
        analise.relatorio()
    );
    println!(
        "regras combinadas com o prefab: gatilhos {:?}",
        w.game.gatilhos.iter().map(|g| &g.id).collect::<Vec<_>>()
    );
    println!(
        "  objetivos {:?}",
        w.game
            .objetivos
            .iter()
            .map(|o| format!("{} ({})", o.id, o.titulo))
            .collect::<Vec<_>>()
    );
    if let Some(o) = w.game.objetivo("bau1/abrir_bau") {
        println!("  condição instanciada: {:?}", o.concluir);
    }
    if let Some(i) = w.game.interacao("bau1/abrir") {
        println!(
            "  interação instanciada: '{}' efeitos {:?}",
            i.rotulo, i.efeitos
        );
    }
    if let Some(g) = w.game.gatilho("bau1/area") {
        println!(
            "  volume de bau1/area (na posição da instância): {:?}",
            g.volume
        );
    }

    let mut mapa = ActionMap::padrao();
    for aviso in mapa.set_phase_actions(&w.game.acoes_extras) {
        println!("  aviso de controles: {aviso}");
    }
    println!(
        "ações da fase: {:?}",
        mapa.phase_actions()
            .iter()
            .map(|a| &a.nome)
            .collect::<Vec<_>>()
    );
    let mut entrada = InputState::new();
    let mut raw = RawInput::new();
    let mut log = Vec::new();
    let jogador = "player";

    let mut teclas = |w: &mut World<GameRules>, raw: &RawInput| {
        let evs = entrada.events(&mapa, raw, "jogo", jogador);
        aplicar(w, &evs);
    };

    println!("\n== 1) andar até o velho (W por 45 passos) ==");
    raw.pressionar("w");
    teclas(&mut w, &raw);
    passos(&mut w, 45, &mut log, true);
    raw.soltar("w");
    teclas(&mut w, &raw);
    println!("  jogador em {}", pos(&w, jogador));
    for v in w.interactions_for(jogador) {
        println!(
            "  interação: {} '{}' alvo={} d={:.2} disponível={}",
            v.id, v.rotulo, v.alvo, v.distancia, v.disponivel
        );
    }
    raw.pressionar("e");
    teclas(&mut w, &raw);
    raw.soltar("e");
    teclas(&mut w, &raw);
    passos(&mut w, 2, &mut log, true);
    if let Some(d) = w.dialog() {
        println!(
            "  diálogo '{}' nó '{}': {} diz \"{}\"",
            d.dialogo, d.no, d.falante, d.texto
        );
        for o in &d.opcoes {
            println!("    [{}] {}", o.indice, o.texto);
        }
    }
    println!("  escolhe a opção 0");
    w.choose(0)?;
    passos(&mut w, 70, &mut log, true);
    println!("  reputação = {}", w.vars.get_i64("reputacao", 0));

    println!("\n== 2) pegar o presente que apareceu ==");
    raw.pressionar("e");
    teclas(&mut w, &raw);
    raw.soltar("e");
    teclas(&mut w, &raw);
    passos(&mut w, 1, &mut log, true);

    println!("\n== 3) andar até a chave e pegar ==");
    raw.pressionar("w");
    teclas(&mut w, &raw);
    passos(&mut w, 45, &mut log, true);
    raw.soltar("w");
    teclas(&mut w, &raw);
    println!("  jogador em {}", pos(&w, jogador));
    raw.pressionar("e");
    teclas(&mut w, &raw);
    raw.soltar("e");
    teclas(&mut w, &raw);
    passos(&mut w, 2, &mut log, true);
    println!("  abre o baú do prefab pela API");
    let r = w.interact(jogador, "bau1/abrir", None)?;
    println!("  interação feita: {} em {}", r.interacao, r.alvo);
    passos(&mut w, 2, &mut log, true);
    println!(
        "  inventário: {:?}",
        w.inventory(jogador)
            .iter()
            .map(|p| format!("{}×{}", p.item, p.quantidade))
            .collect::<Vec<_>>()
    );

    println!("\n== 4) tentar abrir a porta e sair ==");
    raw.pressionar("w");
    teclas(&mut w, &raw);
    passos(&mut w, 45, &mut log, true);
    raw.soltar("w");
    teclas(&mut w, &raw);
    println!("  jogador em {}", pos(&w, jogador));
    raw.pressionar("e");
    teclas(&mut w, &raw);
    raw.soltar("e");
    teclas(&mut w, &raw);
    passos(&mut w, 2, &mut log, true);
    raw.pressionar("w");
    teclas(&mut w, &raw);
    passos(&mut w, 60, &mut log, true);
    raw.soltar("w");
    teclas(&mut w, &raw);
    passos(&mut w, 5, &mut log, true);

    println!("\n== resultado ==");
    println!("  jogador em {}", pos(&w, jogador));
    println!("  resultado: {:?}", w.outcome());
    for o in w.objectives() {
        println!(
            "  objetivo {:<24} {:<7} (opcional={}) desde {:.2}s",
            o.id,
            o.status.as_str(),
            o.opcional,
            o.desde_s
        );
    }
    println!(
        "  variáveis: reputacao={} pontos={} porta_aberta={} abertura_vista={} bau1/aberto={} bau1/valor={:?}",
        w.vars.get_i64("reputacao", 0),
        w.vars.get_i64("pontos", 0),
        w.vars.get_bool("porta_aberta", false),
        w.vars.get_bool("abertura_vista", false),
        w.vars.get_bool("bau1/aberto", false),
        w.vars.get("bau1/valor")
    );
    println!(
        "  inventário: {:?}",
        w.inventory(jogador)
            .iter()
            .map(|p| format!("{}×{}", p.item, p.quantidade))
            .collect::<Vec<_>>()
    );
    println!("  música: {}", w.music_state());
    println!("  máquina 'missao': {:?}", w.evaluate("state('missao')")?);
    println!(
        "  câmera ativa: {:?}",
        w.cameras.ativa.as_deref().unwrap_or("nenhuma")
    );
    let contagem = |prefixo: &str| log.iter().filter(|e| e.tipo.starts_with(prefixo)).count();
    println!(
        "  eventos: trigger={} objective={} dialog={} interaction={} script={} fsm={} music={} checkpoint={} game.won={}",
        contagem("trigger."),
        contagem("objective."),
        contagem("dialog."),
        contagem("interaction"),
        contagem("script."),
        contagem("fsm."),
        contagem("music."),
        contagem("checkpoint"),
        contagem("game.won")
    );

    let snap = w.snapshot("fim")?;
    let mut opts2 = opcoes();
    opts2.raiz = Some(raiz);
    let w2 = World::from_snapshot(&snap, opts2)?;
    println!(
        "\nsnapshot: hash do mundo {} → reaberto {} ({}); resultado reaberto: {}",
        w.state_hash_hex(),
        w2.state_hash_hex(),
        if w.state_hash() == w2.state_hash() {
            "iguais"
        } else {
            "DIFERENTES"
        },
        w2.outcome().as_str()
    );
    Ok(())
}
