//! Troca das cópias antigas de materiais do projeto pela versão nova da engine, com cópia em disco e
//! desfazer. A comparação é do [`materials::atualizar`]; a janela do Studio e o `evengia materiais` usam isto.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use materials::atualizar::{Plano, Situacao, Tipo, montar, planejar};

use crate::desfazer::Desfazer;
use crate::sandbox::caminho_exibicao;

/// De que versão saiu cada cópia (arquivo -> versão). Fica com os materiais para ir junto com o projeto; não é
/// `.ron` para a biblioteca não o ler como material.
const ORIGENS: &str = "materiais/origens.json";

/// Um material do projeto com versão nova.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterialAntigo {
    /// Arquivo, relativo ao projeto.
    pub arquivo: String,
    /// O que muda.
    pub plano: Plano,
}

/// O que a troca fez.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trocados {
    /// Arquivos trocados.
    pub arquivos: Vec<String>,
    /// Onde ficou o que havia.
    pub copia: PathBuf,
}

/// Como a edição aparece no histórico.
pub const DESCRICAO: &str = "atualizar materiais";

fn origens(raiz: &Path) -> Result<BTreeMap<String, String>, String> {
    match std::fs::read_to_string(raiz.join(ORIGENS)) {
        Ok(t) => serde_json::from_str(&t).map_err(|e| format!("{ORIGENS}: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(format!("{ORIGENS}: {e}")),
    }
}

fn planejar_arquivo(
    raiz: &Path,
    arquivo: &str,
    origens: &BTreeMap<String, String>,
) -> Option<(String, Plano)> {
    let texto = std::fs::read_to_string(raiz.join(arquivo)).ok()?;
    match planejar(&texto, origens.get(arquivo).map(String::as_str)) {
        Situacao::TemNova(p) => Some((texto, *p)),
        _ => None,
    }
}

/// Se a versão nova pode ser oferecida: com defeito conhecido, não.
fn oferecida(p: &Plano) -> bool {
    p.novidade.defeito.is_none()
}

/// Materiais do projeto com versão nova na engine, em ordem de arquivo. A que tem defeito conhecido fica de fora.
pub fn levantar(raiz: &Path) -> Vec<MaterialAntigo> {
    // anotação ilegível não esconde o aviso: sem ela, a origem sai pelos valores
    let origens = origens(raiz).unwrap_or_else(|e| {
        tracing::warn!("{e}");
        BTreeMap::new()
    });
    walkdir::WalkDir::new(raiz.join("materiais"))
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type().is_file() && e.file_name().to_string_lossy().ends_with(".material.ron")
        })
        .filter_map(|e| {
            let arquivo = e
                .path()
                .strip_prefix(raiz)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            let (_, plano) = planejar_arquivo(raiz, &arquivo, &origens)?;
            oferecida(&plano).then_some(MaterialAntigo { arquivo, plano })
        })
        .collect()
}

/// A escolha com os companheiros de grupo: quem vira um no outro troca junto.
pub fn com_grupo(lista: &[MaterialAntigo], arquivos: &BTreeSet<String>) -> BTreeSet<String> {
    let grupos: BTreeSet<&str> = lista
        .iter()
        .filter(|m| arquivos.contains(&m.arquivo))
        .filter_map(|m| m.plano.novidade.grupo.as_deref())
        .collect();
    lista
        .iter()
        .filter(|m| {
            arquivos.contains(&m.arquivo)
                || m.plano
                    .novidade
                    .grupo
                    .as_deref()
                    .is_some_and(|g| grupos.contains(g))
        })
        .map(|m| m.arquivo.clone())
        .collect()
}

