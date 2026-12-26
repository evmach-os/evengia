//! Prefabs: casa de madeira e de pedra, ponte inteira e quebrada, herança viva (o original muda,
//! a instância acompanha exceto onde foi sobrescrita), prefab aninhado (mercado com armazém) e
//! regras de jogo do prefab instanciadas onde ele é colocado.
//!
//! `cargo run -p world --example prefab`

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{Dim, Transform};
use std::collections::BTreeMap;
use world::scene::EntityOverride;
use world::{
    EntityKind, PrefabLibrary, Project, Scene, SceneEntity, SceneGame, Value, World, WorldOptions,
};

/// Seção de jogo mínima para o exemplo (o tipo real vem do crate `game`): gatilhos que apontam
/// para entidades e disparam um evento.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Regras {
    #[serde(default)]
    gatilhos: Vec<Gatilho>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Gatilho {
    id: String,
    entidade: String,
    evento: String,
    centro: Vec3,
}

impl SceneGame for Regras {
    fn instantiate(&self, prefixo: &str, t: &Transform) -> Self {
        Regras {
            gatilhos: self
                .gatilhos
                .iter()
                .map(|g| Gatilho {
                    id: format!("{prefixo}/{}", g.id),
                    entidade: format!("{prefixo}/{}", g.entidade),
                    evento: g.evento.replace("${id}", prefixo),
                    centro: t.apply(g.centro),
                })
                .collect(),
        }
    }
    fn merge(&mut self, outro: Self) {
        self.gatilhos.extend(outro.gatilhos);
    }
    fn apply_op(&mut self, op: &serde_json::Value) -> Result<serde_json::Value, String> {
        let g: Gatilho = serde_json::from_value(op.clone()).map_err(|e| e.to_string())?;
        self.gatilhos.push(g.clone());
        Ok(serde_json::json!({ "remover": g.id }))
    }
    fn is_empty(&self) -> bool {
        self.gatilhos.is_empty()
    }
}

fn instancia(id: &str, caminho: &str, params: &[(&str, Value)], pos: Vec3) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Prefab {
            caminho: caminho.into(),
            params: params
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            overrides: BTreeMap::new(),
        },
    )
    .at(pos)
}

