//! Exemplo: navegação 3D sobre um terreno de 96 × 64 m (6 regiões de 32 m) com um morro de
//! encostas íngremes, um lago de 2,5 m de profundidade cheio de partículas de água, uma faixa de
//! lama (partículas) e uma rocha (colisor caixa). Um NPC humano (não nada) vai de oeste a leste:
//! o caminho contorna o lago (água funda bloqueia), prefere dar a volta na lama (3× mais lenta)
//! e evita a encosta acima de 40°. Imprime custo, comprimento, nós expandidos, tempos e um mapa
//! ASCII; compara com um nadador e com um caminho forçado a atravessar a lama.
//!
//! `cargo run -p nav --example nav_3d --release`

use materials::MaterialRegistry;
use nav::{AgentProfile, NavConfig, NavWorld, Path, TabelaCustos};
use sim_core::{
    Aabb, Collider, Heightfield, MaterialId, ParticleDesc, ParticleFlags, Phase, Quat, Sim,
    SimConfig, StaticCollider, Vec3,
};
use sim_lod::RegionGrid;
use std::time::Instant;

const W: f32 = 96.0;
const D: f32 = 64.0;
const LAGO: (f32, f32, f32) = (34.0, 32.0, 10.0); // centro x, z e raio
const PROF_LAGO: f32 = 2.5;
const MORRO: (f32, f32) = (56.0, 52.0);
const LAMA_X: (f32, f32) = (64.0, 74.0);
const LAMA_Z: (f32, f32) = (20.0, 42.0);

fn altura(x: f32, z: f32) -> f32 {
    let mut h = 0.3 * (x * 0.11).sin() * (z * 0.07).cos();
    let dl = ((x - LAGO.0).powi(2) + (z - LAGO.1).powi(2)).sqrt();
    if dl < LAGO.2 {
        h -= PROF_LAGO * (1.0 - (dl / LAGO.2).powi(2));
    }
    let dm2 = (x - MORRO.0).powi(2) + (z - MORRO.1).powi(2);
    h += 16.0 * (-dm2 / (2.0 * 7.0 * 7.0)).exp();
    h
}

