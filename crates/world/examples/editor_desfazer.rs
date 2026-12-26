//! Editor de cena: sequência de operações de autores diferentes (pessoa, Claude pelo MCP,
//! script, construção por IA), operações em JSON como chegam pela API, grupo num passo só,
//! desfazer e refazer, histórico e sinal de "sujo".
//!
//! `cargo run -p world --example editor_desfazer`

use glam::{Vec2, Vec3};
use sim_core::{Dim, Transform};
use world::{
    Author, CameraDef, CameraOp, EntityKind, Region, Scene, SceneEditor, SceneEntity, SceneOp,
    SourceDef, Value,
};

fn resumo(ed: &SceneEditor) -> String {
    let ids: Vec<String> = ed.scene().entidades.iter().map(|e| e.id.clone()).collect();
    format!(
        "[{}] câmera ativa {:?}, sujo: {}",
        ids.join(", "),
        ed.scene().camera_ativa,
        ed.is_dirty()
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut cena: Scene = Scene::new("Oficina", Dim::D3);
    cena.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    let mut ed = SceneEditor::new(cena);
    println!("início: {}", resumo(&ed));

    // Pessoa no editor: coloca uma rocha e a move.
    ed.apply(
        SceneOp::AdicionarEntidade {
            entidade: SceneEntity::new(
                "rocha",
                EntityKind::Sdf {
                    forma: Value::map_from([
                        ("tipo", Value::from("esfera")),
                        ("raio", Value::from(0.6)),
                    ]),
                    material: "pedra".into(),
                },
            )
            .at(Vec3::new(1.0, 0.6, 0.0)),
            indice: None,
        },
        Author::User,
    )?;
    ed.apply(
        SceneOp::Transformar {
            id: "rocha".into(),
            transform: Transform::from_translation(Vec3::new(3.0, 0.6, -2.0)),
        },
        Author::User,
    )?;

    // Claude pelo MCP: operações em JSON (o mesmo texto que viaja no ApplyOps da API).
    let json = [
        r#"{"PlacePrefab": {"prefab": "prefabs/casa.prefab.ron", "id": "casa1", "params": {"material": "pedra"}, "transform": {"translation": [-6, 0, -4]}}}"#,
        r#"{"DefinirPropriedade": {"id": "rocha", "caminho": "kind.forma.raio", "valor": 0.9}}"#,
        r#"{"Camera": {"Adicionar": {"camera": {"id": "cam1", "name": "Vista", "mode": {"Free": {"position": [0, 5, 15], "yaw": 0, "pitch": -10}}, "fov_deg": 60, "near": 0.05, "far": 1000}}}}"#,
        r#"{"Camera": {"Ativar": {"id": "cam1"}}}"#,
    ];
    for j in json {
        let op = SceneOp::from_json(j)?;
        let out = ed.apply(op, Author::Claude)?;
        println!("claude: {} → ids {:?}", out.descricao, out.ids);
    }
    println!(
        "raio da rocha agora: {}",
        ed.scene()
            .entity("rocha")
            .and_then(|e| e.get_property("kind.forma.raio"))
            .map(|v| v.to_string())
            .unwrap_or_default()
    );

    // Script: chuva e vento como fontes.
    ed.apply(
        SceneOp::Fonte {
            id: Some("nuvem".into()),
            fonte: SourceDef::Nuvem {
                umidade: 0.7,
                altitude: 20.0,
                area: Vec2::new(5.0, 5.0),
                taxa: 6.0,
                deriva: true,
            },
            transform: Transform::IDENTITY,
        },
        Author::Script,
    )?;

    // Construção por IA: três operações num passo só (grupo).
    ed.begin_group("Montar trilha com marcadores", Author::AiBuilder);
    ed.apply(
        SceneOp::PintarMaterial {
            id: Some("trilha".into()),
            regiao: Region::Caixa {
                min: Vec3::new(-1.0, -1.0, -8.0),
                max: Vec3::new(1.0, 1.0, 8.0),
            },
            material: "areia".into(),
            apenas: None,
            transform: Transform::IDENTITY,
        },
        Author::AiBuilder,
    )?;
    for (i, z) in [-6.0f32, 6.0].into_iter().enumerate() {
        ed.apply(
            SceneOp::AdicionarEntidade {
                entidade: SceneEntity::new(
                    &format!("marco_{}", i + 1),
                    EntityKind::Marcador {
                        tipo: "checkpoint".into(),
                        props: Default::default(),
                    },
                )
                .at(Vec3::new(0.0, 0.0, z)),
                indice: None,
            },
            Author::AiBuilder,
        )?;
    }
    ed.end_group();

    // Pessoa: renomeia o id da câmera (a câmera ativa acompanha) e salva.
    ed.apply(
        SceneOp::Renomear {
            id: "cam1".into(),
            nome: Some("Vista principal".into()),
            novo_id: Some("cam_principal".into()),
        },
        Author::User,
    )?;
    println!("\ndepois das edições: {}", resumo(&ed));
    let arquivo = std::env::temp_dir().join("evengia-exemplo-editor.scene.ron");
    ed.save(&arquivo)?;
    println!("salvo em {} → sujo: {}", arquivo.display(), ed.is_dirty());

    // Operação inválida não entra no histórico.
    let erro = ed
        .apply(
            SceneOp::Camera(CameraOp::Ativar {
                id: Some("rocha".into()),
            }),
            Author::User,
        )
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    println!("operação recusada: {erro}");

    // Desfazer 3 vezes (renomear, grupo da IA, nuvem do script) e refazer 1.
    println!();
    for _ in 0..3 {
        let out = ed.undo()?.ok_or("nada para desfazer")?;
        println!("desfeito: ids {:?} → {}", out.ids, resumo(&ed));
    }
    let out = ed.redo()?.ok_or("nada para refazer")?;
    println!("refeito:  ids {:?} → {}", out.ids, resumo(&ed));

    // Desfazer tudo volta à cena inicial.
    while ed.can_undo() {
        ed.undo()?;
    }
    println!("tudo desfeito: {}", resumo(&ed));
    while ed.can_redo() {
        ed.redo()?;
    }
    println!("tudo refeito:  {}", resumo(&ed));
    println!("igual ao salvo (sujo = {})", ed.is_dirty());

    // Uma edição nova depois de desfazer descarta o refazer.
    ed.undo()?;
    ed.apply(
        SceneOp::AdicionarEntidade {
            entidade: SceneEntity::new(
                "poste",
                EntityKind::Camera(CameraDef::free("poste", Vec3::Y * 3.0)),
            ),
            indice: Some(1),
        },
        Author::User,
    )?;
    println!("após nova edição: pode refazer = {}", ed.can_redo());

    println!("\nhistórico:");
    for h in &ed.history().entradas {
        println!(
            "  #{:<2} {:<10} {:<48} {}",
            h.indice,
            h.autor.as_str(),
            h.descricao,
            if h.desfeita { "(desfeita)" } else { "" }
        );
    }
    let _ = std::fs::remove_file(&arquivo);
    Ok(())
}