/// Troca os materiais dados, cada um com os campos em conflito que passam ao valor novo. Tudo ou nada: com
/// qualquer falha, os arquivos ficam como estavam.
pub fn atualizar(
    desfazer: &Desfazer,
    autor: &str,
    escolhidos: &[(MaterialAntigo, BTreeSet<String>)],
) -> Result<Trocados, String> {
    if escolhidos.is_empty() {
        return Err("nenhum material escolhido".into());
    }
    let raiz = desfazer.projeto().to_path_buf();
    let mut origens = origens(&raiz)?;
    let mut gravar: Vec<(PathBuf, String)> = Vec::new();
    for (m, usar_novo) in escolhidos {
        let mudou = || {
            format!(
                "{} mudou depois da comparação: confira de novo e repita",
                m.arquivo
            )
        };
        let (texto, plano) = planejar_arquivo(&raiz, &m.arquivo, &origens).ok_or_else(mudou)?;
        if plano != m.plano {
            return Err(mudou());
        }
        let novo = montar(&texto, &plano, usar_novo).map_err(|e| format!("{}: {e}", m.arquivo))?;
        gravar.push((raiz.join(&m.arquivo), novo));
    }
    for (m, _) in escolhidos {
        origens.insert(m.arquivo.clone(), m.plano.nova.clone());
    }
    let anotado = serde_json::to_string_pretty(&origens).map_err(|e| e.to_string())? + "\n";
    gravar.push((raiz.join(ORIGENS), anotado));

    // `antes` e a cópia recusam o que não dá para guardar, e aí nada foi trocado
    let existentes: Vec<PathBuf> = gravar
        .iter()
        .map(|(p, _)| p.clone())
        .filter(|p| p.is_file())
        .collect();
    let copia = desfazer
        .guardar_copia(DESCRICAO, &existentes)
        .map_err(|e| format!("não consegui guardar a cópia, e nada foi trocado: {e}"))?;
    let mut edicao = desfazer.abrir(autor, DESCRICAO).com_copia();
    let mut anteriores = Vec::new();
    for (p, _) in &gravar {
        edicao.antes(p).map_err(|e| e.to_string())?;
        anteriores.push(if p.is_file() {
            Some(std::fs::read(p).map_err(|e| e.to_string())?)
        } else {
            None
        });
    }
    for (i, (p, texto)) in gravar.iter().enumerate() {
        if let Err(e) = world::format::write_text(p, texto) {
            let mut sobrou = Vec::new();
            for ((p, _), antes) in gravar[..=i].iter().zip(&anteriores) {
                let r = match antes {
                    Some(b) => world::format::write_bytes(p, b).map_err(|e| e.to_string()),
                    None if p.is_file() => std::fs::remove_file(p).map_err(|e| e.to_string()),
                    None => Ok(()),
                };
                if r.is_err() {
                    sobrou.push(caminho_exibicao(p));
                }
            }
            return Err(if sobrou.is_empty() {
                format!("{e}; nenhum material foi trocado")
            } else {
                format!(
                    "{e}; não voltaram ao que eram: {}. A cópia está em {}",
                    sobrou.join(", "),
                    caminho_exibicao(&copia)
                )
            });
        }
    }
    edicao.concluir();
    Ok(Trocados {
        arquivos: escolhidos.iter().map(|(m, _)| m.arquivo.clone()).collect(),
        copia,
    })
}

/// O aviso curto (`None` = nada novo).
pub fn aviso(quantos: usize) -> Option<String> {
    match quantos {
        0 => None,
        1 => Some("1 material tem versão nova na engine".into()),
        n => Some(format!("{n} materiais têm versão nova na engine")),
    }
}

