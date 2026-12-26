//! Conversão pelo Blender instalado, oculto. Fora do `cargo test` normal porque depende da instalação:
//! `cargo test -p import --test blender_real -- --ignored`.

mod comum;

use blender::{Blender, ErroBlender, Modo, OP_PYTHON, Opcoes};
use comum::{Pasta, personagem_de_frente, png};
use import::{LoadOrigin, modelo};
use serde_json::json;
use std::time::Duration;

/// Tetraedro de 1 m com a ponta para +Z (a frente do OBJ).
const OBJ: &str = "o Ponta\nv 0 0 1\nv -0.5 0 0\nv 0.5 0 0\nv 0 1 0\n\
                   f 1 3 4\nf 1 4 2\nf 2 4 3\nf 1 2 3\n";

#[test]
#[ignore = "abre o Blender instalado"]
fn converte_obj_e_blend_e_usa_o_cache() {
    let p = Pasta::nova();
    p.gravar("m/ponta.obj", OBJ.as_bytes());
    let a = modelo::importar(&p.0, "m/ponta.obj").unwrap();
    assert_eq!(a.origem, LoadOrigin::Importado);
    assert_eq!(a.modelo.triangulos(), 4);
    assert!(a.modelo.malhas[0].fechada);
    // a frente do OBJ (+Z) vira -Z, como no GLB
    assert!(
        (a.modelo.limites.min.z + 1.0).abs() < 1e-3,
        "{:?}",
        a.modelo.limites
    );
    assert!((a.modelo.limites.max.y - 1.0).abs() < 1e-3);

    // o .blend salvo pela mesma sessão dá o mesmo volume
    let b = blender::compartilhado(&p.0).unwrap();
    assert!(b.conectado());
    b.executar("arquivo.importar", json!({ "arquivo": "m/ponta.obj" }))
        .unwrap();
    b.executar("arquivo.salvar", json!({ "arquivo": "m/ponta.blend" }))
        .unwrap();
    let c = modelo::importar(&p.0, "m/ponta.blend").unwrap();
    assert!(c.modelo.limites.min.abs_diff_eq(a.modelo.limites.min, 1e-4));

    // com o Blender fechado, o cache basta
    b.fechar();
    drop((a, c));
    let d = modelo::importar(&p.0, "m/ponta.obj").unwrap();
    assert_eq!(d.origem, LoadOrigin::CacheDisco);
    assert!(!b.conectado());
}

#[test]
#[ignore = "abre o Blender instalado"]
fn personagem_passa_pelo_blender_sem_mudar() {
    let p = Pasta::nova();
    p.gravar("a.glb", &personagem_de_frente());
    let b = Blender::novo(Opcoes::do_projeto(&p.0)).unwrap();
    b.converter(&p.0.join("a.glb"), &p.0.join("b.glb")).unwrap();
    let a = modelo::carregar(&p.0, "a.glb").unwrap();
    let v = modelo::carregar(&p.0, "b.glb").unwrap();
    assert!(
        v.limites.min.abs_diff_eq(a.limites.min, 1e-3),
        "{:?}",
        v.limites
    );
    assert!(
        v.limites.max.abs_diff_eq(a.limites.max, 1e-3),
        "{:?}",
        v.limites
    );
    assert_eq!(v.esqueletos[0].juntas.len(), 2);
    let com_formas = v.malhas.iter().find(|m| !m.formas.is_empty()).unwrap();
    assert_eq!(com_formas.formas[0].nome, "sorrir");
    assert!((com_formas.formas[0].alcance - a.malhas[0].formas[0].alcance).abs() < 1e-4);
    let andar = &v.clipes[v.clipe("andar").unwrap()];
    assert!((andar.duracao - 1.0).abs() < 1e-3, "{}", andar.duracao);
    // os pesos da expressão acompanham o clipe, e não um valor parado
    let mut pose = visual::PoseLocal::repouso(&v);
    visual::amostrar_clipe(andar, 0.5, false, &mut pose);
    let peso = pose.pesos.iter().flatten().copied().fold(0.0, f32::max);
    assert!((peso - 0.5).abs() < 0.03, "{peso}");
    // a luz continua apontando para a frente do personagem
    assert_eq!(v.luzes.len(), 1);
}

#[test]
#[ignore = "abre o Blender instalado"]
fn trava_cai_e_volta() {
    let p = Pasta::nova();
    let b = Blender::novo(Opcoes {
        permitir_python: true,
        ..Opcoes::do_projeto(&p.0)
    })
    .unwrap();
    // laço que não olha o cancelamento: o prazo encerra o processo
    let e = b
        .executar_em(
            OP_PYTHON,
            json!({ "codigo": "while True: pass" }),
            Duration::from_secs(2),
        )
        .unwrap_err();
    assert!(matches!(e, ErroBlender::Prazo { .. }), "{e}");
    assert!(!b.conectado());
    // a operação seguinte abre outro
    let r = b
        .executar("malha.criar", json!({ "tipo": "cubo", "nome": "C" }))
        .unwrap();
    assert_eq!(r["triangulos"], 12);
    assert_eq!(b.estado().modo, Some(Modo::Oculto));
    assert_eq!(b.estado().quedas, 1);
    assert!(b.raiz().join(".evengia/blender/blender.log").is_file());
}

