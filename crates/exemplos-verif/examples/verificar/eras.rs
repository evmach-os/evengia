//! Vale das Eras (critério v1.0: "um mundo acelerado por 100 anos simulados, aberto em três pontos
//! da linha do tempo"): roda 1 s, grava a era do ano 0 na linha do tempo do projeto, acelera 50 e
//! mais 50 anos pela API (`Engine::fast_forward`, que grava as eras dos anos 50 e 100) e reabre
//! cada uma das três eras numa engine nova, conferindo o relógio, o agregado e alguns passos de
//! física depois de reabrir. Os aldeões precisam ficar em pé no terreiro.

use super::{Checagem, checa, etapa};
use exemplos_verif::medidas::{Forma, de_pe, forma};
use exemplos_verif::postura::Postura;
use exemplos_verif::sessao::Sessao;
use std::path::Path;
use std::time::Instant;
use world::Timeline;

fn resumo(s: &Sessao) -> String {
    let w = s.engine.world();
    let m = w.lod_metrics().unwrap_or_default();
    format!(
        "{} | {} partículas | regiões {} ativas/{} reduzidas/{} agregadas/{} em disco | biomassa {:.0} kg, água {:.0} kg, população {:?}",
        w.clock.label(),
        w.sim.particles.alive_count(),
        m.ativas,
        m.reduzidas,
        m.agregadas,
        m.em_disco,
        m.biomassa_kg,
        m.agua_kg,
        m.populacao
            .iter()
            .map(|(k, v)| format!("{k} {v:.1}"))
            .collect::<Vec<_>>()
    )
}

/// Quanto quem está parado no terreiro pode afundar, m.
const AFUNDA_M: f32 = 0.03;
/// Quanto o corpo desce do nascimento até a pose de equilíbrio, joelhos e folga dos pés, m.
const ASSENTA_M: f32 = 0.14;

/// Roteiro de verificação.
pub fn rodar(pasta: &Path) -> anyhow::Result<Vec<Checagem>> {
    let mut c = Vec::new();
    etapa("eras: 1 s de física, era do ano 0, +50 anos, +50 anos");
    let t0 = Instant::now();
    let mut s = Sessao::abrir(pasta, None)?;
    s.imprimir = false;
    println!("    aberto em {:.1} s", t0.elapsed().as_secs_f64());
    let construcoes = ["casa_pedra/", "casa_madeira/", "acampamento/"];
    let antes: Vec<Forma> = construcoes
        .iter()
        .map(|p| forma(s.engine.world(), |id| id.starts_with(p)))
        .collect();
    let mut gente: Vec<Postura> = ["aldeao_1", "aldeao_2", "aldeao_3"]
        .iter()
        .filter_map(|id| s.engine.world().body_info(id))
        .map(|i| Postura::nova(&i))
        .collect();
    s.rodar(2.0);
    for p in &mut gente {
        p.olhar(s.engine.world());
        let desceu = p.inicio.y - p.centro.y;
        c.push(checa(
            p.ativo && !p.caido && desceu < AFUNDA_M + ASSENTA_M,
            format!("aldeão em pé no terreiro: {p}, desceu {desceu:.2} m"),
        ));
    }
    c.push(checa(
        gente.len() == 3,
        format!("{} de 3 aldeões na vila", gente.len()),
    ));
    for (k, p) in construcoes.iter().enumerate() {
        let depois = forma(s.engine.world(), |id| id.starts_with(p));
        let a = antes[k];
        c.push(checa(
            de_pe(a, depois, 0.25),
            format!(
                "{} de pé depois de 2 s: {} partículas, topo {:.2} → {:.2} m, média {:.2} → {:.2} m",
                p.trim_end_matches('/'),
                depois.n,
                a.y_topo,
                depois.y_topo,
                a.y_medio,
                depois.y_medio
            ),
        ));
    }
    println!("    ano 0: {}", resumo(&s));
    let ano0 = s.engine.world().clock.year();
    let mut tl = Timeline::open(pasta)?;
    tl.record_era(s.engine.world(), "ano_000", "Início (antes de acelerar)")?;
    let mut anos = Vec::new();
    for nome in ["ano_050", "ano_100"] {
        let r = s
            .engine
            .fast_forward(50.0, Some(nome))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        println!(
            "    +50 anos em {:.1} s de parede: {} blocos, {} passos de física nas amostras, {} amostra(s), relógio {}",
            r.segundos_parede,
            r.relatorio.blocos,
            r.relatorio.passos_fisica,
            r.relatorio.amostras.len(),
            r.relatorio.relogio
        );
        println!("    {nome}: {}", resumo(&s));
        anos.push(s.engine.world().clock.year());
    }
    c.push(checa(
        anos.last().copied().unwrap_or(ano0) - ano0 >= 99,
        format!("o mundo avançou 100 anos: ano {ano0} → {:?}", anos.last()),
    ));
    let tl = Timeline::open(pasta)?;
    let nomes: Vec<String> = tl.eras.iter().map(|e| e.nome.clone()).collect();
    for e in &tl.eras {
        println!(
            "    linha do tempo: {:<8} ano {:>5} {:<26} passo {:>6}, {:>9} bytes — {}",
            e.nome, e.ano, e.relogio, e.passo, e.tamanho, e.descricao
        );
    }
    c.push(checa(
        ["ano_000", "ano_050", "ano_100"]
            .iter()
            .all(|n| nomes.iter().any(|x| x == n)),
        format!("três eras na linha do tempo do projeto: {nomes:?}"),
    ));
    drop(s);

    etapa("reabrindo as três eras em engines novas");
    let mut abertas = 0;
    let mut anos_abertos = Vec::new();
    for nome in ["ano_000", "ano_050", "ano_100"] {
        let t = Instant::now();
        let mut s = Sessao::abrir(pasta, None)?;
        s.imprimir = false;
        s.engine
            .open_era(nome)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let abrir = t.elapsed().as_secs_f64();
        let antes = resumo(&s);
        let ano = s.engine.world().clock.year();
        let t = Instant::now();
        s.passos(15);
        println!(
            "    '{nome}' aberta em {abrir:.1} s (ano {ano})\n      aberta: {antes}\n      +0,25 s de física ({:.1} s): {}",
            t.elapsed().as_secs_f64(),
            resumo(&s)
        );
        abertas += 1;
        anos_abertos.push(ano);
    }
    c.push(checa(
        abertas == 3
            && anos_abertos.windows(2).all(|w| w[1] > w[0])
            && anos_abertos.last().copied().unwrap_or(0) - anos_abertos[0] >= 99,
        format!("as três eras reabrem e rodam, nos anos {anos_abertos:?}"),
    ));
    Ok(c)
}