fn main() {
    let reg = MaterialRegistry::builtin();
    let mut sim = Sim::new(SimConfig::default());
    sim.materials = reg.table();
    let terra = reg.id("terra");
    let agua = reg.id("agua");
    let lama = reg.id("lama");
    let pedra = reg.id("pedra");

    // terreno: heightfield de 1 m
    let (nx, nz) = (W as u32 + 1, D as u32 + 1);
    let mut heights = Vec::with_capacity((nx * nz) as usize);
    for iz in 0..nz {
        for ix in 0..nx {
            heights.push(altura(ix as f32, iz as f32));
        }
    }
    let hf = Heightfield {
        origin: Vec3::ZERO,
        cell: 1.0,
        nx,
        nz,
        heights,
    };
    sim.colliders.push(StaticCollider {
        shape: Collider::Heightfield(hf.clone()),
        material: terra,
    });
    // rocha
    sim.colliders.push(StaticCollider {
        shape: Collider::Box {
            center: Vec3::new(50.0, 0.5, 30.0),
            half: Vec3::new(2.5, 2.0, 2.5),
            rotation: Quat::from_rotation_y(0.4),
        },
        material: pedra,
    });

    // lago: partículas de água enchendo a depressão até y = 0
    let r = 0.25f32;
    let mut n_agua = 0;
    let mut x = LAGO.0 - LAGO.2;
    while x <= LAGO.0 + LAGO.2 {
        let mut z = LAGO.1 - LAGO.2;
        while z <= LAGO.1 + LAGO.2 {
            let chao = hf.height_at(x, z);
            let mut y = chao + r;
            while y + r <= 0.001 {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(x, y, z),
                    radius: r,
                    material: agua,
                    phase: Phase::Liquid,
                    ..Default::default()
                });
                n_agua += 1;
                y += 2.0 * r;
            }
            z += 2.0 * r;
        }
        x += 2.0 * r;
    }
    // faixa de lama: uma camada de 0,2 m
    let rl = 0.1f32;
    let mut n_lama = 0;
    let mut x = LAMA_X.0 + rl;
    while x < LAMA_X.1 {
        let mut z = LAMA_Z.0 + rl;
        while z < LAMA_Z.1 {
            let chao = hf.height_at(x, z);
            sim.spawn_particle(ParticleDesc {
                pos: Vec3::new(x, chao + rl, z),
                radius: rl,
                material: lama,
                phase: Phase::Liquid,
                flags: ParticleFlags::SLEEPING,
                ..Default::default()
            });
            n_lama += 1;
            z += 2.0 * rl;
        }
        x += 2.0 * rl;
    }
    println!(
        "cena: terreno {W}×{D} m, {} partículas ({n_agua} de água no lago, {n_lama} de lama), rocha em (50, 30)",
        sim.particles.alive_count()
    );

    let mut nav = NavWorld::new(
        RegionGrid::new_columns(32.0),
        NavConfig::default(),
        &TabelaCustos::default(),
        &reg,
    )
    .expect("configuração válida");
    let rel = nav.build_area(
        &sim,
        Aabb::new(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::new(W - 0.01, 30.0, D - 0.01),
        ),
    );
    println!(
        "campo: {} regiões, {} colunas, {} células, {} partículas lidas, {:.1} ms (célula {:.2} m)",
        rel.regioes.len(),
        rel.colunas,
        nav.quantidade_celulas(),
        rel.particulas,
        rel.tempo_ms,
        nav.celula()
    );

    let de = Vec3::new(4.0, 0.0, 32.0);
    let para = Vec3::new(92.0, 0.0, 30.0);
    let humano = AgentProfile::humano();
    let nadador = AgentProfile::nadador();

    let t0 = Instant::now();
    let p = nav
        .find_path(de, para, &humano)
        .expect("há caminho para o humano");
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    relatorio("humano (não nada)", &nav, &p, &humano, ms, lama, agua);

    let t0 = Instant::now();
    let pn = nav
        .find_path(de, para, &nadador)
        .expect("há caminho para o nadador");
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    relatorio("nadador", &nav, &pn, &nadador, ms, lama, agua);

    // destino dentro da faixa de lama: o caminho tem de entrar nela
    let meio_lama = Vec3::new(69.0, 0.0, 31.0);
    let t0 = Instant::now();
    let pl = nav
        .find_path(de, meio_lama, &humano)
        .expect("há caminho até o meio da lama");
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    relatorio(
        "humano até o meio da lama",
        &nav,
        &pl,
        &humano,
        ms,
        lama,
        agua,
    );

    // um ponto no fundo do lago é inalcançável para quem não nada
    match nav.try_find_path(de, Vec3::new(LAGO.0, -2.0, LAGO.1), &humano) {
        Ok(p) => println!(
            "fundo do lago (humano): caminho inesperado com {} pontos",
            p.pontos.len()
        ),
        Err(e) => println!("fundo do lago (humano): {e}"),
    }
    // topo do morro: a encosta íngreme bloqueia, mas o encaixe procura a célula mais próxima
    let cume = Vec3::new(MORRO.0, 16.0, MORRO.1);
    match nav.try_find_path(de, cume, &humano) {
        Ok(p) => println!(
            "cume do morro (humano): caminho até {:.1?} (encosta > 40° bloqueia)",
            p.pontos.last()
        ),
        Err(e) => println!("cume do morro (humano): {e}"),
    }
    let cabra = AgentProfile {
        nome: "cabra".into(),
        inclinacao_max: 60f32.to_radians(),
        altura_passo: 0.6,
        ..AgentProfile::animal_pequeno()
    };
    match nav.try_find_path(de, cume, &cabra) {
        Ok(p) => println!(
            "cume do morro (cabra, 60°): custo {:.1}, comprimento {:.1} m, chega a y = {:.1} m",
            p.custo,
            p.comprimento,
            p.pontos.last().map_or(0.0, |q| q.y)
        ),
        Err(e) => println!("cume do morro (cabra): {e}"),
    }
    // determinismo: a mesma busca dá o mesmo caminho
    let p2 = nav.find_path(de, para, &humano).expect("caminho");
    println!(
        "determinismo: mesma busca → mesmos pontos: {}",
        if p2.pontos == p.pontos { "sim" } else { "NÃO" }
    );

    mapa(&nav, &humano, &p, &hf);
}

