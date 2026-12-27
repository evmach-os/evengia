//! Liga as regras de combate do jogo ao que a tela mostra ([`render::combate`]): armas, mãos em 1ª pessoa e
//! sangue.

use api::{EngineEvent, QuadroJogo};
use game::GameRules;
use game::rules::{ArmaDef, ModoArma, ModoSangue};
use render::combate::{Acontecimento, ArmaVisual, RegrasVisuais, SituacaoMaos, VisaoNaMao};
use render::{CameraPose, Sangue, entidade_em_primeira_pessoa};
use world::quadro::QuadroMundo;

/// Bloco do save com as marcas de tiro e de sangue: só aparência, com versão própria ([`render::combate`]).
pub const BLOCO_MARCAS: &str = "marcas_na_tela";
/// Opção do jogador: quanto do gramado de folhas ver (`simples` = os tufos de antes, o padrão).
pub const OPCAO_VEGETACAO: &str = "vegetacao";
/// O que vale para quem nunca escolheu.
pub const VEGETACAO_PADRAO: &str = "Simples";
/// Opção do jogador: quanto sangue ver.
pub const OPCAO_SANGUE: &str = "sangue";
/// O que vale para quem nunca escolheu.
pub const SANGUE_PADRAO: &str = "Reduzido";
/// Opção do jogador: gotas, lama, areia e poeira ao pisar e bater (`Ligado` ou `Desligado`).
pub const OPCAO_RESPINGOS: &str = "respingos";
/// O que vale para quem nunca escolheu.
pub const RESPINGOS_PADRAO: &str = "Ligado";
/// Distância entre a câmera e os olhos até a qual as mãos aparecem, m (na passagem entre câmeras, não).
const PERTO_DOS_OLHOS: f32 = 0.35;

/// O que o jogador pede neste quadro.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PedidoCombate {
    /// Segura a mira.
    pub mirando: bool,
    /// Segura a corrida.
    pub correndo: bool,
    /// Sangue escolhido nas opções.
    pub sangue: Sangue,
    /// Respingos ligados nas opções.
    pub respingos: bool,
    /// Chamas escolhidas nas opções.
    pub chamas: render::ModoChamas,
    /// Gramado.
    pub vegetacao: render::Vegetacao,
}

/// Sangue pelo nome no menu. Sem escolha, ou com nome desconhecido, o padrão.
pub fn sangue_por_nome(n: Option<&str>) -> Sangue {
    match n.map(str::to_lowercase).as_deref() {
        Some("desligado") => Sangue::Desligado,
        Some("normal") => Sangue::Normal,
        _ => Sangue::Reduzido,
    }
}

/// Respingos pela escolha no menu. Sem escolha, ou com nome desconhecido, o padrão.
pub fn respingos_por_nome(n: Option<&str>) -> bool {
    match n.map(str::to_lowercase).as_deref() {
        Some("ligado") => true,
        Some("desligado") => false,
        _ => RESPINGOS_PADRAO == "Ligado",
    }
}

fn arma(a: &ArmaDef) -> ArmaVisual {
    ArmaVisual {
        // flecha e pedra também são `Projetil`: só bala tem pólvora
        fogo: a.tipo_dano == "bala" && !matches!(a.modo, ModoArma::CorpoACorpo { .. }),
        corpo_a_corpo: matches!(a.modo, ModoArma::CorpoACorpo { .. }),
        cadencia_s: a.cadencia_s,
        visao: a.visao_em_primeira_pessoa.as_ref().map(|v| VisaoNaMao {
            modelo: v.modelo.clone(),
            encaixe: v.encaixe,
            encaixe_mirando: v.encaixe_mirando,
            clipes: v.clipes.clone(),
            balanco: v.balanco,
            recuo: v.recuo,
            no_clarao: v.no_clarao.clone(),
            no_capsula: v.no_capsula.clone(),
        }),
    }
}

/// A aparência do combate nas regras da fase.
pub fn das_regras(r: &GameRules) -> RegrasVisuais {
    RegrasVisuais {
        armas: r.armas.iter().map(|a| (a.id.clone(), arma(a))).collect(),
        sangue: match r.sangue.modo {
            ModoSangue::Desligado => Sangue::Desligado,
            ModoSangue::Reduzido => Sangue::Reduzido,
            ModoSangue::Normal => Sangue::Normal,
        },
        cor_do_sangue: r.sangue.cor,
    }
}

