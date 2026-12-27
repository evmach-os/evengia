//! Comportamento da física rígida: repouso, rampa, degrau, pulo, projétil, juntas, veículo,
//! determinismo e snapshot, em 3D e 2D.

use glam::{Quat, Vec3};
use rigid::*;

const DT: f32 = 1.0 / 60.0;
const G: Vec3 = Vec3::new(0.0, -9.81, 0.0);

fn mundo(d: Dimensao) -> MundoRigido {
    let mut m = MundoRigido::novo(d, G, 0.0);
    m.criar(&CorpoDesc {
        forma: Forma::Caixa(Vec3::new(50.0, 0.5, 50.0)),
        posicao: Vec3::new(0.0, -0.5, 0.0),
        ..CorpoDesc::default()
    })
    .expect("chão");
    m
}

fn caixa(m: &mut MundoRigido, p: Vec3) -> CorpoId {
    m.criar(&CorpoDesc {
        movimento: Movimento::Dinamico,
        posicao: p,
        densidade: 600.0,
        ..CorpoDesc::default()
    })
    .expect("caixa")
}

fn params() -> ParamsPersonagem {
    ParamsPersonagem {
        altura: 1.8,
        raio: 0.3,
        massa: 75.0,
        velocidade: 4.0,
        corrida: 7.0,
        agachado: 2.0,
        aceleracao: 40.0,
        controle_no_ar: 0.35,
        pulo: 1.1,
        pulos_extras: 0,
        preparo_pulo: 0.0,
        tolerancia_pulo: 0.1,
        gravidade: 1.5,
        rampa_max: 48f32.to_radians(),
        degrau: 0.35,
        nada_acima: 0.6,
    }
}

fn personagem(m: &mut MundoRigido, p: Vec3) -> Personagem {
    Personagem::criar(m, &params(), p, Quat::IDENTITY, Camadas::default()).expect("personagem")
}

fn andar(m: &mut MundoRigido, j: &mut Personagem, e: EntradaPersonagem, passos: u32) {
    for _ in 0..passos {
        j.atualizar(m, &params(), &e, DT).expect("passo");
        m.passo(DT);
    }
}

fn pes(m: &MundoRigido, j: &Personagem) -> Vec3 {
    m.estado(j.corpo).expect("personagem").posicao
}

fn para(d: Vec3) -> EntradaPersonagem {
    EntradaPersonagem {
        direcao: d,
        ..EntradaPersonagem::default()
    }
}

#[test]
fn caixa_cai_e_repousa_nas_duas_dimensoes() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let mut m = mundo(d);
        let c = caixa(&mut m, Vec3::new(0.0, 3.0, 0.0));
        let mut contatos = 0;
        for _ in 0..300 {
            for e in m.passo(DT) {
                contatos += matches!(e, EventoRigido::ContatoInicio { .. }) as u32;
            }
        }
        let e = m.estado(c).expect("caixa");
        assert!((e.posicao.y - 0.5).abs() < 0.02, "{d:?}: {e:?}");
        assert!(e.velocidade.length() < 0.02, "{d:?}: {e:?}");
        assert!(contatos >= 1, "{d:?}");
        assert!((e.massa - 600.0).abs() < 1.0, "{d:?}: {}", e.massa);
    }
}

#[test]
fn personagem_fica_em_pe_e_para() {
    let mut m = mundo(Dimensao::D3);
    let mut j = personagem(&mut m, Vec3::new(0.0, 0.5, 0.0));
    andar(&mut m, &mut j, para(Vec3::ZERO), 90);
    assert!(j.no_chao);
    assert!(pes(&m, &j).y.abs() < 0.02, "{}", pes(&m, &j));
    andar(&mut m, &mut j, para(Vec3::X), 60);
    assert!((j.velocidade.x - 4.0).abs() < 0.1, "{}", j.velocidade);
    andar(&mut m, &mut j, para(Vec3::ZERO), 30);
    assert!(j.velocidade.length() < 0.01, "{}", j.velocidade);
}

fn mundo_plano(d: Dimensao) -> MundoRigido {
    let mut m = MundoRigido::novo(d, G, 0.0);
    m.criar(&CorpoDesc {
        forma: Forma::Semiespaco { normal: Vec3::Y },
        ..CorpoDesc::default()
    })
    .expect("plano");
    m
}

/// O chão de toda cena nova é um plano infinito.
#[test]
fn personagem_fica_no_plano_infinito() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let mut m = mundo_plano(d);
        let mut j = personagem(&mut m, Vec3::new(0.0, 3.0, 0.0));
        andar(&mut m, &mut j, para(Vec3::ZERO), 120);
        assert!(j.no_chao, "{d:?}: {}", pes(&m, &j));
        assert!(pes(&m, &j).y.abs() < 0.02, "{d:?}: {}", pes(&m, &j));
        andar(&mut m, &mut j, para(Vec3::X), 60);
        let p = pes(&m, &j);
        assert!(p.x > 3.0 && p.y.abs() < 0.02, "{d:?}: {p}");
    }
}

#[test]
fn personagem_enterrado_no_plano_sai_por_cima() {
    let mut m = mundo_plano(Dimensao::D3);
    let mut j = personagem(&mut m, Vec3::new(0.0, -0.4, 0.0));
    andar(&mut m, &mut j, para(Vec3::ZERO), 60);
    assert!(pes(&m, &j).y.abs() < 0.05, "{}", pes(&m, &j));
}

#[test]
fn personagem_fica_no_chao_infinito() {
    // o chão do projeto novo: a parry devolvia a profundidade contada para cima, e ele subia 2 m por passo
    for (y, passos) in [(0.05, 60), (1.0, 120)] {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        m.criar(&CorpoDesc {
            forma: Forma::Semiespaco { normal: Vec3::Y },
            ..CorpoDesc::default()
        })
        .expect("chão");
        let mut j = personagem(&mut m, Vec3::new(0.0, y, 0.0));
        andar(&mut m, &mut j, para(Vec3::ZERO), passos);
        assert!(j.no_chao, "de {y} m: {}", pes(&m, &j));
        assert!(pes(&m, &j).y.abs() < 0.02, "de {y} m: {}", pes(&m, &j));
        andar(&mut m, &mut j, para(Vec3::X), 60);
        assert!(
            pes(&m, &j).x > 3.0 && pes(&m, &j).y.abs() < 0.02,
            "de {y} m, andando: {}",
            pes(&m, &j)
        );
    }
}

fn rampa(graus: f32) -> f32 {
    let mut m = mundo(Dimensao::D3);
    let q = Quat::from_rotation_z(graus.to_radians());
    // a face de cima passa pela origem
    m.criar(&CorpoDesc {
        forma: Forma::Caixa(Vec3::new(20.0, 0.5, 5.0)),
        posicao: q * Vec3::new(0.0, -0.5, 0.0),
        rotacao: q,
        ..CorpoDesc::default()
    })
    .expect("rampa");
    let mut j = personagem(&mut m, Vec3::new(-2.0, 0.05, 0.0));
    andar(&mut m, &mut j, para(Vec3::X), 150);
    pes(&m, &j).y
}

#[test]
fn sobe_rampa_leve_e_nao_a_ingreme() {
    assert!(rampa(30.0) > 1.5, "{}", rampa(30.0));
    assert!(rampa(65.0) < 0.6, "{}", rampa(65.0));
}

fn degrau(altura: f32) -> Vec3 {
    let mut m = mundo(Dimensao::D3);
    m.criar(&CorpoDesc {
        forma: Forma::Caixa(Vec3::new(5.0, altura * 0.5, 5.0)),
        posicao: Vec3::new(6.0, altura * 0.5, 0.0),
        ..CorpoDesc::default()
    })
    .expect("degrau");
    let mut j = personagem(&mut m, Vec3::new(-1.0, 0.05, 0.0));
    andar(&mut m, &mut j, para(Vec3::X), 90);
    pes(&m, &j)
}

#[test]
fn sobe_degrau_baixo_e_para_no_alto() {
    let p = degrau(0.25);
    assert!((p.y - 0.25).abs() < 0.03 && p.x > 2.0, "{p}");
    let p = degrau(0.8);
    assert!(p.y < 0.05 && p.x < 1.0, "{p}");
}

