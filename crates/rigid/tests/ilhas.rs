//! O mundo rígido sob mexidas de toda ordem. Em depuração, o Rapier confere a cada passo se todo par que se
//! toca está ligado na ilha certa; estes testes forçam as sequências que podem quebrar isso.

use glam::{Quat, Vec3};
use rigid::*;
use sim_core::DetRng;

const DT: f32 = 1.0 / 60.0;

fn mundo(d: Dimensao) -> MundoRigido {
    MundoRigido::novo(d, Vec3::new(0.0, -9.81, 0.0), 0.0)
}

fn caixa(movimento: Movimento, posicao: Vec3) -> CorpoDesc {
    CorpoDesc {
        movimento,
        posicao,
        ..CorpoDesc::default()
    }
}

/// Dois corpos desligados e encostados não podem virar um par que se toca: ao religar, ninguém o ligaria.
#[test]
fn desligar_de_novo_quem_ja_estava_desligado() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let mut m = mundo(d);
        m.criar(&caixa(Movimento::Estatico, Vec3::ZERO))
            .expect("chão");
        let a = m
            .criar(&caixa(Movimento::Dinamico, Vec3::Y))
            .expect("caixa");
        let b = m
            .criar(&caixa(Movimento::Dinamico, Vec3::Y * 2.0))
            .expect("caixa");
        for _ in 0..30 {
            m.passo(DT);
        }
        for _ in 0..2 {
            for c in [a, b] {
                m.ativar(c, false).expect("desligar");
            }
            for _ in 0..3 {
                m.passo(DT);
            }
        }
        assert!(
            m.contatos(a).is_empty(),
            "{d:?}: corpo desligado em contato"
        );
        m.ativar(a, true).expect("ligar");
        for _ in 0..5 {
            m.passo(DT);
        }
        m.ativar(b, true).expect("ligar");
        for _ in 0..60 {
            m.passo(DT);
        }
        assert!(m.estado(b).expect("b").posicao.y > 1.9, "{d:?}");
    }
}

/// Um corpo que nasce encostado e é visto por uma consulta antes do primeiro passo: quem atualiza a árvore não
/// pode registrar o toque sem avisar as ilhas.
#[test]
fn nascer_encostado_e_consultar_antes_do_passo() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let mut m = mundo(d);
        m.criar(&caixa(Movimento::Estatico, Vec3::ZERO))
            .expect("chão");
        m.passo(DT);
        let mut corpos = Vec::new();
        for k in 0..6 {
            corpos.push(
                m.criar(&caixa(
                    Movimento::Dinamico,
                    Vec3::Y * (0.999 + 0.999 * k as f32),
                ))
                .expect("caixa"),
            );
            m.sincronizar();
            m.raio(Vec3::Y * 20.0, -Vec3::Y, 50.0, &Filtro::default());
            m.passo(DT);
        }
        for _ in 0..120 {
            m.passo(DT);
        }
        for (k, c) in corpos.iter().enumerate() {
            let y = m.estado(*c).expect("corpo").posicao.y;
            assert!((y - 1.0 - k as f32).abs() < 0.1, "{d:?}: caixa {k} em {y}");
        }
    }
}

/// Uma parede nova encosta num corpo que já vive nas ilhas, e uma consulta vem antes do passo: foi assim que a
/// versão com o `CollisionPipeline` nas consultas perdia a ligação ("touching pair not linked").
#[test]
fn parede_nova_ao_lado_de_corpo_antigo_e_consulta() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let mut m = mundo(d);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(20.0, 0.5, 20.0)),
            ..caixa(Movimento::Estatico, Vec3::Y * -0.5)
        })
        .expect("chão");
        let a = m
            .criar(&caixa(Movimento::Dinamico, Vec3::Y * 0.5))
            .expect("caixa");
        for _ in 0..5 {
            m.passo(DT);
        }
        for lado in [1.0, -1.0] {
            m.criar(&caixa(
                Movimento::Estatico,
                Vec3::new(lado * 0.999, 0.5, 0.0),
            ))
            .expect("parede");
            m.sincronizar();
            m.raio(Vec3::Y * 20.0, -Vec3::Y, 50.0, &Filtro::default());
            for _ in 0..5 {
                m.passo(DT);
            }
        }
        assert!(m.estado(a).expect("a").posicao.x.abs() < 0.05, "{d:?}");
    }
}

