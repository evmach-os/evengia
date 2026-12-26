//! O movimento na tela é uniforme mesmo com passos de custo irregular.

use glam::Vec3;
use sim_core::{DetRng, Transform};
use std::sync::Arc;
use std::time::{Duration, Instant};
use world::quadro::{EstadoEntidade, Faixa, QuadroMundo, RitmoQuadro, Vitrine};
use world::{QuadroPar, RelogioExibicao};

const DT: f64 = 1.0 / 60.0;
/// 126 km/h.
const V: f64 = 35.0;

fn quadro(passo: u64) -> Arc<QuadroMundo> {
    quadro_de(passo, DT)
}

fn quadro_de(passo: u64, dt: f64) -> Arc<QuadroMundo> {
    let x = (passo as f64 * dt * V) as f32;
    let mut q = QuadroMundo {
        numero: passo,
        sessao: 1,
        passo,
        tempo_s: passo as f64 * dt,
        dt: dt as f32,
        ..QuadroMundo::default()
    };
    q.estados.push(EstadoEntidade {
        pose: Transform {
            translation: Vec3::new(x, 0.0, 0.0),
            ..Transform::default()
        },
        posicao: Vec3::new(x, 0.0, 0.0),
        velocidade: Vec3::new(V as f32, 0.0, 0.0),
        vivo: true,
        dormindo: false,
        particulas: Faixa::default(),
        olhos: None,
        balanco: Default::default(),
    });
    Arc::new(q)
}

/// Uma publicação: hora, passo e tempo devido de sobra na hora (s).
struct Saida {
    hora: f64,
    passo: u64,
    sobra: f64,
    andamento: f64,
}

/// Passos com custo `custo(k)` ms, em ordem, cada um quando é devido. No passo `perdido`, a
/// simulação desiste de um passo devido.
fn passos(custo: &mut dyn FnMut(u64) -> f64, perdido: Option<u64>, n: u64) -> Vec<Saida> {
    let mut fim = 0.0f64;
    let mut desconto = 0.0;
    (1..=n)
        .map(|passo| {
            if perdido == Some(passo) {
                desconto += DT;
            }
            let devido = passo as f64 * DT + desconto;
            fim = fim.max(devido) + custo(passo) / 1000.0;
            Saida {
                hora: fim,
                passo,
                sobra: fim - devido,
                andamento: 1.0,
            }
        })
        .collect()
}

struct Tela {
    hz: f64,
    /// A CPU pede o quadro até tantos ms fora da hora.
    tremor_ms: f64,
    sincronia: bool,
}

/// Velocidades aparentes (fração da real) de cada quadro depois do aquecimento, e a posição de cada um.
fn assistir(saidas: &[Saida], tela: &Tela, desde_s: f64) -> Vec<(f64, f64)> {
    assistir_a(saidas, tela, desde_s, DT, None)
}

/// Como [`assistir`], com passos de `dt` s e, em `longo`, um quadro da tela de 125 ms.
fn assistir_a(
    saidas: &[Saida],
    tela: &Tela,
    desde_s: f64,
    dt: f64,
    longo: Option<f64>,
) -> Vec<(f64, f64)> {
    let zero = Instant::now();
    let hora = |s: f64| zero + Duration::from_secs_f64(s);
    let v = Vitrine::default();
    v.publicar(quadro_de(0, dt), RitmoQuadro::default());
    let mut relogio = RelogioExibicao::new();
    let mut rng = DetRng::new(9);
    let intervalo = 1.0 / tela.hz;
    let monitor = tela.sincronia.then(|| Duration::from_secs_f64(intervalo));
    let (mut k, mut antes, mut out) = (0, None::<(f64, f64)>, Vec::new());
    let fim = saidas.last().expect("saídas").hora - 0.05;
    let pulados = (0.125 * tela.hz).round() as u64;
    for i in 1..(fim * tela.hz) as u64 {
        let apresentado = i as f64 * intervalo;
        if longo.is_some_and(|t| {
            let k = (t * tela.hz) as u64;
            (k..k + pulados).contains(&i)
        }) {
            continue;
        }
        let pedido = apresentado + f64::from(rng.next_f32()) * tela.tremor_ms / 1000.0;
        while saidas[k].hora <= pedido {
            let s = &saidas[k];
            v.publicar(
                quadro_de(s.passo, dt),
                RitmoQuadro {
                    tocando: true,
                    velocidade: s.andamento as f32,
                    acumulado_s: 0.0,
                    base: hora(s.hora - s.sobra),
                    publicado: hora(s.hora),
                    ..RitmoQuadro::default()
                },
            );
            k += 1;
        }
        let par: QuadroPar = relogio.quadro(&v, hora(pedido), monitor);
        let x = f64::from(par.pose(0, par.alpha()).expect("pose").translation.x);
        if let Some((ha, a)) = antes
            && apresentado > desde_s
        {
            out.push((apresentado, (x - a) / (V * (apresentado - ha))));
        }
        antes = Some((apresentado, x));
    }
    out
}

