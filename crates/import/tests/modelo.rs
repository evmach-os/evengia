//! Importação de modelos visuais: GLB montado em código, cache, recarga e arquivos defeituosos.

mod comum;

use comum::{
    Glb, Pasta, assimetrico, embalar, escrever, grade, personagem, personagem_de_frente, png,
};
use glam::{Vec2, Vec3, Vec4};
use import::modelo::{self, importar_glb};
use import::{AssetChanged, BancoModelos, ChangeKind, ImportError, LoadOrigin};
use serde_json::json;
use std::sync::Arc;
use visual::{ArquivoVisual, ModoAlfa, PoseLocal, Valores, amostrar_clipe, matrizes_de_pele};

fn ler(bytes: &[u8]) -> (visual::Modelo, Vec<String>) {
    importar_glb(bytes, "teste.glb", None, None).unwrap()
}

#[test]
fn personagem_completo() {
    let (m, avisos) = ler(&personagem());
    assert!(avisos.is_empty(), "{avisos:?}");
    m.validar().unwrap();
    assert_eq!(m.nome, "teste");
    let nomes: Vec<&str> = m.nos.iter().map(|n| n.nome.as_str()).collect();
    assert_eq!(nomes, ["Armacao", "raiz", "ponta", "Corpo"]);

    let mat = &m.materiais[0];
    assert_eq!(mat.nome, "tinta");
    assert_eq!((mat.metalico, mat.rugosidade), (0.25, 0.75));
    assert_eq!(mat.emissivo, Vec3::new(4.0, 2.0, 0.0));
    assert_eq!((mat.forca_normal, mat.forca_oclusao), (0.5, 0.4));
    assert_eq!((mat.alfa, mat.limiar_alfa), (ModoAlfa::Recorte, 0.3));
    assert_eq!(mat.dois_lados, visual::Lados::Sim);
    // a mesma imagem é cor (sRGB) e dado (linear): duas texturas, divididas entre os usos
    assert_eq!(m.texturas.len(), 2);
    assert_eq!(mat.tex_cor, mat.tex_emissivo);
    assert_eq!(mat.tex_normal, mat.tex_metal_rug);
    let t = &m.texturas[mat.tex_cor.unwrap() as usize];
    assert!(t.srgb && t.pixelada && !t.repetir);
    assert_eq!(&t.rgba[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);

    let p = &m.malhas[0].niveis[0].partes[0];
    assert_eq!(p.posicoes.len(), 4);
    assert_eq!(p.cores[0], Vec4::new(1.0, 0.5, 0.25, 1.0));
    assert_eq!(p.tangentes.len(), 4);
    assert!(!m.malhas[0].fechada);
    // três canais: UV 0, UV 1 e UV 0 transformada
    assert_eq!((mat.canais_uv.cor, mat.canais_uv.normal), (0, 0));
    assert_eq!((mat.canais_uv.oclusao, mat.canais_uv.emissivo), (1, 2));
    assert_eq!(p.canal_uv(1)[0], Vec2::splat(0.5));
    for (a, b) in p.uvs.iter().zip(p.canal_uv(2)) {
        assert!(b.abs_diff_eq(*a * 2.0 + Vec2::new(0.5, 0.0), 1e-6));
    }
}

#[test]
fn pele_em_ordem_de_hierarquia() {
    let (m, _) = ler(&personagem());
    let e = &m.esqueletos[0];
    let nomes: Vec<&str> = e
        .juntas
        .iter()
        .map(|j| m.nos[*j as usize].nome.as_str())
        .collect();
    assert_eq!(nomes, ["raiz", "ponta"]);
    let p = &m.malhas[0].niveis[0].partes[0];
    for (i, v) in p.posicoes.iter().enumerate() {
        assert!((p.pesos[i].element_sum() - 1.0).abs() < 1e-6);
        // embaixo segue só a raiz; em cima, 3/4 a ponta
        if v.y == 0.0 {
            assert_eq!((p.juntas[i][0], p.pesos[i].x), (0, 1.0));
        } else {
            assert_eq!((p.juntas[i][0], p.pesos[i].x), (1, 0.75));
        }
    }
    // em repouso a pele não mexe na malha
    for mat in matrizes_de_pele(&m, 0, &PoseLocal::repouso(&m)) {
        assert!(mat.abs_diff_eq(glam::Mat4::IDENTITY, 1e-6));
    }
    // meia volta em Y: o que ia de 0 a 1 em X vai de -1 a 0
    assert!(m.limites.min.abs_diff_eq(Vec3::NEG_X, 1e-6));
    assert!(m.limites.max.abs_diff_eq(Vec3::Y, 1e-6));
}

#[test]
fn clipes_linear_e_cubico() {
    let (m, _) = ler(&personagem());
    // o prefixo da armação sai do nome
    let andar = &m.clipes[m.clipe("andar").unwrap()];
    assert_eq!(andar.duracao, 1.0);
    let mut pose = PoseLocal::repouso(&m);
    amostrar_clipe(andar, 0.5, false, &mut pose);
    let (_, angulo) = pose.nos[m.no("ponta").unwrap()].rotation.to_axis_angle();
    assert!((angulo - std::f32::consts::FRAC_PI_4).abs() < 1e-3);

    let pular = &m.clipes[m.clipe("PULAR").unwrap()];
    let Valores::Translacao(v) = &pular.canais[0].valores else {
        panic!("esperava translação");
    };
    assert_eq!(v.len(), 61);
    let mut pose = PoseLocal::repouso(&m);
    amostrar_clipe(pular, 0.25, false, &mut pose);
    let x = pose.nos[m.no("raiz").unwrap()].translation.x;
    assert!((x + 0.156_25).abs() < 1e-3, "{x}");
}

#[test]
fn normais_calculadas_e_niveis() {
    let (m, _) = ler(&grade(60));
    let malha = &m.malhas[0];
    assert!(malha.niveis.len() >= 2, "{} níveis", malha.niveis.len());
    let n: Vec<usize> = malha
        .niveis
        .iter()
        .map(|n| n.partes[0].indices.len())
        .collect();
    assert!(n.windows(2).all(|w| w[1] < w[0]), "{n:?}");
    assert!(
        malha
            .niveis
            .windows(2)
            .all(|w| w[1].tela_min < w[0].tela_min)
    );
    assert_eq!(malha.niveis.last().unwrap().tela_min, 0.0);
    let p = &malha.niveis[0].partes[0];
    // superfície lisa: os vértices continuam divididos entre os triângulos
    assert_eq!(p.posicoes.len(), 61 * 61);
    assert!(p.normais.iter().all(|n| n.y > 0.8 && n.is_normalized()));
}

#[test]
fn formas_prontas() {
    let p = Pasta::nova();
    for nome in modelo::FORMAS {
        let m = modelo::carregar(&p.0, &format!("forma:{nome}")).unwrap();
        m.validar().unwrap();
        assert_eq!(m.malhas[0].fechada, nome != "plano", "{nome}");
        let t = m.limites.size();
        assert!((t.x - if nome == "capsula" { 0.5 } else { 1.0 }).abs() < 1e-3);
        assert!((t.y - if nome == "plano" { 0.0 } else { 1.0 }).abs() < 1e-3);
        // triângulos virados para o lado da normal
        for parte in &m.malhas[0].niveis[0].partes {
            for t in parte.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| parte.posicoes[i as usize]);
                let n = parte.normais[t[0] as usize];
                assert!((b - a).cross(c - a).dot(n) > 0.0, "{nome}: face virada");
            }
        }
    }
    let e = modelo::carregar(&p.0, "forma:abacate").unwrap_err();
    assert!(e.to_string().contains("caixa"), "{e}");
}

