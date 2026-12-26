//! Cena autoral de ida e volta: monta uma cena com todos os tipos de entidade, salva em RON,
//! valida, carrega e compara; depois mostra diagnósticos `arquivo:linha:coluna` de uma cena com
//! erros e a migração de uma cena no formato 0.
//!
//! `cargo run -p world --example cena_roundtrip`

use glam::{Quat, Vec2, Vec3};
use sim_core::{Aabb, Dim, Transform};
use std::collections::BTreeMap;
use world::scene::{ValidationContext, validate_scene_text};
use world::{
    Ambiente, CameraDef, CameraMode, EntityKind, LightDef, PrefabLibrary, Project, Region, Scene,
    SceneEntity, SceneReference, SourceDef, TemperatureCurve, Value,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Projeto temporário (para os caminhos relativos: prefab, asset, região).
    let base = std::env::temp_dir().join("evengia-exemplo-cena");
    let _ = std::fs::remove_dir_all(&base);
    let projeto = Project::create(&base, "Exemplo de cena")?;
    let raiz = projeto.raiz.clone();
    println!("projeto temporário: {}", raiz.display());

    // ---------------------------------------------------------------- cena com todos os tipos
    let mut cena: Scene = Scene::new("Vale do exemplo", Dim::D3);
    cena.seed = 42;
    cena.sim.bounds = Some(Aabb::new(
        Vec3::new(-30.0, -2.0, -30.0),
        Vec3::new(30.0, 30.0, 30.0),
    ));
    cena.ambiente = Ambiente::preset(world::scene::TipoClima::Tropical, -3.0);
    cena.ambiente.hora_inicial = 6.5;
    cena.variaveis.insert("chaves".into(), Value::Int(0));
    cena.variaveis.insert("reputacao".into(), Value::Float(0.5));

    let mut e = |x: SceneEntity| cena.entidades.push(x);
    e(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    )
    .named("Chão"));
    e(SceneEntity::new(
        "duna",
        EntityKind::Gerador {
            tipo: "bloco".into(),
            params: Value::map_from([
                ("material", Value::from("areia")),
                ("tamanho", Value::Vec3(Vec3::new(3.0, 1.0, 2.0))),
                ("raio", Value::from(0.1)),
            ]),
        },
    )
    .at(Vec3::new(6.0, 0.5, 0.0)));
    e(SceneEntity::new(
        "rocha",
        EntityKind::Sdf {
            forma: Value::map_from([
                ("tipo", Value::from("uniao")),
                (
                    "filhos",
                    Value::List(vec![
                        Value::map_from([
                            ("tipo", Value::from("esfera")),
                            ("raio", Value::from(0.8)),
                        ]),
                        Value::map_from([
                            ("tipo", Value::from("esfera")),
                            ("raio", Value::from(0.5)),
                            ("pos", Value::Vec3(Vec3::new(0.7, 0.2, 0.0))),
                        ]),
                    ]),
                ),
                ("rigido", Value::from(true)),
                ("raio_particula", Value::from(0.1)),
            ]),
            material: "pedra".into(),
        },
    )
    .at(Vec3::new(-3.0, 1.0, 4.0))
    .with_tags(&["cenario", "pesado"]));
    e(SceneEntity::new(
        "pedra_solta",
        EntityKind::Asset {
            caminho: "assets/pedra.asset.ron".into(),
            materiais: BTreeMap::from([("pedra".to_string(), "barro".to_string())]),
        },
    )
    .at(Vec3::new(0.0, 4.0, 0.0)));
    e(SceneEntity::new(
        "cacador",
        EntityKind::Corpo {
            def: Value::map_from([
                ("especie", Value::from("humano")),
                ("altura", Value::from(1.75)),
            ]),
            controlador: Some("jogador".into()),
        },
    )
    .at(Vec3::new(0.0, 0.0, 10.0)));
    let mut casa = SceneEntity::new(
        "casa1",
        EntityKind::Prefab {
            caminho: "prefabs/casa.prefab.ron".into(),
            params: BTreeMap::from([("material".into(), Value::from("pedra"))]),
            overrides: BTreeMap::new(),
        },
    )
    .with_transform(Transform {
        translation: Vec3::new(-10.0, 0.0, -6.0),
        rotation: Quat::from_rotation_y(0.4),
        scale: Vec3::ONE,
    });
    casa.nome = "Casa do ferreiro".into();
    e(casa);
    e(SceneEntity::new(
        "cam_principal",
        EntityKind::Camera(CameraDef::free("cam_principal", Vec3::new(0.0, 8.0, 24.0))),
    ));
    e(SceneEntity::new(
        "cam_orbita",
        EntityKind::Camera(CameraDef {
            id: "cam_orbita".into(),
            name: "Órbita na rocha".into(),
            mode: CameraMode::Orbit {
                center: world::OrbitCenter::Entity("rocha".into()),
                radius: 8.0,
                height: 3.0,
                speed_deg_s: 10.0,
            },
            fov_deg: 50.0,
            near: 0.1,
            far: 500.0,
        }),
    ));
    e(SceneEntity::new(
        "nuvem",
        EntityKind::Fonte(SourceDef::Nuvem {
            umidade: 0.9,
            altitude: 22.0,
            area: Vec2::new(8.0, 6.0),
            taxa: 12.0,
            deriva: true,
        }),
    ));
    e(SceneEntity::new(
        "olho_dagua",
        EntityKind::Fonte(SourceDef::Nascente {
            taxa: 0.3,
            material: "agua".into(),
            velocidade: Vec3::new(0.5, 0.0, 0.0),
        }),
    )
    .at(Vec3::new(12.0, 0.5, -4.0)));
    e(SceneEntity::new(
        "vento_vale",
        EntityKind::Fonte(SourceDef::Vento {
            direcao: Vec3::new(0.0, 0.0, 1.0),
            velocidade: 6.0,
            rajada: 2.0,
            area: Some(Vec3::new(10.0, 10.0, 10.0)),
        }),
    ));
    e(SceneEntity::new(
        "raio",
        EntityKind::Fonte(SourceDef::Ignicao {
            pos: Vec3::ZERO,
            temperatura: 600.0,
            raio: 0.5,
            instante: 30.0,
        }),
    )
    .at(Vec3::new(-3.0, 1.8, 4.0)));
    e(SceneEntity::new(
        "clima_local",
        EntityKind::Fonte(SourceDef::Temperatura {
            curva: TemperatureCurve {
                base: Some(24.0),
                por_hora: vec![(5.0, -6.0), (14.0, 7.0), (20.0, 0.0)],
                por_estacao: vec![],
            },
            area: None,
        }),
    ));
    e(SceneEntity::new(
        "trilha",
        EntityKind::PinturaMaterial {
            regiao: Region::Poligono {
                pontos: vec![
                    Vec2::new(-2.0, -2.0),
                    Vec2::new(2.0, -2.0),
                    Vec2::new(0.0, 3.0),
                ],
                y_min: -1.0,
                y_max: 2.0,
            },
            material: "lama".into(),
            apenas: Some("areia".into()),
        },
    )
    .at(Vec3::new(6.0, 0.0, 0.0)));
    e(SceneEntity::new(
        "inicio",
        EntityKind::Marcador {
            tipo: "spawn".into(),
            props: BTreeMap::from([("quem".into(), Value::from("jogador"))]),
        },
    )
    .at(Vec3::new(0.0, 0.0, 8.0)));
    e(SceneEntity::new(
        "sol",
        EntityKind::Luz(LightDef::default()),
    ));
    cena.camera_ativa = Some("cam_principal".into());
    cena.referencias.push(SceneReference {
        id: "vale_2d".into(),
        caminho: "cenas/inicial_2d.scene.ron".into(),
        transform: Transform::from_translation(Vec3::new(100.0, 0.0, 0.0)),
    });

    // ---------------------------------------------------------------- salvar, validar, carregar
    let arquivo = raiz.join("cenas/vale.scene.ron");
    cena.save(&arquivo)?;
    let texto = std::fs::read_to_string(&arquivo)?;
    println!(
        "\nsalvo cenas/vale.scene.ron: {} entidades, {} bytes, {} linhas; trecho:",
        cena.entidades.len(),
        texto.len(),
        texto.lines().count()
    );
    let ini = texto
        .lines()
        .position(|l| l.contains("entidades:"))
        .unwrap_or(0);
    for l in texto.lines().skip(ini).take(24) {
        println!("    {l}");
    }

    let (reg, _) = projeto.materials(None);
    let mut lib = PrefabLibrary::<()>::new(Some(&raiz));
    let mut ctx = ValidationContext::new("cenas/vale.scene.ron")
        .with_root(&raiz)
        .with_materials(&reg)
        .with_prefabs(&mut lib);
    let (lida, diags) = validate_scene_text::<()>(&texto, &mut ctx);
    let erros = diags.iter().filter(|d| d.is_error()).count();
    println!(
        "\nvalidação: {erros} erro(s), {} aviso(s)",
        diags.len() - erros
    );
    for d in &diags {
        println!("    {d}");
    }
    let lida = lida.ok_or("a cena salva não pôde ser lida")?;
    let carregada: Scene = Scene::load(&arquivo)?;
    println!("carregada == original: {}", carregada == cena);
    println!("validada  == original: {}", lida == cena);
    println!("hash da cena: {}", hex(&carregada.content_hash()?));
    if carregada != cena || erros > 0 {
        return Err("ida e volta falhou".into());
    }

    // ---------------------------------------------------------------- cena com erros
    let com_erros = r#"(
    version: 1,
    nome: "Cena quebrada",
    dim: D3,
    seed: 7,
    entidades: [
        (id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"})),
        (id: "casa", kind: Prefab(caminho: "prefabs/casa.prefab.ron", params: {"material": "ouro", "torres": 3})),
        (id: "chao", kind: Marcador(tipo: "spawn")),
        (id: "modelo", kind: Asset(caminho: "../fora/arvore.glb")),
        (id: "estatua", kind: Asset(caminho: "assets/estatua.glb")),
        (id: "cam", kind: Camera((id: "cam", name: "Câmera", mode: FixedLookAt(position: (0.0, 2.0, 5.0), target: "heroi"), fov_deg: 200.0, near: 0.05, far: 100.0))),
        (id: "chuva", kind: Fonte(Nuvem(umidade: 1.5, altitude: 20.0, area: (5.0, 5.0), taxa: 3.0))),
        (id: "pintura", kind: PinturaMaterial(regiao: Esfera(centro: (0.0, 0.0, 0.0), raio: 2.0), material: "marmore")),
    ],
    camera_ativa: Some("camera_que_nao_existe"),
)
"#;
    println!("\ncena com erros (cenas/quebrada.scene.ron):");
    let mut lib = PrefabLibrary::<()>::new(Some(&raiz));
    let mut ctx = ValidationContext::new("cenas/quebrada.scene.ron")
        .with_root(&raiz)
        .with_materials(&reg)
        .with_prefabs(&mut lib);
    for d in validate_scene_text::<()>(com_erros, &mut ctx).1 {
        println!("    {d}");
    }

    let sintaxe = "(\n    version: 1,\n    nome: \"Sem vírgula\"\n    dim: D3,\n    seed: 1,\n)\n";
    println!("\nRON inválido (cenas/sintaxe.scene.ron):");
    let mut ctx = ValidationContext::<()>::new("cenas/sintaxe.scene.ron");
    for d in validate_scene_text::<()>(sintaxe, &mut ctx).1 {
        println!("    {d}");
    }

    // ---------------------------------------------------------------- migração do formato 0
    let v0 = r#"(
    version: 0,
    name: "Protótipo",
    dim: D2,
    seed: 3,
    entities: [(id: "chao", kind: Gerador(tipo: "plano", params: {"material": "terra"}))],
    cameras: [(id: "lado", name: "Lado", mode: Side2D(target: "chao", half_height: 5.0, bounds: None), fov_deg: 60.0, near: 0.05, far: 100.0)],
    active_camera: Some("lado"),
)"#;
    let (migrada, avisos) =
        world::scene::migrate_scene_text::<()>(v0, "cenas/prototipo.scene.ron")?;
    println!("\nmigração do formato 0:");
    for a in &avisos {
        println!("    {a}");
    }
    println!(
        "    nome '{}', versão {}, {} entidades (a câmera virou entidade '{}'), câmera ativa {:?}",
        migrada.nome,
        migrada.version,
        migrada.entidades.len(),
        migrada.entidades[1].id,
        migrada.camera_ativa
    );

    std::fs::remove_dir_all(&base)?;
    Ok(())
}

fn hex(b: &[u8; 32]) -> String {
    b.iter().take(8).map(|x| format!("{x:02x}")).collect()
}
