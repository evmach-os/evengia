//! Lê `assets/samples/humano.mhm` (MakeHuman/MPFB) e converte em `BodyParams`; mostra também
//! variações (criança, idosa) para conferir a conversão.
//!
//! `cargo run -p import --example importar_mhm`

use bodies::BodyParams;
use import::{load_mhm, parse_mhm};

fn show(label: &str, p: &BodyParams) {
    println!(
        "{label}: altura {:.2} m, idade {:.1} anos, massa {:.1} kg (IMC {:.1}), força {:.2}, gordura {:.2}, metabolismo {:.2}",
        p.height,
        p.age,
        p.mass,
        p.mass / (p.height * p.height),
        p.muscle_strength,
        p.fat,
        p.metabolism
    );
    let props: Vec<String> = p
        .proportions
        .iter()
        .map(|(k, v)| format!("{k} {v:.3}"))
        .collect();
    println!("  proporções: {}", props.join(", "));
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples/humano.mhm");
    let mhm = load_mhm(&path)?;
    println!(
        "`{}` (versão {}), esqueleto {:?}, {} modificadores, outras linhas: {:?}",
        mhm.name,
        mhm.version,
        mhm.skeleton,
        mhm.modifiers.len(),
        mhm.fields.keys().collect::<Vec<_>>()
    );
    for (k, v) in &mhm.modifiers {
        println!("  {k:<50} {v:.6}");
    }
    println!(
        "Sexo {:.2} (1 = masculino), idade {:.1} anos, altura {:.3} m",
        mhm.gender(),
        mhm.age_years(),
        mhm.height_m()
    );
    show("humano.mhm", &mhm.to_body_params());

    let child = parse_mhm(
        "version v1.1.1\nname Crianca\nmodifier macrodetails/Gender 0.0\nmodifier macrodetails/Age 0.1875\nmodifier macrodetails/Height 0.5\n",
    )?;
    show("criança (Age 0,1875)", &child.to_body_params());
    let old = parse_mhm(
        "version v1.1.1\nname Idosa\nmodifier macrodetails/Gender 0.0\nmodifier macrodetails/Age 0.9\nmodifier macrodetails/Weight 0.7\nmodifier macrodetails/Muscle 0.3\n",
    )?;
    show("idosa (Age 0,9)", &old.to_body_params());
    let neutral = parse_mhm("version v1.1.1\n")?;
    show("neutro (tudo 0,5)", &neutral.to_body_params());
    match parse_mhm("modifier macrodetails/Age abc\n") {
        Err(e) => println!("Erro esperado: {e}"),
        Ok(_) => println!("ERRO: valor inválido aceito"),
    }
    Ok(())
}