#[test]
fn niveis_do_artista_e_colisor() {
    let mut g = Glb::default();
    let a = g.reais(&[0., 0., 0., 1., 0., 0., 0., 1., 0.], "VEC3");
    let b = g.reais(&[0., 0., 0., 2., 0., 0., 0., 2., 0.], "VEC3");
    let bytes = g.fechar(json!({
        "nodes": [
            { "name": "Casa", "mesh": 0 },
            { "name": "Casa_lod1", "mesh": 1 },
            { "name": "Casa_col", "mesh": 1 }
        ],
        "meshes": [
            { "primitives": [{ "attributes": { "POSITION": a } }] },
            { "primitives": [{ "attributes": { "POSITION": b } }] }
        ]
    }));
    let (m, _) = ler(&bytes);
    let casa = &m.nos[m.no("Casa").unwrap()];
    assert_eq!(m.malhas[casa.malha.unwrap() as usize].niveis.len(), 2);
    assert!(m.nos[m.no("Casa_lod1").unwrap()].malha.is_none());
    let col = &m.nos[m.no("Casa_col").unwrap()];
    assert!(col.e_colisor() && col.malha.is_some());
    // o colisor (2 m) não entra na caixa do modelo
    assert!((m.limites.min.x + 1.0).abs() < 1e-6);
}

#[test]
fn modelo_so_de_colisores_tem_os_limites_deles() {
    let mut g = Glb::default();
    let a = g.reais(&[0., 0., 0., 2., 0., 0., 0., 3., 0.], "VEC3");
    let bytes = g.fechar(json!({
        "nodes": [
            { "name": "Chao_col", "mesh": 0 },
            { "name": "Alto_col", "mesh": 0, "translation": [0.0, 5.0, 0.0] }
        ],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": a } }] }]
    }));
    let (m, _) = ler(&bytes);
    // meia volta em Y: X vai de -2 a 0
    assert!(m.limites.min.abs_diff_eq(Vec3::new(-2.0, 0.0, 0.0), 1e-6));
    assert!(m.limites.max.abs_diff_eq(Vec3::new(0.0, 8.0, 0.0), 1e-6));
}

