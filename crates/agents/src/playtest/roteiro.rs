//! Roteiro curto do jogo de verdade (`testes/real.roteiro.json`): menu, começar, mover, ação
//! principal, pausa e prints. Feito a partir dos controles e do menu do projeto.

use game::input::{ActionDef, ActionMap, Binding, TipoAcao};
use serde_json::{Value, json};
use std::path::Path;

/// Ações que servem de principal, da mais para a menos própria do gênero.
const PRINCIPAIS: [&str; 7] = [
    "atacar",
    "atirar",
    "interagir",
    "usar",
    "pular",
    "freio_mao",
    "acelerar",
];
/// Ações que não são de jogo.
const FORA: [&str; 4] = ["pausa", "inventario", "mapa", "trocar_camera"];

/// O id do primeiro botão que começa o jogo (`IniciarJogo`) nas telas do projeto.
pub fn botao_de_comecar(projeto: &Path) -> Option<String> {
    let mut telas: Vec<_> = std::fs::read_dir(projeto.join("ui"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".ui.ron"))
        .collect();
    telas.sort();
    telas
        .iter()
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .find_map(|t| botao_no_texto(&t))
}

fn botao_no_texto(ron: &str) -> Option<String> {
    let ate = ron.find("IniciarJogo(")?;
    let botao = &ron[ron[..ate].rfind("Botao(")?..ate];
    let (_, id) = botao.split_once("id:")?;
    let id = id.split('"').nth(1)?;
    (!id.is_empty()).then(|| id.to_string())
}

/// Entradas que movem o jogador para os lados e para a frente.
fn mover(acoes: &[ActionDef]) -> Option<Vec<Value>> {
    let segurar = |teclas: Value, quadros: u32| json!({ "entrada": { "teclas": teclas, "quadros": quadros, "pausa": 5 } });
    let andar = acoes.iter().find(|a| a.nome == "andar").or_else(|| {
        acoes
            .iter()
            .find(|a| a.tipo == TipoAcao::Eixo2D && a.nome != "olhar")
    });
    let composto = andar.and_then(|a| {
        a.ligacoes.iter().find_map(|l| match l {
            Binding::Composto2D {
                cima,
                esquerda,
                direita,
                ..
            } => Some([cima, direita, esquerda]),
            _ => None,
        })
    });
    if let Some(teclas) = composto {
        return Some(teclas.iter().map(|t| segurar(json!([t]), 60)).collect());
    }
    // Veículo: acelerar em linha reta.
    acoes.iter().find(|a| a.nome == "acelerar").map(|a| {
        vec![json!({ "entrada": { "acoes": { (a.nome.as_str()): 1.0 }, "quadros": 180 } })]
    })
}

/// Monta o roteiro. Erro = os controles do projeto não dizem como mover ou agir.
pub fn dos_controles(projeto: &Path) -> Result<Value, String> {
    let mapa = ActionMap::load_project(projeto).map_err(|e| e.to_string())?;
    let acoes: Vec<ActionDef> = mapa
        .actions()
        .into_iter()
        .filter(|a| a.contexto == "jogo")
        .collect();
    montar(&acoes, botao_de_comecar(projeto).as_deref())
}

fn montar(acoes: &[ActionDef], comecar: Option<&str>) -> Result<Value, String> {
    let andar = mover(acoes).ok_or("os controles não têm ação de mover (`andar` ou `acelerar`)")?;
    let principal = PRINCIPAIS
        .iter()
        .find_map(|n| acoes.iter().find(|a| a.nome == *n))
        .or_else(|| {
            acoes
                .iter()
                .find(|a| a.tipo == TipoAcao::Botao && !FORA.contains(&a.nome.as_str()))
        })
        .ok_or("os controles não têm uma ação principal")?;
    let mut passos = Vec::new();
    if let Some(id) = comecar {
        passos.push(json!({ "print": "menu" }));
        passos.push(json!({ "menu": { "acionar": id } }));
        passos.push(json!({ "entrada": { "quadros": 30 } }));
    }
    // A condição não é lida enquanto a fase carrega.
    passos.push(json!({ "esperar": { "condicao": "time() > 1", "limite_s": 120.0 } }));
    passos.extend(andar);
    for _ in 0..2 {
        passos.push(json!({ "entrada": {
            "acoes": { (principal.nome.as_str()): 1.0 }, "quadros": 6, "pausa": 40
        } }));
    }
    passos.push(json!({ "print": "jogo" }));
    if acoes.iter().any(|a| a.nome == "pausa") {
        passos.push(json!({ "entrada": { "acoes": { "pausa": 1.0 }, "quadros": 3, "pausa": 30 } }));
        passos.push(json!({ "print": "pausa" }));
        passos.push(json!({ "menu": "voltar" }));
        passos.push(json!({ "entrada": { "quadros": 30 } }));
    }
    Ok(json!({ "passos": passos }))
}

#[cfg(test)]
mod testes {
    use super::*;

    fn nomes(v: &Value) -> Vec<String> {
        v["passos"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_object().unwrap().keys().next().unwrap().clone())
            .collect()
    }

    #[test]
    fn acha_o_botao_que_comeca() {
        let t = r#"filhos: [ Botao((id: "opcoes", acao: AbrirTela("opcoes"))),
            Botao((id: "jogar", texto: "Correr", acao: IniciarJogo("${tema.cena_inicial}"))) ]"#;
        assert_eq!(botao_no_texto(t).as_deref(), Some("jogar"));
        assert_eq!(botao_no_texto("Botao((id: \"sair\", acao: Sair))"), None);
    }

    #[test]
    fn roteiro_dos_controles_padrao_e_de_veiculo() {
        let padrao: Vec<ActionDef> = ActionMap::padrao()
            .actions()
            .into_iter()
            .filter(|a| a.contexto == "jogo")
            .collect();
        let r = montar(&padrao, Some("jogar")).unwrap();
        let n = nomes(&r);
        assert_eq!(&n[..2], ["print", "menu"]);
        assert!(n.iter().filter(|x| *x == "entrada").count() >= 5);
        assert!(n.contains(&"esperar".into()));

        let carro = [ActionDef::new("acelerar", TipoAcao::Eixo1D, "", vec![])];
        let r = montar(&carro, None).unwrap();
        assert!(r.to_string().contains("acelerar"));
        assert!(!nomes(&r).contains(&"menu".into()));
        assert!(montar(&[], None).is_err());
    }

    /// Todo modelo de jogo da engine rende um roteiro.
    #[test]
    fn modelos_de_jogo_rendem_roteiro() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/jogos");
        for m in std::fs::read_dir(base).unwrap().flatten() {
            if m.path().join("controles.ron").is_file() {
                let r = dos_controles(&m.path());
                assert!(r.is_ok(), "{}: {r:?}", m.path().display());
                assert_eq!(botao_de_comecar(&m.path()).as_deref(), Some("jogar"));
            }
        }
    }
}