/// Religar só uma das pontas de uma junta entregava ao solver um corpo fora das ilhas.
#[test]
fn junta_espera_as_duas_pontas_ligadas() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let mut m = mundo(d);
        let teto = m
            .criar(&caixa(Movimento::Estatico, Vec3::Y * 5.0))
            .expect("teto");
        let a = m
            .criar(&caixa(Movimento::Dinamico, Vec3::Y * 3.0))
            .expect("caixa");
        m.ativar(a, false).expect("desligar");
        m.ligar(&JuntaDesc {
            a: teto,
            b: a,
            ancora_a: Vec3::ZERO,
            ancora_b: Vec3::ZERO,
            tipo: TipoJunta::Corda { comprimento: 2.0 },
            colidem: true,
        })
        .expect("junta");
        for _ in 0..3 {
            m.passo(DT);
        }
        for c in [teto, a] {
            m.ativar(c, false).expect("desligar");
        }
        m.passo(DT);
        m.ativar(teto, true).expect("ligar");
        for _ in 0..3 {
            m.passo(DT);
        }
        m.ativar(a, true).expect("ligar");
        for _ in 0..240 {
            m.passo(DT);
        }
        let y = m.estado(a).expect("a").posicao.y;
        assert!((y - 3.0).abs() < 0.05, "{d:?}: a corda não segurou: {y}");
    }
}

/// Trocar uma forma de várias peças por uma simples deixava contatos das peças antigas presos no solver.
#[test]
fn trocar_composta_encostada_por_simples() {
    for d in [Dimensao::D3, Dimensao::D2] {
        let mut m = mundo(d);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(20.0, 0.5, 20.0)),
            ..caixa(Movimento::Estatico, Vec3::Y * -0.5)
        })
        .expect("chão");
        let peca = |x: f32| {
            let f = Forma::Caixa(Vec3::splat(0.3));
            (Vec3::X * x, Quat::IDENTITY, f)
        };
        let composta = Forma::Composta(vec![peca(-1.0), peca(0.0), peca(1.0)]);
        let c = m
            .criar(&CorpoDesc {
                forma: composta.clone(),
                ..caixa(Movimento::Dinamico, Vec3::Y * 0.3)
            })
            .expect("composto");
        for _ in 0..3 {
            for f in [Forma::Caixa(Vec3::splat(0.3)), composta.clone()] {
                for _ in 0..20 {
                    m.passo(DT);
                }
                m.trocar_forma(c, &f, Vec3::ZERO).expect("troca");
            }
        }
        for _ in 0..20 {
            m.passo(DT);
        }
        assert!(
            (m.estado(c).expect("c").posicao.y - 0.3).abs() < 0.01,
            "{d:?}"
        );
    }
}

fn forma(r: &mut DetRng, parado: bool) -> Forma {
    let t = r.range_f32(0.2, 0.6);
    match (r.next_u64() % 6, parado) {
        (0, _) => Forma::Esfera(t),
        (1, _) => Forma::Capsula {
            meia_altura: t,
            raio: 0.2,
        },
        (2, _) => Forma::Composta(vec![
            (Vec3::ZERO, Quat::IDENTITY, Forma::Caixa(Vec3::splat(t))),
            (Vec3::X * t, Quat::IDENTITY, Forma::Esfera(t)),
        ]),
        (3, true) => Forma::Malha {
            pontos: vec![
                Vec3::new(-2.0, 0.0, -2.0),
                Vec3::new(2.0, 0.0, -2.0),
                Vec3::new(2.0, t, 2.0),
                Vec3::new(-2.0, t, 2.0),
            ],
            triangulos: vec![[0, 2, 1], [0, 3, 2]],
        },
        _ => Forma::Caixa(Vec3::new(t, 0.3, t)),
    }
}

