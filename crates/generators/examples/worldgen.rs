//! Gera um mundo de 4 km × 4 km (16 km²), mostra tempos, contagens por bioma, rios, lagos,
//! vilas, cidades, pontes e árvores, confere os critérios 2–4, gera de novo com o mesmo seed
//! comparando o hash e grava um PNG do mapa.
//!
//! `cargo run --release -p generators --example worldgen [-- <seed> <saida.png> <resolucao_m>]`

use generators::worldgen::{Biome, RegionCoord, WorldGenParams, WorldPlan, generate_region};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let seed: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(2026);
    let out = args
        .next()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("evengia_worldgen_mapa.png"));
    let resolucao: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(8.0);
    let params = WorldGenParams {
        seed,
        resolucao,
        ..WorldGenParams::default()
    };
    println!(
        "Mundo {} m × {} m ({:.0} km²), resolução {} m, regiões de {} m, seed {seed}, era {:?}",
        params.tamanho_m,
        params.tamanho_m,
        params.tamanho_m * params.tamanho_m / 1.0e6,
        params.resolucao,
        params.tamanho_regiao_m,
        params.era
    );

    let t0 = Instant::now();
    let plan = WorldPlan::generate(&params)?;
    let t_gen = t0.elapsed();
    let st = plan.stats();
    println!(
        "Gerado em {:.2} s: grade {} × {}, {} regiões, altitude {:.0} a {:.0} m",
        t_gen.as_secs_f64(),
        plan.grade.n,
        plan.grade.n,
        plan.regioes.len(),
        st.altitude.0,
        st.altitude.1
    );
    let total: usize = st.biomas.values().sum();
    println!("Biomas (fração da área):");
    for b in Biome::ALL {
        let n = st.biomas.get(&b).copied().unwrap_or(0);
        if n > 0 {
            println!(
                "  {:<19} {:6.2}%  ({n} células)",
                b.name(),
                100.0 * n as f32 / total as f32
            );
        }
    }
    println!(
        "Rios: {} ({:.1} km), lagos: {}, vilas: {}, cidades: {}, estradas: {} ({:.1} km), pontes: {}",
        st.rios, st.rios_km, st.lagos, st.vilas, st.cidades, st.estradas, st.estradas_km, st.pontes
    );
    println!(
        "Lotes: {:?}; árvores: {}, rochas: {}",
        st.lotes, st.arvores, st.rochas
    );
    for s in &plan.assentamentos {
        println!(
            "  {:<9} {:?} em ({:6.0}, {:6.0}) alt {:5.0} m, {:>3} casas de {}, bioma {}",
            s.nome,
            s.tipo,
            s.centro.x,
            s.centro.z,
            s.centro.y,
            s.casas,
            s.material,
            s.bioma.name()
        );
    }
    let mut pontes: Vec<_> = plan.pontes.iter().collect();
    pontes.sort_by(|a, b| b.vao.total_cmp(&a.vao));
    for b in pontes.iter().take(3) {
        println!(
            "  ponte {} (estrada {}, rio {:?}): vão {:.1} m em ({:.0}, {:.0})",
            b.id, b.estrada, b.rio, b.vao, b.centro.x, b.centro.z
        );
    }
    let mut fins = [0usize; 3];
    for r in &plan.rios {
        match r.fim {
            generators::worldgen::RiverEnd::Mar => fins[0] += 1,
            generators::worldgen::RiverEnd::Lago(_) => fins[1] += 1,
            generators::worldgen::RiverEnd::Confluencia(_) => fins[2] += 1,
        }
    }
    println!(
        "Rios terminam: {} no mar, {} em lago, {} em confluência; {} nascem em lago",
        fins[0],
        fins[1],
        fins[2],
        plan.rios
            .iter()
            .filter(|r| r.nasce_em_lago.is_some())
            .count()
    );

    let t1 = Instant::now();
    let rep = plan.validate();
    println!(
        "Critérios (conferidos em {:.2} s):\n{}",
        t1.elapsed().as_secs_f64(),
        rep.resumo()
    );
    for v in rep.violacoes.iter().take(10) {
        println!(
            "  violação {}: {} em ({:.0}, {:.0}, {:.0})",
            v.criterio, v.descricao, v.pos.x, v.pos.y, v.pos.z
        );
    }
    println!("Sem violações: {}", rep.ok());

    let t2 = Instant::now();
    let again = WorldPlan::generate(&params)?;
    println!(
        "2ª geração com o mesmo seed em {:.2} s: plan_hash {:016x} == {:016x}: {}; planos idênticos: {}",
        t2.elapsed().as_secs_f64(),
        plan.plan_hash(),
        again.plan_hash(),
        plan.plan_hash() == again.plan_hash(),
        plan == again
    );
    let other = WorldPlan::generate(&WorldGenParams {
        seed: seed + 1,
        ..params.clone()
    })?;
    println!("Outro seed muda o hash: {:016x}", other.plan_hash());

    let c = RegionCoord::new(3, 4);
    let t3 = Instant::now();
    let reg = generate_region(&params, c)?;
    println!(
        "Região {} gerada sozinha em {:.2} s: igual à do plano global: {} ({} árvores, {} rochas, {} lotes)",
        c.id(),
        t3.elapsed().as_secs_f64(),
        Some(&reg) == plan.region(c),
        reg.arvores.len(),
        reg.rochas.len(),
        reg.lotes.len()
    );
    if let (Some(a), Some(b)) = (
        plan.region(RegionCoord::new(3, 4)),
        plan.region(RegionCoord::new(4, 4)),
    ) {
        let (na, nb) = (a.relevo.nx as usize, b.relevo.nx as usize);
        let same = (0..a.relevo.nz as usize)
            .all(|j| a.relevo.heights[j * na + na - 1] == b.relevo.heights[j * nb]);
        println!("Borda entre r_3_4 e r_4_4 bate: {same}");
    }

    let img = plan.render_map(2);
    image::save_buffer(
        &out,
        &img.rgb,
        img.largura,
        img.altura,
        image::ColorType::Rgb8,
    )?;
    println!(
        "Mapa {} × {} px gravado em {} (tempo total {:.2} s)",
        img.largura,
        img.altura,
        out.display(),
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}
