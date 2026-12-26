//! Exemplo: carrega a biblioteca de materiais (pasta `assets/` e embutida), lista os materiais,
//! mostra compostos e regras, valida a biblioteca e valida arquivos com erros propositais
//! (imprimindo `arquivo:linha:coluna`), inclusive a migração de um arquivo v0.
//!
//! `cargo run -p materials --example materiais`

use materials::{
    MaterialLibrary, MaterialRegistry, Severity, migrate_material_text, validate_dir, validate_file,
};
use std::path::PathBuf;

fn assets_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn fmt_t(v: f32) -> String {
    if v.is_finite() {
        format!("{v:>7.0}")
    } else {
        "      -".to_string()
    }
}

fn main() {
    // 1) biblioteca da pasta assets/ (materials + rules) e a embutida no binário
    let lib = MaterialLibrary::load(&[assets_dir()]);
    let builtin = MaterialLibrary::builtin();
    println!(
        "biblioteca da pasta: {} materiais, {} compostos, {} regras; embutida: {} materiais, \
         {} compostos, {} regras",
        lib.registry().len(),
        lib.composites().len(),
        lib.rules().rules.len(),
        builtin.registry().len(),
        builtin.composites().len(),
        builtin.rules().rules.len()
    );
    let same_ids = lib
        .registry()
        .names()
        .zip(builtin.registry().names())
        .all(|(a, b)| a == b);
    println!("ids iguais entre pasta e embutida: {same_ids}");
    println!();
    println!(
        "{:>3} {:<14} {:<18} {:>8} {:>7} {:>7} {:>7} {:>7} {:>7}  {:<6} cor",
        "id", "nome", "exibição", "dens.", "c", "fusão", "ebul.", "ignição", "absorç.", "fase"
    );
    for (i, d) in lib.registry().defs().iter().enumerate() {
        let p = &d.physics;
        println!(
            "{:>3} {:<14} {:<18} {:>8.1} {:>7.0} {} {} {} {:>7.2}  {:<6} ({:.2}, {:.2}, {:.2})",
            i,
            d.name,
            d.display_name,
            p.density,
            p.specific_heat,
            fmt_t(p.melting_point),
            fmt_t(p.boiling_point),
            fmt_t(p.ignition_point),
            p.water_absorption,
            format!("{:?}", p.default_phase),
            d.visual.color[0],
            d.visual.color[1],
            d.visual.color[2],
        );
    }
    let reg: &MaterialRegistry = lib.registry();
    println!();
    println!(
        "nome do Blender `mb:carvalho` → id {} (`{}`); `mb:inexistente` → id {} (`{}`, rosa {:?})",
        reg.id("mb:carvalho").0,
        reg.name(reg.id("mb:carvalho")),
        reg.id("mb:inexistente").0,
        reg.name(reg.id("mb:inexistente")),
        reg.get(reg.id("mb:inexistente")).visual.color
    );

    // 2) compostos por profundidade
    println!();
    if let Some(t) = lib.composite("tronco") {
        for d in [0.0, 0.005, 0.019, 0.021, 0.15] {
            println!("tronco a {:>5.1} cm: {}", d * 100.0, t.material_at_depth(d));
        }
    }
    if let Some(c) = lib.composite("corpo_humano") {
        for d in [0.001, 0.0029, 0.004, 0.0125, 0.0135, 0.05] {
            println!(
                "corpo_humano a {:>4.1} mm: {}",
                d * 1000.0,
                c.material_at_depth(d)
            );
        }
    }

    // 3) regras
    println!();
    println!("regras de transição:");
    for r in &lib.rules().rules {
        println!(
            "  {:<26} materiais: {:<60} ações: {}",
            r.name,
            if r.materials.is_empty() {
                "(todos)".to_string()
            } else {
                r.materials.join(",")
            },
            r.then
                .iter()
                .map(|a| a.kind())
                .collect::<Vec<_>>()
                .join("+")
        );
    }

    // 4) validação da biblioteca inteira
    let diags = validate_dir(assets_dir());
    let errs = diags
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    println!();
    println!(
        "validação de assets/: {} diagnósticos, {} erros",
        diags.len(),
        errs
    );
    for d in &diags {
        println!("  {d}");
    }

    // 5) arquivos com erros propositais
    let dir = std::env::temp_dir().join(format!("evengia_materiais_{}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("não foi possível criar {}: {e}", dir.display());
        return;
    }
    let casos = [
        (
            "campo_errado.material.ron",
            r#"// campo com erro de digitação: `densty`
Material(
    version: 1,
    name: "campo_errado",
    physics: (
        densty: 900.0,
    ),
)
"#,
        ),
        (
            "faixas.material.ron",
            r#"// valores fora de faixa
Material(
    version: 1,
    name: "faixas",
    physics: (
        density: -5.0,
        specific_heat: 800.0,
        melting_point: 1500.0,
        boiling_point: 900.0,
        friction: 0.4,
        cohesion: 1.7,
    ),
    visual: (
        opacity: 2.0,
    ),
)
"#,
        ),
        (
            "sintaxe.material.ron",
            "Material(\n    version: 1,\n    name: \"sintaxe\"\n    physics: (),\n)\n",
        ),
        (
            "antigo.material.ron",
            r#"// formato v0: sem `version`, campos soltos e temperaturas em kelvin
Material(
    name: "antigo",
    density: 2400.0,
    specific_heat: 850.0,
    melting_point_k: 1473.15,
    boiling_point_k: 2773.15,
    color: (0.6, 0.6, 0.55),
)
"#,
        ),
        (
            "outro.composite.ron",
            r#"Composite(
    version: 1,
    name: "outro",
    layers: [
        (material: "pele", max_depth: None),
        (material: "material_que_nao_existe", max_depth: Some(0.01)),
    ],
)
"#,
        ),
    ];
    for (nome, texto) in casos {
        let path = dir.join(nome);
        if let Err(e) = std::fs::write(&path, texto) {
            eprintln!("não foi possível escrever {}: {e}", path.display());
            continue;
        }
        println!();
        println!("validando {nome}:");
        for d in validate_file(&path) {
            println!("  {d}");
        }
        if nome == "antigo.material.ron" {
            match migrate_material_text(texto, &path) {
                Ok(novo) => {
                    println!("  texto migrado para v1:");
                    for l in novo.lines() {
                        println!("    {l}");
                    }
                }
                Err(e) => println!("  migração falhou: {e}"),
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