fn materiais(ents: &[SceneEntity]) -> String {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for e in ents {
        if let EntityKind::Sdf { material, .. } = &e.kind {
            *m.entry(material.clone()).or_default() += 1;
        }
    }
    m.iter()
        .map(|(k, v)| format!("{k}×{v}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn ids(ents: &[SceneEntity]) -> String {
    ents.iter()
        .map(|e| e.id.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let base = std::env::temp_dir().join("evengia-exemplo-prefab");
    let _ = std::fs::remove_dir_all(&base);
    let projeto = Project::create(&base, "Exemplo de prefabs")?;
    let raiz = projeto.raiz.clone();
    let mut lib = PrefabLibrary::<()>::new(Some(&raiz));
    println!("prefabs do projeto:");
    for (nome, _) in lib.list() {
        let def = lib.get(&nome)?.clone();
        println!(
            "  {nome:<18} {:<24} parâmetros: {}",
            def.nome,
            def.params
                .iter()
                .map(|(k, p)| format!("{k}={}", p.padrao.to_ron()))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }

    let mut cena: Scene = Scene::new("Vila", Dim::D3);
    cena.seed = 9;

    // ------------------------------------------------------------- casa de madeira × de pedra
    let madeira = instancia("casa_madeira", "casa", &[], Vec3::new(0.0, 0.0, 0.0));
    let pedra = instancia(
        "casa_pedra",
        "prefabs/casa.prefab.ron",
        &[
            ("material", Value::from("pedra")),
            ("com_chamine", Value::from(true)),
            ("andares", Value::from(2)),
        ],
        Vec3::new(12.0, 0.0, 0.0),
    );
    let em = lib.expand(&madeira, &cena)?;
    let ep = lib.expand(&pedra, &cena)?;
    println!(
        "\ncasa de madeira: {} entidades; SDF: {}",
        em.entidades.len(),
        materiais(&em.entidades)
    );
    println!(
        "casa de pedra:   {} entidades; SDF: {}",
        ep.entidades.len(),
        materiais(&ep.entidades)
    );
    let so_pedra: Vec<&str> = ep
        .entidades
        .iter()
        .filter(|e| {
            !em.entidades
                .iter()
                .any(|m| m.id.split('/').nth(1) == e.id.split('/').nth(1))
        })
        .map(|e| e.id.as_str())
        .collect();
    println!("  só na de pedra: {so_pedra:?}");
    let piso = &ep.entidades[0];
    println!(
        "  '{}' nome \"{}\" em {:?}",
        piso.id, piso.nome, piso.transform.translation
    );
    if let Some(cam) = ep.entidades.iter().find(|e| e.kind_name() == "camera")
        && let EntityKind::Camera(c) = &cam.kind
    {
        println!("  câmera do prefab: id '{}', modo {:?}", c.id, c.mode);
    }

    // ------------------------------------------------------------- ponte inteira × quebrada
    for (id, quebrada) in [("ponte_inteira", false), ("ponte_quebrada", true)] {
        let mut inst = instancia(
            id,
            "ponte",
            &[("quebrada", Value::from(quebrada))],
            Vec3::new(0.0, 0.0, 20.0),
        );
        inst.transform.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let ex = lib.expand(&inst, &cena)?;
        println!("\n{id}: {}", ids(&ex.entidades));
        let trav = ex
            .entidades
            .iter()
            .find(|e| e.id.ends_with("travessia"))
            .ok_or("sem travessia")?;
        println!(
            "  travessia: props {}",
            trav.get_property("kind.props")
                .map(|v| v.to_ron())
                .unwrap_or_default()
        );
    }
    for seed in [1, 2, 3, 4] {
        let inst = instancia(
            "p",
            "ponte",
            &[("quebrada", Value::from(true)), ("seed", Value::Int(seed))],
            Vec3::ZERO,
        );
        let ex = lib.expand(&inst, &cena)?;
        let d: Vec<&str> = ex
            .entidades
            .iter()
            .filter(|e| e.id.contains("destrocos"))
            .map(|e| e.id.as_str())
            .collect();
        println!("  seed {seed}: destroços {d:?}");
    }
    let erro = lib
        .expand(
            &instancia(
                "x",
                "ponte",
                &[("quebrada", Value::from("sim"))],
                Vec3::ZERO,
            ),
            &cena,
        )
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    println!("  parâmetro errado: {erro}");

    // ------------------------------------------------------------- herança viva
    let mut casa1 = instancia(
        "casa1",
        "prefabs/casa.prefab.ron",
        &[],
        Vec3::new(-15.0, 0.0, 0.0),
    );
    if let EntityKind::Prefab { overrides, .. } = &mut casa1.kind {
        overrides.insert(
            "porta".into(),
            EntityOverride {
                props: BTreeMap::from([("kind.props.trancada".into(), Value::Bool(true))]),
                ..Default::default()
            },
        );
        overrides.insert(
            "lampiao".into(),
            EntityOverride {
                removida: true,
                ..Default::default()
            },
        );
    }
    let antes = lib.expand(&casa1, &cena)?;
    let porta = |ents: &[SceneEntity]| {
        ents.iter()
            .find(|e| e.id == "casa1/porta")
            .and_then(|e| e.get_property("kind.props"))
            .map(|v| v.to_ron())
            .unwrap_or_default()
    };
    println!("\nherança viva — antes de mudar o original:");
    println!(
        "  porta: {}   (sobrescrito: trancada)",
        porta(&antes.entidades)
    );
    println!(
        "  lampiao presente: {} (removido na instância)",
        antes.entidades.iter().any(|e| e.id.ends_with("lampiao"))
    );
    println!("  entidades: {}", antes.entidades.len());

    // Muda o arquivo original: porta de ferro, telhado padrão de barro e uma varanda nova.
    let arq = raiz.join("prefabs/casa.prefab.ron");
    let mut texto = std::fs::read_to_string(&arq)?;
    texto = texto.replace(
        r#"kind: Marcador(tipo: "porta", props: {"material": "madeira", "trancada": false}),"#,
        r#"kind: Marcador(tipo: "porta", props: {"material": "ferro", "trancada": false}),"#,
    );
    texto = texto.replace(
        r#""material_telhado": (tipo: Texto, padrao: "madeira","#,
        r#""material_telhado": (tipo: Texto, padrao: "barro","#,
    );
    texto = texto.replace(
        "    entidades: [\n",
        "    entidades: [\n        (\n            id: \"varanda\",\n            transform: (translation: (0.0, 0.1, 3.0)),\n            kind: Sdf(forma: {\"tipo\": \"caixa\", \"meia\": (x: 2.0, y: 0.1, z: 1.0), \"raio_particula\": 0.1}, material: \"madeira\"),\n        ),\n",
    );
    std::fs::write(&arq, texto)?;
    let depois = lib.expand(&casa1, &cena)?;
    println!("depois de mudar o original:");
    println!(
        "  porta: {}   (material herdado, trancada mantida)",
        porta(&depois.entidades)
    );
    let telhado = depois
        .entidades
        .iter()
        .find(|e| e.id == "casa1/telhado")
        .ok_or("sem telhado")?;
    println!(
        "  telhado: material {} (novo padrão herdado)",
        telhado
            .get_property("kind.material")
            .map(|v| v.to_ron())
            .unwrap_or_default()
    );
    println!(
        "  varanda nova presente: {}",
        depois.entidades.iter().any(|e| e.id == "casa1/varanda")
    );
    println!("  entidades: {}", depois.entidades.len());

    // ------------------------------------------------------------- prefab aninhado no mundo
    let mut cena2: Scene = Scene::new("Mercado", Dim::D3);
    cena2.entidades.push(SceneEntity::new(
        "chao",
        EntityKind::Gerador {
            tipo: "plano".into(),
            params: Value::map_from([("material", "terra")]),
        },
    ));
    cena2.entidades.push(instancia(
        "mercado",
        "prefabs/mercado.prefab.ron",
        &[
            ("barracas", Value::Int(3)),
            ("material", Value::from("pedra")),
        ],
        Vec3::new(0.0, 0.0, -10.0),
    ));
    let mut w = World::from_scene(cena2, WorldOptions::for_project(&raiz))?;
    let m = w.entity("mercado").ok_or("sem mercado")?.clone();
    println!("\nmundo com mercado: filhos diretos {:?}", m.filhos);
    let arm = w.entity("mercado/armazem").ok_or("sem armazém")?.clone();
    println!(
        "  armazém (prefab casa aninhado): {} filhos, {} partículas, grupo {:?}",
        arm.filhos.len(),
        w.entity_particles("mercado/armazem").len(),
        arm.grupo
    );
    println!(
        "  varanda herdada também no aninhado: {}",
        w.entity("mercado/armazem/varanda").is_some()
    );
    let antes = w
        .entity_position("mercado/armazem/piso")
        .ok_or("sem piso")?;
    w.move_entity(
        "mercado",
        Transform::from_translation(Vec3::new(5.0, 0.0, -10.0)),
    )?;
    let depois = w
        .entity_position("mercado/armazem/piso")
        .ok_or("sem piso")?;
    println!("  mover o mercado +5 m em x leva o piso do armazém de {antes:.2} para {depois:.2}");

    // O original muda com o mundo rodando: só as instâncias afetadas são reconstruídas.
    let texto =
        std::fs::read_to_string(&arq)?.replace(r#""material": "ferro""#, r#""material": "bronze""#);
    std::fs::write(&arq, texto)?;
    w.step_n(5);
    let refeitas = w.refresh_prefabs()?;
    let porta = w
        .defs
        .get("mercado/armazem/porta")
        .and_then(|e| e.get_property("kind.props.material"))
        .map(|v| v.to_ron())
        .unwrap_or_default();
    println!(
        "  original editado com o mundo rodando: reconstruídas {refeitas:?}; porta do armazém agora {porta}"
    );

    // ------------------------------------------------------------- regras de jogo no prefab
    let mut lib_jogo = PrefabLibrary::<Regras>::new(Some(&raiz));
    let mut emb = world::PrefabDef::<Regras>::new("Emboscada");
    emb.entidades.push(SceneEntity::new(
        "toca",
        EntityKind::Marcador {
            tipo: "spawn".into(),
            props: BTreeMap::new(),
        },
    ));
    emb.game.gatilhos.push(Gatilho {
        id: "alerta".into(),
        entidade: "toca".into(),
        evento: "emboscada_${id}".into(),
        centro: Vec3::new(0.0, 0.0, 2.0),
    });
    lib_jogo.insert("emboscada", emb);
    let mut cena3: Scene<Regras> = Scene::new("Estrada", Dim::D3);
    for (id, x) in [("norte", 50.0), ("sul", -50.0)] {
        cena3.entidades.push(
            SceneEntity::new(
                id,
                EntityKind::Prefab {
                    caminho: "emboscada".into(),
                    params: BTreeMap::new(),
                    overrides: BTreeMap::new(),
                },
            )
            .at(Vec3::new(x, 0.0, 0.0)),
        );
    }
    let resolvida = world::resolve_scene(&cena3, &mut lib_jogo)?;
    println!("\nregras de jogo dos prefabs, instanciadas onde foram colocados:");
    for g in &resolvida.game.gatilhos {
        println!(
            "  gatilho '{}' → entidade '{}', evento '{}', centro {:?}",
            g.id, g.entidade, g.evento, g.centro
        );
    }

    std::fs::remove_dir_all(&base)?;
    Ok(())
}