fn conferir(nome: &str, v: &[(f64, f64)]) {
    let pior = v
        .iter()
        .max_by(|a, b| (a.1 - 1.0).abs().total_cmp(&(b.1 - 1.0).abs()))
        .expect("quadros");
    println!(
        "{nome}: {} quadros, pior velocidade {:.2}% em {:.2} s",
        v.len(),
        pior.1 * 100.0,
        pior.0
    );
    assert!(
        (pior.1 - 1.0).abs() < 0.03,
        "{nome}: velocidade {:.3} em {:.3} s",
        pior.1,
        pior.0
    );
}

fn telas() -> Vec<Tela> {
    let mut t = Vec::new();
    for hz in [60.0, 75.0, 120.0, 144.0] {
        for sincronia in [false, true] {
            t.push(Tela {
                hz,
                tremor_ms: 1.0,
                sincronia,
            });
        }
    }
    t
}

fn variado() -> impl FnMut(u64) -> f64 {
    let mut rng = DetRng::new(4);
    move |_| 3.0 + 17.0 * f64::from(rng.next_f32())
}

#[test]
fn custo_de_3_a_20_ms_com_movimento_uniforme() {
    for t in telas() {
        let s = passos(&mut variado(), None, 1200);
        conferir(&format!("{} Hz", t.hz), &assistir(&s, &t, 3.0));
    }
}

#[test]
fn um_passo_perdido_nao_para_nem_volta() {
    for t in telas() {
        let s = passos(&mut variado(), Some(600), 1200);
        conferir(&format!("{} Hz, perdido", t.hz), &assistir(&s, &t, 3.0));
    }
}

fn estavel() -> impl FnMut(u64) -> f64 {
    let mut rng = DetRng::new(4);
    move |_| 3.0 + 4.0 * f64::from(rng.next_f32())
}

#[test]
fn ritmo_estavel_com_movimento_uniforme() {
    for t in telas() {
        let s = passos(&mut estavel(), None, 1200);
        conferir(&format!("{} Hz, estável", t.hz), &assistir(&s, &t, 3.0));
    }
}

#[test]
fn tropeco_em_ritmo_estavel_freia_mas_nao_para_nem_volta() {
    // sem a margem de meio passo (menos atraso na tela), o primeiro tropeço aparece como um freio
    for t in telas() {
        for perdido in [true, false] {
            let mut base = estavel();
            let mut custo = |k: u64| {
                if k == 600 && !perdido { 20.0 } else { base(k) }
            };
            let s = passos(&mut custo, perdido.then_some(600), 1200);
            let v = assistir(&s, &t, 3.0);
            let menor = v.iter().map(|x| x.1).fold(f64::INFINITY, f64::min);
            let maior = v.iter().map(|x| x.1).fold(0.0, f64::max);
            let fora = v.iter().filter(|x| (x.1 - 1.0).abs() > 0.05).count();
            println!(
                "{} Hz, tropeço: {menor:.2} a {maior:.2}, {fora} quadros",
                t.hz
            );
            assert!(
                menor > 0.1 && maior < 1.05 && fora <= 6,
                "{menor} a {maior}, {fora}"
            );
        }
    }
}

#[test]
fn maquina_que_nao_acompanha_anda_devagar_e_sem_parar() {
    // passos de 22 a 28 ms: a engine desacelera o tempo para caber
    let ritmo = 0.97 * DT / 0.025;
    let mut rng = DetRng::new(4);
    let mut fim = 0.0f64;
    let s: Vec<Saida> = (1..=800)
        .map(|passo| {
            let devido = passo as f64 * DT / ritmo;
            fim = fim.max(devido) + 0.022 + 0.006 * f64::from(rng.next_f32());
            Saida {
                hora: fim,
                passo,
                sobra: fim - devido,
                andamento: ritmo,
            }
        })
        .collect();
    for t in telas() {
        let v = assistir(&s, &t, 4.0);
        let menor = v.iter().map(|x| x.1).fold(f64::INFINITY, f64::min) / ritmo;
        let maior = v.iter().map(|x| x.1).fold(0.0, f64::max) / ritmo;
        println!("{} Hz, lenta: {menor:.2} a {maior:.2}", t.hz);
        assert!(menor > 0.9 && maior < 1.1, "{menor} a {maior}");
    }
}

