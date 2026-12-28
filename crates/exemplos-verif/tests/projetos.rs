//! Todo projeto entregue abre e valida: exemplos e modelos de jogo. As partidas completas ficam em
//! `--example verificar_projetos`; aqui só se joga a sala de teste da porta.

use exemplos_verif::{modelos_de_jogo, pasta_exemplos, validacao};
use std::path::PathBuf;

fn exemplos() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(pasta_exemplos())
        .expect("pasta exemplos/")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("projeto.evengia.ron").is_file())
        .collect();
    v.sort();
    v
}

fn conferir(projetos: Vec<PathBuf>) {
    let ruins: Vec<String> = projetos
        .iter()
        .filter_map(|p| {
            let r = validacao::validar(p);
            (!r.ok()).then(|| format!("{}:\n  {}", p.display(), r.erros.join("\n  ")))
        })
        .collect();
    assert!(ruins.is_empty(), "{}", ruins.join("\n"));
}

#[test]
fn exemplos_validam() {
    let v = exemplos();
    assert_eq!(v.len(), 7);
    conferir(v);
}

#[test]
fn modelos_de_jogo_validam() {
    let v = modelos_de_jogo();
    assert_eq!(v.len(), 5);
    conferir(v);
}

/// O que o contrato pede de cada modelo, além de validar.
#[test]
fn modelos_de_jogo_estao_completos() {
    for m in modelos_de_jogo() {
        for f in [
            "ROTEIRO.md",
            "controles.ron",
            "testes/vencer.partida.ron",
            "testes/perder.partida.ron",
            "ui/menu_principal.ui.ron",
            "ui/hud.ui.ron",
            "ui/pausa.ui.ron",
            "ui/opcoes.ui.ron",
            "ui/vitoria.ui.ron",
            "ui/derrota.ui.ron",
        ] {
            assert!(m.join(f).is_file(), "{}: falta {f}", m.display());
        }
    }
}

/// Os GLB seguem o glTF (frente +Z) e o importador os vira para -Z: a mão direita fica em +X e as
/// rodas dianteiras em -Z. Cada um tem a origem registrada.
#[test]
fn modelos_importados_olham_para_a_frente_da_engine() {
    let mut vistos = 0;
    for projeto in exemplos().into_iter().chain(modelos_de_jogo()) {
        let Ok(pasta) = std::fs::read_dir(projeto.join("assets")) else {
            continue;
        };
        let origens =
            std::fs::read_to_string(projeto.join("assets/procedencia.ron")).unwrap_or_default();
        for arq in pasta.filter_map(Result::ok) {
            let nome = arq.file_name().to_string_lossy().to_string();
            if !nome.ends_with(".glb") {
                continue;
            }
            let rel = format!("assets/{nome}");
            assert!(origens.contains(&rel), "{rel} sem procedência");
            let m = import::modelo::carregar(&projeto, &rel).expect("modelo importa");
            let no = |n: &str| {
                m.nos
                    .iter()
                    .find(|x| x.nome == n)
                    .map(|x| x.local.translation)
            };
            if let Some(mut i) = m.nos.iter().position(|x| x.nome == "hand_r") {
                let mut mao = m.nos[i].local.matrix();
                while let Some(pai) = m.nos[i].pai {
                    i = pai as usize;
                    mao = m.nos[i].local.matrix() * mao;
                }
                assert!(mao.w_axis.x > 0.0, "{rel}: mão direita em {}", mao.w_axis);
                vistos += 1;
            }
            if let Some(roda) = no("roda_fd") {
                assert!(roda.x > 0.0 && roda.z < 0.0, "{rel}: roda em {roda}");
                vistos += 1;
            }
        }
    }
    assert!(vistos > 0);
}

fn jogar_porta(partida: &str) {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dados/porta_com_morto");
    let p = exemplos_verif::partida::Partida::carregar(&raiz.join("testes").join(partida))
        .expect("partida");
    let s = exemplos_verif::partida::jogar(&raiz, &p);
    assert!(s.is_ok(), "{:#}", s.err().expect("erro"));
}

/// Três mortos tapando um vão de 1,8 m não trancam a fase: um inimigo e o jogador passam, com a física e a
/// navegação de verdade.
#[test]
fn mortos_no_vao_nao_barram_a_passagem() {
    jogar_porta("passa.partida.ron");
}

/// O mesmo numa porta comum, de 1 m.
#[test]
fn inimigo_passa_por_morto_em_porta_de_1_m() {
    jogar_porta("porta_1m.partida.ron");
}

