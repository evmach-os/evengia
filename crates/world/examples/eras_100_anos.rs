//! Critério de pronto da v1.0: "um mundo acelerado por 100 anos simulados, aberto em três
//! pontos da linha do tempo".
//!
//! Abre a cena `mundo_completo` do modelo de projeto, simula 1 s, avança 100 anos com
//! `World::fast_forward_era` (clima em passos de 6 h, mundo agregado em blocos de 30 dias,
//! uma região amostrada no nível ativo a cada 25 anos para recalibrar o agregado) gravando
//! eras nos anos 0, 50 e 100 na linha do tempo do projeto (`.evengia/eras`). Depois reabre cada
//! era num mundo novo (`World::from_snapshot`), mostra o relógio e o agregado e dá alguns
//! passos para o detalhe voltar perto dos focos. Imprime os tempos.
//!
//! `cargo run -p world --example eras_100_anos --release`

use std::time::Instant;
use world::{EraOptions, Project, Timeline, World, WorldOptions};

fn resumo<G: world::SceneGame>(w: &World<G>) -> String {
    let m = w.lod_metrics().unwrap_or_default();
    format!(
        "{} | {} partículas | regiões {} ativas/{} reduzidas/{} agregadas/{} em disco | agregado {:.1} anos, biomassa {:.0} kg, água {:.0} kg, população {:?}",
        w.clock.label(),
        w.sim.particles.alive_count(),
        m.ativas,
        m.reduzidas,
        m.agregadas,
        m.em_disco,
        m.anos_agregado,
        m.biomassa_kg + 0.0,
        m.agua_kg + 0.0,
        m.populacao
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let modelo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
    let pasta = std::env::temp_dir().join("evengia-exemplo-eras");
    let _ = std::fs::remove_dir_all(&pasta);
    let projeto = Project::create_from_template(&pasta, "Eras", &modelo)?;
    let raiz = projeto.raiz.clone();

    let t0 = Instant::now();
    let mut w: World = World::from_project_scene(&raiz, "cenas/mundo_completo.scene.ron", vec![])?;
    w.step_n(60);
    println!(
        "mundo aberto e 1 s simulado em {:.2} s\n  início: {}",
        t0.elapsed().as_secs_f64(),
        resumo(&w)
    );

    let mut tl = Timeline::open(&raiz)?;
    let opts = EraOptions {
        anos: 100.0,
        passo_dias: 30.0,
        passo_clima_horas: 6.0,
        amostrar_a_cada_anos: Some(25.0),
        passos_por_amostra: 30,
        gravar_a_cada_anos: Some(50.0),
        gravar_inicio: true,
        prefixo: "era".into(),
    };
    let t1 = Instant::now();
    let rel = w.fast_forward_era(&opts, Some(&mut tl))?;
    let t_era = t1.elapsed().as_secs_f64();
    println!(
        "\n100 anos em {:.2} s de parede: {} blocos de 30 dias, {} passos de física nas amostras, ano final {} ({})",
        t_era, rel.blocos, rel.passos_fisica, rel.ano_final, rel.relogio
    );
    for c in &rel.amostras {
        println!(
            "  amostra ano {:>5.1} região {}: {} partículas, {} corpos, {:.2} s de física; T {:.2} → previsto {:.2} / observado {:.2} °C; umidade {:.3} → {:.3} / {:.3}; relaxamento térmico {:.2} d, umidade {:.2} d",
            c.anos_mundo,
            c.regiao,
            c.particulas,
            c.individuos,
            c.duracao_s,
            c.temperatura[0],
            c.temperatura[1],
            c.temperatura[2],
            c.umidade[0],
            c.umidade[1],
            c.umidade[2],
            c.relax_termico_dias,
            c.relax_umidade_dias
        );
    }
    println!("  fim: {}", resumo(&w));
    println!("\nlinha do tempo ({}):", tl.dir().display());
    for e in &tl.eras {
        println!(
            "  {:<8} ano {:>4} {:<24} passo {:>5}, {:>8} bytes — {}",
            e.nome, e.ano, e.relogio, e.passo, e.tamanho, e.descricao
        );
    }

    // reabre as três eras em mundos novos
    let nomes: Vec<String> = tl.eras.iter().map(|e| e.nome.clone()).collect();
    println!("\nreabrindo {} eras:", nomes.len());
    for nome in &nomes {
        let t = Instant::now();
        let snap = tl.load_era(nome)?;
        let mut m: World = World::from_snapshot(&snap, WorldOptions::for_project(&raiz))?;
        let t_abrir = t.elapsed().as_secs_f64();
        let antes = resumo(&m);
        let t = Instant::now();
        m.step_n(30);
        println!(
            "  '{nome}' aberta em {:.2} s ({} avisos)\n    aberta: {antes}\n    +30 passos ({:.2} s): {}\n    humano: {}",
            t_abrir,
            m.diagnosticos.len(),
            t.elapsed().as_secs_f64(),
            resumo(&m),
            m.body_info("humano")
                .map_or("fora do nível ativo".to_string(), |i| format!(
                    "corpo {} ativo {}, centro de massa y = {:.2}",
                    i.corpo.0, i.ativo, i.centro_massa.y
                ))
        );
    }
    println!("\ntotal: {:.2} s", t0.elapsed().as_secs_f64());
    std::fs::remove_dir_all(&pasta)?;
    Ok(())
}
