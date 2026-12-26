//! Montador de GLB em memória, para testar o importador sem arquivos prontos.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// Pasta temporária apagada no fim do teste.
pub struct Pasta(pub PathBuf);

impl Pasta {
    pub fn nova() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "evengia-import-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }

    pub fn gravar(&self, rel: &str, bytes: &[u8]) {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
}

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Default)]
pub struct Glb {
    pub bin: Vec<u8>,
    pub vistas: Vec<Value>,
    pub acessores: Vec<Value>,
}

impl Glb {
    pub fn vista(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        self.vistas
            .push(json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() }));
        self.bin.extend_from_slice(bytes);
        self.vistas.len() - 1
    }

    pub fn acessor(&mut self, vista: usize, tipo: u32, n: usize, forma: &str) -> usize {
        self.acessores
            .push(json!({ "bufferView": vista, "componentType": tipo, "count": n, "type": forma }));
        self.acessores.len() - 1
    }

    pub fn reais(&mut self, v: &[f32], forma: &str) -> usize {
        let c = match forma {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            _ => 16,
        };
        let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let vista = self.vista(&b);
        let i = self.acessor(vista, 5126, v.len() / c, forma);
        // o glTF exige os limites em POSITION, e o crate `gltf` confere
        if forma == "VEC3" {
            let canto = |f: fn(f32, f32) -> f32, ini: f32| -> Vec<f32> {
                (0..3)
                    .map(|e| v.iter().skip(e).step_by(3).copied().fold(ini, f))
                    .collect()
            };
            self.acessores[i]["min"] = json!(canto(f32::min, f32::INFINITY));
            self.acessores[i]["max"] = json!(canto(f32::max, f32::NEG_INFINITY));
        }
        i
    }

    pub fn curtos(&mut self, v: &[u16], forma: &str) -> usize {
        let c = if forma == "VEC4" { 4 } else { 1 };
        let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let vista = self.vista(&b);
        self.acessor(vista, 5123, v.len() / c, forma)
    }

    /// Completa o documento com os dados e fecha o contêiner.
    pub fn fechar(self, mut doc: Value) -> Vec<u8> {
        doc["asset"] = json!({ "version": "2.0" });
        doc["accessors"] = json!(self.acessores);
        doc["bufferViews"] = json!(self.vistas);
        doc["buffers"] = json!([{ "byteLength": self.bin.len() }]);
        embalar(&doc, &self.bin)
    }
}

