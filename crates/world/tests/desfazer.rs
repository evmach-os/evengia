//! Desfazer unificado: cena e arquivos no mesmo histórico.

mod comum;

use comum::{Pasta, bloco, cena, mundo};
use glam::Vec3;
use world::edit::SceneEditor;
use world::{Author, EdicaoArquivo, EntityKind, Scene, SceneEntity, SceneOp, TAG_NO_CHAO, Value};

fn editor(p: &Pasta) -> SceneEditor {
    SceneEditor::new(cena()).with_files(p.caminho())
}

fn ler(p: &Pasta, rel: &str) -> Option<String> {
    std::fs::read_to_string(p.caminho().join(rel)).ok()
}

fn adicionar(id: &str) -> SceneOp {
    SceneOp::AdicionarEntidade {
        entidade: bloco(id, "pedra", 0.4),
        indice: None,
    }
}

#[test]
fn passos_de_cena_e_de_arquivo_se_desfazem_na_ordem() {
    let p = Pasta::nova("misto");
    let mut ed = editor(&p);
    ed.apply(adicionar("a"), Author::User).expect("cena");
    ed.apply_files(
        vec![EdicaoArquivo::escrever("ui/hud.ui.ron", "um")],
        Author::Claude,
        "tela",
    )
    .expect("arquivo");
    ed.apply_files(
        vec![EdicaoArquivo::escrever("ui/hud.ui.ron", "dois")],
        Author::Claude,
        "",
    )
    .expect("arquivo");
    ed.apply(adicionar("b"), Author::User).expect("cena");
    assert_eq!(ed.history().len(), 4);

    ed.undo().expect("desfazer");
    assert!(ed.scene().entity("b").is_none());
    assert_eq!(ler(&p, "ui/hud.ui.ron").as_deref(), Some("dois"));
    let out = ed.undo().expect("desfazer").expect("passo");
    assert_eq!(out.arquivos, ["ui/hud.ui.ron"]);
    assert!(!out.mudou_cena());
    assert_eq!(ler(&p, "ui/hud.ui.ron").as_deref(), Some("um"));
    ed.undo().expect("desfazer");
    assert_eq!(ler(&p, "ui/hud.ui.ron"), None);
    assert!(ed.scene().entity("a").is_some());
    ed.undo().expect("desfazer");
    assert!(ed.scene().entity("a").is_none());
    assert!(!ed.can_undo());

    for _ in 0..4 {
        ed.redo().expect("refazer");
    }
    assert!(ed.scene().entity("a").is_some() && ed.scene().entity("b").is_some());
    assert_eq!(ler(&p, "ui/hud.ui.ron").as_deref(), Some("dois"));
}

#[test]
fn grupo_junta_cena_e_arquivos_num_passo() {
    let p = Pasta::nova("grupo");
    let mut ed = editor(&p);
    ed.begin_group("casa nova", Author::AiBuilder);
    ed.apply_files(
        vec![EdicaoArquivo::escrever("materiais/x.material.ron", "m")],
        Author::AiBuilder,
        "",
    )
    .expect("arquivo");
    ed.apply(adicionar("casa"), Author::AiBuilder)
        .expect("cena");
    ed.end_group();
    assert_eq!(ed.history().len(), 1);
    ed.undo().expect("desfazer");
    assert!(ed.scene().entity("casa").is_none());
    assert_eq!(ler(&p, "materiais/x.material.ron"), None);
    ed.redo().expect("refazer");
    assert!(ed.scene().entity("casa").is_some());
    assert_eq!(ler(&p, "materiais/x.material.ron").as_deref(), Some("m"));
}

#[test]
fn arquivo_nao_suja_a_cena_e_salvar_continua_valendo() {
    let p = Pasta::nova("sujo");
    let mut ed = editor(&p);
    ed.apply(adicionar("a"), Author::User).expect("cena");
    ed.mark_saved();
    ed.apply_files(
        vec![EdicaoArquivo::escrever("x.txt", "1")],
        Author::User,
        "",
    )
    .expect("arquivo");
    assert!(!ed.is_dirty());
    ed.undo().expect("desfazer");
    assert!(!ed.is_dirty());
    ed.undo().expect("desfazer");
    assert!(ed.is_dirty());
}

