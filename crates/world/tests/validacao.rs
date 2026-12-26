//! Combinações inválidas de física acusadas na validação da cena.

use sim_core::Dim;
use world::scene::{
    FisicaDef, FormaColisor, JuntaModeloDef, ModeloDef, PersonagemDef, RigidosConfig, TipoCorpo,
    TipoJuntaDef, ValidationContext, VeiculoDef, validate_scene,
};
use world::{EntityKind, Scene, SceneEntity};

fn erros(m: ModeloDef, rigidos: Option<RigidosConfig>) -> Vec<String> {
    let mut c: Scene = Scene::new("v", Dim::D3);
    c.rigidos = rigidos;
    c.entidades
        .push(SceneEntity::new("m", EntityKind::Modelo(Box::new(m))));
    let texto = c.to_ron_string().expect("ron");
    validate_scene(&c, Some(&texto), &mut ValidationContext::new("v.scene.ron"))
        .into_iter()
        .filter(|d| d.is_error())
        .map(|d| d.codigo.clone())
        .collect()
}

fn caixa() -> ModeloDef {
    ModeloDef {
        caminho: "forma:caixa".into(),
        ..ModeloDef::default()
    }
}

fn com_fisica(f: FisicaDef) -> ModeloDef {
    ModeloDef {
        fisica: Some(f),
        ..caixa()
    }
}

#[test]
fn fisica_valida_passa() {
    let f = FisicaDef {
        tipo: TipoCorpo::Dinamico,
        massa: Some(2.0),
        ..FisicaDef::default()
    };
    assert_eq!(erros(com_fisica(f), None), Vec::<String>::new());
}

#[test]
fn cada_erro_e_acusado() {
    let malha = FisicaDef {
        tipo: TipoCorpo::Dinamico,
        forma: FormaColisor::Malha,
        ..FisicaDef::default()
    };
    assert_eq!(erros(com_fisica(malha), None), ["colisor"]);
    let massa = FisicaDef {
        massa: Some(0.0),
        ..FisicaDef::default()
    };
    assert_eq!(erros(com_fisica(massa), None), ["massa"]);
    let veiculo = ModeloDef {
        veiculo: Some(VeiculoDef::default()),
        ..caixa()
    };
    assert_eq!(erros(veiculo, None), ["veiculo"]);
    let gordo = ModeloDef {
        personagem: Some(PersonagemDef {
            altura: 1.0,
            raio: 0.6,
            ..PersonagemDef::default()
        }),
        ..caixa()
    };
    assert_eq!(erros(gordo, None), ["personagem"]);
    let solto = ModeloDef {
        juntas: vec![JuntaModeloDef {
            com: "ninguem".into(),
            tipo: TipoJuntaDef::Fixa,
            ancora: glam::Vec3::ZERO,
            colidem: false,
        }],
        ..caixa()
    };
    assert_eq!(erros(solto, None), ["junta"]);
    let r = RigidosConfig {
        distancia_suspensao: -1.0,
    };
    assert_eq!(erros(caixa(), Some(r)), ["rigidos"]);
}
