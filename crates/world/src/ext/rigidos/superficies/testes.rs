use super::*;
use sim_core::Transform;
use visual::{Malha, Modelo, NivelMalha, No, Parte};

/// Caixa com faces em grade, para ter superfície em toda célula.
pub(crate) fn caixa(min: Vec3, max: Vec3) -> Malha {
    let p: Vec<Vec3> = (0..8)
        .map(|k| {
            Vec3::select(
                glam::BVec3::new(k & 1 == 0, k & 2 == 0, k & 4 == 0),
                min,
                max,
            )
        })
        .collect();
    let faces: [[u32; 4]; 6] = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    Malha {
        niveis: vec![NivelMalha {
            partes: vec![Parte {
                posicoes: p,
                indices: faces
                    .iter()
                    .flat_map(|f| [f[0], f[1], f[2], f[0], f[2], f[3]])
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }
}

pub(crate) fn no(nome: &str, pai: Option<u32>, malha: Option<u32>, t: Vec3) -> No {
    No {
        nome: nome.into(),
        pai,
        malha,
        local: Transform::from_translation(t),
        esqueleto: None,
        luz: None,
        pesos: Vec::new(),
    }
}

/// Carro de 1,8 × 1 × 4 m com para-choque na frente (-Z).
fn carro() -> Modelo {
    Modelo {
        malhas: vec![
            caixa(Vec3::new(-0.9, 0.3, -2.0), Vec3::new(0.9, 1.3, 2.0)),
            caixa(Vec3::new(-0.9, -0.15, -0.1), Vec3::new(0.9, 0.15, 0.1)),
        ],
        nos: vec![
            no("carroceria", None, Some(0), Vec3::ZERO),
            no("parachoque", Some(0), Some(1), Vec3::new(0.0, 0.5, -2.05)),
        ],
        limites: sim_core::Aabb::new(Vec3::new(-0.9, 0.3, -2.15), Vec3::new(0.9, 1.3, 2.0)),
        ..Default::default()
    }
}

const ACO: DeformacaoDef = DeformacaoDef {
    limite: 2.5e8,
    ductilidade: 1.0,
    rigidez: 2.0e11,
    espessura: 0.0008,
    esmagamento_max: 0.3,
};

fn parachoque() -> Vec<ParteSoltaDef> {
    vec![ParteSoltaDef {
        no: "parachoque".into(),
        resistencia: 9000.0,
        vidro: false,
        massa: 8.0,
    }]
}

fn frontal(kmh: f32) -> Pancada {
    Pancada {
        ponto: Vec3::new(0.0, 0.7, -2.0),
        direcao: Vec3::Z,
        energia: 0.5 * 1150.0 * (kmh / 3.6f32).powi(2),
    }
}

#[test]
fn celula_e_octaedro_cabem_no_combinado() {
    assert_eq!(size_of::<CelulaSuperficie>(), 16);
    for d in [
        Vec3::X,
        Vec3::NEG_Z,
        Vec3::NEG_Y,
        Vec3::new(1.0, -2.0, -3.0).normalize(),
        Vec3::new(-0.2, 0.4, 0.7).normalize(),
    ] {
        assert!(do_octaedro(octaedro(d)).dot(d) > 0.999, "{d}");
    }
}

#[test]
fn mapa_tem_so_a_superficie_com_a_area_certa() {
    let m = carro();
    let mapa = MapaSuperficie::novo(&m, &[1]);
    let n = mapa.celulas.len();
    assert!((400..2000).contains(&n), "{n} células");
    let area: f32 = mapa.celulas.iter().map(|c| c.area).sum();
    let certa = 2.0 * (1.8 + 7.2 + 4.0) + 2.0 * (0.54 + 0.36 + 0.06);
    assert!(
        (area - certa).abs() < 0.01 * certa,
        "{area} m², era {certa}"
    );
    // o mesmo ponto em grupos diferentes dá células diferentes
    let p = Vec3::new(0.0, 0.5, -1.98);
    let (a, b) = (mapa.celula(p, 0), mapa.celula(p, mapa.grupo_do_no(1)));
    assert!(a.is_some() && b.is_some() && a != b);
    let v = mapa.celulas_dos_vertices(&m, 1, &m.malhas[1].niveis[0].partes[0]);
    assert_eq!(v.len(), 8);
    assert!(v.iter().all(|k| mapa.celulas[*k as usize].grupo == 2));
}

#[test]
fn a_energia_diz_o_tamanho_do_amassado() {
    let m = carro();
    let mapa = MapaSuperficie::novo(&m, &[1]);
    let grupo = |n: &str| Some(mapa.grupo_do_no(m.no(n)?));
    let bater = |kmh: f32| {
        let mut s = Superficie::default();
        let e = s.amassar(&mapa, &ACO, &parachoque(), grupo, &frontal(kmh));
        s.fechar(&mapa, &ACO, &parachoque());
        (s, e)
    };
    let (s, e) = bater(1.5);
    assert!(
        s.controle.is_empty() && e.fundo == 0.0,
        "encostar não amassa"
    );
    let (leve, e) = bater(10.0);
    assert!((0.005..0.12).contains(&e.fundo), "10 km/h: {} m", e.fundo);
    assert!(e.partes.is_empty());
    let (s, e) = bater(50.0);
    assert!((0.25..0.7).contains(&e.fundo), "50 km/h: {} m", e.fundo);
    assert_eq!(e.partes, [("parachoque".to_string(), EstadoParte::Solta)]);
    assert!(s.dano > leve.dano && s.dano < 1.0);
    assert_eq!(s.danos["parachoque"], 1.0);
    // a traseira não sente
    for (k, d) in s.controle.iter().enumerate() {
        if mapa.no_de_controle(k).z > 0.0 {
            assert_eq!(*d, [0; 3]);
        }
    }
    let bytes = s.celulas.len() * 16 + s.controle.len() * 6;
    assert!(bytes < 32 * 1024, "{bytes} bytes");
    // bater de novo no mesmo lugar não passa do limite
    let mut s = s;
    for _ in 0..50 {
        s.amassar(&mapa, &ACO, &[], |_| None, &frontal(50.0));
    }
    let fundo = s.controle.iter().map(|d| d[2]).max().unwrap_or(0);
    assert!(f32::from(fundo) * PASSO_CONTROLE <= 0.3 * 4.15 + 1e-3);
    assert!(s.reparar(None) && s.intacta());
}

#[test]
fn vidro_trinca_e_quebra() {
    let m = carro();
    let mapa = MapaSuperficie::novo(&m, &[1]);
    let grupo = |n: &str| Some(mapa.grupo_do_no(m.no(n)?));
    let vidro = [ParteSoltaDef {
        vidro: true,
        resistencia: 100.0,
        ..parachoque().remove(0)
    }];
    let mut s = Superficie::default();
    let p = Pancada {
        ponto: Vec3::new(0.0, 0.5, -2.1),
        direcao: Vec3::Z,
        energia: 60.0,
    };
    let e = s.amassar(&mapa, &ACO, &vidro, grupo, &p);
    assert_eq!(e.partes[0].1, EstadoParte::Trincada);
    let e = s.amassar(&mapa, &ACO, &vidro, grupo, &p);
    assert_eq!(e.partes[0].1, EstadoParte::Quebrada);
    assert!(s.amassar(&mapa, &ACO, &vidro, grupo, &p).partes.is_empty());
}

#[test]
fn troca_de_massa_fecha_a_conta() {
    let mapa = MapaSuperficie::novo(&carro(), &[1]);
    let mut s = Superficie::default();
    let onde = Some((Vec3::new(0.9, 0.4, 0.0), 0.5));
    let mut entrou = 0.0;
    // gotas bem menores que uma unidade por célula
    for _ in 0..1000 {
        entrou += s.trocar(&mapa, Canal::Lama, 1e-4, onde, None);
    }
    assert!((entrou - 0.1).abs() < 1e-3, "{entrou}");
    assert!((s.massa(&mapa, Canal::Lama) - entrou).abs() < 0.01 * entrou);
    // só onde tocou
    for (c, m) in s.celulas.iter().zip(&mapa.celulas) {
        let perto = m.centro.distance(Vec3::new(0.9, 0.4, 0.0)) <= 0.5;
        assert!(perto || c.canais[0] == 0);
    }
    // não cabe mais que o canal cheio
    let coube = s.trocar(&mapa, Canal::Lama, 1e4, onde, None);
    assert!(coube < 10.0, "{coube}");
    let tudo = s.massa(&mapa, Canal::Lama);
    let saiu = s.trocar(&mapa, Canal::Lama, -1e4, None, None);
    assert!((saiu + tudo).abs() < 0.01 * tudo, "saíram {saiu} de {tudo}");
}

#[test]
fn dano_no_veiculo_enfraquece_mas_nunca_para() {
    let mapa = MapaSuperficie::novo(&carro(), &[1]);
    let def = crate::scene::DanoVeiculoDef::default();
    let mut s = Superficie::default();
    assert_eq!(s.efeito_no_veiculo(&def), (1.0, 1.0, 0.0));
    let canto = Pancada {
        ponto: Vec3::new(0.8, 0.7, -2.0),
        direcao: Vec3::new(-0.6, 0.0, 0.8),
        energia: 200_000.0,
    };
    for _ in 0..40 {
        s.amassar(&mapa, &ACO, &[], |_| None, &canto);
    }
    s.fechar(&mapa, &ACO, &[]);
    let (forca, _, puxa) = s.efeito_no_veiculo(&def);
    assert!((0.2..1.0).contains(&forca), "{forca}");
    assert!(puxa < 0.0 && puxa >= -def.alinhamento, "{puxa}");
}

#[test]
fn pneu_enlameado_perde_aderencia_so_nele() {
    let mapa = MapaSuperficie::novo(&carro(), &[1]);
    let g = mapa.grupo_do_no(1);
    let mut s = Superficie::default();
    assert_eq!(s.aderencia_da_roda(&mapa, g), 1.0);
    let (a, b) = mapa.faixa(g);
    for c in &mut s.celulas_mut(&mapa)[a..b] {
        c.canais[Canal::Lama as usize] = 255;
        c.canais[Canal::Molhado as usize] = 255;
    }
    let x = s.aderencia_da_roda(&mapa, g);
    assert!((x - 0.65).abs() < 1e-4, "{x}");
    assert_eq!(s.aderencia_da_roda(&mapa, 0), 1.0);
}

/// Bate de frente num obstáculo que só existe na largura `|x| < meia`; devolve o recuo da frente em alguns x.
fn frente_batida(kmh: f32, meia: f32) -> (Superficie, MapaSuperficie, Vec<f32>) {
    let mapa = MapaSuperficie::novo(&carro(), &[1]);
    let mut s = Superficie::default();
    let face = super::esmagar::Face::nova(&s, &mapa, Vec3::Z, &[]).expect("face");
    let frente = face.colunas.iter().filter(|c| c.tem).map(|c| c.ponto.z);
    let frente = frente.fold(f32::INFINITY, f32::min);
    let folgas: Vec<f32> = face
        .colunas
        .iter()
        .map(|c| {
            if c.ponto.x.abs() < meia {
                c.ponto.z - frente
            } else {
                f32::INFINITY
            }
        })
        .collect();
    let rodas = [
        (Vec3::new(0.8, 0.4, -1.3), 0.33),
        (Vec3::new(-0.8, 0.4, -1.3), 0.33),
    ];
    let energia = 0.5 * 1150.0 * (kmh / 3.6f32).powi(2);
    s.esmagar(&mapa, &ACO, &face, &folgas, &rodas, energia);
    let r = [-0.8, -0.4, 0.0, 0.4, 0.8]
        .map(|x| s.deslocamento(&mapa, Vec3::new(x, 0.7, -2.0)).z)
        .to_vec();
    (s, mapa, r)
}

#[test]
fn muro_reto_achata_a_frente_inteira() {
    for (kmh, de, ate) in [(20.0, 0.005, 0.06), (50.0, 0.06, 0.2), (100.0, 0.25, 0.6)] {
        let (s, _, r) = frente_batida(kmh, 10.0);
        for x in &r {
            assert!((de..ate).contains(x), "{kmh} km/h: {r:?}");
        }
        let (a, b) = r
            .iter()
            .fold((1.0f32, 0.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
        assert!(
            b - a < 0.25 * b + 0.01,
            "{kmh} km/h não achatou por igual: {r:?}"
        );
        assert!(
            s.celulas
                .iter()
                .any(|c| c.canais[Canal::Arranhao as usize] > 40),
            "{kmh} sem risco"
        );
    }
}

#[test]
fn poste_abre_vala_e_a_roda_fica_livre() {
    let (_, mapa, r) = frente_batida(50.0, 0.15);
    assert!(r[2] > 2.0 * r[0] && r[2] > 2.0 * r[4], "{r:?}");
    let (s, mapa, _) = {
        let (s, _, r) = frente_batida(100.0, 10.0);
        (s, mapa, r)
    };
    // a chapa à frente do pneu não passa da banda dele
    let p = Vec3::new(0.8, 0.4, -2.0);
    let z = p.z + s.deslocamento(&mapa, p).z;
    assert!(z < -1.3 - 0.33 + 0.08, "{z}");
}
