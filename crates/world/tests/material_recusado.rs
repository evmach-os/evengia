//! Um material com o que esta engine não conhece fica à vista enquanto o arquivo estiver assim, e sai quando é
//! corrigido.

mod comum;

use comum::{Pasta, cena};
use world::ext::materiais::CAMPO_DESCONHECIDO;
use world::{Severity, World, WorldOptions};

#[test]
fn problema_diz_arquivo_e_campo_ate_ser_corrigido() {
    let p = Pasta::nova("material-recusado");
    let pasta = p.caminho().join("materiais");
    std::fs::create_dir_all(&pasta).expect("pasta");
    let arquivo = pasta.join("lodo.material.ron");
    let com = |campo: &str| {
        let t = format!("(version: 1, name: \"lodo\", physics: (density: 1500.0, {campo}: 0.5))");
        // a recarga olha data e tamanho: `frictoin` e `friction` têm o mesmo tamanho, e a data precisa mudar
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(&arquivo, t).expect("grava");
    };
    com("aderencia_magnetica");
    let opts = WorldOptions {
        raiz: Some(p.caminho().to_path_buf()),
        ..WorldOptions::default()
    };
    let mut w: World = World::from_scene(cena(), opts).expect("mundo");
    let problemas = |w: &World| w.materials_extension().expect("extensão").problemas();
    let r = problemas(&w);
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0].arquivo, "materiais/lodo.material.ron");
    assert_eq!(
        (r[0].severidade, r[0].codigo.as_str()),
        (Severity::Aviso, CAMPO_DESCONHECIDO)
    );
    assert!(r[0].mensagem.contains("`aderencia_magnetica`"), "{r:?}");
    // o material nasce mesmo assim
    let id = w.materiais.try_id("lodo").expect("o lodo existe");
    assert_eq!(w.materiais.get(id).physics.density, 1500.0);

    com("frictoin");
    w.reload_materials();
    let r = problemas(&w);
    assert_eq!((r.len(), r[0].severidade), (1, Severity::Erro), "{r:?}");

    com("friction");
    w.reload_materials();
    assert!(problemas(&w).is_empty());
}