/// O que dizer de um material antes de trocar, uma frase por linha.
pub fn explicar(p: &Plano) -> Vec<String> {
    let mut v = Vec::new();
    if !p.novidade.frase.is_empty() {
        v.push(p.novidade.frase.clone());
    }
    match &p.novidade.prova {
        Some(j) => v.push(format!("provado em: {j}")),
        None => v.push("ainda sem prova em jogo: teste as fases que o usam".into()),
    }
    if p.novidade.aviso {
        v.push("pode mudar como uma fase se resolve".into());
    }
    if p.fisica_dos_dois() {
        v.push(
            "você ajustou a física deste material e a versão nova também mexe nela: as duas juntas podem se comportar de outro jeito"
                .into(),
        );
    }
    let seus = p.do_tipo(Tipo::Mantem).count();
    if seus > 0 {
        v.push(format!("{seus} campo(s) que você mudou ficam como estão"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::ProjectSandbox;
    use std::sync::Arc;

    struct Pasta(PathBuf);

    impl Drop for Pasta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Projeto com a versão mais antiga guardada da lama e da terra, a lama com um ajuste da pessoa.
    fn projeto(nome: &str) -> (Pasta, Desfazer) {
        let p = std::env::temp_dir().join(format!("ev-materiais-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("materiais")).expect("pasta");
        std::fs::write(p.join("projeto.evengia.ron"), "()").expect("manifesto");
        for m in ["lama", "terra"] {
            let t = &materials::atualizar::versoes()[m][0].texto;
            let t = if m == "lama" {
                t.replacen("density: ", "density: 1", 1)
            } else {
                t.clone()
            };
            std::fs::write(p.join(format!("materiais/{m}.material.ron")), t).expect("material");
        }
        let d = Desfazer::new(Arc::new(ProjectSandbox::new(&p).expect("sandbox")));
        (Pasta(p), d)
    }

    #[test]
    fn troca_guarda_copia_mantem_o_ajuste_e_volta_com_desfazer() {
        let (p, d) = projeto("troca");
        let ler = |m: &str| {
            std::fs::read_to_string(p.0.join(format!("materiais/{m}.material.ron"))).expect("lê")
        };
        let (lama, terra) = (ler("lama"), ler("terra"));
        let lista = levantar(&p.0);
        assert_eq!(lista.len(), 2, "{lista:?}");
        // escolher a lama leva a terra junto
        let um = BTreeSet::from(["materiais/lama.material.ron".to_string()]);
        assert_eq!(com_grupo(&lista, &um).len(), 2);

        let todos: Vec<_> = lista.into_iter().map(|m| (m, BTreeSet::new())).collect();
        let r = atualizar(&d, "user", &todos).expect("troca");
        assert_ne!(ler("lama"), lama);
        let densidade = lama
            .lines()
            .find(|l| l.contains("density: 1"))
            .expect("ajuste");
        assert!(ler("lama").contains(densidade.trim()));
        assert_eq!(
            std::fs::read_to_string(r.copia.join("arquivos/materiais/lama.material.ron"))
                .expect("cópia"),
            lama
        );
        assert!(levantar(&p.0).is_empty(), "o aviso volta depois da troca");

        d.desfazer(false).expect("desfaz");
        assert_eq!((ler("lama"), ler("terra")), (lama, terra));
        assert!(!p.0.join(ORIGENS).exists());
        assert_eq!(levantar(&p.0).len(), 2);
    }

    #[test]
    fn versao_com_defeito_conhecido_nao_e_oferecida() {
        let (p, _d) = projeto("defeito");
        for (nome, _) in materials::atualizar::novidades()
            .iter()
            .filter(|(_, n)| n.defeito.is_some())
        {
            for (i, v) in materials::atualizar::versoes()[nome].iter().enumerate() {
                let arquivo = p.0.join(format!("materiais/{nome}{i}.material.ron"));
                std::fs::write(arquivo, &v.texto).expect("material");
            }
        }
        let lista = levantar(&p.0);
        let nomes: Vec<_> = lista.iter().map(|m| m.plano.nome.as_str()).collect();
        assert_eq!(nomes, ["lama", "terra"]);
        // vale também quando nenhum material da biblioteca está marcado
        let mut plano = lista[0].plano.clone();
        assert!(oferecida(&plano));
        plano.novidade.defeito = Some("a jangada fica presa".into());
        assert!(!oferecida(&plano));
    }

    #[test]
    fn arquivo_mudado_depois_da_comparacao_nao_e_trocado() {
        let (p, d) = projeto("mudou");
        let todos: Vec<_> = levantar(&p.0)
            .into_iter()
            .map(|m| (m, BTreeSet::new()))
            .collect();
        let terra = p.0.join("materiais/terra.material.ron");
        let t = std::fs::read_to_string(&terra)
            .expect("lê")
            .replacen("density: ", "density: 2", 1);
        std::fs::write(&terra, &t).expect("grava");
        let lama = std::fs::read(p.0.join("materiais/lama.material.ron")).expect("lê");
        assert!(atualizar(&d, "user", &todos).is_err_and(|e| e.contains("terra")));
        assert_eq!(std::fs::read_to_string(&terra).expect("lê"), t);
        assert_eq!(
            std::fs::read(p.0.join("materiais/lama.material.ron")).expect("lê"),
            lama
        );
    }
}