fn relatorio(
    nome: &str,
    nav: &NavWorld,
    p: &Path,
    perfil: &AgentProfile,
    ms: f64,
    lama: MaterialId,
    agua: MaterialId,
) {
    // amostra o caminho a cada 0,25 m
    let mut em_lama = 0.0f32;
    let mut em_agua_funda = 0.0f32;
    let mut y_max = f32::NEG_INFINITY;
    for w in p.pontos.windows(2) {
        let n = ((w[1] - w[0]).length() / 0.25).ceil().max(1.0) as usize;
        let passo = (w[1] - w[0]).length() / n as f32;
        for k in 0..n {
            let q = w[0] + (w[1] - w[0]) * (k as f32 + 0.5) / n as f32;
            if let Some(c) = nav.celula_em(q + Vec3::Y * 0.2) {
                y_max = y_max.max(c.piso);
                if c.agua > 0.05 && c.liquido == lama {
                    em_lama += passo;
                }
                if c.agua > perfil.profundidade_vau && c.liquido == agua {
                    em_agua_funda += passo;
                }
            }
        }
    }
    println!(
        "\n[{nome}] custo {:.1} | comprimento {:.1} m | {} pontos | {} nós expandidos | {:.2} ms | tempo estimado {:.0} s",
        p.custo,
        p.comprimento,
        p.pontos.len(),
        p.nos_expandidos,
        ms,
        p.tempo_estimado(perfil)
    );
    println!(
        "  trecho em lama: {em_lama:.1} m | em água funda: {em_agua_funda:.1} m | altura máxima do piso: {y_max:.2} m | regiões: {:?}",
        p.regioes.iter().map(|r| (r.x, r.z)).collect::<Vec<_>>()
    );
    let movs: Vec<String> = p.movimentos.iter().map(|m| format!("{m:?}")).collect();
    let mut resumo: Vec<(String, usize)> = Vec::new();
    for m in movs {
        match resumo.iter_mut().find(|(n, _)| *n == m) {
            Some(e) => e.1 += 1,
            None => resumo.push((m, 1)),
        }
    }
    println!("  movimentos: {resumo:?}");
}

/// Mapa ASCII (2 m por caractere): `~` água funda, `,` rasa, `m` lama, `^` encosta íngreme,
/// `#` obstáculo (rocha) ou intransponível, `.` livre, `*` caminho, `A`/`B` início e fim.
fn mapa(nav: &NavWorld, perfil: &AgentProfile, p: &Path, hf: &Heightfield) {
    let passo = 2.0f32;
    let cols = (W / passo) as usize;
    let rows = (D / passo) as usize;
    let mut g = vec![vec![' '; cols]; rows];
    for (rz, row) in g.iter_mut().enumerate() {
        for (cx, ch) in row.iter_mut().enumerate() {
            let q = Vec3::new(
                cx as f32 * passo + passo * 0.5,
                40.0,
                rz as f32 * passo + passo * 0.5,
            );
            *ch = match nav.celula_em(q) {
                None => '?',
                Some(c) => {
                    let lama = nav.custos().get(c.liquido).multiplicador > 2.0;
                    if c.agua > perfil.profundidade_vau {
                        '~'
                    } else if c.agua > 0.05 && lama {
                        'm'
                    } else if c.agua > 0.05 {
                        ','
                    } else if c.piso - hf.height_at(q.x, q.z) > perfil.altura_passo {
                        '#'
                    } else if c.inclinacao > perfil.inclinacao_max {
                        '^'
                    } else if nav.custo_em(q, perfil).is_none() {
                        '#'
                    } else {
                        '.'
                    }
                }
            };
        }
    }
    for w in p.pontos.windows(2) {
        let n = ((w[1] - w[0]).length() / 0.5).ceil().max(1.0) as usize;
        for k in 0..=n {
            let q = w[0] + (w[1] - w[0]) * k as f32 / n as f32;
            let cx = (q.x / passo) as usize;
            let rz = (q.z / passo) as usize;
            if rz < rows && cx < cols {
                g[rz][cx] = '*';
            }
        }
    }
    if let (Some(a), Some(b)) = (p.pontos.first(), p.pontos.last()) {
        g[(a.z / passo) as usize][(a.x / passo) as usize] = 'A';
        g[((b.z / passo) as usize).min(rows - 1)][((b.x / passo) as usize).min(cols - 1)] = 'B';
    }
    println!("\nmapa do caminho do humano (2 m/caractere, z cresce para baixo):");
    for row in g {
        println!("  {}", row.into_iter().collect::<String>());
    }
}