#[test]
fn triangulos_sem_area_nao_derrubam_as_tangentes() {
    let mut g = Glb::default();
    let p = g.reais(
        &[
            1., 0., 0., 1., 0., 0., 1., 0., 0., 2., 0., 0., 2., 0., 0., 2., 0., 0.,
        ],
        "VEC3",
    );
    let u = g.reais(&[0.; 12], "VEC2");
    let bytes = g.fechar(json!({
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": p, "TEXCOORD_0": u } }] }]
    }));
    // com `panic = "abort"` nem o `catch_unwind` seguraria: aqui, qualquer pânico é falha
    let antes = std::panic::take_hook();
    let houve = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let h = houve.clone();
    let eu = std::thread::current().id();
    std::panic::set_hook(Box::new(move |_| {
        if std::thread::current().id() == eu {
            h.store(true, std::sync::atomic::Ordering::SeqCst)
        }
    }));
    let r = std::panic::catch_unwind(|| importar_glb(&bytes, "teste.glb", None, None).is_ok());
    std::panic::set_hook(antes);
    assert!(r.is_ok());
    assert!(!houve.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn malha_comprimida_com_meshopt() {
    let pos: Vec<[f32; 3]> = vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [1., 1., 0.]];
    let ind = [0u32, 1, 2, 2, 1, 3];
    let vp = meshopt::encode_vertex_buffer(&pos).unwrap();
    let vi = meshopt::encode_index_buffer(&ind, 4).unwrap();
    let mut bin = vp.clone();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let ini = bin.len();
    bin.extend(&vi);
    let doc = json!({
        "asset": { "version": "2.0" },
        "extensionsRequired": ["EXT_meshopt_compression"],
        "buffers": [
            { "byteLength": bin.len() },
            { "byteLength": 72, "extensions": { "EXT_meshopt_compression": { "fallback": true } } }
        ],
        "bufferViews": [
            { "buffer": 1, "byteLength": 48, "byteStride": 12, "extensions": {
                "EXT_meshopt_compression": { "buffer": 0, "byteOffset": 0, "byteLength": vp.len(),
                    "byteStride": 12, "count": 4, "mode": "ATTRIBUTES" } } },
            { "buffer": 1, "byteOffset": 48, "byteLength": 24, "extensions": {
                "EXT_meshopt_compression": { "buffer": 0, "byteOffset": ini, "byteLength": vi.len(),
                    "byteStride": 4, "count": 6, "mode": "TRIANGLES" } } }
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5125, "count": 6, "type": "SCALAR" }
        ],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }]
    });
    let (m, _) = ler(&embalar(&doc, &bin));
    assert_eq!(m.triangulos(), 2);
    assert_eq!(m.limites.min, Vec3::NEG_X);
    assert_eq!(m.limites.max, Vec3::Y);
}

#[test]
fn extensao_nao_suportada_explica() {
    for (e, trecho) in [
        ("KHR_draco_mesh_compression", "Draco"),
        ("KHR_texture_basisu", "PNG"),
        ("XX_invento", "XX_invento"),
    ] {
        let doc = json!({ "asset": { "version": "2.0" }, "extensionsRequired": [e] });
        let erro = importar_glb(&embalar(&doc, &[]), "x.glb", None, None).unwrap_err();
        assert!(erro.to_string().contains(trecho), "{erro}");
    }
}

