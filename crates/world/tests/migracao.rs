//! Formato de cena 1 → 2: GLB e glTF voxelizados viram para -Z sem mudar no mundo.

mod comum;

use comum::Pasta;
use glam::{Quat, Vec3};
use std::f32::consts::PI;
use world::scene::migrate_scene_text;
use world::{EntityKind, PrefabDef, PrefabLibrary, Project, Scene, SceneEntity, resolve_scene};

const CENA: &str = r#"// comentário do topo
(
    version: 1, /* versão */
    nome: "Cena (com \"aspas\")",
    dim: D3,
    seed: 3,
    entidades: [
        // sem transformação
        (id: "a", kind: Asset(caminho: "assets/a.glb")),
        (
            id: "b",
            transform: (translation: (5.0, 0.8, 5.0)), // fica
            kind: Asset(caminho: "assets/B.GLTF"),
        ),
        (id: "c", transform: (rotation: (0.1, -0.2, 0.0, 0.97), scale: (1.0, 2.0, 1.0)), kind: Asset(caminho: "assets/c.glb")),
        (id: "d", transform: (rotation: (0.0, 0.0, 0.0, 1.0)), kind: Asset(caminho: "assets/d.asset.ron")),
        (id: "e", kind: Prefab(caminho: "p", overrides: {
            "modelo": (transform: Some((translation: (1.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0)))),
            "bloco": (transform: Some((translation: (2.0, 0.0, 0.0)))),
            "nomeada": (nome: Some("x")),
        })),
    ],
)
"#;

const PREFAB: &str = r#"(
    version: 1,
    nome: "P",
    params: {"arquivo": (tipo: Texto, padrao: "assets/p.glb")},
    entidades: [
        (id: "modelo", kind: Asset(caminho: "${arquivo}")), // parâmetro
        (id: "bloco", kind: Asset(caminho: "assets/x.asset.ron")),
        (id: "nomeada", kind: Asset(caminho: "assets/n.glb")),
    ],
)
"#;

fn giro(e: &SceneEntity) -> Quat {
    e.transform.rotation
}

fn iguais(a: Quat, b: Quat) -> bool {
    a.dot(b).abs() > 1.0 - 1e-5
}

fn meia(q: Quat) -> Quat {
    q * Quat::from_rotation_y(PI)
}

#[test]
fn gira_so_gltf_no_espaco_local() {
    let (c, avisos) = migrate_scene_text::<()>(CENA, "c.scene.ron").expect("migrar");
    assert_eq!(avisos.len(), 1);
    assert_eq!(c.version, world::SCENE_FORMAT_VERSION);
    let e = |id: &str| c.entity(id).expect("entidade");
    assert!(iguais(giro(e("a")), meia(Quat::IDENTITY)));
    assert!(iguais(giro(e("b")), meia(Quat::IDENTITY)));
    assert_eq!(e("b").transform.translation, Vec3::new(5.0, 0.8, 5.0));
    let antes = Quat::from_xyzw(0.1, -0.2, 0.0, 0.97);
    assert!(iguais(giro(e("c")).normalize(), meia(antes.normalize())));
    assert_eq!(e("c").transform.scale, Vec3::new(1.0, 2.0, 1.0));
    assert_eq!(giro(e("d")), Quat::IDENTITY);
}

#[test]
fn quem_ja_esta_no_formato_atual_nao_gira() {
    let c: Scene = Scene::from_ron_str(CENA, "c.scene.ron").expect("migrar");
    let texto = c.to_ron_string().expect("ron");
    let (outra, avisos) = migrate_scene_text::<()>(&texto, "c.scene.ron").expect("ler");
    assert!(avisos.is_empty());
    assert_eq!(outra, c);
}

/// Biblioteca com o prefab no formato 1 dentro de uma pasta.
fn projeto(nome: &str) -> Pasta {
    let p = Pasta::nova(nome);
    std::fs::create_dir_all(p.caminho().join("prefabs")).expect("pasta");
    std::fs::write(p.caminho().join("prefabs/p.prefab.ron"), PREFAB).expect("prefab");
    p
}

