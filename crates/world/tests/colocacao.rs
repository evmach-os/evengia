//! Personagem que nasce dentro de sólido ou no ar, e rota que passa por dentro de construção, viram
//! aviso na validação do projeto.

use glam::Vec3;
use materials::MaterialRegistry;
use sim_core::{Dim, Transform};
use std::collections::BTreeMap;
use world::prefab::PrefabLibrary;
use world::scene::colocacao::{Arredores, conferir_personagens};
use world::scene::{ModeloDef, PersonagemDef, SceneGame};
use world::{EntityKind, Scene, SceneEntity, Value};

fn gerador(id: &str, tipo: &str, params: &[(&str, Value)]) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: tipo.into(),
            params: Value::Map(
                params
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect::<BTreeMap<_, _>>(),
            ),
        },
    )
}

fn personagem(id: &str, em: Vec3) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Modelo(Box::new(ModeloDef {
            caminho: "forma:capsula".into(),
            personagem: Some(PersonagemDef::default()),
            ..ModeloDef::default()
        })),
    )
    .at(em)
}

fn cena(outros: Vec<SceneEntity>) -> Scene {
    let mut c: Scene = Scene::new("colocacao", Dim::D3);
    c.entidades = vec![gerador("chao", "plano", &[("material", "terra".into())])];
    c.entidades.push(gerador(
        "casa",
        "construcao",
        &[
            ("montagem", "casa".into()),
            ("material", "madeira".into()),
            ("comprimento", Value::Float(4.4)),
            ("largura", Value::Float(4.0)),
            ("altura", Value::Float(2.6)),
        ],
    ));
    c.entidades.extend(outros);
    c
}

fn codigos<G: SceneGame>(c: &Scene<G>) -> Vec<String> {
    conferir_personagens(
        c,
        None,
        "c.scene.ron",
        None,
        &MaterialRegistry::builtin(),
        &mut PrefabLibrary::new(None),
    )
    .into_iter()
    .map(|d| format!("{}: {}", d.codigo, d.mensagem))
    .collect()
}

/// Ponto no meio de uma parede da casa, na altura do peito, e um no meio do cômodo.
fn parede_e_sala() -> (Vec3, Vec3) {
    let c = cena(Vec::new());
    let a = Arredores::novo(
        &c,
        &mut PrefabLibrary::new(None),
        &[Vec3::ZERO],
        None,
        &MaterialRegistry::builtin(),
    )
    .expect("arredores");
    let p = PersonagemDef::default();
    let sala = Vec3::Y * a.apoio(Vec3::Y * 0.6, &[]).expect("piso");
    let parede = (0..60)
        .map(|k| sala + Vec3::X * 0.05 * k as f32)
        .find(|q| a.dentro_de(*q, &p).as_deref() == Some("casa"))
        .expect("a parede no caminho para fora");
    (parede, sala)
}

#[test]
fn dentro_da_parede_avisa_e_no_comodo_ou_fora_nao() {
    let (parede, sala) = parede_e_sala();
    assert!(parede.x > 1.0, "parede em {parede}, longe do meio da sala");
    let v = codigos(&cena(vec![personagem("p", parede)]));
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].contains("'p'") && v[0].contains("'casa'"), "{v:?}");
    let v = codigos(&cena(vec![
        personagem("morador", sala),
        personagem("fora", Vec3::new(8.0, 0.0, 0.0)),
    ]));
    assert!(v.is_empty(), "{v:?}");
}

#[test]
fn altura_do_mundo_com_no_chao_avisa_queda() {
    // o engano do mundo aberto: a altura do terreno somada duas vezes
    let alto = personagem("aldeao", Vec3::new(9.0, 62.0, 0.0)).with_tags(&["no_chao"]);
    let v = codigos(&cena(vec![alto]));
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].starts_with("personagem-no-ar"), "{v:?}");
    assert!(v[0].contains("folga sobre o chão"), "{v:?}");
    let rente = personagem("aldeao", Vec3::new(9.0, 0.0, 0.0)).with_tags(&["no_chao"]);
    assert!(codigos(&cena(vec![rente])).is_empty());
}

/// Seção de jogo só com uma rota.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Regras(Vec<Vec3>);

impl SceneGame for Regras {
    fn instantiate(&self, _: &str, _: &Transform) -> Self {
        self.clone()
    }
    fn merge(&mut self, outro: Self) {
        self.0.extend(outro.0);
    }
    fn apply_op(&mut self, _: &serde_json::Value) -> Result<serde_json::Value, String> {
        Err("sem operações".into())
    }
    fn rotas(&self) -> Vec<world::scene::Rota> {
        vec![world::scene::Rota {
            id: "ronda".into(),
            entidade: None,
            pontos: self.0.clone(),
        }]
    }
}

#[test]
fn ponto_de_rota_na_parede_avisa_qual_e() {
    let (parede, _) = parede_e_sala();
    let base = cena(Vec::new());
    let mut c: Scene<Regras> = Scene::new("rota", Dim::D3);
    c.entidades = base.entidades;
    // a altura da rota é aproximada: um ponto livre um pouco acima do chão não é engano
    c.game = Regras(vec![Vec3::new(7.0, 1.2, 0.0), parede]);
    let v = codigos(&c);
    assert_eq!(v.len(), 1, "{v:?}");
    assert!(v[0].contains("ponto 2 da rota 'ronda'"), "{v:?}");
}
