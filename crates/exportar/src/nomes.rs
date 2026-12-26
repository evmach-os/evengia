//! Nomes seguros: arquivo do Windows, identificador do jogo e caminho dentro de pacote.

use std::path::PathBuf;

/// Maior nome de arquivo gerado a partir do nome do jogo, em caracteres.
const MAXIMO: usize = 80;

/// Nome reservado pelo Windows (`CON`, `COM1`...), com ou sem extensão.
fn reservado(parte: &str) -> bool {
    let base = parte
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"].contains(&base.as_str()) {
        return true;
    }
    ["COM", "LPT"].iter().any(|p| {
        base.strip_prefix(p).is_some_and(|resto| {
            let mut c = resto.chars();
            matches!(
                (c.next(), c.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
    })
}

/// Caracteres invisíveis ou que mudam a direção do texto (`exe.jpg` disfarçado).
fn enganoso(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Nome do jogo → nome de arquivo ou pasta válido no Windows. Vazio vira `Jogo`.
pub fn higienizar_nome(nome: &str) -> String {
    let mut s = String::new();
    for c in nome.chars().filter(|c| !enganoso(*c)) {
        let c = if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
            ' '
        } else {
            c
        };
        if !(c == ' ' && s.ends_with(' ')) {
            s.push(c);
        }
    }
    let s: String = s
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .chars()
        .take(MAXIMO)
        .collect();
    let s = s.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if s.is_empty() {
        "Jogo".into()
    } else if reservado(s) {
        format!("Jogo {s}")
    } else {
        s.into()
    }
}

/// Texto → letras minúsculas sem acento, números e `-`.
fn letras(texto: &str) -> String {
    let mut s = String::new();
    for c in texto.to_lowercase().chars() {
        let c = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c if c.is_ascii_alphanumeric() => c,
            _ => '-',
        };
        if !(c == '-' && (s.is_empty() || s.ends_with('-'))) {
            s.push(c);
        }
        if s.len() >= 40 {
            break;
        }
    }
    s.trim_end_matches('-').to_string()
}

/// Identificador estável do jogo: `empresa.jogo`. Não depende da pasta nem da versão.
pub fn identificador(empresa: &str, jogo: &str) -> String {
    let mut j = letras(jogo);
    if j.is_empty() {
        // nome sem letras latinas: o resumo do texto continua estável
        j = format!("jogo-{}", &blake3::hash(jogo.as_bytes()).to_hex()[..12]);
    }
    let e = letras(empresa);
    let id = if e.is_empty() { j } else { format!("{e}.{j}") };
    if id_valido(&id) {
        id
    } else {
        format!("jogo-{id}")
    }
}

/// O identificador serve como nome de pasta.
pub fn id_valido(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 100
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !id.starts_with('.')
        && !id.ends_with('.')
        && !id.contains("..")
        && !reservado(id)
}

/// Nome de uma entrada de pacote → caminho relativo que não sai da pasta de destino nem tem
/// significado especial no Windows. `None` = recusado.
pub fn caminho_seguro(nome: &str) -> Option<PathBuf> {
    let mut p = PathBuf::new();
    for parte in nome.split(['/', '\\']) {
        let ruim = parte.is_empty()
            || parte.ends_with('.')
            || parte.ends_with(' ')
            || parte
                .chars()
                .any(|c| c.is_control() || r#"<>:"|?*"#.contains(c))
            || reservado(parte);
        if ruim {
            return None;
        }
        p.push(parte);
    }
    Some(p)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nome_malicioso_vira_nome_de_arquivo() {
        assert_eq!(
            higienizar_nome("../../Windows/System32"),
            "Windows System32"
        );
        assert_eq!(higienizar_nome("C:\\x\\y"), "C x y");
        assert_eq!(higienizar_nome("  ..  "), "Jogo");
        assert_eq!(higienizar_nome(""), "Jogo");
        assert_eq!(higienizar_nome("con"), "Jogo con");
        assert_eq!(higienizar_nome("LPT1.txt"), "Jogo LPT1.txt");
        assert_eq!(higienizar_nome("Vale\u{202e}gpj"), "Valegpj");
        assert_eq!(
            higienizar_nome("Vale do Aço: O Início?"),
            "Vale do Aço O Início"
        );
        assert_eq!(higienizar_nome("fim. . ."), "fim");
        assert_eq!(higienizar_nome(&"a".repeat(500)).len(), MAXIMO);
    }

    #[test]
    fn identificador_e_estavel_e_valido() {
        assert_eq!(
            identificador("Estúdio X", "Vale do Aço!"),
            "estudio-x.vale-do-aco"
        );
        assert_eq!(identificador("", "Vale"), "vale");
        assert_eq!(identificador("", "con"), "jogo-con");
        for (e, j) in [("", ""), ("", "日本"), ("..", "../.."), ("con", "nul")] {
            let id = identificador(e, j);
            assert!(id_valido(&id), "{id}");
            assert_eq!(id, identificador(e, j));
        }
        assert!(!id_valido("../x"));
        assert!(!id_valido("a/b"));
    }

    #[test]
    fn caminho_de_pacote_nao_escapa() {
        for ruim in [
            "",
            "/etc/passwd",
            "../x",
            "a/../../x",
            "a\\..\\x",
            "C:/x",
            "C:x",
            "a/./b",
            "a//b",
            "a/b.txt:fluxo",
            "a/NUL",
            "a/aux.txt",
            "a/b.",
            "a/b ",
            "\\\\srv\\x",
        ] {
            assert!(caminho_seguro(ruim).is_none(), "{ruim:?}");
        }
        assert_eq!(
            caminho_seguro("cenas/início.scene.ron"),
            Some(PathBuf::from("cenas").join("início.scene.ron"))
        );
    }
}
