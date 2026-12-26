//! Escreve `assets/samples/cena.glb`, um GLB válido montado à mão (JSON + BIN):
//!
//! - malha `Caixa` (1 x 1 x 0,6 m) com material `mb:carvalho`;
//! - malha `Esfera` (raio 0,5 m) com material `mb:pedra`;
//! - nó marcador `PontoSpawn` com extras `{"tipo": "spawn", "jogador": 1}` e nó `Gatilho` com
//!   `{"evengia_tipo": "gatilho", "raio": 2}`;
//! - armação `quadril → joelho → tornozelo` com a malha `Perna` (`mb:carne`) ligada por skin;
//! - animações `Girar` (rotação da caixa em Y) e `Dobrar_joelho`.
//!
//! Depois relê o arquivo com o importador para conferir.
//!
//! `cargo run -p import --example gerar_amostras`

use glam::{Mat4, Quat, Vec3};
use import::import_gltf;
use serde_json::{Value, json};
use std::f32::consts::{FRAC_PI_2, PI};

/// Buffer binário com visões e acessores.
struct Builder {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Builder {
    fn align(&mut self) {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
    }

    fn view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        self.align();
        let offset = self.bin.len();
        self.bin.extend_from_slice(bytes);
        let mut v = json!({ "buffer": 0, "byteOffset": offset, "byteLength": bytes.len() });
        if let Some(t) = target {
            v["target"] = json!(t);
        }
        self.views.push(v);
        self.views.len() - 1
    }