#[test]
fn arquivos_defeituosos_dao_erro() {
    let um = |doc: serde_json::Value| {
        let r = importar_glb(&embalar(&doc, &[0; 64]), "x.glb", None, None);
        assert!(r.is_err(), "aceitou {doc}");
    };
    let com = |extra: serde_json::Value| {
        let mut d = json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 64 }],
            "bufferViews": [{ "buffer": 0, "byteLength": 64 }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }]
        });
        for (k, v) in extra.as_object().unwrap() {
            d[k] = v.clone();
        }
        d
    };
    um(com(
        json!({ "bufferViews": [{ "buffer": 0, "byteOffset": 60, "byteLength": 64 }] }),
    ));
    um(com(
        json!({ "bufferViews": [{ "buffer": 9, "byteLength": 64 }] }),
    ));
    um(com(
        json!({ "bufferViews": [{ "buffer": 0, "byteOffset": u64::MAX, "byteLength": 64 }] }),
    ));
    um(com(json!({ "buffers": [{ "byteLength": 65_000 }] })));
    um(com(
        json!({ "accessors": [{ "bufferView": 0, "componentType": 5126,
        "count": 4_000_000_000u64, "type": "VEC3" }] }),
    ));
    um(com(json!({ "accessors": [{ "componentType": 5126,
        "count": 4_000_000_000u64, "type": "VEC3" }] })));
    um(com(
        json!({ "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3,
        "type": "VEC3", "sparse": { "count": 1, "indices": { "bufferView": 0, "componentType": 5126 },
        "values": { "bufferView": 0 } } }] }),
    ));
    // ciclos, dois pais e filhos inexistentes
    um(com(json!({ "scenes": [{ "nodes": [0] }],
        "nodes": [{ "children": [1] }, { "children": [0] }] })));
    um(com(
        json!({ "nodes": [{ "children": [2] }, { "children": [2] }, {}] }),
    ));
    um(com(json!({ "nodes": [{ "children": [7] }] })));
    um(com(json!({ "nodes": [{ "mesh": 5 }] })));
    um(com(json!({ "nodes": [{ "mesh": 0, "skin": 3 }] })));
    um(com(json!({ "nodes": [{ "translation": [1e39, 0, 0] }] })));
    um(com(
        json!({ "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 0 }] }] }),
    ));
    um(com(
        json!({ "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 4 }] }] }),
    ));
    um(com(
        json!({ "images": [{ "bufferView": 0 }], "textures": [{ "source": 0 }],
        "materials": [{ "normalTexture": { "index": 0 } }] }),
    ));
    um(com(
        json!({ "images": [{ "uri": "../../segredo.png" }], "textures": [{ "source": 0 }],
        "materials": [{ "normalTexture": { "index": 0 } }] }),
    ));
}

/// Qualquer corte ou byte trocado dá erro ou um modelo válido, nunca pânico.
#[test]
fn corrupcao_nunca_entra_em_panico() {
    let bom = personagem();
    for corte in (0..bom.len()).step_by(37) {
        let _ = importar_glb(&bom[..corte], "x.glb", None, None);
    }
    let mut r = sim_core::DetRng::new(7);
    for _ in 0..400 {
        let mut ruim = bom.clone();
        for _ in 0..4 {
            let i = (r.next_u32() as usize) % ruim.len();
            ruim[i] = r.next_u32() as u8;
        }
        if let Ok((m, _)) = importar_glb(&ruim, "x.glb", None, None) {
            m.validar().unwrap();
        }
        let _ = import::import_gltf_slice(&ruim, None);
    }
}

#[test]
fn cache_e_arc_dividido() {
    let p = Pasta::nova();
    p.gravar("modelos/heroi.glb", &personagem());
    let a = modelo::importar(&p.0, "modelos/heroi.glb").unwrap();
    assert_eq!(a.origem, LoadOrigin::Importado);
    let b = modelo::importar(&p.0, "./modelos\\heroi.glb").unwrap();
    assert_eq!(b.origem, LoadOrigin::Memoria);
    assert!(Arc::ptr_eq(&a.modelo, &b.modelo));
    let arquivo = modelo::caminho_cache(&p.0, "modelos/heroi.glb")
        .unwrap()
        .unwrap();
    assert!(arquivo.is_file());

    let copia = visual::Modelo::clone(&a.modelo);
    drop((a, b));
    let c = modelo::importar(&p.0, "modelos/heroi.glb").unwrap();
    assert_eq!(c.origem, LoadOrigin::CacheDisco);
    assert_eq!(*c.modelo, copia);

    // cache estragado é refeito
    drop(c);
    std::fs::write(&arquivo, b"EVMOlixo").unwrap();
    let d = modelo::importar(&p.0, "modelos/heroi.glb").unwrap();
    assert_eq!(d.origem, LoadOrigin::Importado);
    assert_eq!(*d.modelo, copia);
}

#[test]
fn gltf_com_arquivos_externos() {
    let p = Pasta::nova();
    let bin: Vec<u8> = [0f32, 0., 0., 1., 0., 0., 0., 1., 0.]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    p.gravar("m/dados do modelo.bin", &bin);
    p.gravar("tex/cor.png", &png());
    let doc = json!({
        "asset": { "version": "2.0" },
        "buffers": [{ "uri": "dados%20do%20modelo.bin", "byteLength": 36 }],
        "bufferViews": [{ "buffer": 0, "byteLength": 36 }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }],
        "images": [{ "uri": "../tex/cor.png" }],
        "textures": [{ "source": 0 }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 0 }] }]
    });
    p.gravar("m/a.gltf", &serde_json::to_vec(&doc).unwrap());
    let i = modelo::importar(&p.0, "m/a.gltf").unwrap();
    assert_eq!(i.modelo.texturas.len(), 1);
    assert_eq!(
        i.dependencias,
        ["m/a.gltf", "m/dados do modelo.bin", "tex/cor.png"]
    );
}

#[test]
fn recarga_a_quente_mantem_o_anterior_no_erro() {
    let p = Pasta::nova();
    p.gravar("a.glb", &grade(4));
    let b = BancoModelos::novo(&p.0);
    let antes = b.modelo("a.glb").unwrap();
    assert_eq!(b.revisao("a.glb"), 1);
    let mudou = [AssetChanged {
        path: "a.glb".into(),
        kind: ChangeKind::Alterado,
    }];

    p.gravar("a.glb", &grade(6));
    let r = b.recarregar(&mudou);
    assert_eq!(r.len(), 1);
    assert_eq!(*r[0].1.as_ref().unwrap(), 2);
    let depois = b.modelo("a.glb").unwrap();
    assert!(depois.triangulos() > antes.triangulos());

    p.gravar("a.glb", b"glTF estragado");
    assert!(b.recarregar(&mudou)[0].1.is_err());
    assert!(Arc::ptr_eq(&b.modelo("a.glb").unwrap(), &depois));
    assert_eq!(b.revisao("a.glb"), 2);
}