pub fn embalar(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let mut j = serde_json::to_vec(doc).unwrap();
    while !j.len().is_multiple_of(4) {
        j.push(b' ');
    }
    let mut b = bin.to_vec();
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
    let total = 12 + 8 + j.len() + 8 + b.len();
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((j.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(j);
    out.extend((b.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(b);
    out
}

/// PNG de 2 x 2: vermelho, verde, azul e branco.
pub fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_raw(
        2,
        2,
        vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ],
    )
    .unwrap();
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Quadrado de 1 m em pé, com textura, cores, pele de duas juntas (gravadas fora de ordem) e um clipe
/// linear e outro cúbico.
pub fn personagem() -> Vec<u8> {
    let mut g = Glb::default();
    let pos = g.reais(&[0., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 0.], "VEC3");
    let nor = g.reais(&[0., 0., 1.].repeat(4), "VEC3");
    let uv0 = g.reais(&[0., 1., 1., 1., 1., 0., 0., 0.], "VEC2");
    let uv1 = g.reais(&[0.5; 8], "VEC2");
    let cor = g.reais(&[1., 0.5, 0.25, 1.].repeat(4), "VEC4");
    // no arquivo: junta 0 = ponta (nó 2), junta 1 = raiz (nó 1)
    let juntas = g.curtos(&[1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0], "VEC4");
    let pesos = g.reais(
        &[
            2., 0., 0., 0., 2., 0., 0., 0., 3., 1., 0., 0., 3., 1., 0., 0.,
        ],
        "VEC4",
    );
    let ind = g.curtos(&[0, 1, 2, 0, 2, 3], "SCALAR");
    let mut inv = glam::Mat4::from_translation(glam::Vec3::NEG_Y)
        .to_cols_array()
        .to_vec();
    inv.extend(glam::Mat4::IDENTITY.to_cols_array());
    let inv = g.reais(&inv, "MAT4");
    let img = g.vista(&png());
    let t = g.reais(&[0., 1.], "SCALAR");
    let q = std::f32::consts::FRAC_1_SQRT_2;
    let giro = g.reais(&[0., 0., 0., 1., 0., 0., q, q], "VEC4");
    // entrada, valor, saída por chave
    let mut c = vec![0f32; 18];
    c[12] = 1.0;
    let cubica = g.reais(&c, "VEC3");
    g.fechar(json!({
        "scene": 0,
        "scenes": [{ "nodes": [0, 3] }],
        "nodes": [
            { "name": "Armacao", "children": [1] },
            { "name": "raiz", "children": [2] },
            { "name": "ponta", "translation": [0, 1, 0] },
            { "name": "Corpo", "mesh": 0, "skin": 0 }
        ],
        "skins": [{ "joints": [2, 1], "inverseBindMatrices": inv }],
        "images": [{ "name": "pintura", "bufferView": img, "mimeType": "image/png" }],
        "samplers": [{ "magFilter": 9728, "wrapS": 33071, "wrapT": 33071 }],
        "textures": [{ "source": 0, "sampler": 0 }],
        "materials": [{
            "name": "tinta",
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": 0 },
                "metallicRoughnessTexture": { "index": 0 },
                "metallicFactor": 0.25, "roughnessFactor": 0.75
            },
            "normalTexture": { "index": 0, "scale": 0.5 },
            "occlusionTexture": { "index": 0, "texCoord": 1, "strength": 0.4 },
            "emissiveTexture": { "index": 0, "extensions": {
                "KHR_texture_transform": { "scale": [2, 2], "offset": [0.5, 0] } } },
            "emissiveFactor": [1, 0.5, 0],
            "alphaMode": "MASK", "alphaCutoff": 0.3, "doubleSided": true,
            "extensions": { "KHR_materials_emissive_strength": { "emissiveStrength": 4 } }
        }],
        "meshes": [{ "name": "Corpo", "primitives": [{
            "attributes": { "POSITION": pos, "NORMAL": nor, "TEXCOORD_0": uv0, "TEXCOORD_1": uv1,
                "COLOR_0": cor, "JOINTS_0": juntas, "WEIGHTS_0": pesos },
            "indices": ind, "material": 0
        }] }],
        "animations": [
            { "name": "Armacao|andar",
              "samplers": [{ "input": t, "output": giro }],
              "channels": [{ "sampler": 0, "target": { "node": 2, "path": "rotation" } }] },
            { "name": "pular",
              "samplers": [{ "input": t, "output": cubica, "interpolation": "CUBICSPLINE" }],
              "channels": [{ "sampler": 0, "target": { "node": 1, "path": "translation" } }] }
        ]
    }))
}

/// Grade de `n` x `n` quadrados só com posições e índices de 32 bits.
pub fn grade(n: u32) -> Vec<u8> {
    let mut g = Glb::default();
    let mut p = Vec::new();
    let mut i = Vec::new();
    for z in 0..=n {
        for x in 0..=n {
            let (fx, fz) = (x as f32 / n as f32, z as f32 / n as f32);
            p.extend([fx, (fx * 6.0).sin() * 0.05, fz]);
        }
    }
    for z in 0..n {
        for x in 0..n {
            let a = z * (n + 1) + x;
            i.extend([a, a + n + 1, a + 1, a + 1, a + n + 1, a + n + 2]);
        }
    }
    let pos = g.reais(&p, "VEC3");
    let b: Vec<u8> = i.iter().flat_map(|x| x.to_le_bytes()).collect();
    let v = g.vista(&b);
    let ind = g.acessor(v, 5125, i.len(), "SCALAR");
    g.fechar(json!({
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": pos }, "indices": ind }] }]
    }))
}

/// Personagem de frente para +Z, como manda o glTF: corpo, nariz, armação deitada (como o Blender
/// grava), encaixe na mão direita, forma `sorrir`, luz na cabeça e um clipe que gira a cabeça 90° em X,
/// anda para a frente e sorri.
pub fn personagem_de_frente() -> Vec<u8> {
    use glam::{Mat4, Quat, Vec3};
    let mut g = Glb::default();
    let v = [
        Vec3::new(-0.2, 0.0, 0.0),
        Vec3::new(0.2, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.1),
        // cabeça, com o nariz por último
        Vec3::new(-0.1, 1.5, 0.0),
        Vec3::new(0.1, 1.5, 0.0),
        Vec3::new(0.0, 1.5, 0.3),
    ];
    let pos = g.reais(
        &v.iter().flat_map(|p| p.to_array()).collect::<Vec<_>>(),
        "VEC3",
    );
    let nor = g.reais(&[0., 0., 1.].repeat(6), "VEC3");
    let j = [1u16, 1, 1, 0, 0, 0];
    let juntas = g.curtos(
        &j.iter().flat_map(|j| [*j, 0, 0, 0]).collect::<Vec<_>>(),
        "VEC4",
    );
    let pesos = g.reais(&[1., 0., 0., 0.].repeat(6), "VEC4");
    let ind = g.curtos(&[0, 1, 2, 3, 4, 5], "SCALAR");
    let mut d = [0f32; 18];
    d[15..18].copy_from_slice(&[0.0, 0.05, 0.1]);
    let delta = g.reais(&d, "VEC3");
    let deitada = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let raiz = Mat4::from_quat(deitada);
    let cabeca = raiz * Mat4::from_translation(Vec3::Z);
    let inv: Vec<f32> = [cabeca, raiz]
        .iter()
        .flat_map(|m| m.inverse().to_cols_array())
        .collect();
    let inv = g.reais(&inv, "MAT4");
    let t = g.reais(&[0., 1.], "SCALAR");
    let q = std::f32::consts::FRAC_1_SQRT_2;
    let giro = g.reais(&[0., 0., 0., 1., q, 0., 0., q], "VEC4");
    // a frente do mundo (+Z) é -Y no espaço da armação deitada
    let avanco = g.reais(&[0., 0., 0., 0., -2., 0.], "VEC3");
    let sorriso = g.reais(&[0., 1.], "SCALAR");
    g.fechar(json!({
        "extensionsUsed": ["KHR_lights_punctual"],
        "extensions": { "KHR_lights_punctual": { "lights": [{ "name": "lanterna", "type": "spot",
            "color": [1, 0.5, 0], "intensity": 30, "range": 8,
            "spot": { "innerConeAngle": 0.2, "outerConeAngle": 0.4 } }] } },
        "nodes": [
            { "name": "Armacao", "rotation": deitada.to_array(), "children": [1] },
            { "name": "quadril", "children": [2] },
            { "name": "cabeca", "translation": [0, 0, 1], "children": [4] },
            { "name": "Corpo", "mesh": 0, "skin": 0 },
            // virada para a frente do personagem, no espaço da cabeça
            { "name": "lanterna", "rotation": [q, 0, 0, q],
              "extensions": { "KHR_lights_punctual": { "light": 0 } } },
            { "name": "mao_direita", "translation": [-0.5, 1, 0] }
        ],
        "skins": [{ "joints": [2, 1], "inverseBindMatrices": inv }],
        "meshes": [{ "name": "Corpo", "weights": [0], "extras": { "targetNames": ["sorrir"] },
            "primitives": [{ "attributes": { "POSITION": pos, "NORMAL": nor, "JOINTS_0": juntas,
                "WEIGHTS_0": pesos }, "indices": ind, "targets": [{ "POSITION": delta }] }] }],
        "animations": [{ "name": "andar",
            "samplers": [{ "input": t, "output": giro }, { "input": t, "output": avanco },
                { "input": t, "output": sorriso }],
            "channels": [
                { "sampler": 0, "target": { "node": 2, "path": "rotation" } },
                { "sampler": 1, "target": { "node": 1, "path": "translation" } },
                { "sampler": 2, "target": { "node": 3, "path": "weights" } }
            ] }]
    }))
}

/// Grava um modelo como GLB padrão (frente +Z), só com o nível mais fino.
pub fn escrever(modelo: &visual::Modelo) -> Vec<u8> {
    use visual::{TipoLuz, Valores};
    let mut m = modelo.clone();
    m.girar_frente();
    let mut g = Glb::default();
    let v3 = |v: &[glam::Vec3]| v.iter().flat_map(|p| p.to_array()).collect::<Vec<f32>>();
    let mut malhas = Vec::new();
    for malha in &m.malhas {
        let mut prims = Vec::new();
        for p in &malha.niveis[0].partes {
            let mut a = json!({
                "POSITION": g.reais(&v3(&p.posicoes), "VEC3"),
                "NORMAL": g.reais(&v3(&p.normais), "VEC3")
            });
            if !p.juntas.is_empty() {
                let j: Vec<u16> = p.juntas.iter().flatten().copied().collect();
                let w: Vec<f32> = p.pesos.iter().flat_map(|w| w.to_array()).collect();
                a["JOINTS_0"] = json!(g.curtos(&j, "VEC4"));
                a["WEIGHTS_0"] = json!(g.reais(&w, "VEC4"));
            }
            let i: Vec<u16> = p.indices.iter().map(|i| *i as u16).collect();
            let i = g.curtos(&i, "SCALAR");
            let mut alvos = Vec::new();
            for f in &p.formas {
                let mut pos = vec![glam::Vec3::ZERO; p.posicoes.len()];
                let mut nor = pos.clone();
                for (k, v) in f.vertices.iter().enumerate() {
                    pos[*v as usize] = f.posicoes[k];
                    nor[*v as usize] = f.normais[k];
                }
                alvos.push(json!({ "POSITION": g.reais(&v3(&pos), "VEC3"),
                    "NORMAL": g.reais(&v3(&nor), "VEC3") }));
            }
            prims.push(json!({ "attributes": a, "indices": i, "targets": alvos }));
        }
        let nomes: Vec<&str> = malha.formas.iter().map(|f| f.nome.as_str()).collect();
        malhas.push(json!({ "name": malha.nome, "primitives": prims,
            "extras": { "targetNames": nomes } }));
    }
    let mut nos = Vec::new();
    for (i, n) in m.nos.iter().enumerate() {
        let filhos: Vec<usize> = (0..m.nos.len())
            .filter(|f| m.nos[*f].pai == Some(i as u32))
            .collect();
        let mut j = json!({ "name": n.nome, "children": filhos,
            "translation": n.local.translation.to_array(),
            "rotation": n.local.rotation.to_array(), "scale": n.local.scale.to_array() });
        if let Some(x) = n.malha {
            j["mesh"] = json!(x);
        }
        if let Some(x) = n.esqueleto {
            j["skin"] = json!(x);
        }
        if let Some(x) = n.luz {
            j["extensions"] = json!({ "KHR_lights_punctual": { "light": x } });
        }
        nos.push(j);
    }
    let mut peles = Vec::new();
    for e in &m.esqueletos {
        let inv: Vec<f32> = e.inversas.iter().flat_map(|m| m.to_cols_array()).collect();
        peles.push(json!({ "joints": e.juntas, "inverseBindMatrices": g.reais(&inv, "MAT4") }));
    }
    let mut clipes = Vec::new();
    for c in &m.clipes {
        let (mut canais, mut curvas) = (Vec::new(), Vec::new());
        for k in &c.canais {
            let (caminho, saida) = match &k.valores {
                Valores::Translacao(v) => ("translation", g.reais(&v3(v), "VEC3")),
                Valores::Escala(v) => ("scale", g.reais(&v3(v), "VEC3")),
                Valores::Rotacao(v) => {
                    let v: Vec<f32> = v.iter().flat_map(|q| q.to_array()).collect();
                    ("rotation", g.reais(&v, "VEC4"))
                }
                Valores::Pesos { valores, .. } => ("weights", g.reais(valores, "SCALAR")),
            };
            canais.push(json!({ "sampler": curvas.len(),
                "target": { "node": k.no, "path": caminho } }));
            curvas.push(json!({ "input": g.reais(&k.tempos, "SCALAR"), "output": saida }));
        }
        clipes.push(json!({ "name": c.nome, "channels": canais, "samplers": curvas }));
    }
    let luzes: Vec<Value> = m
        .luzes
        .iter()
        .map(|l| {
            let mut j = json!({ "name": l.nome, "color": l.cor.to_array(),
                "intensity": l.intensidade, "range": l.alcance });
            match l.tipo {
                TipoLuz::Direcional => j["type"] = json!("directional"),
                TipoLuz::Ponto => j["type"] = json!("point"),
                TipoLuz::Holofote { interno, externo } => {
                    j["type"] = json!("spot");
                    j["spot"] = json!({ "innerConeAngle": interno, "outerConeAngle": externo });
                }
            }
            j
        })
        .collect();
    g.fechar(
        json!({ "nodes": nos, "meshes": malhas, "skins": peles, "animations": clipes,
        "extensions": { "KHR_lights_punctual": { "lights": luzes } } }),
    )
}

/// Objeto fechado e assimétrico nos três eixos: corpo de caixa e uma ponta para +Z e +X, num nó movido,
/// girado e escalado, com marcador, colisor, nível de detalhe e um nó fora da cena.
pub fn assimetrico() -> Vec<u8> {
    let mut g = Glb::default();
    let mut caixa = |lo: [f32; 3], hi: [f32; 3]| {
        let v: Vec<f32> = (0..8)
            .flat_map(|k| [0, 1, 2].map(|e| if k >> e & 1 == 1 { hi[e] } else { lo[e] }))
            .collect();
        let i = [
            0u16, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2,
            4, 6, 1, 3, 5, 3, 7, 5,
        ];
        let (p, i) = (g.reais(&v, "VEC3"), g.curtos(&i, "SCALAR"));
        json!({ "primitives": [{ "attributes": { "POSITION": p }, "indices": i }] })
    };
    let malhas = [
        caixa([-0.5, 0.0, -0.3], [0.5, 1.0, 0.3]),
        caixa([0.2, 0.6, 0.3], [0.4, 0.8, 0.9]),
        caixa([-5.0; 3], [5.0; 3]),
    ];
    let giro = glam::Quat::from_rotation_y(0.4);
    g.fechar(json!({
        "scene": 0,
        "scenes": [{ "nodes": [0, 5] }],
        "nodes": [
            { "name": "raiz", "translation": [1, 0.5, 2], "rotation": giro.to_array(),
              "scale": [1.5, 1, 2], "children": [1, 2, 3, 4] },
            { "name": "Corpo", "mesh": 0 },
            { "name": "Ponta", "mesh": 1 },
            { "name": "Corpo_col", "mesh": 2 },
            { "name": "Corpo_lod1", "mesh": 2 },
            { "name": "Saida", "translation": [0.3, 0.7, 4],
              "rotation": glam::Quat::from_rotation_x(0.5).to_array(), "extras": { "tipo": "spawn" } },
            { "name": "Perdido", "mesh": 2 }
        ],
        "meshes": malhas
    }))
}