    fn accessor(
        &mut self,
        view: usize,
        ctype: u32,
        count: usize,
        ty: &str,
        minmax: Option<(Vec<f32>, Vec<f32>)>,
    ) -> usize {
        let mut a =
            json!({ "bufferView": view, "componentType": ctype, "count": count, "type": ty });
        if let Some((mn, mx)) = minmax {
            a["min"] = json!(mn);
            a["max"] = json!(mx);
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    fn vec3s(&mut self, v: &[Vec3], target: Option<u32>, with_minmax: bool) -> usize {
        let bytes: Vec<u8> = v
            .iter()
            .flat_map(|p| p.to_array())
            .flat_map(f32::to_le_bytes)
            .collect();
        let view = self.view(&bytes, target);
        let mm = with_minmax.then(|| {
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for p in v {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
            (lo.to_array().to_vec(), hi.to_array().to_vec())
        });
        self.accessor(view, 5126, v.len(), "VEC3", mm)
    }

    fn indices(&mut self, idx: &[u16]) -> usize {
        let bytes: Vec<u8> = idx.iter().flat_map(|i| i.to_le_bytes()).collect();
        let view = self.view(&bytes, Some(34963));
        self.accessor(view, 5123, idx.len(), "SCALAR", None)
    }

    fn scalars(&mut self, v: &[f32]) -> usize {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let view = self.view(&bytes, None);
        let lo = v.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        self.accessor(view, 5126, v.len(), "SCALAR", Some((vec![lo], vec![hi])))
    }

    fn quats(&mut self, q: &[Quat]) -> usize {
        let bytes: Vec<u8> = q
            .iter()
            .flat_map(|r| r.to_array())
            .flat_map(f32::to_le_bytes)
            .collect();
        let view = self.view(&bytes, None);
        self.accessor(view, 5126, q.len(), "VEC4", None)
    }
}

/// Caixa com 4 vértices por face (normais por face).
fn box_mesh(half: Vec3) -> (Vec<Vec3>, Vec<Vec3>, Vec<u16>) {
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X),
    ];
    for (n, u, v) in faces {
        let base = pos.len() as u16;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pos.push((n + u * su + v * sv) * half);
            nrm.push(n);
        }
        // ordem anti-horária vista de fora (u × v = n)
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (pos, nrm, idx)
}

/// Esfera UV fechada (a costura reaproveita a primeira coluna; polos num vértice só).
fn sphere_mesh(r: f32, stacks: u16, slices: u16) -> (Vec<Vec3>, Vec<Vec3>, Vec<u16>) {
    let mut pos = vec![Vec3::Y * r];
    let mut nrm = vec![Vec3::Y];
    for i in 1..stacks {
        let th = PI * i as f32 / stacks as f32;
        for j in 0..slices {
            let ph = 2.0 * PI * j as f32 / slices as f32;
            let n = Vec3::new(th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin());
            pos.push(n * r);
            nrm.push(n);
        }
    }
    pos.push(Vec3::NEG_Y * r);
    nrm.push(Vec3::NEG_Y);
    let south = (pos.len() - 1) as u16;
    let ring = |i: u16, j: u16| 1 + (i - 1) * slices + j % slices;
    let mut idx = Vec::new();
    for j in 0..slices {
        idx.extend_from_slice(&[0, ring(1, j + 1), ring(1, j)]);
        idx.extend_from_slice(&[south, ring(stacks - 1, j), ring(stacks - 1, j + 1)]);
    }
    for i in 1..stacks - 1 {
        for j in 0..slices {
            let (a, b) = (ring(i, j), ring(i, j + 1));
            let (c, d) = (ring(i + 1, j), ring(i + 1, j + 1));
            idx.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    (pos, nrm, idx)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut b = Builder {
        bin: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };

    // caixa e esfera
    let (bp, bn, bi) = box_mesh(Vec3::new(0.5, 0.5, 0.3));
    let box_pos = b.vec3s(&bp, Some(34962), true);
    let box_nrm = b.vec3s(&bn, Some(34962), false);
    let box_idx = b.indices(&bi);
    let (sp, sn, si) = sphere_mesh(0.5, 16, 24);
    let sph_pos = b.vec3s(&sp, Some(34962), true);
    let sph_nrm = b.vec3s(&sn, Some(34962), false);
    let sph_idx = b.indices(&si);

    // perna com skin: anéis em y = 1,0 / 0,5 / 0,0 (x = 4)
    let rings = [1.0f32, 0.5, 0.0];
    let corners = [(-0.1f32, -0.1f32), (0.1, -0.1), (0.1, 0.1), (-0.1, 0.1)];
    let mut lp = Vec::new();
    let mut joints_u16: Vec<u8> = Vec::new();
    let mut weights: Vec<u8> = Vec::new();
    for (ri, y) in rings.iter().enumerate() {
        for (cx, cz) in corners {
            lp.push(Vec3::new(4.0 + cx, *y, cz));
            for j in [ri as u16, 0, 0, 0] {
                joints_u16.extend_from_slice(&j.to_le_bytes());
            }
            for w in [1.0f32, 0.0, 0.0, 0.0] {
                weights.extend_from_slice(&w.to_le_bytes());
            }
        }
    }
    let mut li: Vec<u16> = Vec::new();
    for r in 0..2u16 {
        for c in 0..4u16 {
            let a = r * 4 + c;
            let bb = r * 4 + (c + 1) % 4;
            let a2 = a + 4;
            let b2 = bb + 4;
            li.extend_from_slice(&[a, a2, bb, bb, a2, b2]);
        }
    }
    li.extend_from_slice(&[0, 1, 2, 0, 2, 3]); // topo
    li.extend_from_slice(&[8, 10, 9, 8, 11, 10]); // base
    let leg_pos = b.vec3s(&lp, Some(34962), true);
    let jv = b.view(&joints_u16, Some(34962));
    let leg_joints = b.accessor(jv, 5123, lp.len(), "VEC4", None);
    let wv = b.view(&weights, Some(34962));
    let leg_weights = b.accessor(wv, 5126, lp.len(), "VEC4", None);
    let leg_idx = b.indices(&li);

    // juntas: mundo = Armacao(4,0,0) · quadril(0,1,0; 180° em Z) · joelho(0,0,5) · tornozelo
    let flip = Quat::from_rotation_z(PI);
    let w_quadril = Mat4::from_translation(Vec3::new(4.0, 1.0, 0.0)) * Mat4::from_quat(flip);
    let w_joelho = w_quadril * Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
    let w_tornozelo = w_joelho * Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0));
    let ibm: Vec<u8> = [w_quadril, w_joelho, w_tornozelo]
        .iter()
        .flat_map(|m| m.inverse().to_cols_array())
        .flat_map(f32::to_le_bytes)
        .collect();
    let ibm_view = b.view(&ibm, None);
    let ibm_acc = b.accessor(ibm_view, 5126, 3, "MAT4", None);

    // animações
    let t_girar = b.scalars(&[0.0, 1.0, 2.0]);
    let r_girar = b.quats(&[
        Quat::IDENTITY,
        Quat::from_rotation_y(FRAC_PI_2),
        Quat::from_rotation_y(PI),
    ]);
    let t_dobrar = b.scalars(&[0.0, 0.5, 1.0]);
    let r_dobrar = b.quats(&[
        Quat::IDENTITY,
        Quat::from_rotation_x(60f32.to_radians()),
        Quat::IDENTITY,
    ]);

    let doc = json!({
        "asset": { "version": "2.0", "generator": "evengia gerar_amostras" },
        "scene": 0,
        "scenes": [{ "name": "Cena", "nodes": [0] }],
        "nodes": [
            { "name": "Mundo", "children": [1, 2, 3, 4, 5, 6] },
            { "name": "Caixa", "mesh": 0, "translation": [0.0, 0.5, 0.0] },
            { "name": "Esfera", "mesh": 1, "translation": [2.0, 0.5, 0.0] },
            { "name": "PontoSpawn", "translation": [-2.0, 0.0, 1.0],
              "extras": { "tipo": "spawn", "jogador": 1 } },
            { "name": "Gatilho", "translation": [0.0, 0.0, -3.0],
              "extras": { "evengia_tipo": "gatilho", "raio": 2 } },
            { "name": "Perna", "mesh": 2, "skin": 0 },
            { "name": "Armacao", "translation": [4.0, 0.0, 0.0], "children": [7] },
            { "name": "quadril", "translation": [0.0, 1.0, 0.0],
              "rotation": flip.to_array(), "children": [8] },
            { "name": "joelho", "translation": [0.0, 0.5, 0.0], "children": [9] },
            { "name": "tornozelo", "translation": [0.0, 0.5, 0.0] }
        ],
        "materials": [
            { "name": "mb:carvalho", "pbrMetallicRoughness":
                { "baseColorFactor": [0.55, 0.40, 0.24, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.8 } },
            { "name": "mb:pedra", "pbrMetallicRoughness":
                { "baseColorFactor": [0.5, 0.5, 0.52, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.9 } },
            { "name": "mb:carne", "pbrMetallicRoughness":
                { "baseColorFactor": [0.8, 0.45, 0.4, 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.6 } }
        ],
        "meshes": [
            { "name": "Caixa", "primitives": [{ "attributes": { "POSITION": box_pos, "NORMAL": box_nrm },
                "indices": box_idx, "material": 0 }] },
            { "name": "Esfera", "primitives": [{ "attributes": { "POSITION": sph_pos, "NORMAL": sph_nrm },
                "indices": sph_idx, "material": 1 }] },
            { "name": "Perna", "primitives": [{ "attributes": { "POSITION": leg_pos,
                "JOINTS_0": leg_joints, "WEIGHTS_0": leg_weights },
                "indices": leg_idx, "material": 2 }] }
        ],
        "skins": [{ "name": "Armacao", "joints": [7, 8, 9], "skeleton": 6,
                    "inverseBindMatrices": ibm_acc }],
        "animations": [
            { "name": "Girar",
              "samplers": [{ "input": t_girar, "output": r_girar, "interpolation": "LINEAR" }],
              "channels": [{ "sampler": 0, "target": { "node": 1, "path": "rotation" } }] },
            { "name": "Dobrar_joelho",
              "samplers": [{ "input": t_dobrar, "output": r_dobrar, "interpolation": "LINEAR" }],
              "channels": [{ "sampler": 0, "target": { "node": 8, "path": "rotation" } }] }
        ],
        "accessors": b.accessors,
        "bufferViews": b.views,
        "buffers": [{ "byteLength": b.bin.len() }]
    });

    // GLB: cabeçalho + chunk JSON (espaços) + chunk BIN (zeros), tudo alinhado em 4
    let mut json_bytes = serde_json::to_vec(&doc)?;
    while !json_bytes.len().is_multiple_of(4) {
        json_bytes.push(b' ');
    }
    let mut bin = b.bin;
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_bytes);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&bin);

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("cena.glb");
    std::fs::write(&path, &glb)?;
    println!("Escrito assets/samples/cena.glb ({} bytes)", glb.len());

    let scene = import_gltf(&path)?;
    println!(
        "Relido: {} nós, {} malhas ({} triângulos), materiais {:?}, {} marcadores, {} skin(s), {} animações",
        scene.nodes.len(),
        scene.meshes.len(),
        scene.triangle_count(),
        scene.materials,
        scene.markers.len(),
        scene.skins.len(),
        scene.animations.len()
    );
    Ok(())
}
