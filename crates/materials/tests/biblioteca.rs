//! A biblioteca padrão (embutida de `assets/`) carrega sem erros nem avisos, com as curvas de
//! reologia por umidade dos solos e a ordem física esperada (Fase 10).

use materials::{MaterialLibrary, Severity};

#[test]
fn biblioteca_padrao_carrega_limpa() {
    let lib = MaterialLibrary::builtin();
    let problemas: Vec<String> = lib
        .diagnostics()
        .into_iter()
        .filter(|d| d.severity != Severity::Info)
        .map(|d| format!("{}:{}: {}", d.path.display(), d.line, d.message))
        .collect();
    assert!(problemas.is_empty(), "diagnósticos: {problemas:#?}");
    for nome in [
        "agua", "terra", "lama", "areia", "argila", "neve", "cinza", "lava", "madeira",
    ] {
        assert!(
            lib.registry().defs().iter().any(|d| d.name == nome),
            "falta o material {nome}"
        );
    }
}

#[test]
fn solos_tem_curva_de_umidade_coerente() {
    let lib = MaterialLibrary::builtin();
    let def = |n: &str| {
        lib.registry()
            .defs()
            .iter()
            .find(|d| d.name == n)
            .unwrap_or_else(|| panic!("material {n}"))
            .physics
    };
    for nome in ["terra", "areia", "argila", "neve", "cinza"] {
        let m = def(nome);
        assert!(!m.rheology.is_empty(), "{nome} sem curva de reologia");
        let seco = m.rheology_at(0.0);
        let encharcado = m.rheology_at(m.water_absorption);
        assert!(seco.fluidity < 0.5, "{nome} seco já escoa");
        assert!(
            encharcado.fluidity > seco.fluidity,
            "{nome} encharcado não escoa mais que seco"
        );
    }
    // terra úmida de chuva gruda mais que seca
    let terra = def("terra");
    assert!(terra.rheology_at(0.15).cohesion > terra.rheology_at(0.0).cohesion);
    // lama perde viscosidade até virar lodo
    let lama = def("lama");
    assert!(lama.rheology_at(0.6).viscosity < lama.rheology_at(0.25).viscosity);
    // água é líquida e sem elasticidade (não é geleia)
    let agua = def("agua");
    assert_eq!(agua.rheology_at(1.0).elasticity, 0.0);
}