#[test]
fn material_visual_ida_volta_e_troca() {
    let p = Pasta::nova();
    p.gravar("tex/cor.png", &png());
    let v = ArquivoVisual {
        nome: "ouro".into(),
        metalico: 1.0,
        rugosidade: 0.2,
        tex_cor: Some("tex/cor.png".into()),
        ..ArquivoVisual::default()
    };
    modelo::salvar_visual(&p.0, "visuais/ouro.visual.ron", &v).unwrap();
    assert_eq!(
        modelo::ler_visual(&p.0, "visuais/ouro.visual.ron").unwrap(),
        v
    );
    let c = modelo::carregar_visual(&p.0, "visuais/ouro.visual.ron").unwrap();
    assert!(c.texturas[0].srgb);

    let (mut m, _) = ler(&personagem());
    assert_eq!(modelo::aplicar_visual(&mut m, "nada", &c), 0);
    assert_eq!(modelo::aplicar_visual(&mut m, "TINTA", &c), 1);
    m.validar().unwrap();
    let mat = &m.materiais[0];
    assert_eq!((mat.nome.as_str(), mat.metalico), ("tinta", 1.0));
    assert_eq!(mat.tex_cor, Some(2));

    // texto escrito à mão, sem Some() e só com o que interessa
    p.gravar(
        "b.visual.ron",
        br#"(rugosidade: 0.1, tex_cor: "tex/cor.png")"#,
    );
    assert_eq!(
        modelo::ler_visual(&p.0, "b.visual.ron").unwrap().tex_cor,
        Some("tex/cor.png".into())
    );
    p.gravar("c.visual.ron", b"(rugosidade: 7.0)");
    assert!(modelo::ler_visual(&p.0, "c.visual.ron").is_err());
}

#[test]
fn clipes_extras_pelo_nome_dos_ossos() {
    let p = Pasta::nova();
    p.gravar("anim/correr.glb", &personagem());
    let (alvo, _) = ler(&personagem());
    let clipes = modelo::carregar_clipes(&p.0, "anim/correr.glb", &alvo).unwrap();
    assert_eq!(clipes.len(), 2);
    assert_eq!(clipes[0].canais[0].no as usize, alvo.no("ponta").unwrap());

    let alvo = Arc::new(alvo);
    let m = modelo::com_clipes(&p.0, &alvo, &["anim/correr.glb".into()]).unwrap();
    // mesmos nomes: trocados, não repetidos
    assert_eq!(m.clipes.len(), 2);
    assert!(Arc::ptr_eq(
        &alvo,
        &modelo::com_clipes(&p.0, &alvo, &[]).unwrap()
    ));

    p.gravar("sem.glb", &grade(2));
    assert!(modelo::carregar_clipes(&p.0, "sem.glb", &alvo).is_err());
}

#[test]
fn caminho_nao_sai_do_projeto() {
    let p = Pasta::nova();
    for c in ["../fora.glb", "a/../../fora.glb", "C:/x.glb", "/x.glb", ""] {
        assert!(modelo::carregar(&p.0, c).is_err(), "{c}");
    }
    p.gravar("a.txt", b"oi");
    assert!(matches!(
        modelo::carregar(&p.0, "a.txt"),
        Err(ImportError::UnsupportedFormat(_))
    ));
}

#[test]
fn voxelizacao_continua_recusando_sem_panico() {
    let doc = json!({
        "asset": { "version": "2.0" },
        "buffers": [{ "byteLength": 12 }],
        "bufferViews": [{ "buffer": 0, "byteLength": 12 }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 900, "type": "VEC3",
            "min": [0, 0, 0], "max": [1, 1, 1] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }]
    });
    assert!(import::import_gltf_slice(&embalar(&doc, &[0; 12]), None).is_err());
    // um arquivo bom segue virando malha para partículas
    let c = import::import_gltf_slice(&personagem(), None).unwrap();
    assert_eq!(c.triangle_count(), 2);
}

/// Vértices do nível fino no instante `t` do clipe, com formas e pele.
fn posar(m: &visual::Modelo, t: f32) -> Vec<Vec3> {
    let mut pose = PoseLocal::repouso(m);
    amostrar_clipe(&m.clipes[0], t, false, &mut pose);
    let mut out = Vec::new();
    for (i, no) in m.nos.iter().enumerate() {
        let (Some(malha), Some(e)) = (no.malha, no.esqueleto) else {
            continue;
        };
        let pele = matrizes_de_pele(m, e as usize, &pose);
        for p in &m.malhas[malha as usize].niveis[0].partes {
            let (pos, _) = visual::aplicar_formas(p, &pose.pesos[i]);
            for (k, v) in pos.iter().enumerate() {
                let mut soma = Vec3::ZERO;
                for (j, w) in p.juntas[k].iter().zip(p.pesos[k].to_array()) {
                    soma += pele[*j as usize].transform_point3(*v) * w;
                }
                out.push(soma);
            }
        }
    }
    out
}