#[test]
fn pedido_com_erro_nao_deixa_nada_pela_metade() {
    let p = Pasta::nova("atomico");
    let mut ed = editor(&p);
    let r = ed.apply_files(
        vec![
            EdicaoArquivo::escrever("a.txt", "1"),
            EdicaoArquivo::escrever("../fora.txt", "2"),
        ],
        Author::Claude,
        "",
    );
    assert!(r.is_err());
    assert_eq!(ler(&p, "a.txt"), None);
    for proibido in [".evengia/x", ".git/config", "C:/Windows/x.txt"] {
        assert!(
            ed.apply_files(
                vec![EdicaoArquivo::escrever(proibido, "x")],
                Author::Claude,
                ""
            )
            .is_err(),
            "{proibido}"
        );
    }
    assert!(!ed.can_undo());
}

#[test]
fn mudanca_por_fora_e_preservada_ao_desfazer() {
    let p = Pasta::nova("conflito");
    let mut ed = editor(&p);
    ed.apply_files(
        vec![EdicaoArquivo::escrever("nota.txt", "da engine")],
        Author::Claude,
        "",
    )
    .expect("arquivo");
    std::fs::write(p.caminho().join("nota.txt"), "da pessoa").expect("escrever");
    let out = ed.undo().expect("desfazer").expect("passo");
    assert_eq!(ler(&p, "nota.txt"), None);
    assert_eq!(out.copias.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&out.copias[0]).expect("cópia"),
        "da pessoa"
    );
}

#[test]
fn conteudo_grande_vai_para_o_disco_e_volta() {
    let p = Pasta::nova("grande");
    let mut ed = editor(&p);
    let grande = vec![7u8; world::edit::EM_MEMORIA_MAX + 10];
    ed.apply_files(
        vec![EdicaoArquivo::escrever("assets/m.glb", grande.clone())],
        Author::User,
        "",
    )
    .expect("arquivo");
    ed.apply_files(
        vec![EdicaoArquivo::apagar("assets/m.glb")],
        Author::User,
        "",
    )
    .expect("apagar");
    assert!(!p.caminho().join("assets/m.glb").exists());
    ed.undo().expect("desfazer");
    let volta = std::fs::read(p.caminho().join("assets/m.glb")).expect("ler");
    assert_eq!(volta, grande);
}

fn altura(w: &world::World, id: &str) -> f32 {
    w.entity(id).expect("entidade").transform.translation.y
}

#[test]
fn no_chao_reassenta_ao_mover_e_volta_ao_desfazer() {
    let mut c: Scene = cena();
    c.entidades.retain(|e| e.id != "monte");
    // degrau de 1 m para x > 2
    c.entidades.push(
        SceneEntity::new(
            "degrau",
            EntityKind::Gerador {
                tipo: "caixa_estatica".into(),
                params: Value::map_from([
                    ("material", Value::from("pedra")),
                    ("meia", Value::Vec3(Vec3::new(2.0, 1.0, 2.0))),
                ]),
            },
        )
        .at(Vec3::new(4.0, 0.0, 0.0)),
    );
    let mut b = bloco("b", "madeira", 0.4);
    b.tags.push(TAG_NO_CHAO.into());
    c.entidades.push(b);
    let mut ed: SceneEditor = SceneEditor::new(c.clone());
    let mut w = mundo(c);
    let y0 = altura(&w, "b");
    let mut t = ed.scene().entity("b").expect("b").transform;
    t.translation.x = 4.0;
    let op = SceneOp::Transformar {
        id: "b".into(),
        transform: t,
    };
    ed.apply(op.clone(), Author::User).expect("cena");
    w.apply_scene_op(&op).expect("mundo");
    let y1 = altura(&w, "b");
    assert!((y1 - y0 - 1.0).abs() < 0.05, "subiu no degrau: {y0} → {y1}");
    let out = ed.undo().expect("desfazer").expect("passo");
    let mut copia = ed.scene().clone();
    let feita = world::edit::apply_op(&mut copia, &out.inversa)
        .expect("inversa")
        .inversa;
    w.apply_scene_op(&feita).expect("mundo");
    assert!((altura(&w, "b") - y0).abs() < 0.02);
}