#[test]
fn prefab_e_sobrescritas_giram_conforme_o_tipo_da_entidade() {
    let def = PrefabDef::<()>::from_ron_str(PREFAB, "p.prefab.ron").expect("prefab");
    // o arquivo vem de parâmetro: fica marcada, sem girar
    assert_eq!(giro(&def.entidades[0]), Quat::IDENTITY);
    assert_eq!(def.entidades[0].tags, [world::scene::TAG_FRENTE_ANTIGA]);
    assert_eq!(giro(&def.entidades[1]), Quat::IDENTITY);

    let p = projeto("migra-prefab");
    let mut lib = PrefabLibrary::<()>::new(Some(p.caminho()));
    let mut c: Scene = Scene::from_ron_str(CENA, "c.scene.ron").expect("migrar");
    let conferir = |c: &Scene, lib: &mut PrefabLibrary| {
        let r = resolve_scene(c, lib).expect("resolver");
        let g = |id: &str| giro(r.entidades.iter().find(|e| e.id == id).expect("entidade"));
        // era a identidade no formato 1: uma meia volta, e não duas (a do prefab mais a daqui)
        assert!(iguais(g("e/modelo"), meia(Quat::IDENTITY)));
        assert!(iguais(g("e/bloco"), Quat::IDENTITY));
        assert!(iguais(g("e/nomeada"), meia(Quat::IDENTITY)));
    };
    conferir(&c, &mut lib);
    // convertida à mão da biblioteca dá no mesmo, sem marcas
    lib.converter_frentes(&mut c);
    let EntityKind::Prefab { overrides, .. } = &c.entity("e").expect("e").kind else {
        panic!("prefab");
    };
    assert!(overrides.values().all(|o| !o.frente_antiga));
    conferir(&c, &mut lib);
}

#[test]
fn migrar_o_projeto_preserva_o_resto_do_texto() {
    let p = Pasta::nova("migra-projeto");
    let raiz = p.caminho().join("jogo");
    let mut proj = Project::create(&raiz, "Jogo").expect("criar");
    assert!(
        proj.version_warnings().is_empty(),
        "projeto novo já nasce no formato atual: {:?}",
        proj.version_warnings()
    );
    let arquivo = raiz.join("cenas/velha.scene.ron");
    std::fs::write(&arquivo, CENA).expect("cena");
    let r = proj.migrate::<()>().expect("migrar");
    assert!(r.migrados.iter().any(|m| m == "cenas/velha.scene.ron"));
    let novo = std::fs::read_to_string(&arquivo).expect("ler");
    let mudadas: Vec<(&str, &str)> = CENA
        .lines()
        .zip(novo.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(CENA.lines().count(), novo.lines().count());
    assert_eq!(mudadas.len(), 6, "{mudadas:#?}");
    assert!(novo.contains("version: 2, /* versão */"));
    assert!(novo.contains(
        "transform: (rotation: (0.0, 1.0, 0.0, 0.0), translation: (5.0, 0.8, 5.0)), // fica"
    ));
    assert!(novo.contains("rotation: (0.0, 0.97, 0.1, 0.2), scale: (1.0, 2.0, 1.0)"));
    let copia = std::fs::read_to_string(raiz.join(&r.copias[0])).expect("cópia");
    assert_eq!(copia, CENA);
}

#[test]
fn arquivo_por_parametro_e_decidido_por_instancia() {
    let p = projeto("migra-parametro");
    let mut lib = PrefabLibrary::<()>::new(Some(p.caminho()));
    let c: Scene = Scene::from_ron_str(
        r#"(version: 1, nome: "x", dim: D3, seed: 1, entidades: [
            (id: "padrao", kind: Prefab(caminho: "p")),
            (id: "outro", kind: Prefab(caminho: "p", params: {"arquivo": "assets/q.asset.ron"})),
        ])"#,
        "x.scene.ron",
    )
    .expect("cena");
    let r = resolve_scene(&c, &mut lib).expect("resolver");
    let e = |id: &str| r.entidades.iter().find(|e| e.id == id).expect("entidade");
    assert!(iguais(giro(e("padrao/modelo")), meia(Quat::IDENTITY)));
    assert_eq!(giro(e("outro/modelo")), Quat::IDENTITY);
    assert!(e("padrao/modelo").tags.is_empty() && e("outro/modelo").tags.is_empty());
}

#[test]
fn projeto_recem_criado_nao_tem_nada_da_pessoa() {
    let raiz = std::env::temp_dir().join(format!("evengia-dela-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&raiz);
    let p = Project::create(&raiz, "Meu \"jogo\"").expect("criar");
    let dela = || Project::changed_since_creation(&raiz, &p.list_files());
    assert_eq!(dela(), Vec::<String>::new());

    let manifesto = raiz.join("projeto.evengia.ron");
    let t = std::fs::read_to_string(&manifesto).unwrap();
    std::fs::write(&manifesto, t.replace('\r', "").replace('\n', "\r\n")).unwrap();
    assert_eq!(dela(), Vec::<String>::new(), "fim de linha não conta");

    std::fs::write(
        &manifesto,
        t.replace("\"passos_por_segundo\": 60", "\"passos_por_segundo\": 30"),
    )
    .unwrap();
    std::fs::write(raiz.join("cenas/inicial.scene.ron"), "da pessoa").unwrap();
    std::fs::write(raiz.join("assets/barco.glb"), b"x").unwrap();
    let mut todos = p.list_files();
    todos.retain(|a| Project::changed_since_creation(&raiz, std::slice::from_ref(a)).len() == 1);
    assert_eq!(
        todos,
        [
            "assets/barco.glb",
            "cenas/inicial.scene.ron",
            "projeto.evengia.ron"
        ]
    );
    let _ = std::fs::remove_dir_all(&raiz);
}