#[test]
fn pulo_tem_a_altura_pedida_em_qualquer_passo() {
    for dt in [1.0 / 120.0, 1.0 / 60.0, 1.0 / 30.0] {
        let mut m = mundo(Dimensao::D3);
        let mut j = personagem(&mut m, Vec3::ZERO);
        for _ in 0..30 {
            j.atualizar(&mut m, &params(), &para(Vec3::ZERO), dt)
                .expect("passo");
            m.passo(dt);
        }
        let mut topo = 0.0f32;
        let (mut pulos, mut pousos) = (0, 0);
        for k in 0..(1.5 / dt) as u32 {
            let e = EntradaPersonagem {
                pular: k == 0,
                ..EntradaPersonagem::default()
            };
            let v = j.atualizar(&mut m, &params(), &e, dt).expect("passo");
            pulos += v.pulou as u32;
            pousos += v.pousou.is_some() as u32;
            m.passo(dt);
            topo = topo.max(pes(&m, &j).y);
        }
        assert!((topo - 1.1).abs() < 0.05, "dt {dt}: {topo}");
        assert_eq!((pulos, pousos), (1, 1), "dt {dt}");
    }
}

#[test]
fn nao_levanta_debaixo_de_teto() {
    let mut m = mundo(Dimensao::D3);
    m.criar(&CorpoDesc {
        forma: Forma::Caixa(Vec3::new(1.0, 0.1, 1.0)),
        posicao: Vec3::new(3.0, 1.4, 0.0),
        ..CorpoDesc::default()
    })
    .expect("teto");
    let mut j = personagem(&mut m, Vec3::ZERO);
    let baixo = EntradaPersonagem {
        agachar: true,
        ..para(Vec3::X)
    };
    andar(&mut m, &mut j, baixo, 93);
    let x = pes(&m, &j).x;
    assert!((2.2..3.8).contains(&x), "{x}");
    andar(&mut m, &mut j, para(Vec3::ZERO), 20);
    assert!(j.agachado);
    andar(&mut m, &mut j, para(Vec3::X), 120);
    assert!(!j.agachado, "saiu de baixo e devia levantar");
}

#[test]
fn plataforma_leva_o_personagem() {
    let mut m = mundo(Dimensao::D3);
    let p = m
        .criar(&CorpoDesc {
            movimento: Movimento::Cinematico,
            forma: Forma::Caixa(Vec3::new(2.0, 0.25, 2.0)),
            posicao: Vec3::new(0.0, 1.0, 0.0),
            ..CorpoDesc::default()
        })
        .expect("plataforma");
    let mut j = personagem(&mut m, Vec3::new(0.0, 1.3, 0.0));
    for k in 0..180 {
        let x = (k as f32 - 30.0).max(0.0) * DT;
        m.mover_para(p, Vec3::new(x, 1.0, 0.0), Quat::IDENTITY)
            .expect("plataforma");
        j.atualizar(&mut m, &params(), &para(Vec3::ZERO), DT)
            .expect("passo");
        m.passo(DT);
    }
    let (a, b) = (pes(&m, &j), m.estado(p).expect("plataforma").posicao);
    assert!((a.x - b.x).abs() < 0.25, "{a} {b}");
    assert!((a.y - 1.25).abs() < 0.05, "{a}");
}

#[test]
fn personagem_empurra_caixa() {
    let mut m = mundo(Dimensao::D3);
    let c = m
        .criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            posicao: Vec3::new(1.5, 0.5, 0.0),
            massa: Some(20.0),
            ..CorpoDesc::default()
        })
        .expect("caixa");
    let mut j = personagem(&mut m, Vec3::ZERO);
    andar(&mut m, &mut j, para(Vec3::X), 120);
    assert!(m.estado(c).expect("caixa").posicao.x > 1.8);
}

#[test]
fn projetil_nao_atravessa_parede_fina() {
    for previsao in [0.0, 0.3] {
        projetil(previsao);
    }
}

fn projetil(previsao: f32) {
    let mut m = mundo(Dimensao::D3);
    let parede = m
        .criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(0.02, 2.0, 2.0)),
            posicao: Vec3::new(5.0, 2.0, 0.0),
            ..CorpoDesc::default()
        })
        .expect("parede");
    let bala = m
        .criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            forma: Forma::Esfera(0.02),
            posicao: Vec3::new(0.0, 2.0, 0.0),
            velocidade: Vec3::X * 400.0,
            gravidade: 0.0,
            continua: true,
            previsao,
            ..CorpoDesc::default()
        })
        .expect("bala");
    let mut acertou = false;
    for _ in 0..30 {
        acertou |= m.passo(DT).iter().any(
            |e| matches!(e, EventoRigido::ContatoInicio { a, b, .. } if (*a, *b) == (parede, bala)),
        );
    }
    assert!(acertou);
    let x = m.estado(bala).expect("bala").posicao.x;
    assert!(x < 5.0, "com previsão {previsao}, atravessou: {x}");
}

#[test]
fn sensor_avisa_entrada_saida_e_remocao() {
    let mut m = mundo(Dimensao::D3);
    let s = m
        .criar(&CorpoDesc {
            sensor: true,
            posicao: Vec3::new(0.0, 0.5, 0.0),
            ..CorpoDesc::default()
        })
        .expect("sensor");
    let c = caixa(&mut m, Vec3::new(0.0, 0.5, 0.0));
    let entrou = EventoRigido::SensorEntrou {
        sensor: s,
        outro: c,
    };
    let saiu = EventoRigido::SensorSaiu {
        sensor: s,
        outro: c,
    };
    assert!(m.passo(DT).contains(&entrou));
    m.teleportar(c, Vec3::new(10.0, 0.5, 0.0), Quat::IDENTITY)
        .expect("teleporte");
    assert!((0..3).any(|_| m.passo(DT).contains(&saiu)));
    m.teleportar(c, Vec3::new(0.0, 0.5, 0.0), Quat::IDENTITY)
        .expect("teleporte");
    assert!((0..3).any(|_| m.passo(DT).contains(&entrou)));
    assert!(m.remover(c));
    assert_eq!(m.passo(DT).iter().filter(|e| **e == saiu).count(), 1);
}

#[test]
fn juntas_seguram() {
    let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
    let pino = m
        .criar(&CorpoDesc {
            forma: Forma::Esfera(0.05),
            posicao: Vec3::new(0.0, 5.0, 0.0),
            ..CorpoDesc::default()
        })
        .expect("pino");
    let peso = |m: &mut MundoRigido, p: Vec3| {
        m.criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            forma: Forma::Esfera(0.2),
            posicao: p,
            rotacao: Quat::from_rotation_y(0.7),
            ..CorpoDesc::default()
        })
        .expect("peso")
    };
    let a = peso(&mut m, Vec3::new(1.0, 5.0, 0.0));
    let b = peso(&mut m, Vec3::new(0.0, 4.0, 0.0));
    let volta = Quat::from_rotation_y(-0.7);
    m.ligar(&JuntaDesc {
        a: pino,
        b: a,
        ancora_a: Vec3::ZERO,
        ancora_b: volta * Vec3::new(-1.0, 0.0, 0.0),
        tipo: TipoJunta::Dobradica {
            eixo: Vec3::Z,
            limites: None,
            motor: None,
        },
        colidem: false,
    })
    .expect("dobradiça");
    m.ligar(&JuntaDesc {
        a: pino,
        b,
        ancora_a: Vec3::ZERO,
        ancora_b: Vec3::ZERO,
        tipo: TipoJunta::Corda { comprimento: 1.5 },
        colidem: false,
    })
    .expect("corda");
    let mut menor = f32::MAX;
    for _ in 0..240 {
        m.passo(DT);
        let p = m.estado(a).expect("a").posicao;
        let r = p - Vec3::new(0.0, 5.0, 0.0);
        assert!((r.length() - 1.0).abs() < 0.05, "{p}");
        assert!(p.z.abs() < 0.05, "a dobradiça saiu do plano: {p}");
        menor = menor.min(p.y);
        let q = m.estado(b).expect("b").posicao;
        assert!((q - Vec3::new(0.0, 5.0, 0.0)).length() < 1.6, "{q}");
    }
    assert!(menor < 4.1, "o pêndulo não balançou: {menor}");
}

fn carro(m: &mut MundoRigido) -> (Veiculo, ParamsVeiculo) {
    let p = ParamsVeiculo {
        rodas: [(-0.8, -1.3), (0.8, -1.3), (-0.8, 1.3), (0.8, 1.3)]
            .map(|(x, z)| ParamsRoda {
                posicao: Vec3::new(x, -0.1, z),
                raio: 0.35,
                direcao: z < 0.0,
                tracao: z > 0.0,
                aderencia: 1.0,
            })
            .to_vec(),
        forca_motor: 6000.0,
        forca_freio: 9000.0,
        angulo_max: 32f32.to_radians(),
        velocidade_max: 45.0,
        suspensao: 0.25,
        rigidez: 30.0,
        amortecimento: 0.6,
        aderencia: 1.6,
    };
    let c = m
        .criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            forma: Forma::Caixa(Vec3::new(0.9, 0.35, 2.0)),
            posicao: Vec3::new(0.0, 1.0, 0.0),
            massa: Some(1200.0),
            ..CorpoDesc::default()
        })
        .expect("chassi");
    (Veiculo::novo(c, &p), p)
}