/// O quadro publicado, que é o que o render recebe, manda desenhar o modelo desta entidade.
fn na_tela(w: &world::World<game::GameRules>, id: &str) -> bool {
    let mut p = world::Publicador::new();
    p.publicar(w, world::RitmoQuadro::default(), None);
    let q = p.vitrine().par().atual;
    let i = q.entidades.indice(id);
    q.modelos.iter().any(|m| Some(m.entidade) == i && m.visivel)
}

/// Salvar com o morto no chão e reabrir: ele continua lá, sem barrar, e ainda dá saque e recebe tiro.
#[test]
fn morto_no_chao_sobrevive_a_salvar_e_reabrir() {
    use agents::sessao::Sessao;
    use game::comandos;
    use glam::Vec3;
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dados/porta_com_morto");
    let mut s = Sessao::abrir(&raiz, None).expect("abrir");
    s.imprimir = false;
    s.rodar(0.5);
    s.engine
        .apply_input(comandos::atacar("jogador", "porteiro"))
        .expect("tiro");
    s.rodar(1.5);
    assert!(s.cond("dead('porteiro')"));
    let onde = s.pos("porteiro").expect("corpo");
    assert!(
        s.engine.world().encaixe("porteiro").is_some(),
        "ainda barra"
    );
    assert!(
        na_tela(s.engine.world(), "porteiro"),
        "o corpo não é desenhado"
    );
    let salvo = s.engine.snapshot("teste").expect("salvar");

    let mut s = Sessao::abrir(&raiz, None).expect("reabrir");
    s.imprimir = false;
    s.engine.restore_snapshot(&salvo).expect("carregar");
    s.rodar(0.3);
    assert!(s.cond("dead('porteiro') and exists('porteiro')"));
    assert!(s.pos("porteiro").expect("corpo").distance(onde) < 0.05);
    assert!(
        s.engine.world().encaixe("porteiro").is_some(),
        "voltou a barrar"
    );
    assert!(
        na_tela(s.engine.world(), "porteiro"),
        "o corpo sumiu da tela ao carregar"
    );
    // tiro no corpo: marca nele, e não na parede atrás
    let mut mira = comandos::atacar("jogador", "");
    if let world::InputEvent::Jogo { dados, .. } = &mut mira {
        let olho = s.pos("jogador").expect("jogador") + Vec3::Y * 1.6;
        let alvo = onde + Vec3::Y * 0.18;
        dados.insert("origem".into(), world::Value::Vec3(olho));
        dados.insert(
            "direcao".into(),
            world::Value::Vec3((alvo - olho).normalize()),
        );
    }
    s.engine.apply_input(mira).expect("tiro");
    let marcou = s
        .passo()
        .iter()
        .any(|e| e.tipo == "combat.impact" && e.alvo == "porteiro");
    assert!(marcou, "o tiro não achou o corpo");
    // passa por cima, e o saque ainda está nele
    assert!(
        s.andar_ate("jogador", Vec3::new(0.0, 0.0, 1.2), 0.3, 10.0)
            .expect("andar")
    );
    s.engine
        .apply_input(comandos::interagir("jogador", "revistar", Some("porteiro")))
        .expect("revistar");
    s.passo();
    assert!(s.cond("has('jogador', 'chave')"));
    // só o morto pode barrar: o outro, vivo, também quer o vão
    s.engine.despawn("outro").expect("tirar");
    s.passo();
    assert!(
        s.andar_ate("jogador", Vec3::new(0.0, 0.0, -4.0), 0.4, 10.0)
            .expect("andar"),
        "o corpo barrou depois de carregar"
    );
}

/// Um só dos dois do lado de lá da porta de 1 m (`fica`), e o jogador do lado de cá.
fn abrir_encontro(fica: &str, sai: &str) -> agents::sessao::Sessao {
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dados/porta_com_morto");
    let mut s =
        agents::sessao::Sessao::abrir(&raiz, Some("cenas/encontro.scene.ron")).expect("abrir");
    s.imprimir = false;
    s.engine.despawn(sai).expect("tirar");
    assert!(s.pos(fica).is_some());
    s.rodar(0.1);
    s
}

