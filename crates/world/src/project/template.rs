//! Modelo de projeto novo, embutido no binário (cópia de `templates/projeto/` do repositório).
//! Assim a engine instalada cria projetos sem precisar da pasta de modelos.

// Listas de arquivos geradas pelo build.rs a partir de `templates/projeto/` (texto e binário):
// `TEMPLATE_FILES` (`{{nome}}` e `{{versao_engine}}` são trocados na criação) e
// `TEMPLATE_BINARY_FILES`. Arquivo novo no modelo entra sozinho no próximo build.
include!(concat!(env!("OUT_DIR"), "/modelo_projeto.rs"));

/// Pastas que todo projeto tem.
pub const PROJECT_DIRS: &[&str] = &[
    "cenas",
    "materiais",
    "prefabs",
    "ui",
    "scripts",
    "assets",
    "audio",
    "regras",
];

/// Troca os marcadores do modelo.
pub fn fill(texto: &str, nome: &str, versao_engine: &str) -> String {
    texto
        .replace("{{nome}}", &nome.replace('"', "'"))
        .replace("{{versao_engine}}", versao_engine)
}