fn contem(v: &[Vec3], p: Vec3) -> bool {
    v.iter().any(|x| x.abs_diff_eq(p, 1e-4))
}

fn global(m: &visual::Modelo, nome: &str) -> glam::Mat4 {
    let mut i = m.no(nome);
    let mut g = glam::Mat4::IDENTITY;
    while let Some(k) = i {
        let n = &m.nos[k];
        g = glam::Mat4::from_scale_rotation_translation(
            n.local.scale,
            n.local.rotation,
            n.local.translation,
        ) * g;
        i = n.pai.map(|p| p as usize);
    }
    g
}

#[test]
fn frente_do_gltf_vira_menos_z() {
    let (m, avisos) = ler(&personagem_de_frente());
    assert!(avisos.is_empty(), "{avisos:?}");
    // nariz em +Z no arquivo, em -Z aqui; a mão direita passa de -X para +X
    let repouso = posar(&m, 0.0);
    assert!(contem(&repouso, Vec3::new(0.0, 1.5, -0.3)), "{repouso:?}");
    let mao = global(&m, "mao_direita").w_axis.truncate();
    assert!(mao.abs_diff_eq(Vec3::new(0.5, 1.0, 0.0), 1e-5), "{mao}");
    // nó sem giro no arquivo continua sem giro
    assert!(
        m.nos[m.no("mao_direita").unwrap()]
            .local
            .rotation
            .abs_diff_eq(glam::Quat::IDENTITY, 1e-6)
    );
    // no fim do clipe: sorriso (0, 0,05, 0,1), cabeça 90° em X e 2 m à frente
    // no glTF: (0, 1,55, 0,4) → em volta de (0, 1, 0) → (0, 0,6, 0,55) → + (0, 0, 2)
    let fim = posar(&m, 1.0);
    assert!(contem(&fim, Vec3::new(0.0, 0.6, -2.55)), "{fim:?}");
}

#[test]
fn ida_e_volta_do_personagem() {
    let (a, _) = ler(&personagem_de_frente());
    let (b, _) = ler(&escrever(&a));
    let mut dobro = a.clone();
    dobro.girar_frente();
    assert_ne!(dobro, a);
    dobro.girar_frente();
    assert_eq!(dobro, a);

    for t in [0.0, 0.3, 0.7, 1.0] {
        let (x, y) = (posar(&a, t), posar(&b, t));
        assert_eq!(x.len(), y.len());
        for p in &x {
            assert!(contem(&y, *p), "t = {t}: falta {p} em {y:?}");
        }
    }
    for n in &a.nos {
        assert!(global(&a, &n.nome).abs_diff_eq(global(&b, &n.nome), 1e-5));
    }
    assert!(a.limites.min.abs_diff_eq(b.limites.min, 1e-5));
    assert!(a.limites.max.abs_diff_eq(b.limites.max, 1e-5));
    assert_eq!(a.malhas[0].formas, b.malhas[0].formas);
    assert_eq!(a.luzes, b.luzes);
}

#[test]
fn luz_do_arquivo() {
    let (m, _) = ler(&personagem_de_frente());
    let l = &m.luzes[0];
    assert_eq!((l.nome.as_str(), l.intensidade), ("lanterna", 30.0));
    assert_eq!(l.alcance, Some(8.0));
    assert_eq!(l.cor, Vec3::new(1.0, 0.5, 0.0));
    assert_eq!(
        l.tipo,
        visual::TipoLuz::Holofote {
            interno: 0.2,
            externo: 0.4
        }
    );
    assert_eq!(m.nos[m.no("lanterna").unwrap()].luz, Some(0));
    // armação -90° e nó +90° em X se anulam: no glTF aponta para -Z do mundo, aqui para +Z
    let d = global(&m, "lanterna").transform_vector3(l.direcao);
    assert!(d.abs_diff_eq(Vec3::Z, 1e-5), "{d}");
}