fn dirigir(m: &mut MundoRigido, v: &mut Veiculo, p: &ParamsVeiculo, e: EntradaVeiculo, n: u32) {
    for _ in 0..n {
        v.atualizar(m, p, &e, DT).expect("veículo");
        m.passo(DT);
    }
}

#[test]
fn veiculo_anda_reto_vira_e_freia() {
    let mut m = mundo(Dimensao::D3);
    let (mut v, p) = carro(&mut m);
    dirigir(&mut m, &mut v, &p, EntradaVeiculo::default(), 90);
    assert!(v.rodas.iter().all(|r| r.no_chao));
    let acelera = EntradaVeiculo {
        acelerar: 1.0,
        ..EntradaVeiculo::default()
    };
    dirigir(&mut m, &mut v, &p, acelera, 180);
    let e = m.estado(v.corpo).expect("carro");
    assert!(e.posicao.z < -10.0, "{e:?}");
    assert!(e.posicao.x.abs() < 0.1, "saiu da reta: {e:?}");
    assert!(v.velocidade > 8.0, "{}", v.velocidade);
    let vira = EntradaVeiculo {
        acelerar: 0.3,
        virar: 1.0,
        ..EntradaVeiculo::default()
    };
    dirigir(&mut m, &mut v, &p, vira, 60);
    let e = m.estado(v.corpo).expect("carro");
    assert!(
        (e.rotacao * Vec3::NEG_Z).x > 0.1,
        "não virou à direita: {e:?}"
    );
    let freia = EntradaVeiculo {
        frear: 1.0,
        ..EntradaVeiculo::default()
    };
    dirigir(&mut m, &mut v, &p, freia, 240);
    assert!(v.velocidade.abs() < 0.3, "{}", v.velocidade);
}

#[test]
fn veiculo_capotado_se_desvira() {
    let mut m = mundo(Dimensao::D3);
    let (mut v, p) = carro(&mut m);
    m.teleportar(
        v.corpo,
        Vec3::new(0.0, 0.6, 0.0),
        Quat::from_rotation_z(std::f32::consts::PI),
    )
    .expect("teleporte");
    let e = EntradaVeiculo {
        acelerar: 0.5,
        ..EntradaVeiculo::default()
    };
    dirigir(&mut m, &mut v, &p, e, 300);
    let q = m.estado(v.corpo).expect("carro").rotacao;
    assert!((q * Vec3::Y).y > 0.9);
}

fn cena(d: Dimensao) -> (MundoRigido, Personagem) {
    let mut m = mundo(d);
    for k in 0..12 {
        let p = Vec3::new((k % 3) as f32 * 0.6, 1.0 + k as f32 * 1.1, 0.0);
        caixa(&mut m, p);
    }
    let j = personagem(&mut m, Vec3::new(-3.0, 0.0, 0.0));
    (m, j)
}

fn bytes(m: &MundoRigido) -> Vec<u8> {
    let mut b = Vec::new();
    m.bytes_de_estado(&mut b);
    b
}

#[test]
fn mesma_cena_da_o_mesmo_estado_e_snapshot_continua_igual() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let (mut a, mut ja) = cena(d);
        let (mut b, mut jb) = cena(d);
        let e = para(Vec3::X);
        andar(&mut a, &mut ja, e, 120);
        andar(&mut b, &mut jb, e, 120);
        assert_eq!(bytes(&a), bytes(&b), "{d:?}");
        let mut copia = (a.clone(), ja);
        let salvo = postcard::to_allocvec(&(&a, &ja)).expect("salvar");
        let (mut c, mut jc): (MundoRigido, Personagem) =
            postcard::from_bytes(&salvo).expect("abrir");
        andar(&mut a, &mut ja, e, 120);
        andar(&mut c, &mut jc, e, 120);
        assert_eq!(bytes(&a), bytes(&c), "{d:?}: o snapshot divergiu");
        andar(&mut copia.0, &mut copia.1, e, 120);
        assert_eq!(bytes(&a), bytes(&copia.0), "{d:?}: a cópia divergiu");
        assert_eq!(ja, jc);
    }
}

#[test]
fn consultas_veem_corpo_novo_e_respeitam_filtro() {
    let mut m = mundo(Dimensao::D3);
    let c = caixa(&mut m, Vec3::new(0.0, 0.5, 0.0));
    m.sincronizar();
    let o = Vec3::new(0.0, 5.0, 0.0);
    let a = m
        .raio(o, -Vec3::Y, 10.0, &Filtro::default())
        .expect("acerto");
    assert_eq!(a.corpo, c);
    assert!((a.distancia - 4.0).abs() < 1e-3 && a.normal.y > 0.99);
    let a = m.raio(o, -Vec3::Y, 10.0, &Filtro::sem(c)).expect("chão");
    assert!((a.distancia - 5.0).abs() < 1e-3);
    let a = m
        .varredura(
            &Forma::Esfera(0.25),
            o,
            Quat::IDENTITY,
            -Vec3::Y,
            10.0,
            &Filtro::default(),
        )
        .expect("forma")
        .expect("acerto");
    assert!((a.distancia - 3.75).abs() < 0.01, "{a:?}");
    let v = m
        .sobreposicao(
            &Forma::Esfera(0.1),
            Vec3::new(0.0, 0.5, 0.0),
            Quat::IDENTITY,
            &Filtro::default(),
        )
        .expect("forma");
    assert_eq!(v, vec![c]);
    m.remover(c);
    m.sincronizar();
    assert_ne!(
        m.raio(o, -Vec3::Y, 10.0, &Filtro::default())
            .map(|a| a.corpo),
        Some(c)
    );
}

#[test]
fn formas_de_malha_apoiam() {
    // um L: a decomposição não pode preencher o vão como o casco faria
    let bloco = |min: Vec3, max: Vec3, p: &mut Vec<Vec3>, t: &mut Vec<[u32; 3]>| {
        let b = p.len() as u32;
        for k in 0..8 {
            let e = |i: u32, a: f32, c: f32| if k >> i & 1 == 1 { c } else { a };
            p.push(Vec3::new(
                e(0, min.x, max.x),
                e(1, min.y, max.y),
                e(2, min.z, max.z),
            ));
        }
        for f in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            t.push([b + f[0], b + f[1], b + f[2]]);
            t.push([b + f[0], b + f[2], b + f[3]]);
        }
    };
    let (mut p, mut t) = (Vec::new(), Vec::new());
    bloco(
        Vec3::new(-1.0, 0.0, -0.5),
        Vec3::new(1.0, 0.3, 0.5),
        &mut p,
        &mut t,
    );
    bloco(
        Vec3::new(-1.0, 0.3, -0.5),
        Vec3::new(-0.7, 2.0, 0.5),
        &mut p,
        &mut t,
    );
    for forma in [
        Forma::Malha {
            pontos: p.clone(),
            triangulos: t.clone(),
        },
        Forma::Decomposta {
            pontos: p.clone(),
            triangulos: t.clone(),
        },
    ] {
        let mut m = mundo(Dimensao::D3);
        m.criar(&CorpoDesc {
            forma,
            ..CorpoDesc::default()
        })
        .expect("L");
        let c = m
            .criar(&CorpoDesc {
                movimento: Movimento::Dinamico,
                forma: Forma::Esfera(0.2),
                posicao: Vec3::new(0.4, 1.5, 0.0),
                ..CorpoDesc::default()
            })
            .expect("bola");
        for _ in 0..90 {
            m.passo(DT);
        }
        let y = m.estado(c).expect("bola").posicao.y;
        assert!((y - 0.5).abs() < 0.08, "{y}");
    }
}

