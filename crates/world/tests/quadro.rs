//! O quadro publicado: par, revisões, reaproveitamento e fidelidade ao mundo.

mod comum;

use comum::{bloco, cena, mundo};
use glam::Vec3;
use sim_core::BodyId;
use std::sync::Arc;
use std::time::{Duration, Instant};
use world::quadro::{HISTORICO, OpcoesDepuracao, Publicador, RitmoQuadro};
use world::{EntityKind, LightDef, SceneEntity, SceneOp, Value};

fn tocando(acumulado_s: f64, atraso_s: f64) -> RitmoQuadro {
    RitmoQuadro {
        tocando: true,
        acumulado_s,
        atraso_s,
        ..RitmoQuadro::default()
    }
}

#[test]
fn par_guarda_os_dois_ultimos_passos() {
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    p.publicar(&w, tocando(0.0, 0.0), None);
    assert!(Arc::ptr_eq(&v.par().anterior, &v.par().atual));
    assert!(!v.par().interpolavel());
    for _ in 0..3 {
        w.step();
        p.publicar(&w, tocando(0.0, 0.0), None);
    }
    let par = v.par();
    assert!(par.interpolavel());
    assert_eq!((par.anterior.passo, par.atual.passo), (2, 3));
    assert_eq!(par.atual.particulas.pos, w.sim.particles.pos);
}

#[test]
fn republicar_o_mesmo_passo_mantem_o_anterior() {
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    p.publicar(&w, tocando(0.0, 0.0), None);
    w.step();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let antes = v.par();
    w.apply_scene_op(&SceneOp::AdicionarEntidade {
        entidade: bloco("novo", "pedra", 0.4).at(Vec3::new(3.0, 1.0, 0.0)),
        indice: None,
    })
    .expect("operação");
    p.publicar(&w, tocando(0.0, 0.0), None);
    let depois = v.par();
    assert_eq!(depois.anterior.passo, antes.anterior.passo);
    assert_eq!(depois.atual.passo, antes.atual.passo);
    assert!(depois.atual.numero > antes.atual.numero);
    assert!(depois.atual.entidade("novo").is_some());
}

/// O calor publicado de quem arde é o que as transições soltaram, e publicar não muda a simulação.
#[test]
fn chamas_do_quadro_somam_o_calor_solto() {
    let arder = |publica: bool| {
        let mut c = cena();
        c.entidades
            .push(bloco("lenha", "madeira", 0.4).at(Vec3::new(3.0, 0.3, 0.0)));
        let mut w = mundo(c);
        let madeira = w.materiais.id("madeira");
        for i in 0..w.sim.particles.len() {
            if w.sim.particles.material[i] == madeira {
                w.sim.wake(i as u32);
                w.sim.particles.temperature[i] = 700.0;
            }
        }
        let calor = |w: &world::World| {
            w.extension::<world::ext::materiais::MaterialsExtension>()
                .expect("materiais")
                .stats()
                .1
                .heat_released_j
        };
        let mut p = Publicador::new();
        // dois passos: o primeiro acende, o segundo dá a base da medida
        for _ in 0..2 {
            w.step();
            p.publicar(&w, tocando(0.0, 0.0), None);
        }
        let (antes, mut soma) = (calor(&w), 0f64);
        for _ in 0..60 {
            w.step();
            if publica {
                p.publicar(&w, tocando(0.0, 0.0), None);
                let q = p.vitrine().par().atual.clone();
                soma += (q.particulas.chamas.iter())
                    .map(|c| f64::from(c.1 * q.dt))
                    .sum::<f64>();
            }
        }
        (soma, calor(&w) - antes, w.sim.particles.pos.clone())
    };
    let (soma, solto, pos) = arder(true);
    assert!(solto > 1.0e4, "nada ardeu: {solto} J");
    assert!((soma / solto - 1.0).abs() < 0.03, "{soma} J de {solto} J");
    assert_eq!(pos, arder(false).2);
}

#[test]
fn salto_nao_interpola() {
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    let inicio = w.snapshot("inicio").expect("snapshot");
    for _ in 0..4 {
        w.step();
        p.publicar(&w, tocando(0.0, 0.0), None);
    }
    w.restore(&inicio).expect("restaurar");
    p.saltar();
    p.publicar(&w, tocando(0.008, 0.0), None);
    assert!(!v.par().interpolavel());
    assert_eq!(v.par().alpha(), 1.0);
}