#[test]
fn formas_esparsas_com_normais_e_pesos() {
    let (m, _) = ler(&personagem_de_frente());
    let malha = &m.malhas[0];
    assert_eq!(malha.forma("SORRIR"), Some(0));
    assert!((malha.formas[0].alcance - (0.05f32.powi(2) + 0.01).sqrt()).abs() < 1e-5);
    let f = &malha.niveis[0].partes[0].formas[0];
    // só o nariz se mexe; os dois vizinhos entram porque a normal muda
    assert_eq!(f.vertices.len(), 3);
    assert_eq!(f.posicoes.iter().filter(|d| **d != Vec3::ZERO).count(), 1);
    assert!(f.normais.iter().any(|n| n.length() > 1e-3));

    let no = m.no("Corpo").unwrap();
    let mut pose = PoseLocal::repouso(&m);
    assert_eq!(pose.pesos[no], [0.0]);
    amostrar_clipe(&m.clipes[0], 0.25, false, &mut pose);
    assert!((pose.pesos[no][0] - 0.25).abs() < 1e-6);
    let repouso = PoseLocal::repouso(&m);
    visual::misturar_poses(&mut pose, &repouso, 0.5);
    assert!((pose.pesos[no][0] - 0.125).abs() < 1e-6);
}

#[test]
fn formas_seguem_nos_niveis_de_detalhe_e_no_cache() {
    // grade em que cada vértice sobe a própria coordenada X: fácil de conferir depois de reduzir
    let n = 40u32;
    let mut g = Glb::default();
    let (mut p, mut d, mut i) = (Vec::new(), Vec::new(), Vec::new());
    for z in 0..=n {
        for x in 0..=n {
            let fx = x as f32 / n as f32;
            p.extend([fx, 0.0, z as f32 / n as f32]);
            d.extend([0.0, fx, 0.0]);
        }
    }
    for z in 0..n as u16 {
        for x in 0..n as u16 {
            let a = z * (n as u16 + 1) + x;
            let b = a + n as u16 + 1;
            i.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    let (p, d) = (g.reais(&p, "VEC3"), g.reais(&d, "VEC3"));
    let i = g.curtos(&i, "SCALAR");
    let bytes = g.fechar(json!({
        "nodes": [{ "name": "a", "mesh": 0, "weights": [0.5] }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": p }, "indices": i,
            "targets": [{ "POSITION": d }] }] }]
    }));
    let pasta = Pasta::nova();
    pasta.gravar("a.glb", &bytes);
    let m = modelo::carregar(&pasta.0, "a.glb").unwrap();
    assert!(m.malhas[0].niveis.len() > 1);
    assert_eq!(m.malhas[0].formas[0].nome, "forma_0");
    assert_eq!(m.pesos_iniciais(0), [0.5]);
    for nivel in &m.malhas[0].niveis {
        let parte = &nivel.partes[0];
        let f = &parte.formas[0];
        assert!(!f.vertices.is_empty());
        for (k, v) in f.vertices.iter().enumerate() {
            // X trocou de sinal com o giro da frente
            let x = -parte.posicoes[*v as usize].x;
            assert!((f.posicoes[k].y - x).abs() < 1e-5);
        }
    }
    let copia = visual::Modelo::clone(&m);
    drop(m);
    let c = modelo::importar(&pasta.0, "a.glb").unwrap();
    assert_eq!(c.origem, LoadOrigin::CacheDisco);
    assert_eq!(*c.modelo, copia);
}

#[test]
fn formas_demais_dao_erro() {
    let mut g = Glb::default();
    let p = g.reais(&[0., 0., 0., 1., 0., 0., 0., 1., 0.], "VEC3");
    let alvos = vec![json!({ "POSITION": p }); visual::FORMAS_MAX + 1];
    let bytes = g.fechar(json!({
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": p }, "targets": alvos }] }]
    }));
    let e = importar_glb(&bytes, "x.glb", None, None).unwrap_err();
    assert!(e.to_string().contains("256"), "{e}");
}

/// Posições finais (nós aplicados) do nível mais fino do que é desenhado.
fn no_espaco_do_modelo(m: &visual::Modelo) -> Vec<Vec3> {
    m.nos
        .iter()
        .filter(|n| !n.e_colisor())
        .filter_map(|n| Some((global(m, &n.nome), &m.malhas[n.malha? as usize])))
        .flat_map(|(g, malha)| {
            malha.niveis[0]
                .partes
                .iter()
                .flat_map(|p| &p.posicoes)
                .map(move |v| g.transform_point3(*v))
        })
        .collect()
}

