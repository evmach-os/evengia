//! Regras de pancada, sujeira e água sobre a física de verdade: efeito, condição e consequência.

use agents::sessao::Sessao;
use game::{Effect, comandos};

fn abrir() -> Sessao {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dados/superficies");
    let mut s = Sessao::abrir(&raiz, None).expect("abrir");
    s.imprimir = false;
    s.rodar(0.1);
    s
}

/// Efeitos no formato em que se escrevem na cena.
fn fazer(s: &mut Sessao, efeitos: &str) {
    let e: Vec<Effect> = ron::from_str(efeitos).expect("efeitos");
    s.engine
        .apply_input(comandos::efeitos(&e, "", "").expect("json"))
        .expect("aplicar");
    s.passo();
}

#[test]
fn sujar_e_limpar_mudam_a_condicao() {
    let mut s = abrir();
    assert!(s.cond("sujeira('lata', 'lama') == 0"));
    fazer(
        &mut s,
        r#"[Sujar(entidade: "lata", canal: Lama, quanto: 0.8)]"#,
    );
    assert!(s.cond("sujeira('lata', 'lama') > 0.6 and sujeira('lata', 'poeira') < 0.1"));
    fazer(&mut s, r#"[Limpar(entidade: "lata", canal: Some(Lama))]"#);
    assert!(s.cond("sujeira('lata', 'lama') < 0.05"));
    // mancha pequena: só um pedaço do modelo
    fazer(
        &mut s,
        r#"[Sujar(entidade: "lata", canal: Fuligem, ponto: Some((0.5, 0.0, 0.0)), raio: 0.3)]"#,
    );
    assert!(s.cond("sujeira('lata', 'fuligem') > 0 and sujeira('lata', 'fuligem') < 0.5"));
}

#[test]
fn amassar_da_dano_e_reparar_desfaz() {
    let mut s = abrir();
    fazer(
        &mut s,
        r#"[Amassar(entidade: "lata", energia: 40000.0, ponto: (-0.5, 0.0, 0.0), direcao: (1.0, 0.0, 0.0))]"#,
    );
    assert!(s.cond("dano_de('lata') > 0"));
    fazer(&mut s, r#"[Reparar(entidade: "lata")]"#);
    assert!(s.cond("dano_de('lata') == 0"));
}

#[test]
fn encharcado_queima_menos_e_esfria_mais() {
    let mut s = abrir();
    fazer(&mut s, r#"[Molhar(entidade: "molhada")]"#);
    assert!(s.cond("molhado('molhada') > 0.5 and molhado('seca') < 0.1"));
    fazer(
        &mut s,
        r#"[Ferir(entidade: "molhada", quantidade: 40.0, tipo: "fogo"), Ferir(entidade: "seca", quantidade: 40.0, tipo: "fogo")]"#,
    );
    assert!(s.cond("health('molhada') == 80 and health('seca') == 60"));
    // corte não muda com água
    fazer(
        &mut s,
        r#"[Ferir(entidade: "molhada", quantidade: 10.0, tipo: "corte")]"#,
    );
    assert!(s.cond("health('molhada') == 70"));
    s.rodar(3.0);
    assert!(s.cond("prop('molhada', 'calor') < prop('seca', 'calor_seco') - 10"));
    fazer(&mut s, r#"[Secar(entidade: "molhada")]"#);
    assert!(s.cond("molhado('molhada') < 0.05"));
}
