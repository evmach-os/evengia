//! Utilidades dos exemplos de teste automático e construção assistida: pasta de saída, projeto
//! de exemplo (modelo do repositório + a fase de exemplo do `game`) e as variantes impossíveis
//! da fase.

#![allow(dead_code)]

use game::GameRules;
use sim_core::Vec3;
use std::path::{Path, PathBuf};
use world::{EntityKind, Project, Scene, SceneEntity, Value, ValueMap};

/// Pasta do build (`target/d-ai2`), três níveis acima do executável do exemplo.
pub fn pasta_saida() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent()?.parent()?.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/d-ai2"))
}

/// Raiz do repositório.
pub fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Cria (do zero) um projeto a partir do modelo `templates/projeto`.
pub fn projeto_do_modelo(dir: &Path, nome: &str) -> Result<Project, Box<dyn std::error::Error>> {
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(Project::create_from_template(
        dir,
        nome,
        &repo().join("templates/projeto"),
    )?)
}

/// Projeto com a fase de exemplo do `game` (`cenas/fase_vila.scene.ron` + o prefab do baú).
pub fn projeto_vila(dir: &Path) -> Result<Project, Box<dyn std::error::Error>> {
    let p = projeto_do_modelo(dir, "vila do portão")?;
    let dados = repo().join("crates/game/examples/dados");
    std::fs::copy(
        dados.join("fase_vila.scene.ron"),
        dir.join("cenas/fase_vila.scene.ron"),
    )?;
    std::fs::copy(
        dados.join("prefabs/bau.prefab.ron"),
        dir.join("prefabs/bau.prefab.ron"),
    )?;
    Ok(p)
}

/// Encurta o limite de tempo da derrota `tempo` (deixa o teste das variantes mais rápido).
fn limite_de_tempo(c: &mut Scene<GameRules>, s: u32) {
    for d in &mut c.game.derrota {
        if d.id == "tempo" {
            d.condicoes = vec![format!("time() > {s}")];
        }
    }
}

/// Lê uma cena do projeto.
pub fn ler_cena(dir: &Path, rel: &str) -> Result<Scene<GameRules>, Box<dyn std::error::Error>> {
    Ok(Scene::load(&dir.join(rel))?)
}

/// Variante "porta sem interação": a interação de abrir a porta some (nada conclui o objetivo
/// `abrir_porta`). O limite de tempo da fase cai para 60 s.
pub fn variante_porta_sem_interacao(dir: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let mut c = ler_cena(dir, "cenas/fase_vila.scene.ron")?;
    c.nome = "Vila do portão (porta sem interação)".into();
    c.game.interacoes.retain(|i| i.id != "abrir_porta");
    limite_de_tempo(&mut c, 60);
    let rel = "cenas/fase_porta_sem_interacao.scene.ron";
    c.save(&dir.join(rel))?;
    Ok(rel.into())
}

/// Variante "chave atrás de água funda": a chave fica numa ilha cercada por um fosso de 1,6 m
/// cheio de água (o chão plano vira um mapa de alturas com o fosso), e entrar na água funda
/// mata (gatilhos `agua_funda_*`). O limite de tempo da fase cai para 60 s.
pub fn variante_chave_na_ilha(dir: &Path) -> Result<String, Box<dyn std::error::Error>> {
    let mut c = ler_cena(dir, "cenas/fase_vila.scene.ron")?;
    c.nome = "Vila do portão (chave atrás de água funda)".into();
    limite_de_tempo(&mut c, 60);
    let ilha = Vec3::new(0.0, 0.0, -6.0);
    let (x0, z0, cel, n) = (-20.0f32, -30.0f32, 0.5f32, 81i64);
    let mut alturas = Vec::new();
    for k in 0..n {
        for i in 0..n {
            let x = x0 + i as f32 * cel;
            let z = z0 + k as f32 * cel;
            let d = (x - ilha.x).abs().max((z - ilha.z).abs());
            let h = if d > 1.6 && d < 3.4 { -1.6 } else { 0.0 };
            alturas.push(Value::Float(h));
        }
    }
    let mut p = ValueMap::new();
    p.insert("material".into(), Value::Text("terra".into()));
    p.insert("nx".into(), Value::Int(n));
    p.insert("nz".into(), Value::Int(n));
    p.insert("celula".into(), Value::Float(cel as f64));
    p.insert("alturas".into(), Value::List(alturas));
    let chao = c
        .entidades
        .iter_mut()
        .find(|e| e.id == "chao")
        .ok_or("a fase de exemplo não tem 'chao'")?;
    chao.kind = EntityKind::Gerador {
        tipo: "mapa_alturas".into(),
        params: Value::Map(p),
    };
    chao.transform.translation = Vec3::new(x0, 0.0, z0);
    let mut a = ValueMap::new();
    a.insert("tipo".into(), Value::Text("lago".into()));
    a.insert(
        "contorno".into(),
        Value::List(
            [(-3.6, -3.6), (3.6, -3.6), (3.6, 3.6), (-3.6, 3.6)]
                .iter()
                .map(|(x, z)| Value::Vec3(Vec3::new(*x, 0.0, *z)))
                .collect(),
        ),
    );
    a.insert("profundidade_max".into(), Value::Float(2.0));
    a.insert("espacamento".into(), Value::Float(0.45));
    a.insert("max_particulas".into(), Value::Int(4000));
    let idx = c.entity_index("chao").map_or(0, |i| i + 1);
    c.entidades.insert(
        idx,
        SceneEntity::new(
            "fosso",
            EntityKind::Gerador {
                tipo: "agua".into(),
                params: Value::Map(a),
            },
        )
        .named("Fosso da ilha")
        .at(Vec3::new(ilha.x, -0.1, ilha.z)),
    );
    let lados = [
        (
            "agua_funda_norte",
            Vec3::new(0.0, 0.0, -2.5),
            Vec3::new(3.3, 2.0, 0.85),
        ),
        (
            "agua_funda_sul",
            Vec3::new(0.0, 0.0, 2.5),
            Vec3::new(3.3, 2.0, 0.85),
        ),
        (
            "agua_funda_oeste",
            Vec3::new(-2.5, 0.0, 0.0),
            Vec3::new(0.85, 2.0, 1.65),
        ),
        (
            "agua_funda_leste",
            Vec3::new(2.5, 0.0, 0.0),
            Vec3::new(0.85, 2.0, 1.65),
        ),
    ];
    for (id, d, meia) in lados {
        let mut g = game::Gatilho::new(id, game::Volume::caixa(ilha + d, meia));
        g.nome = "Água funda".into();
        g.ao_entrar = vec![
            game::Effect::Falar {
                falante: "@ator".into(),
                texto: "Água funda!".into(),
                ouvinte: String::new(),
                duracao_s: 0.8,
                audio: None,
            },
            game::Effect::Matar {
                entidade: "@ator".into(),
            },
        ];
        c.game.gatilhos.push(g);
    }
    let rel = "cenas/fase_chave_na_ilha.scene.ron";
    c.save(&dir.join(rel))?;
    Ok(rel.into())
}