#[test]
fn modelo_e_asset_ocupam_o_mesmo_lugar() {
    let bytes = assimetrico();
    let (m, _) = ler(&bytes);
    let c = import::import_gltf_slice(&bytes, None).unwrap();

    // colisor, nível de detalhe e nó fora da cena não entram em nenhum dos dois
    let nomes: Vec<&str> = c
        .meshes
        .iter()
        .map(|x| c.nodes[x.node].name.as_str())
        .collect();
    assert_eq!(nomes, ["Corpo", "Ponta"]);

    // a quina da ponta, calculada à mão no glTF e virada 180° em Y
    let quina = Vec3::new(1.0, 0.5, 2.0)
        + glam::Quat::from_rotation_y(0.4) * (Vec3::new(0.4, 0.8, 0.9) * Vec3::new(1.5, 1.0, 2.0));
    let quina = Vec3::new(-quina.x, quina.y, -quina.z);
    let malha: Vec<Vec3> = c
        .meshes
        .iter()
        .flat_map(|x| x.mesh.positions.iter().copied())
        .collect();
    let visual = no_espaco_do_modelo(&m);
    assert!(contem(&visual, quina), "{quina} fora do Modelo");
    assert!(contem(&malha, quina), "{quina} fora do Asset");
    // e todos os demais pontos coincidem, nos dois sentidos
    assert!(visual.iter().all(|p| contem(&malha, *p)));
    assert!(malha.iter().all(|p| contem(&visual, *p)));
    let (lo, hi) = malha.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(a, b), p| (a.min(*p), b.max(*p)),
    );
    assert!(m.limites.min.abs_diff_eq(lo, 1e-5) && m.limites.max.abs_diff_eq(hi, 1e-5));

    // marcador no mesmo lugar e com a mesma orientação do nó do Modelo
    let saida = global(&m, "Saida");
    let marcador = &c.markers[0].transform;
    assert!(marcador.matrix().abs_diff_eq(saida, 1e-5));

    // as partículas preenchem o mesmo volume
    let opcoes = import::VoxelOptions {
        espacamento: 0.05,
        ..import::VoxelOptions::default()
    };
    let a = c.to_particle_asset("x", &opcoes).unwrap();
    // numa quina girada o centro da última célula fica um pouco para dentro
    let folga = opcoes.espacamento * 2.0;
    let (mut plo, mut phi) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    for p in &a.particles {
        plo = plo.min(p.pos);
        phi = phi.max(p.pos);
    }
    assert!(
        plo.abs_diff_eq(m.limites.min, folga),
        "{plo} {}",
        m.limites.min
    );
    assert!(
        phi.abs_diff_eq(m.limites.max, folga),
        "{phi} {}",
        m.limites.max
    );
    // há matéria na ponta e nada no lugar dela sem o giro
    let ponta = Vec3::new(1.0, 0.5, 2.0)
        + glam::Quat::from_rotation_y(0.4) * (Vec3::new(0.3, 0.7, 0.8) * Vec3::new(1.5, 1.0, 2.0));
    let perto = |q: Vec3| a.particles.iter().any(|p| p.pos.distance(q) < 0.1);
    assert!(perto(Vec3::new(-ponta.x, ponta.y, -ponta.z)));
    assert!(!perto(ponta));
}

#[test]
fn ossos_e_clipes_do_asset_acompanham_o_modelo() {
    let bytes = personagem_de_frente();
    let (m, _) = ler(&bytes);
    let c = import::import_gltf_slice(&bytes, None).unwrap();
    for n in &c.nodes {
        assert!(n.world.abs_diff_eq(global(&m, &n.name), 1e-5), "{}", n.name);
    }
    for (junta, ligacao) in c.skins[0].joints.iter().zip(&c.skins[0].bind_world) {
        assert!(ligacao.abs_diff_eq(global(&m, &c.nodes[*junta].name), 1e-5));
    }
    // mesma pose no meio do clipe
    let mut pose = PoseLocal::repouso(&m);
    amostrar_clipe(&m.clipes[0], 0.4, false, &mut pose);
    for t in &c.animations[0].tracks {
        let x = t.sample(0.4, &c.nodes[t.node_index].local);
        let y = pose.nos[m.no(&t.node).unwrap()];
        assert!(x.translation.abs_diff_eq(y.translation, 1e-5));
        assert!(x.rotation.dot(y.rotation).abs() > 1.0 - 1e-5, "{}", t.node);
    }
    // o corpo continua no referencial do `bodies`: em pé, origem entre os pés
    let corpo = c.skin_body_def(0).unwrap();
    let cabeca = corpo.bones.iter().find(|b| b.name == "cabeca").unwrap();
    let quadril = corpo.bones.iter().find(|b| b.name == "quadril").unwrap();
    assert!((cabeca.head.y - quadril.head.y - 1.0).abs() < 1e-4);
    assert!((import::scene::gltf_to_engine_body() * Vec3::NEG_Z).abs_diff_eq(Vec3::X, 1e-6));
}

#[test]
fn marcador_da_engine_nao_e_desenhado() {
    let mut g = Glb::default();
    let p = g.reais(&[0., 0., 0., 1., 0., 0., 0., 1., 0.], "VEC3");
    let bytes = g.fechar(json!({
        "nodes": [
            { "name": "gatilho", "mesh": 0, "extras": { "evengia_tipo": "gatilho", "raio": 2 } },
            { "name": "terceiro", "mesh": 0, "extras": { "type": "prop", "tipo": "x" } },
            { "name": "comum", "mesh": 0 }
        ],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": p } }] }]
    }));
    let (m, _) = ler(&bytes);
    let malha = |n: &str| m.nos[m.no(n).unwrap()].malha;
    assert_eq!(malha("gatilho"), None);
    assert!(malha("terceiro").is_some() && malha("comum").is_some());
}