#[test]
fn mapa_de_alturas_fica_no_lugar() {
    let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
    // sobe em X e não em Z: pega troca de eixos
    let (nx, nz) = (5u32, 9u32);
    let alturas = (0..nz)
        .flat_map(|_| (0..nx).map(|x| x as f32 * 0.5))
        .collect();
    m.criar(&CorpoDesc {
        forma: Forma::Alturas {
            celula: 1.0,
            nx,
            nz,
            alturas,
        },
        posicao: Vec3::new(10.0, 1.0, 20.0),
        ..CorpoDesc::default()
    })
    .expect("terreno");
    m.sincronizar();
    for (x, z, h) in [(11.0, 27.5, 1.5), (13.0, 20.5, 2.5)] {
        let a = m
            .raio(Vec3::new(x, 50.0, z), -Vec3::Y, 100.0, &Filtro::default())
            .expect("terreno");
        assert!((a.ponto.y - h).abs() < 0.02, "({x}, {z}): {}", a.ponto.y);
    }
    let fora = Vec3::new(9.0, 50.0, 21.0);
    assert!(m.raio(fora, -Vec3::Y, 100.0, &Filtro::default()).is_none());
}

/// U de uma peça só, extrudado em Z: um contorno com frente, fundo e lados.
fn letra_u() -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let c = [
        (-1.0, 0.0),
        (1.0, 0.0),
        (1.0, 1.5),
        (0.7, 1.5),
        (0.7, 0.3),
        (-0.7, 0.3),
        (-0.7, 1.5),
        (-1.0, 1.5),
    ];
    let n = c.len() as u32;
    let p = [0.25f32, -0.25]
        .iter()
        .flat_map(|z| c.iter().map(|(x, y)| Vec3::new(*x, *y, *z)))
        .collect();
    let face = [
        [0, 1, 4],
        [0, 4, 5],
        [1, 2, 3],
        [1, 3, 4],
        [0, 5, 6],
        [0, 6, 7],
    ];
    let mut t = Vec::new();
    for f in face {
        t.push(f);
        t.push([f[0] + n, f[2] + n, f[1] + n]);
    }
    for i in 0..n {
        let j = (i + 1) % n;
        t.push([i, i + n, j]);
        t.push([j, i + n, j + n]);
    }
    (p, t)
}

#[test]
fn concava_de_uma_peca_so_mantem_o_vao_em_2d() {
    let (pontos, triangulos) = letra_u();
    let mut m = mundo(Dimensao::D2);
    let u = m
        .criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            forma: Forma::Decomposta { pontos, triangulos },
            densidade: 100.0,
            ..CorpoDesc::default()
        })
        .expect("U");
    let bola = m
        .criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            forma: Forma::Esfera(0.2),
            posicao: Vec3::new(0.0, 2.0, 0.0),
            densidade: 100.0,
            ..CorpoDesc::default()
        })
        .expect("bola");
    // 2 × 0,3 do fundo mais dois braços de 0,3 × 1,2; a frente e o fundo não somam
    let massa = m.estado(u).expect("U").massa;
    assert!((massa - 132.0).abs() < 1.5, "{massa}");
    for _ in 0..180 {
        m.passo(DT);
    }
    let y = m.estado(bola).expect("bola").posicao.y;
    assert!((y - 0.5).abs() < 0.05, "a bola não entrou no vão: {y}");
    assert!(m.estado(u).expect("U").posicao.y.abs() < 0.03);
}

#[test]
fn desvirar_deixa_em_pe_com_o_mesmo_rumo_em_qualquer_posicao() {
    let mut m = mundo(Dimensao::D3);
    let (mut v, _) = carro(&mut m);
    for k in 0..16 {
        // inclui o rumo +Z, oposto à frente padrão
        let rumo = Quat::from_rotation_y(k as f32 * std::f32::consts::TAU / 16.0);
        for tombo in [
            Quat::IDENTITY,
            Quat::from_rotation_z(std::f32::consts::PI),
            Quat::from_rotation_z(1.7),
            Quat::from_rotation_x(1.2),
            Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        ] {
            m.teleportar(v.corpo, Vec3::Y * 3.0, rumo * tombo)
                .expect("teleporte");
            v.desvirar(&mut m).expect("desvirar");
            let q = m.estado(v.corpo).expect("carro").rotacao;
            assert!((q * Vec3::Y).y > 0.9999, "rodas para cima: {k} {tombo}");
            let (a, b) = (q * Vec3::NEG_Z, rumo * Vec3::NEG_Z);
            assert!(a.dot(b) > 0.999, "perdeu o rumo: {k} {tombo}: {a} {b}");
        }
    }
}

#[test]
fn andar_e_igual_para_os_dois_lados_e_o_chao_nao_pisca() {
    for d in [Dimensao::D3, Dimensao::D2] {
        for lado in [1.0f32, -1.0] {
            for (graus, sobe) in [(40.0f32, true), (50.0, false), (65.0, false)] {
                let mut m = mundo(d);
                let q = Quat::from_rotation_z(graus.to_radians() * lado);
                m.criar(&CorpoDesc {
                    forma: Forma::Caixa(Vec3::new(20.0, 0.5, 5.0)),
                    posicao: q * Vec3::NEG_Y * 0.5,
                    rotacao: q,
                    ..CorpoDesc::default()
                })
                .expect("rampa");
                let mut j = personagem(&mut m, Vec3::X * -2.0 * lado);
                andar(&mut m, &mut j, para(Vec3::ZERO), 5);
                let mut no_ar = 0;
                for _ in 0..120 {
                    andar(&mut m, &mut j, para(Vec3::X * lado), 1);
                    no_ar += !j.no_chao as u32;
                }
                let y = pes(&m, &j).y;
                assert_eq!(y > 1.0, sobe, "{d:?} {lado} {graus}: {y}");
                assert!(sobe || y < 0.1, "{d:?} {lado} {graus}: {y}");
                assert_eq!(no_ar, 0, "{d:?} {lado} {graus}: o chão pisca");
            }
        }
    }
}

#[test]
fn semiespaco_so_empurra_quem_esta_nele() {
    for (altura, normal) in [
        (-45.0f32, Vec3::Y),
        (-0.4, Vec3::Y),
        (-45.0, Vec3::new(0.3, 1.0, 0.0).normalize()),
    ] {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(5.0, 0.1, 5.0)),
            posicao: Vec3::Y * -0.1,
            ..CorpoDesc::default()
        })
        .expect("piso");
        m.criar(&CorpoDesc {
            forma: Forma::Semiespaco { normal },
            posicao: Vec3::Y * altura,
            ..CorpoDesc::default()
        })
        .expect("plano");
        let mut j = personagem(&mut m, Vec3::ZERO);
        andar(&mut m, &mut j, para(Vec3::X * 0.5), 60);
        let p = pes(&m, &j);
        assert!(
            p.y.abs() < 0.02 && (1.0..2.5).contains(&p.x),
            "{altura}: {p}"
        );
        // enterrado no plano, sai dele
        m.teleportar(j.corpo, Vec3::new(50.0, altura - 0.3, 0.0), Quat::IDENTITY)
            .expect("teleporte");
        if normal == Vec3::Y {
            j.reiniciar();
            andar(&mut m, &mut j, para(Vec3::ZERO), 20);
            let y = pes(&m, &j).y;
            assert!((y - altura).abs() < 0.03, "{altura}: {y}");
        }
    }
}

/// Pista de chapas de 2 m como malha, com o topo dado por `y(z)`; em cada emenda a chapa seguinte começa
/// `degrau` acima ou abaixo, com 2 mm de fresta.
fn pista(m: &mut MundoRigido, y: impl Fn(f32) -> f32, degrau: f32) {
    let l = 150.0;
    let (mut p, mut t) = (Vec::new(), Vec::new());
    for k in 0..300 {
        let (a, b) = (300.0 - 2.0 * k as f32, 298.002 - 2.0 * k as f32);
        let d = if k % 2 == 0 { 0.0 } else { degrau };
        let i = p.len() as u32;
        for (x, z) in [(-l, a), (l, a), (l, b), (-l, b)] {
            p.push(Vec3::new(x, y(z) + d, z));
        }
        t.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
    }
    m.criar(&CorpoDesc {
        forma: Forma::Malha {
            pontos: p,
            triangulos: t,
        },
        ..CorpoDesc::default()
    })
    .expect("pista");
}

