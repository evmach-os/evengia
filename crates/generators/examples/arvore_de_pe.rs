//! Uma árvore intacta perde ligações só por assentar? Quais, quando e por quê.
//!
//! ```text
//! cargo run --release -p generators --example arvore_de_pe -- [--especie Carvalho] [--idade 5]
//!     [--subpassos 4] [--segundos 8] [--vento 0] [--corta 1.0]
//!     [--grupos Unico] [--fratura] [--quebra 0.3] [--rigidez 0.9]
//! ```

use generators::{SpawnOptions, TreeGrouping, TreeParams, TreeSpecies, generate_tree};
use materials::MaterialLibrary;
use sim_core::{BodyId, Collider, Sim, SimConfig, SimEvent, StaticCollider, Transform, Vec3};
use std::collections::BTreeMap;

fn opcao<T: std::str::FromStr>(nome: &str, padrao: T) -> T {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == nome)
        .and_then(|i| a.get(i + 1)?.parse().ok())
        .unwrap_or(padrao)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let especie = match opcao("--especie", "Carvalho".to_string()).as_str() {
        "Pinheiro" => TreeSpecies::Pinheiro,
        "Betula" => TreeSpecies::Betula,
        _ => TreeSpecies::Carvalho,
    };
    let p = TreeParams {
        especie,
        idade_anos: opcao("--idade", 5.0),
        seed: opcao("--seed", 21),
        folhas: true,
        folhas_por_ponta: 2,
        agrupamento: match opcao("--grupos", "Unico".to_string()).as_str() {
            "Nenhum" => TreeGrouping::Nenhum,
            "PorGalho" => TreeGrouping::PorGalho,
            "PorPernada" => TreeGrouping::PorPernada,
            "Estrutura" => TreeGrouping::Estrutura,
            _ => TreeGrouping::Unico,
        },
        deformacao_quebra: Some(opcao("--quebra", 0.0f32)).filter(|x| *x > 0.0),
        rigidez_grupos: opcao("--rigidez", TreeParams::default().rigidez_grupos),
        fratura_grupos: std::env::args().any(|a| a == "--fratura"),
        ..TreeParams::default()
    };
    let lib = MaterialLibrary::builtin();
    let reg = lib.registry();
    let mut sim = Sim::new(SimConfig {
        substeps: opcao("--subpassos", 4),
        iterations: 1,
        max_velocity: 40.0,
        wind: Vec3::X * opcao("--vento", 0.0f32),
        ..SimConfig::default()
    });
    sim.materials = reg.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: reg.id("terra"),
    });
    let t = generate_tree(&p)?;
    let opts = SpawnOptions {
        moisture: 0.6,
        ..SpawnOptions::default()
    };
    let s = t
        .asset
        .spawn_with(&mut sim, reg, &Transform::IDENTITY, BodyId(1), &opts);
    let nome = |i: u32| reg.name(sim.particles.material[i as usize]).to_string();
    let nomes: Vec<String> = s.particles.iter().map(|&i| nome(i)).collect();
    let par = |sim: &Sim, a: u32, b: u32| {
        let n = |i: u32| reg.name(sim.particles.material[i as usize]);
        let (x, y) = (n(a), n(b));
        if x <= y {
            format!("{x}-{y}")
        } else {
            format!("{y}-{x}")
        }
    };
    // o comprimento de repouso é a distância de quando nasce?
    let mut total: BTreeMap<String, (usize, f32, f32)> = BTreeMap::new();
    for d in &sim.constraints.distance {
        let l = sim.particles.pos[d.a as usize].distance(sim.particles.pos[d.b as usize]);
        let e = total.entry(par(&sim, d.a, d.b)).or_default();
        e.0 += 1;
        e.1 = e.1.max((l / d.rest - 1.0).abs());
        e.2 = d.break_strain;
    }
    println!(
        "{especie:?}: {} partículas, {} grupos, espaçamento {:.3} m",
        s.particles.len(),
        sim.constraints.shape.len(),
        t.spacing
    );
    for (k, (n, folga, quebra)) in &total {
        println!(
            "  {k}: {n} ligações, nascem com até {folga:.4} de deformação, quebram a {quebra}"
        );
    }
    // o que nasce sem caminho até o chão cai, por mais firme que a árvore seja
    let mut presa: Vec<bool> = (sim.particles.inv_mass.iter()).map(|w| *w <= 0.0).collect();
    let pes = presa.iter().filter(|x| **x).count();
    loop {
        let antes = presa.iter().filter(|x| **x).count();
        for d in &sim.constraints.distance {
            let l = presa[d.a as usize] || presa[d.b as usize];
            presa[d.a as usize] = l;
            presa[d.b as usize] = l;
        }
        if presa.iter().filter(|x| **x).count() == antes {
            break;
        }
    }
    let solta = |folha: bool| {
        (s.particles.iter().zip(&nomes))
            .filter(|(i, n)| (*n == "folha") == folha && !presa[**i as usize])
            .count()
    };
    println!(
        "  {pes} partículas presas; nascem soltas {} de madeira e {} de folha",
        solta(false),
        solta(true)
    );
    let y0: Vec<f32> = s
        .particles
        .iter()
        .map(|&i| sim.particles.pos[i as usize].y)
        .collect();
    let (mut rompidas, mut janela) = (
        BTreeMap::<String, usize>::new(),
        BTreeMap::<String, usize>::new(),
    );
    let passos = (opcao("--segundos", 8.0f32) * 60.0) as u32;
    let marcos = [1, 2, 5, 10, 20, 30, 60, 120, 240, 360, 480, 720, 1200];
    // machado: solta tudo o que cruza a altura pedida no terceiro segundo
    let corta: f32 = opcao("--corta", 0.0);
    for passo in 1..=passos {
        if corta > 0.0 && passo == 180 {
            let y = |i: u32| sim.particles.pos[i as usize].y;
            let ks: Vec<usize> = (sim.constraints.distance.iter().enumerate())
                .filter(|(_, d)| (y(d.a) - corta) * (y(d.b) - corta) <= 0.0)
                .map(|(k, _)| k)
                .collect();
            println!("cortadas {} ligações", sim.break_distances(&ks));
        }
        sim.step();
        for e in std::mem::take(&mut sim.events) {
            if let SimEvent::Break { a, b, .. } = e {
                let k = par(&sim, a, b);
                *janela.entry(k.clone()).or_default() += 1;
                *rompidas.entry(k).or_default() += 1;
            }
        }
        if marcos.contains(&passo) || passo == passos {
            // folha solta: sem ligação com nada que não seja folha
            let mut presa = vec![false; sim.particles.len()];
            for d in sim.constraints.distance.iter().filter(|d| !d.broken) {
                let folha = |i: u32| reg.name(sim.particles.material[i as usize]) == "folha";
                if !(folha(d.a) && folha(d.b)) {
                    presa[d.a as usize] = true;
                    presa[d.b as usize] = true;
                }
            }
            let (mut folhas, mut soltas, mut no_chao, mut desceu) = (0, 0, 0, 0.0f32);
            for (k, &i) in s.particles.iter().enumerate() {
                let y = sim.particles.pos[i as usize].y;
                if nomes[k] == "folha" {
                    folhas += 1;
                    soltas += usize::from(!presa[i as usize]);
                    no_chao += usize::from(y < 0.1 && y0[k] > 0.3);
                } else {
                    desceu = desceu.max(y0[k] - y);
                }
            }
            println!(
                "passo {passo:>4}: romperam {janela:?}; folhas soltas {soltas} de {folhas}, {no_chao} no chão; \
                 madeira desceu até {desceu:.2} m; {} subpassos",
                sim.metrics().substeps
            );
            janela.clear();
        }
    }
    let mut grupos: Vec<usize> = (sim.constraints.shape.iter())
        .map(|g| g.particles.len())
        .collect();
    grupos.sort_unstable_by(|a, b| b.cmp(a));
    let soma: usize = grupos.iter().sum();
    grupos.truncate(6);
    println!(
        "maiores pedaços {grupos:?} de {soma} em {} grupos",
        sim.constraints.shape.len()
    );
    println!("total: {rompidas:?}");
    Ok(())
}