/// Quem persegue para atacar não abre caminho: o jogador só passa por ele recuando ou o derrubando. E não fica
/// preso no vão estreito em que os dois se encontram.
#[test]
fn quem_ataca_nao_sai_da_frente_nem_prende_no_vao() {
    use game::comandos;
    use glam::Vec3;
    let mut s = abrir_encontro("outro", "amigo");
    // os dois chegam juntos ao vão
    let passou = s
        .andar_ate("jogador", Vec3::new(0.0, 0.0, -4.0), 0.4, 6.0)
        .expect("andar");
    let (eu, ele) = (s.pos("jogador").unwrap(), s.pos("outro").unwrap());
    println!("no vão: jogador {eu:.2}, inimigo {ele:.2}");
    assert!(!passou, "o inimigo saiu da frente");
    assert!(eu.z.abs() < 1.0 && ele.z.abs() < 1.5, "não se encontraram");
    // empurrando mais, ele não cede
    s.andar_ate("jogador", Vec3::new(0.0, 0.0, -4.0), 0.4, 2.0)
        .expect("andar");
    let andou = s.pos("outro").unwrap().distance(ele);
    println!("empurrado por 2 s, o inimigo andou {andou:.2} m");
    assert!(andou < 0.3, "o inimigo cedeu {andou} m");
    assert!(
        s.andar_ate("jogador", Vec3::new(0.0, 0.0, 4.0), 0.4, 4.0)
            .expect("andar"),
        "preso no vão: não consegue recuar, em {}",
        s.pos("jogador").unwrap()
    );
    s.engine
        .apply_input(comandos::atacar("jogador", "outro"))
        .expect("tiro");
    s.rodar(1.0);
    assert!(s.cond("dead('outro')"));
    assert!(
        s.andar_ate("jogador", Vec3::new(0.0, 0.0, -4.0), 0.4, 6.0)
            .expect("andar"),
        "derrubado, ele ainda barra"
    );
}

/// Quem acompanha o jogador sai do vão estreito para ele passar.
#[test]
fn quem_acompanha_sai_do_vao() {
    use glam::Vec3;
    let mut s = abrir_encontro("amigo", "outro");
    s.engine
        .follow("amigo", "jogador", &api::FollowOptions::default())
        .expect("seguir");
    assert!(
        s.andar_ate("jogador", Vec3::new(0.0, 0.0, 1.8), 0.3, 6.0)
            .expect("andar")
    );
    s.rodar(3.0);
    let (eu, ela) = (s.pos("jogador").unwrap(), s.pos("amigo").unwrap());
    println!("esperando: jogador {eu:.2}, quem acompanha {ela:.2}");
    let passou = s
        .andar_ate("jogador", Vec3::new(0.0, 0.0, -4.0), 0.4, 8.0)
        .expect("andar");
    let (eu, ela) = (s.pos("jogador").unwrap(), s.pos("amigo").unwrap());
    println!("depois: jogador {eu:.2}, quem acompanha {ela:.2}");
    assert!(passou, "quem acompanha trancou a porta: {eu} e {ela}");
}

/// Quem morre cai na direção do golpe, sem atravessar parede, e a arma fica ao lado, não em cima dele.
#[test]
fn queda_segue_o_golpe_e_respeita_a_parede() {
    use agents::sessao::Sessao;
    use game::comandos;
    use glam::Vec3;
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dados/queda");
    let mut s = Sessao::abrir(&raiz, None).expect("abrir");
    s.imprimir = false;
    s.rodar(0.5);
    let mut quedas = std::collections::BTreeSet::new();
    for alvo in [
        "aberto",
        "de_costas",
        "virado_a",
        "virado_b",
        "parede",
        "corredor",
    ] {
        let x = s.pos(alvo).expect("alvo").x;
        let mut t = s
            .engine
            .world()
            .entity("jogador")
            .expect("jogador")
            .transform;
        t.translation = Vec3::new(x, 0.05, 7.0);
        s.engine.teleportar("jogador", t).expect("ir");
        s.rodar(0.3);
        s.engine
            .apply_input(comandos::atacar("jogador", alvo))
            .expect("tiro");
        s.rodar(2.5);
        assert!(s.cond(&format!("dead('{alvo}')")), "{alvo}");
        let w = s.engine.world();
        let clipe = w.clipe_atual(alvo).expect("clipe").to_string();
        quedas.insert(clipe.clone());
        let giro = w.entity(alvo).expect("corpo").transform.rotation;
        let cabeca = giro
            * match clipe.as_str() {
                "morrer" => Vec3::Z,
                "morrer_frente" => Vec3::NEG_Z,
                "morrer_direita" => Vec3::X,
                "morrer_esquerda" => Vec3::NEG_X,
                outro => panic!("{alvo}: clipe '{outro}'"),
            };
        // o tiro vai para -Z: em campo aberto, a cabeça de todos vai para lá
        if !matches!(alvo, "parede" | "corredor") {
            assert!(
                cabeca.z < -0.9,
                "{alvo}: '{clipe}' leva a cabeça para {cabeca}"
            );
        }
        let corpo = s.pos(alvo).expect("corpo");
        for (parte, d) in [("cabeça", cabeca), ("pés", -cabeca)] {
            let h = w.raio(corpo + Vec3::Y * 0.4, d, 0.9, &[alvo]);
            assert!(
                h.is_none(),
                "{alvo}, {clipe}: {parte} a {:.2} m do quadril dentro de '{}'",
                h.as_ref().map_or(0.0, |h| h.distancia),
                h.as_ref().map_or("", |h| h.entidade.as_str())
            );
        }
        let arma = w
            .entities
            .values()
            .filter(|e| e.tags.iter().any(|t| t == "arma_solta"))
            .map(|e| e.transform.translation - corpo)
            .min_by(|a, b| a.length().total_cmp(&b.length()))
            .expect("arma no chão");
        let do_lado = (arma - cabeca * arma.dot(cabeca)) * Vec3::new(1.0, 0.0, 1.0);
        assert!(
            do_lado.length() > 0.3,
            "{alvo}, {clipe}: arma a {:.2} m do eixo do corpo",
            do_lado.length()
        );
    }
    assert_eq!(quedas.len(), 4, "finais vistos: {quedas:?}");
}