/// Maior variação do comprimento de uma suspensão entre passos e maior pico de um passo só, em mm.
fn tremor(kmh: f32, virar: f32, degrau: f32, y: impl Fn(f32) -> f32) -> (f32, f32) {
    let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
    pista(&mut m, &y, degrau);
    let (mut v, p) = carro(&mut m);
    // na reta, do começo da pista; na curva, do meio dela
    let z = if virar == 0.0 { 280.0 } else { 0.0 };
    let t = Vec3::new(0.0, y(z) + 0.63, z);
    m.teleportar(v.corpo, t, Quat::IDENTITY).expect("teleporte");
    dirigir(&mut m, &mut v, &p, EntradaVeiculo::default(), 60);
    m.definir_velocidade(v.corpo, Vec3::NEG_Z * (kmh / 3.6), Vec3::ZERO)
        .expect("velocidade");
    let mut anterior: Vec<Vec<f32>> = Vec::new();
    let passos = ((450.0 / (kmh / 3.6)) / DT).min(240.0) as u32;
    let (mut salto, mut pico) = (0.0f32, 0.0f32);
    for k in 0..passos {
        let e = EntradaVeiculo {
            acelerar: if v.velocidade < kmh / 3.6 { 0.4 } else { 0.0 },
            virar,
            frear: 0.0,
        };
        v.atualizar(&mut m, &p, &e, DT).expect("veículo");
        m.passo(DT);
        v.assentar(&mut m, &p);
        let c: Vec<f32> = v.rodas.iter().map(|r| r.comprimento * 1000.0).collect();
        // os primeiros passos são do empurrão, não da pista
        if k > 20
            && let [.., a, b] = &anterior[..]
        {
            for i in 0..4 {
                salto = salto.max((c[i] - b[i]).abs());
                let volta = (b[i] - a[i]) * (b[i] - c[i]);
                if volta > 0.0 && (b[i] - a[i]).abs().min((b[i] - c[i]).abs()) > 20.0 {
                    let e = m.estado(v.corpo).expect("carro");
                    println!(
                        "  passo {k} roda {i}: {a:.1?} {b:.1?} {c:.1?} em {} {}",
                        e.posicao, e.rotacao
                    );
                }
                if volta > 0.0 {
                    pico = pico.max((b[i] - a[i]).abs().min((b[i] - c[i]).abs()));
                }
            }
        }
        anterior.push(c);
    }
    (salto, pico)
}

#[test]
fn roda_nao_quica_em_reta_lisa_nem_nas_emendas() {
    for kmh in [40.0, 80.0, 126.0, 180.0] {
        let (salto, pico) = tremor(kmh, 0.0, 0.0, |_| 0.0);
        println!("reta lisa {kmh} km/h: variação {salto:.2} mm, pico {pico:.2} mm");
        assert!(salto < 2.0, "reta lisa a {kmh} km/h: {salto} mm");
        let (salto, pico) = tremor(kmh, 0.15, 0.0, |_| 0.0);
        println!("curva {kmh} km/h: variação {salto:.2} mm, pico {pico:.2} mm");
        assert!(pico < 2.0, "curva a {kmh} km/h: {pico} mm");
        let (salto, pico) = tremor(kmh, 0.0, 0.002, |_| 0.0);
        println!("emendas de 2 mm {kmh} km/h: variação {salto:.2} mm, pico {pico:.2} mm");
        assert!(pico < 3.0, "emendas a {kmh} km/h: {pico} mm");
        // lombadas suaves em chapas retas de 2 m, como as pistas geradas
        let (salto, pico) = tremor(kmh, 0.0, 0.0, |z| (z * 0.05).sin() * 0.3);
        println!("ondulada {kmh} km/h: variação {salto:.2} mm, pico {pico:.2} mm");
        assert!(pico < 4.0, "ondulada a {kmh} km/h: {pico} mm");
    }
}

/// Maior penetração, em mm, depois do primeiro passo de contato entre dois corpos de 1.000 kg.
fn batida(kmh: f32, composto: bool, previsao: f32) -> f32 {
    let meia = Vec3::new(0.9, 0.6, 2.0);
    let forma = || {
        if !composto {
            return Forma::Caixa(meia);
        }
        // carroceria e cabine em cascos, com a mesma largura
        let casco = |a: Vec3, b: Vec3| {
            Forma::Casco(
                (0..8)
                    .map(|k| {
                        Vec3::new(
                            if k & 1 == 0 { a.x } else { b.x },
                            if k & 2 == 0 { a.y } else { b.y },
                            if k & 4 == 0 { a.z } else { b.z },
                        )
                    })
                    .collect(),
            )
        };
        Forma::Composta(vec![
            (
                Vec3::ZERO,
                Quat::IDENTITY,
                casco(-meia, Vec3::new(0.9, 0.1, 2.0)),
            ),
            (
                Vec3::ZERO,
                Quat::IDENTITY,
                casco(Vec3::new(-0.7, 0.1, -1.0), Vec3::new(0.7, 0.6, 1.0)),
            ),
        ])
    };
    let mut pior = 0.0f32;
    // o instante do toque dentro do passo muda o quanto entra
    for fase in 0..8 {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(50.0, 0.5, 50.0)),
            posicao: Vec3::Y * -1.1,
            atrito: 0.05,
            ..CorpoDesc::default()
        })
        .expect("chão");
        let mut criar = |x: f32, v: f32| {
            m.criar(&CorpoDesc {
                movimento: Movimento::Dinamico,
                forma: forma(),
                posicao: Vec3::X * x,
                velocidade: Vec3::X * v,
                massa: Some(1000.0),
                atrito: 0.05,
                previsao,
                ..CorpoDesc::default()
            })
            .expect("corpo")
        };
        let v = kmh / 3.6;
        let a = criar(-1.2 - v * DT * fase as f32 / 8.0, v);
        let b = criar(1.2, 0.0);
        let mut toques = 0;
        let mut rastro = String::new();
        for k in 0..90 {
            m.passo(DT);
            let x = |c| m.estado(c).expect("corpo").posicao.x;
            let entra = 1.8 - (x(b) - x(a));
            if entra > -0.05 && rastro.len() < 900 {
                let e = m.estado(a).expect("a");
                rastro += &format!(
                    "\n    {k}: {:.1} mm va {:.2} vb {:.2} wa {:.3}",
                    entra * 1000.0,
                    e.velocidade.x,
                    m.estado(b).expect("b").velocidade.x,
                    e.angular.length()
                );
            }
            let foi = m.estado(b).expect("b").velocidade.x > 0.1 * v;
            toques += (toques > 0 || foi || entra > 0.0) as u32;
            if toques > 1 {
                pior = pior.max(entra * 1000.0);
            }
        }
        assert!(toques > 0, "não bateu a {kmh} km/h");
        if previsao > 0.0 && pior > 10.0 {
            println!("fase {fase} composto={composto}: {pior:.1} mm{rastro}");
            break;
        }
    }
    pior
}

#[test]
fn batida_lateral_nao_entra_no_outro() {
    let mut piores = Vec::new();
    for kmh in [5.0, 15.0, 30.0, 80.0] {
        for composto in [false, true] {
            let sem = batida(kmh, composto, 0.0);
            let com = batida(kmh, composto, 1.0);
            println!(
                "{kmh} km/h composto={composto}: {sem:.1} mm sem antecipar, {com:.1} mm com 1 m"
            );
            piores.push((kmh, composto, com));
        }
    }
    for (kmh, composto, mm) in piores {
        assert!(mm < 10.0, "{kmh} km/h composto={composto}: {mm} mm");
    }
}

/// Um corpo rápido que desliza e gira roçando o chão avança o que a velocidade manda, com ou sem `continua`.
#[test]
fn rocar_o_chao_rapido_nao_da_tranco() {
    for continua in [false, true] {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(500.0, 0.5, 50.0)),
            posicao: Vec3::Y * -0.5,
            atrito: 0.05,
            ..CorpoDesc::default()
        })
        .expect("chão");
        let c = m
            .criar(&CorpoDesc {
                movimento: Movimento::Dinamico,
                forma: Forma::Caixa(Vec3::new(2.0, 0.6, 0.9)),
                posicao: Vec3::new(-400.0, 0.62, 0.0),
                velocidade: Vec3::X * 40.0,
                angular: Vec3::new(0.3, 1.0, 0.2),
                massa: Some(1000.0),
                atrito: 0.05,
                continua,
                previsao: 1.0,
                ..CorpoDesc::default()
            })
            .expect("carro");
        for k in 0..300 {
            let a = m.estado(c).expect("c");
            m.passo(DT);
            let b = m.estado(c).expect("c");
            let (andou, devia) = ((b.posicao - a.posicao).x, b.velocidade.x * DT);
            assert!(
                (andou - devia).abs() < 0.02,
                "continua={continua} passo {k}: andou {andou}, devia {devia}"
            );
        }
    }
}