#[test]
fn em_regime_nada_e_alocado() {
    const N: usize = HISTORICO + 1;
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    for _ in 0..8 {
        w.step();
        p.publicar(&w, tocando(0.0, 0.0), None);
    }
    assert_eq!(p.quadros(), N, "os da vitrine e um em montagem");
    let v = p.vitrine();
    let (mut ponteiros, mut capacidades) = (Vec::new(), Vec::new());
    for _ in 0..2 * N {
        w.step();
        p.publicar(&w, tocando(0.0, 0.0), None);
        let q = v.par().atual;
        ponteiros.push(q.particulas.pos.as_ptr() as usize);
        capacidades.push(q.particulas.pos.capacity());
    }
    assert_eq!(
        ponteiros[..N],
        ponteiros[N..],
        "o rodízio reaproveita os vetores"
    );
    assert_eq!(capacidades[..N], capacidades[N..]);
}

#[test]
fn leitor_que_segura_o_par_nao_ve_o_quadro_mudar() {
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    w.step();
    p.publicar(&w, tocando(0.0, 0.0), None);
    w.step();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let preso = v.par();
    let copia = preso.atual.particulas.pos.clone();
    for _ in 0..10 {
        w.step();
        p.publicar(&w, tocando(0.0, 0.0), None);
    }
    assert_eq!(preso.atual.particulas.pos, copia);
    assert!(p.quadros() <= HISTORICO + 4);
}

#[test]
fn compartilhados_so_trocam_quando_mudam() {
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let a = v.par().atual;
    w.step();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let b = v.par().atual;
    assert_eq!(a.materiais.revisao, b.materiais.revisao);
    assert_eq!(a.terreno.revisao, b.terreno.revisao);
    assert_eq!(a.entidades.revisao, b.entidades.revisao);
    assert!(Arc::ptr_eq(&a.entidades.dado, &b.entidades.dado));
    // só a entidade mexida ganha revisão
    w.entity_mut("monte")
        .expect("monte")
        .props
        .insert("vida".into(), Value::Int(3));
    w.step();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let c = v.par().atual;
    assert!(c.entidades.revisao > b.entidades.revisao);
    let rev = |q: &world::QuadroMundo, id: &str| q.entidades.get(id).map(|e| e.revisao);
    assert_eq!(rev(&b, "chao"), rev(&c, "chao"));
    assert_ne!(rev(&b, "monte"), rev(&c, "monte"));
}

#[test]
fn mover_nao_troca_a_parte_fixa() {
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let a = v.par().atual;
    let mut t = w.entity("monte").expect("monte").transform;
    t.translation.x += 2.0;
    w.move_entity("monte", t).expect("mover");
    p.publicar(&w, tocando(0.0, 0.0), None);
    let b = v.par().atual;
    assert_eq!(a.entidades.revisao, b.entidades.revisao);
    let x = b.entidade("monte").expect("monte").1;
    assert!((x.pose.translation.x - t.translation.x).abs() < 1e-5);
}

#[test]
fn luzes_chegam_ao_quadro() {
    let mut c = cena();
    c.entidades.push(
        SceneEntity::new(
            "lampada",
            EntityKind::Luz(LightDef {
                intensidade: 7.0,
                ..LightDef::default()
            }),
        )
        .at(Vec3::new(1.0, 3.0, 0.0)),
    );
    let mut w = mundo(c);
    let mut p = Publicador::new();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let q = p.vitrine().par().atual;
    assert_eq!(q.luzes.len(), 1);
    assert_eq!(q.luzes[0].intensidade, 7.0);
    assert!(q.luzes[0].ligada);
    let props = &mut w.entity_mut("lampada").expect("lâmpada").props;
    props.insert("ligada".into(), Value::Bool(false));
    p.publicar(&w, tocando(0.0, 0.0), None);
    assert!(!p.vitrine().par().atual.luzes[0].ligada);
}

#[test]
fn alpha_desconta_o_atraso_e_fica_na_faixa() {
    let mut w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    w.step();
    p.publicar(&w, tocando(0.0, 0.0), None);
    w.step();
    let base = Instant::now();
    let r = RitmoQuadro {
        base,
        ..tocando(0.004, 0.004)
    };
    p.publicar(&w, r, None);
    let par = v.par();
    let dt = par.atual.dt;
    // recém-publicado: o movimento continua de onde o par anterior parou
    assert!(par.alpha_em(base) < 1e-3);
    let meio = base + Duration::from_secs_f32(dt * 0.5);
    assert!((par.alpha_em(meio) - 0.5).abs() < 0.01);
    assert_eq!(par.alpha_em(base + Duration::from_secs(1)), 1.0);
    v.definir_ritmo(RitmoQuadro::default());
    assert_eq!(v.par().alpha(), 1.0, "parado mostra o último passo");
}