/// Lugar apertado, para quase tudo se tocar.
fn lugar(r: &mut DetRng) -> Vec3 {
    Vec3::new(
        r.range_f32(-1.5, 1.5),
        r.range_f32(0.0, 2.5),
        r.range_f32(-1.0, 1.0),
    )
}

thread_local! {
    /// Operações a pular, para isolar um defeito: `ILHAS_SEM=5,6,14`.
    static SEM: Vec<u64> = std::env::var("ILHAS_SEM")
        .unwrap_or_default()
        .split(',')
        .filter_map(|x| x.parse().ok())
        .collect();
}

fn mexer(m: &mut MundoRigido, r: &mut DetRng, vivos: &mut Vec<CorpoId>, juntas: &mut Vec<JuntaId>) {
    let algum = |r: &mut DetRng, v: &[CorpoId]| {
        (!v.is_empty()).then(|| v[(r.next_u64() % v.len() as u64) as usize])
    };
    let op = r.next_u64() % 16;
    if SEM.with(|s| s.contains(&op)) {
        return;
    }
    let Some(c) = algum(r, vivos).filter(|_| op > 2 || vivos.len() > 24) else {
        let movimento = match r.next_u64() % 4 {
            0 => Movimento::Estatico,
            1 => Movimento::Cinematico,
            _ => Movimento::Dinamico,
        };
        let parado = movimento == Movimento::Estatico;
        let d = CorpoDesc {
            movimento,
            forma: forma(r, parado),
            sensor: r.next_u64().is_multiple_of(8),
            continua: r.next_u64().is_multiple_of(8),
            ..caixa(movimento, lugar(r))
        };
        vivos.push(m.criar(&d).expect("criar"));
        return;
    };
    let estado = m.estado(c).expect("vivo");
    match op {
        0..=4 => {
            m.remover(c);
            vivos.retain(|x| *x != c);
            // o mesmo lugar é ocupado na hora: índices do Rapier são reaproveitados
            if r.next_u64().is_multiple_of(2) {
                vivos.push(
                    m.criar(&caixa(Movimento::Dinamico, estado.posicao))
                        .expect("criar"),
                );
            }
        }
        5 | 6 => {
            let f = forma(r, false);
            m.trocar_forma(c, &f, Vec3::ZERO).expect("forma");
        }
        7 => m
            .teleportar(c, lugar(r), Quat::from_rotation_z(r.range_f32(-1.0, 1.0)))
            .expect("teleporte"),
        8..=10 => {
            // liga e desliga também quem já estava assim, e às vezes duas vezes no mesmo passo
            m.ativar(c, r.next_u64().is_multiple_of(2)).expect("ativar");
            if r.next_u64().is_multiple_of(3) {
                m.ativar(c, r.next_u64().is_multiple_of(2)).expect("ativar");
            }
        }
        11 => {
            let aceita = if r.next_u64().is_multiple_of(2) {
                Camadas::TODAS
            } else {
                Camadas::PERSONAGEM
            };
            m.definir_camadas(
                c,
                Camadas {
                    membro: Camadas::COMUM,
                    aceita,
                },
            )
            .expect("camadas");
        }
        12 => m
            .mover_para(c, lugar(r), Quat::IDENTITY)
            .expect("cinemático"),
        13 => m.sincronizar(),
        14 => {
            if let Some(b) = algum(r, vivos).filter(|b| *b != c) {
                let j = m.ligar(&JuntaDesc {
                    a: c,
                    b,
                    ancora_a: Vec3::ZERO,
                    ancora_b: Vec3::ZERO,
                    tipo: TipoJunta::Corda { comprimento: 1.5 },
                    colidem: r.next_u64().is_multiple_of(2),
                });
                juntas.push(j.expect("junta"));
            }
        }
        _ => {
            if let Some(j) = juntas.pop() {
                m.soltar(j);
            }
        }
    }
}