/// Um evento da engine para a apresentação.
pub fn acontecimento(e: &EngineEvent) -> Acontecimento {
    Acontecimento {
        tipo: e.tipo.clone(),
        tempo_s: e.tempo_s,
        origem: e.origem.clone(),
        alvo: e.alvo.clone(),
        dados: e.dados.clone(),
    }
}

/// A situação de quem é visto por dentro, pelo quadro publicado.
pub fn situacao<'a>(q: &'a QuadroMundo, pose: &CameraPose, p: &PedidoCombate) -> SituacaoMaos<'a> {
    let vivo = |id: &&str| {
        q.entidade(id).is_some_and(|(_, s)| s.vivo)
            && q.olhos(id)
                .is_some_and(|(o, _)| o.distance(pose.position) < PERTO_DOS_OLHOS)
    };
    let combate = QuadroJogo::de(q).and_then(|j| j.combate.as_deref());
    let jogador = entidade_em_primeira_pessoa(q)
        .filter(vivo)
        .filter(|id| combate.is_some_and(|c| c.entidade == *id && c.vida > 0.0));
    SituacaoMaos {
        jogador,
        arma: combate.map_or("", |c| c.arma.as_str()),
        recarga: combate.and_then(|c| c.recarga),
        velocidade: jogador
            .and_then(|id| q.entidade(id))
            .map_or(glam::Vec3::ZERO, |(_, s)| s.velocidade),
        mirando: p.mirando,
        correndo: p.correndo,
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::opcoes::{Opcoes, arquivo_opcoes};

    #[test]
    fn sangue_do_menu() {
        assert_eq!(sangue_por_nome(None), Sangue::Reduzido);
        assert_eq!(sangue_por_nome(Some("Normal")), Sangue::Normal);
        assert_eq!(sangue_por_nome(Some("Desligado")), Sangue::Desligado);
    }

    /// O que aparece na tela: a escolha do jogador, até o teto do projeto.
    fn na_tela(o: &Opcoes, r: &GameRules) -> Sangue {
        sangue_por_nome(o.texto(OPCAO_SANGUE).as_deref()).min(das_regras(r).sangue)
    }

    #[test]
    fn sangue_comeca_reduzido_e_a_escolha_nao_se_perde() {
        let pasta = std::env::temp_dir().join(format!("evengia-sangue-{}", std::process::id()));
        std::fs::create_dir_all(&pasta).expect("pasta temporária");
        let arquivo = arquivo_opcoes(Some(&pasta)).expect("arquivo");
        let ler = || {
            let (o, aviso) = Opcoes::carregar(Some(&arquivo));
            assert_eq!(aviso, None);
            o
        };
        let livre = GameRules::default();
        // jogo novo, e jogo exportado na primeira vez: a pasta do jogador ainda não tem opções
        assert_eq!(na_tela(&Opcoes::carregar(None).0, &livre), Sangue::Reduzido);
        assert_eq!(na_tela(&ler(), &livre), Sangue::Reduzido);
        // opções gravadas antes de o sangue existir
        std::fs::write(
            &arquivo,
            r#"(version: 1, preferencias: {"legendas": false})"#,
        )
        .expect("grava");
        assert_eq!(na_tela(&ler(), &livre), Sangue::Reduzido);
        assert!(!ler().bool("legendas", true), "o resto do arquivo fica");
        // quem escolheu continua com a escolha, também depois de o jogo gravar de novo
        for (nome, s) in [
            ("Normal", Sangue::Normal),
            ("Desligado", Sangue::Desligado),
            ("Reduzido", Sangue::Reduzido),
        ] {
            let texto = format!(r#"(version: 1, preferencias: {{"sangue": "{nome}"}})"#);
            std::fs::write(&arquivo, texto).expect("grava");
            let o = ler();
            assert_eq!(na_tela(&o, &livre), s, "{nome}");
            o.salvar(&arquivo).expect("salva");
            assert_eq!(na_tela(&ler(), &livre), s, "{nome}, regravado");
        }
        // o projeto pode baixar o teto; nunca sobe a escolha
        let mut sem = GameRules::default();
        sem.sangue.modo = ModoSangue::Desligado;
        std::fs::write(
            &arquivo,
            r#"(version: 1, preferencias: {"sangue": "Normal"})"#,
        )
        .expect("grava");
        assert_eq!(na_tela(&ler(), &sem), Sangue::Desligado);
        let _ = std::fs::remove_dir_all(&pasta);
    }

    /// Todo modelo com o seletor oferece os três e deixa os três valerem; o projeto em branco tem o seletor.
    #[test]
    fn modelos_oferecem_os_tres_e_nenhum_e_barrado() {
        let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
        let mut projetos = vec![raiz.join("projeto")];
        let jogos = std::fs::read_dir(raiz.join("jogos")).expect("modelos");
        projetos.extend(jogos.flatten().map(|e| e.path()));
        let mut com_seletor = Vec::new();
        for p in &projetos {
            let nome = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let tela = std::fs::read_to_string(p.join("ui/opcoes.ui.ron")).unwrap_or_default();
            let Some(linha) = tela.lines().find(|l| l.contains("Opcao(\"sangue\")")) else {
                continue;
            };
            assert!(
                linha.contains(r#"opcoes: ["Reduzido", "Normal", "Desligado"]"#),
                "{nome}: {linha}"
            );
            for c in std::fs::read_dir(p.join("cenas")).expect("cenas").flatten() {
                let c = c.path();
                let texto = std::fs::read_to_string(&c).unwrap_or_default();
                let cena: world::Scene<GameRules> =
                    world::Scene::from_ron_str(&texto, &c.display().to_string()).expect("cena");
                assert_eq!(
                    das_regras(&cena.game).sangue,
                    Sangue::Normal,
                    "{}",
                    c.display()
                );
                assert_eq!(na_tela(&Opcoes::default(), &cena.game), Sangue::Reduzido);
            }
            com_seletor.push(nome);
        }
        for m in [
            "projeto",
            "acao-primeira-pessoa",
            "acao-terceira-pessoa",
            "aventura-sobrevivencia",
        ] {
            assert!(
                com_seletor.iter().any(|n| n == m),
                "{m} sem o seletor de sangue"
            );
        }
    }

    /// Quem nunca escolheu vê respingos; quem desligou continua sem. Todo modelo com menu de opções tem o seletor.
    #[test]
    fn respingos_ligados_por_padrao() {
        let na_tela = |o: &Opcoes| respingos_por_nome(o.texto(OPCAO_RESPINGOS).as_deref());
        assert!(respingos_por_nome(None));
        assert!(na_tela(&Opcoes::default()));
        let mut o = Opcoes::default();
        o.preferencias.insert(
            OPCAO_RESPINGOS.into(),
            world::Value::Text("Desligado".into()),
        );
        assert!(!na_tela(&o));
        let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
        let mut projetos = vec![raiz.join("projeto")];
        let jogos = std::fs::read_dir(raiz.join("jogos")).expect("modelos");
        projetos.extend(jogos.flatten().map(|e| e.path()));
        let mut telas = 0;
        for p in projetos {
            let Ok(tela) = std::fs::read_to_string(p.join("ui/opcoes.ui.ron")) else {
                continue;
            };
            let certo = r#"Opcao("respingos"), opcoes: ["Ligado", "Desligado"]"#;
            assert!(tela.contains(certo), "{}", p.display());
            telas += 1;
        }
        assert!(telas >= 6, "{telas} telas de opções");
    }

    #[test]
    fn so_arma_de_bala_tem_clarao() {
        let com = |modo, tipo: &str| {
            arma(&ArmaDef {
                modo,
                tipo_dano: tipo.into(),
                ..ArmaDef::default()
            })
        };
        let raio = ModoArma::Raio {
            alcance: 10.0,
            dispersao_graus: 0.0,
            chumbos: 1,
        };
        assert!(com(raio, "bala").fogo);
        let flecha = ModoArma::Projetil {
            projetil: "flecha".into(),
            dispersao_graus: 0.0,
            chumbos: 1,
        };
        assert!(!com(flecha, "corte").fogo);
    }
}