/// Passos leves de `dt` s, com um de 125 ms perto de `tropeco` s: a engine recupera 40 ms e segue.
fn leves(dt: f64, tropeco: Option<f64>) -> Vec<Saida> {
    let mut rng = DetRng::new(4);
    let (mut fim, mut desconto) = (0.0f64, 0.0);
    (1..=(16.0 / dt) as u64)
        .map(|passo| {
            let mut devido = passo as f64 * dt + desconto;
            if fim - devido > 0.04 {
                desconto += fim - devido - 0.04;
                devido = fim - 0.04;
            }
            let longo = tropeco.is_some_and(|t| (passo as f64 * dt - t).abs() < 0.5 * dt);
            // a thread acorda com até 1,5 ms de erro
            let custo = if longo {
                0.125
            } else {
                0.001 + 0.0015 * f64::from(rng.next_f32())
            };
            fim = fim.max(devido) + custo;
            Saida {
                hora: fim,
                passo,
                sobra: fim - devido,
                andamento: 1.0,
            }
        })
        .collect()
}

/// (passos por segundo, quadros por segundo)
const PARES: [(f64, f64); 5] = [
    (120.0, 60.0),
    (120.0, 75.0),
    (60.0, 144.0),
    (100.0, 60.0),
    (120.0, 144.0),
];

#[test]
fn passos_e_quadros_em_ritmos_diferentes() {
    for (sim, hz) in PARES {
        for longo in [None, Some(9.0)] {
            let t = Tela {
                hz,
                tremor_ms: 1.0,
                sincronia: false,
            };
            let v = assistir_a(&leves(1.0 / sim, None), &t, 3.0, 1.0 / sim, longo);
            conferir(&format!("{sim}/{hz}, quadro longo {longo:?}"), &v);
        }
    }
}

#[test]
fn passo_de_125_ms_volta_ao_ritmo_sem_salto() {
    for (sim, hz) in PARES {
        let t = Tela {
            hz,
            tremor_ms: 1.0,
            sincronia: false,
        };
        let v = assistir_a(&leves(1.0 / sim, Some(9.0)), &t, 3.0, 1.0 / sim, None);
        let menor = v.iter().map(|x| x.1).fold(f64::INFINITY, f64::min);
        let maior = v.iter().map(|x| x.1).fold(0.0, f64::max);
        let fora = v
            .iter()
            .filter(|x| x.0 > 9.3 && (x.1 - 1.0).abs() > 0.03)
            .count();
        println!("{sim}/{hz}, passo longo: {menor:.2} a {maior:.2}, {fora} quadros depois");
        assert!(menor >= 0.0 && maior < 1.15, "{menor} a {maior}");
        assert!(fora as f64 <= 0.5 * hz, "{fora} quadros fora do ritmo");
    }
}

#[test]
fn quem_bateu_nao_e_prolongado() {
    let par = |x1: f32, v: f32| {
        let v0 = Vitrine::default();
        for (p, x) in [(1, 0.0), (2, x1)] {
            let mut q = Arc::into_inner(quadro(p)).expect("único");
            q.estados[0].pose.translation.x = x;
            q.estados[0].velocidade.x = v;
            v0.publicar(Arc::new(q), RitmoQuadro::default());
        }
        v0.par()
    };
    let passo = (V * DT) as f32;
    let livre = par(passo, V as f32).pose(0, 1.5).expect("pose");
    assert!((livre.translation.x - 1.5 * passo).abs() < 1e-3);
    // parou na parede no meio do passo
    let bateu = par(0.5 * passo, 0.0).pose(0, 1.5).expect("pose");
    assert_eq!(bateu.translation.x, 0.5 * passo);
}

#[test]
fn parado_mostra_o_ultimo_e_tocar_nao_recua() {
    let v = Vitrine::default();
    let mut r = RelogioExibicao::new();
    for p in 0..3 {
        v.publicar(quadro(p), RitmoQuadro::default());
    }
    let agora = Instant::now();
    let par = r.quadro(&v, agora, None);
    assert_eq!((par.atual.passo, par.alpha()), (2, 1.0));
    v.definir_ritmo(RitmoQuadro {
        tocando: true,
        base: agora,
        ..RitmoQuadro::default()
    });
    let mut antes = r.mostrado_s().expect("instante");
    for k in 1..30 {
        r.quadro(&v, agora + Duration::from_millis(16 * k), None);
        let t = r.mostrado_s().expect("instante");
        assert!(t >= antes && t <= (2.5 * DT) + 1e-9, "{antes} → {t}");
        antes = t;
    }
}