/// Nada atravessa chão nem parede finos, em qualquer velocidade e passo.
#[test]
fn nada_atravessa_o_que_e_fino() {
    let corpos = [
        ("carro", Forma::Caixa(Vec3::new(2.0, 0.6, 0.9)), 1000.0),
        ("caixa", Forma::Caixa(Vec3::splat(0.125)), 5.0),
        ("bola", Forma::Esfera(0.05), 0.2),
        (
            "composto",
            Forma::Composta(vec![
                (
                    Vec3::Y * -0.2,
                    Quat::IDENTITY,
                    Forma::Caixa(Vec3::new(0.5, 0.1, 0.3)),
                ),
                (
                    Vec3::Y * 0.2,
                    Quat::IDENTITY,
                    Forma::Caixa(Vec3::new(0.2, 0.3, 0.2)),
                ),
            ]),
            80.0,
        ),
    ];
    // lâmina de lado `e` no plano X = 0, como caixa ou como malha de uma face
    let lamina = |e: f32| {
        if e > 0.0 {
            return Forma::Caixa(Vec3::new(e * 0.5, 30.0, 30.0));
        }
        let p = |y: f32, z: f32| Vec3::new(0.0, y * 30.0, z * 30.0);
        Forma::Malha {
            pontos: vec![p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)],
            // a frente olha para de onde os corpos vêm: malha aberta só segura por esse lado
            triangulos: vec![[0, 2, 1], [0, 3, 2]],
        }
    };
    let mut falhas = Vec::new();
    for (nome, forma, massa) in &corpos {
        for espessura in [0.0f32, 0.02, 0.05] {
            for v in [20.0f32, 50.0, 100.0] {
                for ms in [8.0f32, 16.0, 33.0, 100.0] {
                    for (vies, continua) in [(0.0f32, false), (1.0, false), (0.0, true)] {
                        // três pontos de partida: o instante do toque dentro do passo muda tudo
                        for fase in 0..3 {
                            let mut m = MundoRigido::novo(Dimensao::D3, Vec3::ZERO, 0.0);
                            m.criar(&CorpoDesc {
                                forma: lamina(espessura),
                                ..CorpoDesc::default()
                            })
                            .expect("lâmina");
                            let dt = ms / 1000.0;
                            let longe = 4.0 + fase as f32 / 3.0 * v * dt.min(DT);
                            let c = m
                                .criar(&CorpoDesc {
                                    movimento: Movimento::Dinamico,
                                    forma: forma.clone(),
                                    posicao: Vec3::X * -longe,
                                    velocidade: Vec3::new(v, v * vies, 0.0),
                                    massa: Some(*massa),
                                    previsao: 1.0,
                                    continua,
                                    ..CorpoDesc::default()
                                })
                                .expect("corpo");
                            let mut fora = false;
                            for _ in 0..(1.0 / dt) as u32 {
                                m.passo(dt);
                                let p = m.estado(c).expect("c").posicao;
                                // saiu pela borda da lâmina: não conta
                                if p.y.abs() > 28.0 {
                                    break;
                                }
                                fora |= p.x > 0.0;
                            }
                            if fora {
                                falhas.push(format!(
                                    "{nome} a {v} m/s, passo {ms} ms, espessura {espessura}, vies {vies}, \
                                     continua {continua}, fase {fase}"
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        falhas.is_empty(),
        "{} atravessaram:\n{}",
        falhas.len(),
        falhas.join("\n")
    );
}

/// O personagem que cai rápido para no chão fino.
#[test]
fn personagem_caindo_nao_atravessa_chao_fino() {
    for espessura in [0.02f32, 0.05] {
        for v in [20.0f32, 50.0, 100.0] {
            for ms in [8.0f32, 16.0, 33.0, 100.0] {
                let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
                m.criar(&CorpoDesc {
                    forma: Forma::Caixa(Vec3::new(20.0, espessura * 0.5, 20.0)),
                    posicao: Vec3::Y * (espessura * -0.5),
                    ..CorpoDesc::default()
                })
                .expect("chão");
                let mut j = personagem(&mut m, Vec3::Y * 6.0);
                j.velocidade = Vec3::NEG_Y * v;
                j.no_chao = false;
                let (p, x) = (params(), EntradaPersonagem::default());
                let dt = ms / 1000.0;
                for _ in 0..(1.0 / dt) as u32 {
                    let n = rigid::subpassos(dt);
                    for _ in 0..n {
                        j.atualizar(&mut m, &p, &x, dt / n as f32)
                            .expect("personagem");
                        m.passo(dt / n as f32);
                    }
                }
                let y = m.estado(j.corpo).expect("herói").posicao.y;
                assert!(
                    y > -0.03,
                    "{v} m/s, passo {ms} ms, chão de {espessura} m: caiu a {y}"
                );
            }
        }
    }
}

#[test]
fn pilha_com_antecipacao_fica_parada() {
    let mut m = mundo(Dimensao::D3);
    let v: Vec<CorpoId> = (0..10)
        .map(|k| {
            m.criar(&CorpoDesc {
                movimento: Movimento::Dinamico,
                forma: Forma::Caixa(Vec3::splat(0.25)),
                posicao: Vec3::Y * (0.25 + 0.5 * k as f32),
                previsao: 0.3,
                ..CorpoDesc::default()
            })
            .expect("caixa")
        })
        .collect();
    for _ in 0..300 {
        m.passo(DT);
    }
    let antes = m.estado(v[9]).expect("topo").posicao;
    let mut tremor = 0.0f32;
    for _ in 0..300 {
        m.passo(DT);
        tremor = tremor.max((m.estado(v[9]).expect("topo").posicao - antes).length());
    }
    assert!(tremor < 0.002, "a pilha treme {tremor} m");
    assert!((antes.y - 4.75).abs() < 0.05 && antes.x.hypot(antes.z) < 0.03);
}

#[test]
fn contato_com_forca_tem_peso_deslize_e_normal() {
    let mut m = mundo(Dimensao::D3);
    let c = m
        .criar(&CorpoDesc {
            movimento: Movimento::Dinamico,
            forma: Forma::Caixa(Vec3::splat(0.5)),
            posicao: Vec3::Y * 0.5,
            massa: Some(100.0),
            atrito: 0.0,
            ..CorpoDesc::default()
        })
        .expect("caixa");
    for _ in 0..60 {
        m.passo(DT);
    }
    m.definir_velocidade(c, Vec3::X * 3.0, Vec3::ZERO)
        .expect("velocidade");
    m.passo(DT);
    let v = m.contatos_com_forca();
    assert_eq!(v.len(), 1, "{v:?}");
    let k = v[0];
    let (lado, peso) = (if k.a == c { 1.0 } else { -1.0 }, 100.0 * 9.81 * DT);
    assert!(
        (k.impulso - peso).abs() < 0.1 * peso,
        "{} N·s, peso {peso}",
        k.impulso
    );
    assert!((k.deslize * lado - Vec3::X * 3.0).length() < 0.1, "{k:?}");
    assert!((k.normal * lado + Vec3::Y).length() < 0.01, "{k:?}");
}

/// Uma jangada de 320 kg sobre molas de água, com qualquer passo: assenta no calado certo, sem balançar.
#[test]
fn empuxo_implicito_assenta_em_qualquer_passo() {
    let (lado, alto, massa) = (1.6f32, 0.3f32, 320.0f32);
    let k = 1000.0 * 9.81 * lado * lado;
    for ms in [8.0f32, 16.7, 33.0, 50.0, 100.0] {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        let c = m
            .criar(&CorpoDesc {
                movimento: Movimento::Dinamico,
                forma: Forma::Caixa(Vec3::new(lado, alto, lado) * 0.5),
                posicao: Vec3::Y * (alto * 0.5 + 0.2),
                rotacao: Quat::from_rotation_x(0.15),
                massa: Some(massa),
                ..CorpoDesc::default()
            })
            .expect("jangada");
        let dt = ms / 1000.0;
        let passos = (12.0 / dt) as u32;
        let (mut baixo, mut alto_, mut inclina) = (f32::MAX, f32::MIN, 0.0f32);
        for i in 0..passos {
            let s = m.estado(c).expect("c");
            // como a sim: a pose do fim do passo com a velocidade do começo
            let y = s.posicao.y + s.velocidade.y * dt;
            let fundo = alto * 0.5 - y;
            let dentro = fundo.clamp(0.0, alto);
            let molha = dentro > 0.0 && dentro < alto;
            let cima = s.rotacao * Vec3::Y;
            let giro = k * lado * lado / 12.0;
            let arrasto = if dentro > 0.0 { 300.0 } else { 0.0 };
            let gira = if dentro > 0.0 { 60.0 } else { 0.0 };
            let prevista = cima + s.angular.cross(cima) * dt;
            m.impulso_implicito(
                c,
                (Vec3::Y * k * dentro - s.velocidade * arrasto) * dt,
                (prevista.cross(Vec3::Y) * if molha { giro } else { 0.0 } - s.angular * gira) * dt,
                &Reacao {
                    rigidez: if molha { k } else { 0.0 },
                    rigidez_giro: glam::Mat3::from_diagonal(
                        Vec3::new(1.0, 0.0, 1.0) * if molha { giro } else { 0.0 },
                    ),
                    amortecimento: glam::Mat3::from_diagonal(Vec3::splat(arrasto)),
                    amortecimento_giro: glam::Mat3::from_diagonal(Vec3::splat(gira)),
                },
                dt,
            )
            .expect("empuxo");
            m.passo(dt);
            if i > passos * 3 / 4 {
                let s = m.estado(c).expect("c");
                baixo = baixo.min(s.posicao.y);
                alto_ = alto_.max(s.posicao.y);
                inclina = inclina.max((s.rotacao * Vec3::Y).angle_between(Vec3::Y));
            }
        }
        let calado = alto * 0.5 - (baixo + alto_) * 0.5;
        println!(
            "jangada {ms} ms: calado {calado:.3} m, balanço {:.4} m, inclina {inclina:.4}",
            alto_ - baixo
        );
        assert!((calado - 0.125).abs() < 0.01, "{ms} ms: calado {calado}");
        assert!(alto_ - baixo < 0.02 && inclina < 0.03, "{ms} ms: balança");
    }
}

/// O chão infinito dos projetos novos: tudo que anda pousa nele e fica, vindo devagar ou depressa.
#[test]
fn chao_infinito_segura_caixa_composto_carro_e_varredura() {
    let novo = || {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        m.criar(&CorpoDesc {
            forma: Forma::Semiespaco { normal: Vec3::Y },
            ..CorpoDesc::default()
        })
        .expect("chão");
        m
    };
    let peca = |x: f32| {
        let cubo = |k: i32, b: i32| if k & b == 0 { -0.25 } else { 0.25 };
        let casco = (0..8)
            .map(|k| Vec3::new(cubo(k, 1) * 2.0, cubo(k, 2), cubo(k, 4)))
            .collect();
        (Vec3::X * x, Quat::IDENTITY, Forma::Casco(casco))
    };
    let formas = [
        ("caixa", Forma::Caixa(Vec3::splat(0.25))),
        ("esfera", Forma::Esfera(0.25)),
        ("casco", peca(0.0).2),
        ("composto", Forma::Composta(vec![peca(-0.4), peca(0.4)])),
    ];
    for (nome, forma) in formas {
        for v in [0.0f32, 20.0, 100.0] {
            for altura in [0.3f32, 5.0, 45.0] {
                let mut m = novo();
                let c = m
                    .criar(&CorpoDesc {
                        movimento: Movimento::Dinamico,
                        forma: forma.clone(),
                        posicao: Vec3::Y * altura,
                        velocidade: Vec3::NEG_Y * v,
                        massa: Some(50.0),
                        previsao: 1.0,
                        ..CorpoDesc::default()
                    })
                    .expect("corpo");
                let mut topo = 0.0f32;
                for _ in 0..360 {
                    m.passo(DT);
                    topo = topo.max(m.estado(c).expect("c").posicao.y);
                }
                let y = m.estado(c).expect("c").posicao.y;
                assert!(
                    (y - 0.25).abs() < 0.02,
                    "{nome} de {altura} m a {v} m/s: {y}"
                );
                assert!(
                    topo <= altura + 0.02 + v * 1e-3,
                    "{nome} de {altura} m a {v} m/s: subiu a {topo}"
                );
            }
        }
    }
    // a varredura acha o plano na distância certa, de perto e de longe
    let mut m = novo();
    m.sincronizar();
    for altura in [0.6f32, 5.0, 45.0] {
        let p = Vec3::new(3.0, altura, -2.0);
        let f = Filtro::default();
        let a = m
            .varredura(
                &Forma::Esfera(0.5),
                p,
                Quat::IDENTITY,
                Vec3::NEG_Y,
                100.0,
                &f,
            )
            .expect("varredura")
            .expect("acerto");
        assert!(
            (a.distancia - (altura - 0.5)).abs() < 0.01,
            "{altura}: {}",
            a.distancia
        );
        assert!(
            a.normal.dot(Vec3::Y) > 0.99,
            "{altura}: normal {}",
            a.normal
        );
    }
    let mut m = novo();
    let (mut v, p) = carro(&mut m);
    m.teleportar(v.corpo, Vec3::Y * 0.7, Quat::IDENTITY)
        .expect("teleporte");
    dirigir(&mut m, &mut v, &p, EntradaVeiculo::default(), 120);
    let y = m.estado(v.corpo).expect("carro").posicao.y;
    let acelera = EntradaVeiculo {
        acelerar: 1.0,
        ..EntradaVeiculo::default()
    };
    dirigir(&mut m, &mut v, &p, acelera, 240);
    let s = m.estado(v.corpo).expect("carro");
    assert!(v.velocidade > 5.0, "não andou: {}", v.velocidade);
    assert!(
        (s.posicao.y - y).abs() < 0.15,
        "carro de {y} a {}",
        s.posicao.y
    );
}

/// Num corpo de várias peças, o ponto do contato é onde a peça encosta, e não no meio do corpo.
#[test]
fn contato_de_peca_sai_no_lugar() {
    let mut m = mundo(Dimensao::D3);
    let pe = |x: f32| {
        let forma = Forma::Caixa(Vec3::new(0.1, 0.1, 0.1));
        (Vec3::new(x, 0.0, 0.0), Quat::IDENTITY, forma)
    };
    let mesa = CorpoDesc {
        movimento: Movimento::Dinamico,
        forma: Forma::Composta(vec![pe(-2.0), pe(2.0)]),
        massa: Some(10.0),
        ..CorpoDesc::default()
    };
    // criada antes e depois do chão no par: o ponto é o mesmo
    let c = m
        .criar(&CorpoDesc {
            posicao: Vec3::Y * 0.3,
            ..mesa
        })
        .expect("mesa");
    let mut inicio = None;
    for _ in 0..90 {
        for e in m.passo(DT) {
            if let EventoRigido::ContatoInicio { ponto, .. } = e {
                inicio = Some(ponto);
            }
        }
    }
    let p = inicio.expect("encostou");
    assert!(
        (p.x.abs() - 2.0).abs() < 0.15 && p.y.abs() < 0.3,
        "início em {p}"
    );
    let v = m.contatos_com_forca();
    let k = v.iter().find(|k| k.a == c || k.b == c).expect("apoiada");
    assert!((k.ponto.x.abs() - 2.0).abs() < 0.15, "apoio em {}", k.ponto);
}

/// Uma frente reta contra um muro: o choque traz a área inteira e a velocidade, com passo curto e longo.
#[test]
fn choque_traz_a_area_e_a_velocidade() {
    for (dt, previsao) in [(DT, 0.0), (DT, 1.0), (2.0 * DT, 0.0), (2.0 * DT, 1.0)] {
        let mut m = MundoRigido::novo(Dimensao::D3, Vec3::ZERO, 0.0);
        let muro = m
            .criar(&CorpoDesc {
                forma: Forma::Caixa(Vec3::new(5.0, 5.0, 0.5)),
                ..CorpoDesc::default()
            })
            .expect("muro");
        let v = 13.9f32;
        let c = m
            .criar(&CorpoDesc {
                movimento: Movimento::Dinamico,
                forma: Forma::Caixa(Vec3::new(0.9, 0.5, 2.0)),
                posicao: Vec3::Z * 6.0,
                velocidade: Vec3::NEG_Z * v,
                massa: Some(1200.0),
                previsao,
                ..CorpoDesc::default()
            })
            .expect("carro");
        let (mut impulso, mut largura) = (0.0f32, 0.0f32);
        for _ in 0..60 {
            m.passo(dt);
            for k in m.choques() {
                assert_eq!((k.a, k.b), (muro.min(c), muro.max(c)));
                assert!(k.normal.z.abs() > 0.99, "normal {}", k.normal);
                impulso += k.impulso;
                for (p, j) in &k.pontos {
                    assert!((p.z - 0.5).abs() < 0.3 && *j > 0.0, "ponto {p}, {j} N·s");
                    largura = largura.max(p.x.abs());
                }
            }
        }
        assert!(
            largura > 0.8,
            "passo {dt}, previsão {previsao}: só até {largura} m do meio"
        );
        let vista = impulso / 1200.0;
        assert!(
            (vista / v - 1.0).abs() < 0.2,
            "passo {dt}, previsão {previsao}: {vista} m/s de {v}"
        );
    }
}

/// No preparo segue andando na mesma velocidade; sai 0,1 s depois, com a mesma altura, uma vez só.
#[test]
fn preparo_do_pulo_nao_freia_nem_muda_a_altura() {
    for dt in [1.0 / 60.0, 1.0 / 240.0] {
        let p = ParamsPersonagem {
            preparo_pulo: 0.1,
            ..params()
        };
        let mut m = mundo(Dimensao::D3);
        let mut j = personagem(&mut m, Vec3::ZERO);
        let mut anda = |j: &mut Personagem, pular: bool| {
            let e = EntradaPersonagem {
                pular,
                ..para(Vec3::X)
            };
            let ev = j.atualizar(&mut m, &p, &e, dt).expect("passo");
            m.passo(dt);
            (ev, pes(&m, j))
        };
        for _ in 0..(1.0 / dt) as u32 {
            anda(&mut j, false);
        }
        let v = j.velocidade.x;
        let (mut saiu, mut alto) = (Vec::new(), 0.0f32);
        for k in 0..(0.6 / dt) as u32 {
            // aperta de novo no meio do preparo: não conta
            let (ev, onde) = anda(&mut j, k == 0 || (k as f32 * dt - 0.05).abs() < dt * 0.5);
            if ev.pulou {
                saiu.push(k as f32 * dt);
            }
            assert!((j.velocidade.x - v).abs() < 1e-3, "{}", j.velocidade);
            alto = alto.max(onde.y);
        }
        assert_eq!(saiu.len(), 1, "{saiu:?}");
        assert!((saiu[0] - 0.1).abs() < 1.1 * dt, "{saiu:?}");
        assert!((alto - params().pulo).abs() < 0.02, "sobe {alto}");
    }
}

/// Quem passa da beirada com os joelhos dobrados ainda salta; quem pede já fora dela salta na hora.
#[test]
fn preparo_do_pulo_na_beirada() {
    let p = ParamsPersonagem {
        preparo_pulo: 0.1,
        ..params()
    };
    for (fora, espera) in [(false, 0.1), (true, 0.0)] {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(5.0, 0.5, 5.0)),
            posicao: Vec3::new(-5.0, 9.5, 0.0),
            ..CorpoDesc::default()
        })
        .expect("plataforma");
        let mut j = personagem(&mut m, Vec3::new(-4.0, 10.0, 0.0));
        let (mut pediu, mut saiu) = (None, None);
        for k in 0..240 {
            let x = pes(&m, &j).x;
            let agora = if fora { !j.no_chao && k > 10 } else { x > -0.1 };
            let e = EntradaPersonagem {
                pular: agora && pediu.is_none(),
                ..para(Vec3::X)
            };
            if e.pular {
                pediu = Some(k);
            }
            if j.atualizar(&mut m, &p, &e, DT).expect("passo").pulou {
                saiu = saiu.or(Some(k));
            }
            m.passo(DT);
        }
        let d = (saiu.expect("saltou") - pediu.expect("pediu")) as f32 * DT;
        assert!((d - espera).abs() < 1.1 * DT, "fora {fora}: {d} s");
    }
}

/// Ladeira de `graus` que desce para +X: o chão é plano e a gravidade, inclinada.
fn ladeira(graus: f32) -> MundoRigido {
    let (seno, cosseno) = graus.to_radians().sin_cos();
    let mut m = MundoRigido::novo(Dimensao::D3, Vec3::new(seno, -cosseno, 0.0) * 9.81, 0.0);
    m.criar(&CorpoDesc {
        forma: Forma::Semiespaco { normal: Vec3::Y },
        atrito: 0.5,
        ..CorpoDesc::default()
    })
    .expect("chão");
    m
}

#[test]
fn caixa_na_ladeira_para_ou_desce_como_o_atrito_manda() {
    for graus in [10.0f32, 20.0, 25.0, 30.0, 40.0] {
        let mut m = ladeira(graus);
        let c = m
            .criar(&CorpoDesc {
                movimento: Movimento::Dinamico,
                forma: Forma::Caixa(Vec3::splat(0.25)),
                posicao: Vec3::Y * 0.25,
                massa: Some(50.0),
                atrito: 0.5,
                ..CorpoDesc::default()
            })
            .expect("caixa");
        let estado = |m: &MundoRigido| m.estado(c).expect("caixa");
        for _ in 0..30 {
            m.passo(DT);
        }
        let v0 = estado(&m).velocidade.x;
        for _ in 0..60 {
            m.passo(DT);
        }
        let a = estado(&m).velocidade.x - v0;
        for _ in 0..510 {
            m.passo(DT);
        }
        let e = estado(&m);
        let (seno, cosseno) = graus.to_radians().sin_cos();
        let certa = 9.81 * (seno - 0.5 * cosseno);
        println!(
            "caixa a {graus} graus: {a:.3} m/s² (certo {:.3}), anda {:.4} m, dorme {}",
            certa.max(0.0),
            e.posicao.x,
            e.dormindo
        );
        if certa < 0.0 {
            assert!(e.posicao.x.abs() < 0.01 && e.dormindo, "{graus}: {e:?}");
        } else {
            assert!((a / certa - 1.0).abs() < 0.1, "{graus}: {a} {certa}");
        }
    }
}

#[test]
fn carro_freado_na_ladeira_fica_parado_e_dorme() {
    let mut ruins = Vec::new();
    for graus in [10.0f32, 20.0, 30.0] {
        // de frente, atravessado e de través
        for rumo in [90.0f32, 0.0, 45.0] {
            for frear in [1.0, 0.0] {
                let mut m = ladeira(graus);
                let (mut v, p) = carro(&mut m);
                let q = Quat::from_rotation_y(rumo.to_radians());
                m.teleportar(v.corpo, Vec3::Y * 0.7, q).expect("teleporte");
                let e = EntradaVeiculo {
                    frear,
                    ..EntradaVeiculo::default()
                };
                dirigir(&mut m, &mut v, &p, e, 120);
                let x0 = m.estado(v.corpo).expect("carro").posicao;
                dirigir(&mut m, &mut v, &p, e, 600);
                let s = m.estado(v.corpo).expect("carro");
                let d = s.posicao - x0;
                println!(
                    "carro a {graus} graus, rumo {rumo}, freio {frear}: anda {:.2} mm em 10 s, dorme {}",
                    d.length() * 1e3,
                    s.dormindo
                );
                if frear > 0.0 && (d.length() > 0.01 || !s.dormindo) {
                    ruins.push(format!("{graus} {rumo}: {d} {}", s.dormindo));
                }
            }
        }
    }
    assert!(ruins.is_empty(), "{ruins:#?}");
}

/// O corpo rígido guarda a velocidade em vez de tirá-la da posição: a 3 e a 8 km a pilha fica parada e a caixa que
/// desliza para no mesmo lugar.
#[test]
fn repouso_e_atrito_longe_da_origem() {
    let ensaio = |o: Vec3| {
        let mut m = MundoRigido::novo(Dimensao::D3, G, 0.0);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(50.0, 0.5, 50.0)),
            posicao: o - Vec3::Y * 0.5,
            ..CorpoDesc::default()
        })
        .expect("chão");
        let pilha: Vec<CorpoId> = (0..6)
            .map(|k| caixa(&mut m, o + Vec3::Y * (0.5 + k as f32)))
            .collect();
        let solta = caixa(&mut m, o + Vec3::new(5.0, 0.5, 0.0));
        m.definir_velocidade(solta, Vec3::X * 4.0, Vec3::ZERO)
            .expect("velocidade");
        for _ in 0..300 {
            m.passo(DT);
        }
        let topo = m.estado(pilha[5]).expect("topo");
        let s = m.estado(solta).expect("solta");
        [
            topo.posicao.y,
            topo.velocidade.length(),
            s.posicao.x - o.x,
            s.velocidade.length(),
        ]
    };
    let a = ensaio(Vec3::ZERO);
    for d in [3000.0, 8000.0] {
        let b = ensaio(Vec3::new(0.6 * d, 0.0, 0.8 * d));
        println!("a {d} m: {b:?}, na origem {a:?}");
        assert!((0..4).all(|k| (a[k] - b[k]).abs() < 0.02), "{b:?} e {a:?}");
    }
}
