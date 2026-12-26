//! Enseada do Farol (fase 2D): vitória por uma sequência roteirizada de ações nomeadas (com uma
//! queda proposital na lava para conferir a volta ao checkpoint) e derrota por três quedas no
//! poço. Confere que as teclas de pular (espaço, W, seta para cima e botão sul) tiram a Lia do chão, também
//! correndo e durante uma fala, e que o poço dá para pular correndo. Confere falas com áudio, música por
//! regra, roteiro de abertura, checkpoints, fogo de verdade na fogueira e lava quente no fosso.

use super::{Checagem, checa, etapa};
use exemplos_verif::sessao::Sessao;
use game::{ActionMap, InputState, RawInput};
use glam::Vec3;
use std::path::Path;

const J: &str = "jogador";

fn p(x: f32, y: f32) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

/// Quadros apertado: um toque de pessoa.
const TOQUE: u32 = 4;

/// Aperta as entradas pelo mapa de controles do projeto, como o runtime faz: cada quadro vira ações nomeadas.
/// Devolve a maior altura dos pés acima de `y0`.
fn apertar(
    s: &mut Sessao,
    mapa: &ActionMap,
    estado: &mut InputState,
    teclas: &[&str],
    botoes: &[&str],
    quadros: u32,
    y0: f32,
) -> f32 {
    let mut raw = RawInput::new().com_teclas(teclas);
    raw.controle_botoes
        .extend(botoes.iter().map(|b| (*b).to_string()));
    let mut alto = 0.0f32;
    for _ in 0..quadros {
        for v in estado.update(mapa, &raw, "jogo") {
            if matches!(v.acao.as_str(), "andar" | "pular" | "correr") {
                s.acao(J, &v.acao, v.valor, v.eixo);
            }
        }
        s.passo();
        alto = alto.max(s.pos(J).map_or(0.0, |p| p.y - y0));
    }
    alto
}

/// Pula com cada tecla, no lugar e correndo, e por cima do poço.
fn pulos(pasta: &Path, c: &mut Vec<Checagem>) -> anyhow::Result<()> {
    let mapa = ActionMap::load_project(pasta)?;
    let mut e = InputState::new();
    let mut s = Sessao::abrir(pasta, None)?;
    s.imprimir = false;
    // o primeiro pulo é durante as falas da abertura
    s.rodar(1.0);
    for (nome, teclas, botoes) in [
        ("espaço", &["espaco"][..], &[][..]),
        ("W", &["w"], &[]),
        ("seta para cima", &["seta_cima"], &[]),
        ("botão sul", &[], &["sul"]),
    ] {
        let y0 = s.pos(J).map_or(f32::NAN, |p| p.y);
        let alto = apertar(&mut s, &mapa, &mut e, teclas, botoes, TOQUE, y0).max(apertar(
            &mut s,
            &mapa,
            &mut e,
            &[],
            &[],
            70,
            y0,
        ));
        let pousou = s.pos(J).is_some_and(|p| (p.y - y0).abs() < 0.05);
        c.push(checa(
            alto > 0.8 && pousou,
            format!("{nome} faz a Lia pular {alto:.2} m e ela pousa"),
        ));
    }
    // W com D: pular correndo não vira diagonal nem tira velocidade
    let ritmo = |s: &mut Sessao, e: &mut InputState, teclas: &[&str]| {
        let x0 = s.pos(J).map_or(f32::NAN, |p| p.x);
        apertar(s, &mapa, e, teclas, &[], 30, 0.0);
        s.pos(J).map_or(f32::NAN, |p| p.x - x0) * 2.0
    };
    ritmo(&mut s, &mut e, &["a"]);
    // já embalada, para comparar ritmos iguais
    ritmo(&mut s, &mut e, &["d"]);
    let reto = ritmo(&mut s, &mut e, &["d"]);
    let pulando = ritmo(&mut s, &mut e, &["d", "w"]);
    c.push(checa(
        pulando > reto * 0.95,
        format!("com D e W juntos ela segue a {pulando:.1} m/s (só D: {reto:.1} m/s)"),
    ));
    // correndo, por cima do poço sem a tábua e da lava sem a ponte: vale como travessia e não mata
    s.andar_ate(J, p(-14.0, 0.5), 0.2, 20.0)?;
    let corrida = ["d", "shift_esq"];
    for (nome, beira, do_outro_lado) in [("do poço", -8.35, -4.0), ("da lava", 9.65, 14.0)] {
        let mut faltam = 1200;
        while faltam > 0 && s.pos(J).is_some_and(|p| p.x < beira) {
            faltam -= 1;
            apertar(&mut s, &mapa, &mut e, &corrida, &[], 1, 0.0);
        }
        apertar(
            &mut s,
            &mapa,
            &mut e,
            &["d", "shift_esq", "espaco"],
            &[],
            TOQUE,
            0.0,
        );
        let mut pousou = f32::NAN;
        for _ in 0..50 {
            let antes = s.pos(J).map_or(f32::NAN, |p| p.y);
            apertar(&mut s, &mapa, &mut e, &corrida, &[], 1, 0.0);
            if let Some(p) = s
                .pos(J)
                .filter(|p| pousou.is_nan() && antes > 0.05 && p.y < 0.05)
            {
                pousou = p.x;
            }
        }
        apertar(&mut s, &mapa, &mut e, &[], &[], 20, 0.0);
        let fim = s.pos(J).unwrap_or(Vec3::NAN);
        c.push(checa(
            fim.x > do_outro_lado && fim.y > -0.1 && s.num("deaths()") < 0.5,
            format!(
                "correndo, o pulo passa por cima {nome} com {:.2} m de sobra (parou em x={:.1}, y={:.2}; mortes {})",
                pousou - do_outro_lado,
                fim.x,
                fim.y,
                s.valor("deaths()")
            ),
        ));
    }
    Ok(())
}

