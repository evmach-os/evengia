//! Biblioteca padrão embutida no binário (`include_str!` de `assets/materials` e `assets/rules`),
//! para a engine funcionar sem a pasta de assets.

macro_rules! embed {
    ($dir:literal, $file:literal) => {
        (
            concat!($dir, "/", $file),
            include_str!(concat!("../../../assets/", $dir, "/", $file)),
        )
    };
}

/// (caminho relativo a `assets/`, conteúdo) de cada arquivo embutido, em ordem de caminho.
pub const BUILTIN_SOURCES: &[(&str, &str)] = &[
    embed!("materials", "agua.material.ron"),
    embed!("materials", "ar.material.ron"),
    embed!("materials", "areia.material.ron"),
    embed!("materials", "argamassa.material.ron"),
    embed!("materials", "argila.material.ron"),
    embed!("materials", "barro.material.ron"),
    embed!("materials", "borracha.material.ron"),
    embed!("materials", "brasa.material.ron"),
    embed!("materials", "carne.material.ron"),
    embed!("materials", "carvalho.material.ron"),
    embed!("materials", "casca.material.ron"),
    embed!("materials", "cavilha.material.ron"),
    embed!("materials", "cerne.material.ron"),
    embed!("materials", "cimento.material.ron"),
    embed!("materials", "cinza.material.ron"),
    embed!("materials", "cola.material.ron"),
    embed!("materials", "corda.material.ron"),
    embed!("materials", "corpo_humano.composite.ron"),
    embed!("materials", "desconhecido.material.ron"),
    embed!("materials", "ferro.material.ron"),
    embed!("materials", "folha.material.ron"),
    embed!("materials", "folha_seca.material.ron"),
    embed!("materials", "fumaca.material.ron"),
    embed!("materials", "fumaca_branca.material.ron"),
    embed!("materials", "fumaca_preta.material.ron"),
    embed!("materials", "gelo.material.ron"),
    embed!("materials", "gordura.material.ron"),
    embed!("materials", "grama.material.ron"),
    embed!("materials", "granito.material.ron"),
    embed!("materials", "lama.material.ron"),
    embed!("materials", "lataria.material.ron"),
    embed!("materials", "lava.material.ron"),
    embed!("materials", "madeira.material.ron"),
    embed!("materials", "musculo.material.ron"),
    embed!("materials", "neve.material.ron"),
    embed!("materials", "osso.material.ron"),
    embed!("materials", "parafuso.material.ron"),
    embed!("materials", "pedra.material.ron"),
    embed!("materials", "pele.material.ron"),
    embed!("materials", "pinho.material.ron"),
    embed!("materials", "plastico.material.ron"),
    embed!("materials", "prego.material.ron"),
    embed!("materials", "sangue.material.ron"),
    embed!("materials", "tecido.material.ron"),
    embed!("materials", "telha.material.ron"),
    embed!("materials", "terra.material.ron"),
    embed!("materials", "tijolo.material.ron"),
    embed!("materials", "tronco.composite.ron"),
    embed!("materials", "vapor.material.ron"),
    embed!("materials", "vidro.material.ron"),
    embed!("rules", "transicoes.ron"),
];

/// Prefixo dos caminhos virtuais dos arquivos embutidos.
pub const BUILTIN_PREFIX: &str = "embutido:/";
