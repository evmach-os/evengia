//! Importa `assets/samples/cena.glb` (gere antes com `gerar_amostras`): malhas, materiais,
//! marcadores, skin, animações, partículas por material e o cache binário (2ª carga).
//!
//! `cargo run -p import --example importar_glb`

use import::{AssetDatabase, LoadOrigin, TriMesh, VoxelOptions, import_gltf, voxelize};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let sample =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples/cena.glb");
    if !sample.exists() {
        return Err("assets/samples/cena.glb não existe: rode `cargo run -p import --example gerar_amostras`".into());
    }
    let scene = import_gltf(&sample)?;
    println!("Nós ({}):", scene.nodes.len());
    for (i, n) in scene.nodes.iter().enumerate() {
        let parent = n
            .parent
            .map(|p| scene.nodes[p].name.as_str())
            .unwrap_or("-");
        let w = n.world.w_axis;
        println!(
            "  [{i}] {:<11} pai {:<8} mundo ({:5.2}, {:5.2}, {:5.2}){}",
            n.name,
            parent,
            w.x,
            w.y,
            w.z,
            if n.extras.is_empty() {
                String::new()
            } else {
                format!(" extras {:?}", n.extras)
            }
        );
    }
    println!("Malhas:");
    for m in &scene.meshes {
        let b = m.mesh.bounds();
        println!(
            "  {:<7} {} triângulos, materiais {:?}, fechada: {}, volume {:.4} m³, área {:.3} m², \
             caixa ({:.2},{:.2},{:.2})-({:.2},{:.2},{:.2}){}",
            m.name,
            m.mesh.triangle_count(),
            m.mesh.materials,
            m.mesh.boundary_edge_count() == 0,
            m.mesh.signed_volume().abs(),
            m.mesh.surface_area(),
            b.min.x,
            b.min.y,
            b.min.z,
            b.max.x,
            b.max.y,
            b.max.z,
            if m.skinned { " (skin)" } else { "" }
        );
    }
    println!("Materiais (sem `mb:`): {:?}", scene.materials);
    println!("Marcadores:");
    for mk in &scene.markers {
        let t = mk.transform.translation;
        println!(
            "  {:<10} tipo `{}` em ({:.1}, {:.1}, {:.1}) props {:?}",
            mk.name, mk.kind, t.x, t.y, t.z, mk.props
        );
    }
    for (i, sk) in scene.skins.iter().enumerate() {
        println!("Skin `{}`: {} juntas", sk.name, sk.joints.len());
        if let Some(def) = scene.skin_body_def(i) {
            for b in &def.bones {
                println!(
                    "  osso {:<10} pai {:<8} head ({:5.2},{:5.2},{:5.2}) tail ({:5.2},{:5.2},{:5.2}) massa {:.1} kg",
                    b.name,
                    b.parent.map(|p| def.bones[p].name.as_str()).unwrap_or("-"),
                    b.head.x,
                    b.head.y,
                    b.head.z,
                    b.tail.x,
                    b.tail.y,
                    b.tail.z,
                    b.mass
                );
            }
            println!(
                "  {} juntas; altura {:.2} m (origem entre os pés)",
                def.joints.len(),
                def.params.height
            );
        }
    }
    for a in &scene.animations {
        println!(
            "Animação `{}`: {:.2} s, {} trilha(s)",
            a.name,
            a.duration,
            a.tracks.len()
        );
        for t in &a.tracks {
            let rest = &scene.nodes[t.node_index].local;
            let mid = t.sample(a.duration * 0.25, rest);
            let (axis, angle) = mid.rotation.to_axis_angle();
            println!(
                "  nó `{}`: {} chaves de rotação; em t = {:.2} s gira {:.1}° em ({:.2}, {:.2}, {:.2})",
                t.node,
                t.rotation.as_ref().map(|c| c.keys.len()).unwrap_or(0),
                a.duration * 0.25,
                angle.to_degrees(),
                axis.x,
                axis.y,
                axis.z
            );
        }
    }

    // voxelização: fatia 2D e malha aberta (caixa sem a face de baixo: os raios em Y erram)
    let opts2d = VoxelOptions {
        plano_z: Some(0.0),
        ..VoxelOptions::default()
    };
    let flat = scene.to_particle_asset("cena_2d", &opts2d)?;
    println!(
        "Voxelização 2D (z = 0): {} partículas {:?}",
        flat.particle_count(),
        flat.material_counts()
    );
    if let Some(caixa) = scene.meshes.iter().find(|m| m.name == "Caixa") {
        let mut open = TriMesh::new();
        for t in 0..caixa.mesh.triangle_count() {
            let [a, b, c] = caixa.mesh.triangle(t);
            let normal = (b - a).cross(c - a);
            if normal.y < -0.9 * normal.length() {
                continue;
            }
            open.push_triangle(a, b, c, caixa.mesh.triangle_material(t));
        }
        let closed = voxelize(&caixa.mesh, "fechada", &VoxelOptions::default())?;
        let opened = voxelize(&open, "aberta", &VoxelOptions::default())?;
        let one_axis = voxelize(
            &open,
            "aberta_1_voto",
            &VoxelOptions {
                votos_minimos: 3,
                ..VoxelOptions::default()
            },
        )?;
        println!(
            "Caixa fechada: {} partículas; sem a base ({} arestas de borda): {} com votação 2 de 3, {} exigindo os 3 eixos",
            closed.particle_count(),
            open.boundary_edge_count(),
            opened.particle_count(),
            one_axis.particle_count()
        );
        let deepest = closed
            .particles
            .iter()
            .map(|p| p.depth)
            .fold(0.0f32, f32::max);
        println!("  profundidade máxima na caixa fechada: {deepest:.3} m (meia espessura 0,3 m)");
    }

    // banco de assets numa pasta de projeto temporária
    let proj = std::env::temp_dir().join(format!("evengia_glb_{}", std::process::id()));
    std::fs::create_dir_all(&proj)?;
    std::fs::copy(&sample, proj.join("cena.glb"))?;
    let db = AssetDatabase::open(&proj)?;
    db.clear_cache()?;
    let t0 = Instant::now();
    let first = db.load_info("cena.glb")?;
    let t_import = t0.elapsed();
    let a = &first.asset;
    println!(
        "1ª carga ({:?}): {:.1} ms → {} partículas, {} ligações, {} marcadores, {} corpo(s)",
        first.origin,
        t_import.as_secs_f64() * 1e3,
        a.particle_count(),
        a.link_count(),
        a.markers.len(),
        a.bodies.len()
    );
    for (m, n) in a.material_counts() {
        println!("  {m:<9} {n} partículas");
    }
    let cache_file = db.cache_path(&first.key);
    println!(
        "  cache: {} ({} bytes)",
        cache_file
            .strip_prefix(&proj)
            .unwrap_or(&cache_file)
            .display(),
        std::fs::metadata(&cache_file)?.len()
    );

    let db2 = AssetDatabase::open(&proj)?;
    let t1 = Instant::now();
    let second = db2.load_info("cena.glb")?;
    let t_cache = t1.elapsed();
    println!(
        "2ª carga ({:?}, banco novo): {:.1} ms; igual à 1ª: {}",
        second.origin,
        t_cache.as_secs_f64() * 1e3,
        second.asset == first.asset
    );
    let t2 = Instant::now();
    let third = db2.load_info("cena.glb")?;
    println!(
        "3ª carga ({:?}): {:.2} ms; mesmo Arc: {}",
        third.origin,
        t2.elapsed().as_secs_f64() * 1e3,
        std::sync::Arc::ptr_eq(&third.asset, &second.asset)
    );
    assert_eq!(first.origin, LoadOrigin::Importado);
    assert_eq!(second.origin, LoadOrigin::CacheDisco);
    std::fs::remove_dir_all(&proj)?;
    Ok(())
}
