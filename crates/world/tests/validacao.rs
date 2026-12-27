//! Combinações inválidas de física acusadas na validação da cena.

use sim_core::Dim;
use world::scene::{
    FisicaDef, FormaColisor, JuntaModeloDef, ModeloDef, PersonagemDef, RigidosConfig, TipoCorpo,
    TipoJuntaDef, ValidationContext, VeiculoDef, validate_scene,
};
use world::{EntityKind, Scene, SceneEntity, Value};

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

/// Com `no_chao` a altura é a folga sobre o chão: a altura do mundo posta ali por engano é avisada.
#[test]
fn folga_grande_no_chao_e_avisada() {
    let avisa = |kind: EntityKind, y: f32, tags: &[&str]| {
        let mut c: Scene = Scene::new("v", Dim::D3);
        c.entidades.push(
            SceneEntity::new("m", kind)
                .at(glam::Vec3::new(0.0, y, 0.0))
                .with_tags(tags),
        );
        let texto = c.to_ron_string().expect("ron");
        validate_scene(&c, Some(&texto), &mut ValidationContext::new("v.scene.ron"))
            .iter()
            .filter(|d| d.codigo == "no-chao-alto")
            .count()
    };
    let avisos = |y: f32, tags: &[&str]| avisa(EntityKind::Modelo(Box::new(caixa())), y, tags);
    assert_eq!(avisos(61.9, &["no_chao"]), 1);
    assert_eq!(avisos(2.5, &["no_chao"]), 0);
    assert_eq!(avisos(61.9, &[]), 0);
    // o que tem raiz ou alicerce não flutua nem um palmo; a origem da rocha é o meio dela
    let gerador = |tipo: &str, y: f32| {
        let params = Value::Map(
            [(
                "tamanho".to_string(),
                Value::Vec3(glam::Vec3::new(1.0, 0.8, 1.0)),
            )]
            .into(),
        );
        let params = if tipo == "rocha" {
            params
        } else {
            Value::Map(Default::default())
        };
        let kind = EntityKind::Gerador {
            tipo: tipo.into(),
            params,
        };
        avisa(kind, y, &["no_chao"])
    };
    for (tipo, y, n) in [
        ("arvore", 0.0, 0),
        ("arvore", 0.85, 1),
        ("construcao", 0.3, 1),
        ("rocha", 0.5, 0),
        ("rocha", 0.9, 1),
    ] {
        assert_eq!(gerador(tipo, y), n, "{tipo} a {y} m");
    }
}

/// Gerador que o mundo recusaria só ao abrir a cena: o erro sai já no `validar`.
fn erros_do_gerador(tipo: &str, params: &[(&str, Value)]) -> Vec<String> {
    let mut c: Scene = Scene::new("g", Dim::D3);
    c.entidades.push(SceneEntity::new(
        "g",
        EntityKind::Gerador {
            tipo: tipo.into(),
            params: Value::Map(
                (params.iter())
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            ),
        },
    ));
    let texto = c.to_ron_string().expect("ron");
    validate_scene(&c, Some(&texto), &mut ValidationContext::new("g.scene.ron"))
        .into_iter()
        .filter(|d| d.is_error())
        .map(|d| format!("{}: {}", d.codigo, d.mensagem))
        .collect()
}

#[test]
fn coqueiro_so_vale_como_cenario() {
    let especie = |e: &str| [("especie", Value::from(e))];
    let e = erros_do_gerador("arvore", &especie("Coqueiro"));
    assert!(
        e.len() == 1 && e[0].starts_with("gerador-especie") && e[0].contains("arvore_cenario"),
        "{e:?}"
    );
    assert!(erros_do_gerador("arvore_cenario", &especie("Coqueiro")).is_empty());
    assert!(erros_do_gerador("arvore", &especie("Betula")).is_empty());
}

#[test]
fn mata_com_valor_impossivel_e_erro() {
    for (campo, valor) in [
        ("densidade", Value::Float(9000.0)),
        ("escala", Value::Text("x".into())),
    ] {
        let e = erros_do_gerador("mata", &[(campo, valor)]);
        assert!(e.len() == 1 && e[0].starts_with("gerador-mata"), "{e:?}");
    }
    assert!(erros_do_gerador("mata", &[("densidade", Value::Float(80.0))]).is_empty());
}

#[test]
fn agua_de_cenario_sem_forma_e_erro() {
    let e = erros_do_gerador("agua_cenario", &[]);
    assert!(e.len() == 1 && e[0].starts_with("gerador-forma"), "{e:?}");
    assert!(erros_do_gerador("agua_cenario", &[("raio", Value::Float(30.0))]).is_empty());
}