#[test]
fn milhares_de_mexidas_com_semente() {
    let passos = 4000;
    for d in [Dimensao::D3, Dimensao::D2] {
        for semente in 0..6u64 {
            let mut r = DetRng::new(semente);
            let mut m = mundo(d);
            m.criar(&CorpoDesc {
                forma: Forma::Caixa(Vec3::new(20.0, 0.5, 20.0)),
                ..caixa(Movimento::Estatico, Vec3::Y * -0.5)
            })
            .expect("chão");
            let (mut vivos, mut juntas) = (Vec::new(), Vec::new());
            for k in 0..passos {
                // rajadas e trégua: os corpos também precisam dormir e acordar
                if k % 400 < 250 {
                    for _ in 0..r.next_u64() % 4 {
                        mexer(&mut m, &mut r, &mut vivos, &mut juntas);
                    }
                }
                if k % 131 == 130 {
                    m = if r.next_u64().is_multiple_of(2) {
                        let b = postcard::to_allocvec(&m).expect("salvar");
                        postcard::from_bytes(&b).expect("abrir")
                    } else {
                        m.clone()
                    };
                }
                m.passo(DT);
                for c in &vivos {
                    let e = m.estado(*c).expect("vivo");
                    assert!(e.posicao.is_finite(), "{d:?} semente {semente} passo {k}");
                }
            }
        }
    }
}

/// O mesmo mundo, corrido de uma vez e salvando e voltando em pontos sorteados, tem de dar no mesmo.
/// `ILHAS_SEMENTES` e `ILHAS_PASSOS` alongam. Numa queda, a semente e o passo saem na mensagem.
#[test]
fn salvar_e_voltar_da_no_mesmo() {
    let numero = |k: &str, padrao: u64| {
        let v = std::env::var(k).ok().and_then(|x| x.parse().ok());
        v.unwrap_or(padrao)
    };
    let (sementes, passos) = (numero("ILHAS_SEMENTES", 4), numero("ILHAS_PASSOS", 800));
    for semente in 100..100 + sementes {
        let d = if semente % 4 == 3 {
            Dimensao::D2
        } else {
            Dimensao::D3
        };
        let mut direto = Corrida::nova(d, semente);
        let mut salvo = Corrida::nova(d, semente);
        // sorteio à parte: os dois recebem as mesmas mexidas
        let mut quando = DetRng::new(semente ^ 0x5a17);
        for k in 0..passos {
            direto.mexer(k);
            salvo.mexer(k);
            if quando.next_u64().is_multiple_of(40) {
                let b = postcard::to_allocvec(&salvo.m).expect("salvar");
                salvo.m = postcard::from_bytes(&b).expect("abrir");
            }
            let (a, b) = (direto.andar(), salvo.andar());
            assert!(
                a == b,
                "{d:?} semente {semente} passo {k}: salvar mudou o mundo"
            );
        }
        println!(
            "{d:?} semente {semente}: {passos} passos iguais, resumo {:016x}",
            direto.andar()
        );
    }
}

struct Corrida {
    m: MundoRigido,
    r: DetRng,
    vivos: Vec<CorpoId>,
    juntas: Vec<JuntaId>,
}

impl Corrida {
    fn nova(d: Dimensao, semente: u64) -> Self {
        let mut m = mundo(d);
        m.criar(&CorpoDesc {
            forma: Forma::Caixa(Vec3::new(20.0, 0.5, 20.0)),
            ..caixa(Movimento::Estatico, Vec3::Y * -0.5)
        })
        .expect("chão");
        Self {
            m,
            r: DetRng::new(semente),
            vivos: Vec::new(),
            juntas: Vec::new(),
        }
    }

    fn mexer(&mut self, k: u64) {
        if k % 400 < 250 {
            for _ in 0..self.r.next_u64() % 4 {
                mexer(&mut self.m, &mut self.r, &mut self.vivos, &mut self.juntas);
            }
        }
    }

    /// Um passo e o resumo de posições e velocidades, bit a bit.
    fn andar(&mut self) -> u64 {
        self.m.passo(DT);
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for c in &self.vivos {
            let e = self.m.estado(*c).expect("vivo");
            let v = [e.posicao, e.velocidade, e.angular].map(|v| v.to_array());
            for x in v.into_iter().flatten().chain(e.rotacao.to_array()) {
                h = (h ^ u64::from(x.to_bits())).wrapping_mul(0x100_0000_01b3);
            }
        }
        h
    }
}
