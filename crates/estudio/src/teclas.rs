//! Critério "teclas": a interação funciona pela tecla, no jogo de verdade, uma vez por aperto e com o mesmo
//! efeito que tem nas regras. Uma cópia da fase põe o jogador já ao lado de uma interação; a engine joga o
//! aperto sem janela e diz o que tem de valer depois.

use agents::sessao::Sessao;
use game::rules::GameRules;
use glam::Vec3;
use std::path::{Path, PathBuf};
use world::Scene;

/// Cópia da fase, na pasta de estado: não entra no jogo exportado.
const COPIA: &str = ".evengia/teclas.scene.ron";
/// Quanto a engine espera o mundo assentar antes e depois do aperto, s.
const ASSENTAR_S: f64 = 0.5;

/// O que apertar e o que conferir depois.
pub(crate) struct Prova {
    /// Cena com o jogador no lugar.
    pub cena: String,
    pub interacao: String,
    /// Condições que valem depois do aperto.
    pub depois: Vec<String>,
    arquivo: PathBuf,
}

impl Drop for Prova {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.arquivo);
    }
}

/// Prepara a prova da primeira interação que a tecla alcança. `None`: a fase não tem interação.
pub(crate) fn preparar(raiz: &Path, arquivo: &str) -> Result<Option<Prova>, String> {
    // Cena que não se lê já reprova em "Arquivos válidos".
    let Ok(texto) = std::fs::read_to_string(raiz.join(arquivo)) else {
        return Ok(None);
    };
    let cena = Scene::<GameRules>::from_ron_str(&texto, arquivo).map_err(|e| e.to_string())?;
    if cena.game.interacoes.is_empty() {
        return Ok(None);
    }
    let copia = raiz.join(COPIA);
    if let Some(p) = copia.parent() {
        std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    // Apaga a cópia em qualquer saída daqui para baixo.
    let mut prova = Prova {
        cena: COPIA.into(),
        interacao: String::new(),
        depois: Vec::new(),
        arquivo: copia.clone(),
    };
    for i in &cena.game.interacoes {
        let alvos = cena.entidades.iter().filter(|e| {
            i.entidade.as_deref() == Some(e.id.as_str())
                || i.tag.as_ref().is_some_and(|t| e.tags.contains(t))
        });
        for alvo in alvos.take(3) {
            let longe = (0.7 * i.alcance).clamp(0.6, 1.6);
            for lado in [Vec3::Z, Vec3::X, Vec3::NEG_X, Vec3::NEG_Z] {
                let mut c = cena.clone();
                let Some(eu) = c
                    .entidades
                    .iter_mut()
                    .find(|e| e.tags.iter().any(|t| t == "jogador"))
                else {
                    return Err("a fase não tem entidade com a etiqueta `jogador`".into());
                };
                let y = eu.transform.translation.y;
                let id = eu.id.clone();
                eu.transform.translation = alvo.transform.translation + longe * lado;
                eu.transform.translation.y = y;
                let t = c.to_ron_string().map_err(|e| e.to_string())?;
                std::fs::write(&copia, t).map_err(|e| e.to_string())?;
                if let Some(depois) = apertar(raiz, &id, &i.id, &c.game)? {
                    prova.interacao.clone_from(&i.id);
                    prova.depois = depois;
                    return Ok(Some(prova));
                }
            }
        }
    }
    Err("nenhuma interação da fase fica ao alcance da tecla no começo do jogo".into())
}

/// Aperta sem janela. Devolve o que mudou, como condições, se foi a interação esperada.
fn apertar(
    raiz: &Path,
    eu: &str,
    interacao: &str,
    regras: &GameRules,
) -> Result<Option<Vec<String>>, String> {
    let mut s = Sessao::abrir(raiz, Some(COPIA)).map_err(|e| e.to_string())?;
    s.rodar(ASSENTAR_S);
    let efeitos = regras
        .interacoes
        .iter()
        .find(|i| i.id == interacao)
        .map(|i| serde_json::to_string(&i.efeitos).unwrap_or_default())
        .unwrap_or_default();
    // Só o que a interação diz mexer: relógio e contadores mudam sozinhos.
    let citado = |nome: &str| efeitos.contains(&format!("\"{nome}\""));
    let mut expressoes: Vec<String> = regras
        .variaveis
        .keys()
        .filter(|v| citado(v))
        .map(|v| format!("var('{v}')"))
        .collect();
    expressoes.extend(
        regras
            .itens
            .iter()
            .filter(|i| citado(&i.id))
            .map(|i| format!("quantity('{eu}', '{}')", i.id)),
    );
    expressoes.push("dialog()".into());
    let ler = |s: &Sessao| -> Vec<String> { expressoes.iter().map(|e| s.valor(e)).collect() };
    let antes = ler(&s);
    if s.interagir(eu).as_deref() != Some(interacao) {
        return Ok(None);
    }
    s.rodar(ASSENTAR_S);
    let depois = expressoes
        .iter()
        .zip(antes.iter().zip(ler(&s)))
        .filter(|(_, (a, d))| *a != d)
        .map(|(e, (_, d))| {
            let literal = d.parse::<f64>().is_ok() || d == "true" || d == "false";
            if literal {
                format!("{e} == {d}")
            } else {
                format!("{e} == '{}'", d.trim_matches(['"', '\'']))
            }
        })
        .collect();
    Ok(Some(depois))
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Na aventura, falar com o morador abre o diálogo dele, e a cópia não fica para trás.
    #[test]
    fn prova_da_aventura() {
        let raiz = std::env::temp_dir().join(format!("evengia-teclas-{}", std::process::id()));
        let modelo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../templates/jogos/aventura-sobrevivencia");
        copiar(&modelo, &raiz);
        let p = preparar(&raiz, "cenas/ilha.scene.ron").unwrap().unwrap();
        assert!(!p.interacao.is_empty());
        assert!(!p.depois.is_empty(), "{}: nada muda depois", p.interacao);
        assert!(raiz.join(COPIA).is_file());
        drop(p);
        assert!(!raiz.join(COPIA).exists());
        assert!(preparar(&raiz, "cenas/menu.scene.ron").unwrap().is_none());
        std::fs::remove_dir_all(&raiz).ok();
    }

    fn copiar(de: &Path, para: &Path) {
        std::fs::create_dir_all(para).unwrap();
        for e in std::fs::read_dir(de).unwrap().flatten() {
            let destino = para.join(e.file_name());
            if e.path().is_dir() {
                copiar(&e.path(), &destino);
            } else {
                std::fs::copy(e.path(), destino).unwrap();
            }
        }
    }
}