/// Registro lido de volta pelo teste.
#[derive(Clone, Default)]
struct Registro(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Registro {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("registro").extend_from_slice(b);
        Ok(b.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A arma de quem cai entre caixotes nasce onde cabe. Dentro de um deles, a física a tirava girando até 17 graus por
/// passo, sem velocidade nenhuma, e a peça era refeita a cada empurrão.
#[test]
fn arma_solta_nasce_onde_cabe() {
    use agents::sessao::Sessao;
    use game::comandos;
    let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/dados/queda");
    let registro = Registro::default();
    let r = registro.clone();
    let quem = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::WARN)
        .with_writer(move || r.clone())
        .finish();
    let _quem = tracing::subscriber::set_default(quem);
    let mut s = Sessao::abrir(&raiz, Some("cenas/caixotes.scene.ron")).expect("abrir");
    s.imprimir = false;
    s.rodar(0.5);
    let mut t = (s.engine.world().entity("jogador").expect("jogador")).transform;
    t.translation = glam::Vec3::new(-6.0, 0.05, 7.0);
    s.engine.teleportar("jogador", t).expect("ir");
    s.rodar(0.3);
    s.engine
        .apply_input(comandos::atacar("jogador", "aberto"))
        .expect("tiro");
    let (mut caiu, mut refeita, mut maior, mut coube) = (0, 0, 0.0f32, false);
    let mut antes: Option<glam::Quat> = None;
    for _ in 0..180 {
        for e in s.passo() {
            if e.tipo == "combat.drop" {
                let w = s.engine.world();
                let t = w.entity("rifle_solta").expect("arma").transform;
                (caiu, coube) = (caiu + 1, w.cabe("rifle_solta", &t, &[]));
            }
            refeita += usize::from(e.tipo == "scene.entity_rebuilt");
        }
        let giro = (s.engine.world().entity("rifle_solta/arma")).map(|e| e.transform.rotation);
        if let (Some(a), Some(b)) = (antes, giro) {
            maior = maior.max(a.angle_between(b).to_degrees());
        }
        antes = giro;
    }
    let log = String::from_utf8_lossy(&registro.0.lock().expect("registro")).into_owned();
    println!("coube: {coube}, refeita {refeita} vezes, {maior:.1} graus no maior passo\n{log}");
    assert_eq!(caiu, 1);
    assert!(coube, "nasceu dentro de um caixote");
    assert!(antes.is_some(), "a arma sumiu");
    assert!(!log.contains("girou"), "{log}");
    assert_eq!(refeita, 0, "a arma foi refeita");
}

/// Um material próprio do projeto que queima precisa de regra que o acenda: as regras citam cada material pelo
/// nome, e a cópia de uma folha da engine fica de fora sem aviso nenhum.
#[test]
fn material_que_queima_tem_regra_que_acende() {
    let mut sem = Vec::new();
    for p in exemplos().into_iter().chain(modelos_de_jogo()) {
        let lib =
            materials::MaterialLibrary::load_with_builtin(&[p.join("materiais"), p.join("regras")]);
        let acende: Vec<&String> = (lib.rules().rules.iter())
            .filter(|r| {
                (r.then.iter()).any(|a| matches!(a, materials::rules::Action::Ignite { .. }))
            })
            .flat_map(|r| &r.materials)
            .collect();
        for d in lib.registry().defs() {
            let do_projeto = p
                .join("materiais")
                .join(format!("{}.material.ron", d.name))
                .is_file();
            let f = &d.physics;
            if do_projeto
                && f.ignition_point.is_finite()
                && f.heat_value > 0.0
                && !acende.contains(&&d.name)
            {
                sem.push(format!("{}: {}", p.display(), d.name));
            }
        }
    }
    assert!(sem.is_empty(), "nunca acendem: {sem:?}");
}