/// Extensão dos vértices posados no instante `t` de um clipe.
fn extensao(m: &visual::Modelo, clipe: &str, t: f32) -> (glam::Vec3, glam::Vec3) {
    let c = &m.clipes[m
        .clipe(clipe)
        .unwrap_or_else(|| panic!("sem {clipe}: {:?}", nomes(m)))];
    let mut pose = visual::PoseLocal::repouso(m);
    visual::amostrar_clipe(c, t, false, &mut pose);
    let (mut lo, mut hi) = (glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY);
    for (i, no) in m.nos.iter().enumerate() {
        let (Some(malha), Some(e)) = (no.malha, no.esqueleto) else {
            continue;
        };
        let pele = visual::matrizes_de_pele(m, e as usize, &pose);
        for p in &m.malhas[malha as usize].niveis[0].partes {
            let (pos, _) = visual::aplicar_formas(p, &pose.pesos[i]);
            for (k, v) in pos.iter().enumerate() {
                let mut s = glam::Vec3::ZERO;
                for (j, w) in p.juntas[k].iter().zip(p.pesos[k].to_array()) {
                    s += pele[*j as usize].transform_point3(*v) * w;
                }
                lo = lo.min(s);
                hi = hi.max(s);
            }
        }
    }
    (lo, hi)
}

fn nomes(m: &visual::Modelo) -> Vec<&str> {
    m.clipes.iter().map(|c| c.nome.as_str()).collect()
}

#[test]
#[ignore = "abre o Blender instalado"]
fn fbx_com_armadura_e_clipe_ida_e_volta() {
    let p = Pasta::nova();
    p.gravar("a.glb", &personagem_de_frente());
    let b = blender::compartilhado(&p.0).unwrap();
    b.permitir_python(true);
    b.executar("cena.limpar", json!({})).unwrap();
    b.executar("arquivo.importar", json!({ "arquivo": "a.glb" }))
        .unwrap();
    // o exportador FBX do próprio Blender, com as opções padrão de quem usa o menu
    b.executar(
        OP_PYTHON,
        json!({ "codigo": "bpy.ops.export_scene.fbx(filepath=ctx.raiz + '/a.fbx')" }),
    )
    .unwrap();
    b.executar("cena.limpar", json!({})).unwrap();

    let a = modelo::carregar(&p.0, "a.glb").unwrap();
    let f = modelo::importar(&p.0, "a.fbx").unwrap();
    let v = &f.modelo;
    assert!(
        v.limites.min.abs_diff_eq(a.limites.min, 2e-3)
            && v.limites.max.abs_diff_eq(a.limites.max, 2e-3),
        "{:?} e {:?}",
        a.limites,
        v.limites
    );
    assert!(v.esqueletos[0].juntas.len() >= 2);
    let duracao = v.clipes[v.clipe("andar").unwrap_or_else(|| panic!("{:?}", nomes(v)))].duracao;
    assert!((duracao - 1.0).abs() < 0.05, "{duracao}");
    for t in [0.0, 0.5, 1.0] {
        let (x, y) = (extensao(&a, "andar", t), extensao(v, "andar", t * duracao));
        assert!(
            x.0.abs_diff_eq(y.0, 0.03) && x.1.abs_diff_eq(y.1, 0.03),
            "t = {t}: {x:?} e {y:?}"
        );
    }
}

#[test]
#[ignore = "abre o Blender instalado"]
fn obj_com_mtl_e_textura() {
    let p = Pasta::nova();
    p.gravar("m/tex/cor.png", &png());
    p.gravar(
        "m/caixa.mtl",
        b"newmtl pintado\nKd 1 1 1\nmap_Kd tex/cor.png\nnewmtl liso\nKd 0.8 0.2 0.1\nd 1\n",
    );
    p.gravar(
        "m/caixa.obj",
        b"mtllib caixa.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 2 0\nv 1 2 0\n\
          vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl pintado\nf 1/1 2/2 3/3 4/4\n\
          usemtl liso\nf 4/1 3/2 6/3 5/4\n",
    );
    let i = modelo::importar(&p.0, "m/caixa.obj").unwrap();
    assert_eq!(
        i.dependencias,
        ["m/caixa.obj", "m/caixa.mtl", "m/tex/cor.png"]
    );
    let m = &i.modelo;
    let achar = |n: &str| m.materiais.iter().find(|x| x.nome == n).unwrap();
    let t = &m.texturas[achar("pintado").tex_cor.unwrap() as usize];
    assert_eq!((t.largura, t.altura, t.srgb), (2, 2, true));
    assert_eq!(&t.rgba[..4], &[255, 0, 0, 255]);
    let liso = achar("liso");
    assert!(liso.tex_cor.is_none());
    assert!(
        (liso.cor_base.x - 0.8).abs() < 0.02 && (liso.cor_base.y - 0.2).abs() < 0.02,
        "{}",
        liso.cor_base
    );
    // mudar só a textura muda a chave: a recarga a quente funciona para o OBJ
    let chave = i.chave.clone();
    p.gravar("m/tex/cor.png", &personagem_de_frente());
    let outra = modelo::caminho_cache(&p.0, "m/caixa.obj").unwrap().unwrap();
    assert!(!outra.to_string_lossy().contains(&chave));
}
