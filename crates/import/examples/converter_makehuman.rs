//! Converte a malha base do MakeHuman (CC0) para o formato da engine
//! (`assets/modelos/humano_base.evhm`, lido pelo `bodies::HumanBase`).
//!
//! A pasta de dados deve ter `base.obj`, `default.mhskel`, `default_weights.mhw` e `targets/`
//! com os alvos macro (`universal-*` e de etnia). Os comandos de download, a URL e o commit
//! estão em `assets/modelos/LICENCA-MakeHuman.md`.
//!
//! `cargo run -p import --example converter_makehuman --release -- <pasta_dos_dados> [saida.evhm]`

use std::path::PathBuf;

const ORIGEM: &str = "https://github.com/makehumancommunity/makehuman (commit a8bc2d54ff0ac92e78ff71431b1023eda42bf482): makehuman/data/3dobjs/base.obj, makehuman/data/rigs/default.mhskel, makehuman/data/rigs/default_weights.mhw, makehuman/data/targets/macrodetails/*.target";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let pasta = PathBuf::from(
        args.next()
            .ok_or("uso: converter_makehuman <pasta_dos_dados> [saida.evhm]")?,
    );
    let saida = args.next().map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/modelos/humano_base.evhm")
    });
    let fontes = import::MakeHumanSources::in_dir(&pasta, ORIGEM);
    let (base, rel) = import::convert_makehuman(&fontes)?;
    println!(
        "corpo: {} vértices, {} quadriláteros, {} arestas de borda; {} alvos ({} deslocamentos cortados)",
        rel.vertices, rel.quads, rel.boundary_edges, rel.targets, rel.clamped_deltas
    );
    for (osso, w) in &rel.bone_weight {
        println!("  {osso:<12} {w:>8.1} (soma dos pesos)");
    }
    for (nome, p) in &base.landmarks {
        println!(
            "  marco {nome:<12} ({:+.3}, {:+.3}, {:+.3}) m",
            p[0], p[1], p[2]
        );
    }
    let bytes = base.encode()?;
    if let Some(d) = saida.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&saida, &bytes)?;
    // confere a leitura
    let lido = bodies::HumanBase::decode(&bytes)?;
    assert_eq!(lido, base);
    println!(
        "gravado {} ({:.2} MB); leitura conferida",
        saida.display(),
        bytes.len() as f64 / 1e6
    );
    Ok(())
}
