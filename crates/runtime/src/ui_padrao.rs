//! Telas padrão da engine (cópia das do modelo de projeto, `templates/projeto/ui/`), usadas só
//! quando a pasta `ui/` do projeto não define a tela: assim um projeto sem interface ainda tem
//! menu principal, HUD, pausa, opções, inventário, diálogo e telas de resultado. As telas do
//! projeto sempre têm prioridade.

use ui::UiRuntime;

/// Documentos padrão: (nome virtual, telas que define, texto).
const PADRAO: &[(&str, &[&str], &str)] = &[
    // em ordem de dependência: quem abre outra tela vem depois dela
    (
        "_padrao/opcoes.ui.ron",
        &["opcoes"],
        include_str!("../../../templates/projeto/ui/opcoes.ui.ron"),
    ),
    (
        "_padrao/inventario.ui.ron",
        &["inventario"],
        include_str!("../../../templates/projeto/ui/inventario.ui.ron"),
    ),
    (
        "_padrao/fabricacao.ui.ron",
        &["fabricacao"],
        include_str!("../../../templates/projeto/ui/fabricacao.ui.ron"),
    ),
    (
        "_padrao/loja.ui.ron",
        &["loja"],
        include_str!("../../../templates/projeto/ui/loja.ui.ron"),
    ),
    (
        "_padrao/placar.ui.ron",
        &["placar"],
        include_str!("../../../templates/projeto/ui/placar.ui.ron"),
    ),
    (
        "_padrao/saves.ui.ron",
        &["saves"],
        include_str!("../../../templates/projeto/ui/saves.ui.ron"),
    ),
    (
        "_padrao/hud.ui.ron",
        &["hud"],
        include_str!("../../../templates/projeto/ui/hud.ui.ron"),
    ),
    (
        "_padrao/dialogo.ui.ron",
        &["dialogo"],
        include_str!("../../../templates/projeto/ui/dialogo.ui.ron"),
    ),
    (
        "_padrao/vitoria.ui.ron",
        &["vitoria"],
        include_str!("../../../templates/projeto/ui/vitoria.ui.ron"),
    ),
    (
        "_padrao/derrota.ui.ron",
        &["derrota"],
        include_str!("../../../templates/projeto/ui/derrota.ui.ron"),
    ),
    (
        "_padrao/pausa.ui.ron",
        &["pausa"],
        include_str!("../../../templates/projeto/ui/pausa.ui.ron"),
    ),
    (
        "_padrao/menu_principal.ui.ron",
        &["menu_principal"],
        include_str!("../../../templates/projeto/ui/menu_principal.ui.ron"),
    ),
];

/// Tema padrão (cores e estilos que as telas padrão usam).
const TEMA: (&str, &str) = (
    "_padrao/tema.ui.ron",
    include_str!("../../../templates/projeto/ui/tema.ui.ron"),
);

/// Completa o runtime com as telas padrão que o projeto não define. Devolve as telas
/// acrescentadas.
pub fn completar(rt: &mut UiRuntime) -> Vec<String> {
    let existentes = rt.telas();
    let faltam: Vec<&(&str, &[&str], &str)> = PADRAO
        .iter()
        .filter(|(_, telas, _)| telas.iter().all(|t| !existentes.iter().any(|e| e == t)))
        .collect();
    if faltam.is_empty() {
        return Vec::new();
    }
    // o tema padrão entra antes (nome começa com '_'): o do projeto, se houver, prevalece
    if let Err(d) = rt.carregar_texto(TEMA.0, TEMA.1) {
        tracing::warn!(
            "tema padrão da interface rejeitado: {}",
            d.first().map(|x| x.to_string()).unwrap_or_default()
        );
    }
    let pasta = rt.pasta().map(|p| p.to_path_buf());
    let mut acrescentadas = Vec::new();
    for (nome, telas, texto) in faltam {
        let texto = sem_imagens_ausentes(texto, pasta.as_deref());
        match rt.carregar_texto(nome, &texto) {
            Ok(_) => acrescentadas.extend(telas.iter().map(|t| t.to_string())),
            Err(d) => tracing::warn!(
                "tela padrão {nome} rejeitada: {}",
                d.first().map(|x| x.to_string()).unwrap_or_default()
            ),
        }
    }
    if !acrescentadas.is_empty() {
        tracing::info!(
            "a pasta ui/ do projeto não define {}: usando as telas padrão da engine",
            acrescentadas.join(", ")
        );
        revalidar(rt);
    }
    acrescentadas
}