/// Anda até o ponto e aperta `interagir`; devolve a interação executada.
fn ir_e_interagir(s: &mut Sessao, alvo: Vec3, tol: f32) -> anyhow::Result<Option<String>> {
    s.andar_ate(J, alvo, tol, 20.0)?;
    let r = s.interagir(J);
    println!(
        "    · em ({:.2}, {:.2}) interagiu: {:?}",
        s.pos(J).map_or(f32::NAN, |p| p.x),
        s.pos(J).map_or(f32::NAN, |p| p.y),
        r
    );
    s.passos(3);
    Ok(r)
}

/// Quem atravessou não empurrou a ponte para fora do encaixe.
fn ponte_firme(s: &Sessao, id: &str, x: f32) -> Checagem {
    let q = s.pos(id).unwrap_or(Vec3::NAN);
    checa(
        (q.x - x).abs() < 0.2 && (q.y + 0.1).abs() < 0.1,
        format!(
            "'{id}' continua no encaixe depois da travessia ({:.2}, {:.2})",
            q.x, q.y
        ),
    )
}

/// Roteiro de verificação.
pub fn rodar(pasta: &Path) -> anyhow::Result<Vec<Checagem>> {
    let mut c = Vec::new();
    etapa("teclas de pular");
    pulos(pasta, &mut c)?;

    // ------------------------------------------------------------------ vitória
    etapa("partida 1: vitória por ações nomeadas");
    let mut s = Sessao::abrir(pasta, None)?;
    {
        let w = s.engine.world();
        println!(
            "    mundo: {} partículas, {} entidades, {} colisores",
            w.sim.particles.alive_count(),
            w.entities.len(),
            w.sim.colliders.len()
        );
    }
    let abertura = s.ate_evento("script.end", 12.0);
    c.push(checa(
        abertura,
        format!(
            "roteiro de abertura tocou e terminou (t={:.1} s; câmeras trocadas: {})",
            s.tempo(),
            s.n("camera.switch")
        ),
    ));
    let fogo = s.num("burning_in('calor_fogueira')");
    let temp_fogo = s.num("temperature_in('calor_fogueira')");
    let temp_lava = s.num("temperature_in('fosso')");
    let agua = s.num("water_depth('poco')");
    println!(
        "    fogueira: {fogo:.0} partículas queimando, {temp_fogo:.0} °C; lava {temp_lava:.0} °C; poço {agua:.2} m"
    );
    c.push(checa(
        s.cond("burning_in('calor_fogueira') > 0"),
        format!("a fogueira pegou fogo de verdade ({fogo:.0} partículas em combustão, {temp_fogo:.0} °C)"),
    ));
    c.push(checa(
        s.cond("water_depth('poco') > 2.0"),
        format!("o poço tem água funda ({agua:.2} m)"),
    ));

    // Tomé e o diálogo (opção 1 = "Como eu atravesso?", depois 0 = "Eu vou buscá-la").
    ir_e_interagir(&mut s, p(-22.0 + 2.0, 0.5), 0.3)?;
    let falas = s.conduzir_dialogo(&[1, 0], 60.0);
    for f in &falas {
        println!("    fala: {f}");
    }
    c.push(checa(
        s.concluido("conversar") && falas.len() >= 4,
        format!(
            "diálogo do Tomé com escolhas: {} falas, objetivo 'conversar' concluído",
            falas.len()
        ),
    ));
    ir_e_interagir(&mut s, p(-15.4, 0.5), 0.6)?;
    c.push(checa(s.concluido("tabua"), "pegou a tábua no barracão"));
    ir_e_interagir(&mut s, p(-12.5, 0.4), 0.5)?;
    ir_e_interagir(&mut s, p(-9.8, 0.5), 0.3)?;
    s.passos(30);
    c.push(checa(
        s.concluido("ponte") && s.cond("exists('ponte_tabua')"),
        format!(
            "a tábua cobre o poço (ponte_tabua no mundo: {})",
            s.cond("exists('ponte_tabua')")
        ),
    ));
    s.andar_ate(J, p(-2.5, 0.5), 0.3, 20.0)?;
    s.passos(10);
    c.push(checa(
        s.n("checkpoint") >= 1,
        format!(
            "atravessou o poço pela tábua sem cair e gravou o checkpoint (mortes: {})",
            s.valor("deaths()")
        ),
    ));
    c.push(ponte_firme(&s, "ponte_tabua", -6.0));
    ir_e_interagir(&mut s, p(1.5, 0.4), 0.5)?;
    ir_e_interagir(&mut s, p(5.0, 0.5), 0.5)?;
    c.push(checa(s.concluido("chave"), "pegou a chave do farol"));

    // Queda proposital na lava: morre e volta ao checkpoint do poço (snapshot do mundo), sem a
    // chave (pega depois do checkpoint).
    etapa("queda proposital na lava (volta ao checkpoint)");
    let lava_antes = s.num("temperature_in('fosso')");
    s.andar_por(J, glam::Vec2::new(1.0, 0.0), 2.5);
    let morreu = s.ate("deaths() >= 1", 5.0);
    let renasceu = s.ate_evento("respawn", 5.0);
    s.passos(5);
    let pos = s.pos(J).unwrap_or(Vec3::NAN);
    c.push(checa(
        morreu && renasceu && pos.x < 0.0,
        format!(
            "caiu na lava ({lava_antes:.0} °C), morreu e voltou ao checkpoint em ({:.1}, {:.1}); tem a chave: {}",
            pos.x,
            pos.y,
            s.cond("has('jogador', 'chave')")
        ),
    ));
    ir_e_interagir(&mut s, p(1.5, 0.4), 0.5)?;
    ir_e_interagir(&mut s, p(5.0, 0.5), 0.5)?;
    ir_e_interagir(&mut s, p(8.6 - 1.0, 0.5), 0.3)?;
    s.passos(30);
    c.push(checa(
        s.concluido("ponte_lava") && s.cond("exists('ponte_levadica')"),
        "baixou a ponte levadiça sobre a lava",
    ));
    s.andar_ate(J, p(15.5, 0.5), 0.3, 20.0)?;
    c.push(ponte_firme(&s, "ponte_levadica", 12.0));
    ir_e_interagir(&mut s, p(19.5, 0.4), 0.5)?;
    ir_e_interagir(&mut s, p(24.0, 0.5), 0.2)?;
    c.push(checa(
        !s.cond("exists('porta_farol')"),
        "abriu a porta do farol com a chave",
    ));
    ir_e_interagir(&mut s, p(25.5, 0.5), 0.2)?;
    let falas_nina = s.conduzir_dialogo(&[], 20.0);
    c.push(checa(
        s.concluido("resgate"),
        format!("resgatou a Nina ({} fala(s))", falas_nina.len()),
    ));
    s.andar_ate(J, p(33.0, 0.5), 0.3, 30.0)?;
    let venceu = s.ate_evento("game.won", 5.0) || s.resultado().starts_with("won");
    s.rodar(4.0);
    println!("    objetivos: {}", s.objetivos());
    println!("    resultado: {}", s.resultado());
    c.push(checa(
        venceu && s.resultado().starts_with("won"),
        format!(
            "VITÓRIA em t={:.1} s com {} morte(s); objetivos: {}",
            s.tempo(),
            s.valor("deaths()"),
            s.objetivos()
        ),
    ));
    let com_audio = s
        .eventos("dialog.line")
        .filter(|e| e.dados.contains_key("audio"))
        .count();
    c.push(checa(
        com_audio >= 8,
        format!(
            "falas: {} linhas, {} com áudio sintetizado",
            s.n("dialog.line"),
            com_audio
        ),
    ));
    let musicas: Vec<String> = s
        .eventos("music.state")
        .filter_map(|e| e.dados.get("estado").map(|v| v.to_string()))
        .collect();
    c.push(checa(
        musicas.iter().any(|m| m.contains("perigo"))
            && musicas.iter().any(|m| m.contains("vitoria")),
        format!("música por regra: {}", musicas.join(" → ")),
    ));
    c.push(checa(
        s.concluido("conchas"),
        format!(
            "objetivo opcional das conchas (prefab com regra própria): {} conchas",
            s.valor("var('conchas')")
        ),
    ));
    let telas: Vec<String> = s
        .eventos("ui.show")
        .filter_map(|e| e.dados.get("tela").map(|v| v.to_string()))
        .collect();
    c.push(checa(
        telas.iter().any(|t| t.contains("vitoria")),
        format!("telas pedidas à UI: {}", telas.join(", ")),
    ));
    println!("    eventos de jogo: {}", s.resumo_eventos());
    println!("    vazão: {:.0} passos/s ({} passos)", s.vazao(), s.passos);
    drop(s);

    // ------------------------------------------------------------------ derrota
    etapa("partida 2: derrota (três quedas no poço)");
    let mut s = Sessao::abrir(pasta, None)?;
    s.imprimir = false;
    s.ate_evento("script.end", 12.0);
    for i in 1..=3 {
        s.andar_por(J, glam::Vec2::new(1.0, 0.0), 6.0);
        let caiu = s.ate(&format!("deaths() >= {i}"), 5.0);
        println!(
            "    tentativa {i}: caiu = {caiu}, mortes = {}, resultado = {}",
            s.valor("deaths()"),
            s.resultado()
        );
        if i < 3 {
            s.ate_evento("respawn", 5.0);
            s.passos(5);
        }
    }
    let perdeu = s.ate("deaths() >= 3", 2.0);
    s.rodar(2.0);
    c.push(checa(
        perdeu && s.resultado().starts_with("lost"),
        format!(
            "DERROTA: {} (motivo na UI: {})",
            s.resultado(),
            s.valor("var('motivo_derrota')")
        ),
    ));
    let musicas: Vec<String> = s
        .eventos("music.state")
        .filter_map(|e| e.dados.get("estado").map(|v| v.to_string()))
        .collect();
    c.push(checa(
        musicas.iter().any(|m| m.contains("derrota")),
        format!("música da derrota: {}", musicas.join(" → ")),
    ));
    Ok(c)
}