#[test]
fn raio_do_quadro_e_o_do_sim() {
    let mut w = mundo(cena());
    for _ in 0..5 {
        w.step();
    }
    let mut p = Publicador::new();
    p.publicar(&w, tocando(0.0, 0.0), None);
    let q = p.vitrine().par().atual;
    for k in 0..40 {
        let o = Vec3::new(-2.0 + 0.1 * k as f32, 6.0, 0.03 * k as f32);
        let d = Vec3::new(0.02, -1.0, 0.01);
        let a = w.sim.raycast(o, d, 20.0);
        let b = q.raio(o, d, 20.0, BodyId::NONE);
        match (a, b) {
            (Some(a), Some(b)) => assert!((a.t - b.t).abs() < 2e-3, "{} {}", a.t, b.t),
            (a, b) => assert_eq!(a.is_some(), b.is_some()),
        }
    }
}

#[test]
fn restricoes_so_com_a_depuracao_ligada() {
    let w = mundo(cena());
    let mut p = Publicador::new();
    let v = p.vitrine();
    p.publicar(&w, tocando(0.0, 0.0), None);
    assert!(v.par().atual.restricoes.is_empty());
    v.definir_depuracao(OpcoesDepuracao {
        restricoes: true,
        regioes: true,
    });
    p.publicar(&w, tocando(0.0, 0.0), None);
    assert!(!v.par().atual.regioes.is_empty());
}

#[test]
fn revisoes_nao_se_repetem_entre_publicadores() {
    let w = mundo(cena());
    let (a, b) = (
        world::QuadroMundo::de_mundo(&w),
        world::QuadroMundo::de_mundo(&w),
    );
    assert_ne!(a.entidades.revisao, b.entidades.revisao);
    assert_ne!(a.terreno.revisao, b.terreno.revisao);
}

#[test]
fn definir_pose_nao_mexe_nas_luzes_do_modelo() {
    use sim_core::Transform;
    use world::quadro::InstanciaLuz;
    let mut c = cena();
    c.entidades.push(SceneEntity::new(
        "lampada",
        EntityKind::Luz(LightDef::default()),
    ));
    let mut q = Arc::try_unwrap(world::QuadroMundo::de_mundo(&mundo(c))).expect("quadro solto");
    let i = q.entidades.indice("lampada").expect("lâmpada");
    q.luzes.push(InstanciaLuz {
        entidade: i,
        def: Arc::new(LightDef::default()),
        pose: Transform::default(),
        interno_deg: Some(20.0),
        intensidade: 1.0,
        ligada: true,
    });
    let nova = Transform {
        translation: Vec3::new(5.0, 0.0, 0.0),
        ..Transform::default()
    };
    q.definir_pose(i, nova, Vec3::ZERO);
    assert_eq!(q.luzes[0].pose, nova);
    assert_eq!(q.luzes[1].pose, Transform::default());
    let f = q.guardar_pesos([0.25, 0.5]);
    assert_eq!(f.de(&q.pesos), [0.25, 0.5]);
}

#[test]
fn publicar_nao_muda_o_mundo() {
    let (mut a, mut b) = (mundo(cena()), mundo(cena()));
    let mut p = Publicador::new();
    for _ in 0..30 {
        a.step();
        b.step();
        p.publicar(&b, tocando(0.0, 0.0), None);
    }
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn passo_na_cpu_nao_oferece_posicoes_da_gpu() {
    let mut w = mundo(cena());
    w.step();
    assert!(world::QuadroMundo::de_mundo(&w).posicoes_gpu.is_none());
}

/// A aparência de um corpo é só desenho: chega ao quadro e a simulação sai igual, bit a bit.
#[test]
fn aparencia_nao_muda_a_simulacao() {
    let rodar = |aparencia: Option<&str>| {
        let mut def = Value::map_from([
            ("species", Value::from("Humanoid")),
            ("height", Value::from(1.7)),
            ("mass", Value::from(68.0)),
        ]);
        if let (Some(a), Value::Map(m)) = (aparencia, &mut def) {
            m.insert("aparencia".into(), Value::from(a));
        }
        let mut c = cena();
        c.entidades.push(
            SceneEntity::new(
                "pessoa",
                EntityKind::Corpo {
                    def,
                    controlador: None,
                },
            )
            .at(Vec3::new(2.5, 1.0, 0.0)),
        );
        let mut w = mundo(c);
        w.step_n(90);
        let q = world::QuadroMundo::de_mundo(&w);
        let k = q.entidades.indice("pessoa").expect("pessoa no quadro") as usize;
        let corpo = q.entidades.lista[k].articulado.clone().expect("corpo");
        let n = corpo.instancia.particles.len();
        (w.sim.state_hash(), n, corpo.aparencia.clone())
    };
    let (sem, com) = (rodar(None), rodar(Some("modelos/pessoa.glb")));
    assert!(sem.1 > 100);
    assert_eq!((sem.0, sem.1), (com.0, com.1));
    assert_eq!(
        (sem.2, com.2.as_deref()),
        (None, Some("modelos/pessoa.glb"))
    );
}