/// Tira das telas padrão as imagens que a pasta `ui/` do projeto não tem (o logotipo do
/// modelo), para não aparecer o marcador de imagem ausente.
fn sem_imagens_ausentes(texto: &str, pasta: Option<&std::path::Path>) -> String {
    let mut saida = String::with_capacity(texto.len());
    let mut resto = texto;
    while let Some(i) = resto.find("Imagem((") {
        let Some(f) = resto[i..].find("))").map(|f| i + f + 2) else {
            break;
        };
        let bloco = &resto[i..f];
        let caminho = bloco
            .split("caminho:")
            .nth(1)
            .and_then(|c| c.split('"').nth(1))
            .unwrap_or("");
        let existe = pasta.is_some_and(|p| !caminho.is_empty() && p.join(caminho).is_file());
        saida.push_str(&resto[..i]);
        if existe {
            saida.push_str(bloco);
            resto = &resto[f..];
        } else {
            // some também a vírgula que separa o widget do próximo
            resto = resto[f..].strip_prefix(',').unwrap_or(&resto[f..]);
        }
    }
    saida.push_str(resto);
    saida
}

/// Arquivos do projeto rejeitados por abrir uma tela que só existe agora (a padrão) são lidos
/// de novo, validados contra todas as telas carregadas.
fn revalidar(rt: &mut UiRuntime) {
    let Some(pasta) = rt.pasta().map(|p| p.to_path_buf()) else {
        return;
    };
    let mut arquivos: Vec<String> = rt
        .diagnosticos()
        .into_iter()
        .filter(|d| d.is_error() && d.codigo == "tela-inexistente")
        .map(|d| d.arquivo)
        .filter(|a| !a.starts_with("_padrao/"))
        .collect();
    arquivos.sort();
    arquivos.dedup();
    for a in arquivos {
        let Ok(texto) = std::fs::read_to_string(pasta.join(&a)) else {
            continue;
        };
        match rt.carregar_texto(&a, &texto) {
            Ok(_) => tracing::info!("ui/{a}: aceita com as telas padrão"),
            Err(d) => tracing::warn!(
                "ui/{a}: {}",
                d.first().map(|x| x.to_string()).unwrap_or_default()
            ),
        }
    }
}

/// Um arquivo do projeto que redefine uma tela padrão (criado com o jogo rodando) foi recusado
/// por tela duplicada: as telas padrão saem e o arquivo do projeto entra. `None` = não era o
/// caso; senão, as telas do arquivo ou o primeiro erro.
pub fn ceder(rt: &mut UiRuntime, arquivo: &str) -> Option<Result<Vec<String>, String>> {
    let pasta = rt.pasta()?.to_path_buf();
    let texto = std::fs::read_to_string(pasta.join(arquivo)).ok()?;
    let (doc, _) = ui::validate::ler_documento(&texto, arquivo);
    let ids: Vec<String> = doc?.telas.iter().map(|t| t.id.clone()).collect();
    let mut removeu = false;
    for (nome, telas, _) in PADRAO {
        if telas.iter().any(|t| ids.iter().any(|i| i == t)) {
            removeu |= rt.remover_documento(nome);
        }
    }
    if !removeu {
        return None;
    }
    Some(match rt.carregar_texto(arquivo, &texto) {
        Ok(_) => Ok(ids),
        Err(d) => Err(d.first().map(|x| x.to_string()).unwrap_or_default()),
    })
}
