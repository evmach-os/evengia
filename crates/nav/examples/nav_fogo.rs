//! Exemplo: área em chamas evitada. Um campo de grama de 64 × 64 m (4 regiões de 32 m) com um
//! incêndio no meio (brasas em chamas a 450 °C) e fumaça quente soprada para leste. O humano
//! (tolera 60 °C) contorna o fogo e a fumaça; o bombeiro (tolera 500 °C) passa por dentro.
//! Depois, 200 NPCs vão ao mesmo alvo seguindo um campo de fluxo calculado uma vez; o fogo se
//! espalha para o lado por onde o caminho passava (z maior), o campo fica desatualizado e é
//! recalculado, e o caminho troca de lado.
//!
//! `cargo run -p nav --example nav_fogo --release`

use materials::MaterialRegistry;
use nav::{AgentProfile, CellFlags, FlowField, NavConfig, NavWorld, Orcamento, Path, TabelaCustos};
use sim_core::{
    Aabb, Collider, Heightfield, ParticleDesc, ParticleFlags, Phase, Sim, SimConfig,
    StaticCollider, Vec3,
};
use sim_lod::RegionGrid;
use std::time::Instant;

const S: f32 = 64.0;
const FOGO: (f32, f32, f32) = (32.0, 32.0, 7.0);

fn brasas(sim: &mut Sim, brasa: sim_core::MaterialId, cx: f32, cz: f32, raio: f32) -> usize {
    let mut n = 0;
    let mut x = cx - raio;
    while x <= cx + raio {
        let mut z = cz - raio;
        while z <= cz + raio {
            if (x - cx).powi(2) + (z - cz).powi(2) <= raio * raio {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(x, 0.1, z),
                    radius: 0.1,
                    material: brasa,
                    temperature: 450.0,
                    fuel: 0.05,
                    flags: ParticleFlags::BURNING.with(ParticleFlags::SLEEPING),
                    ..Default::default()
                });
                n += 1;
            }
            z += 0.5;
        }
        x += 0.5;
    }
    n
}

fn main() {
    let reg = MaterialRegistry::builtin();
    let mut sim = Sim::new(SimConfig::default());
    sim.materials = reg.table();
    let grama = reg.id("grama");
    let brasa = reg.id("brasa");
    let fumaca = reg.id("fumaca");
    let n = S as u32 + 1;
    sim.colliders.push(StaticCollider {
        shape: Collider::Heightfield(Heightfield {
            origin: Vec3::ZERO,
            cell: 1.0,
            nx: n,
            nz: n,
            heights: vec![0.0; (n * n) as usize],
        }),
        material: grama,
    });
    let nb = brasas(&mut sim, brasa, FOGO.0, FOGO.1, FOGO.2);
    // fumaça quente a leste do fogo (vento oeste → leste)
    let mut nf = 0;
    let mut x = 39.0;
    while x <= 47.0 {
        let mut z = 28.0;
        while z <= 36.0 {
            for k in 0..3 {
                sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(x, 0.6 + k as f32 * 0.5, z),
                    radius: 0.2,
                    material: fumaca,
                    phase: Phase::Gas,
                    temperature: 250.0,
                    ..Default::default()
                });
                nf += 1;
            }
            z += 1.0;
        }
        x += 1.0;
    }
    println!(
        "cena: campo de grama 64×64 m, {nb} brasas em chamas (450 °C, raio 7 m), {nf} partículas de fumaça a 250 °C"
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
        Aabb::new(Vec3::ZERO, Vec3::new(S - 0.01, 5.0, S - 0.01)),
    );
    println!(
        "campo: {} colunas em {:.1} ms; célula no centro do fogo: {:?}",
        rel.colunas,
        rel.tempo_ms,
        nav.celula_em(Vec3::new(FOGO.0, 0.5, FOGO.1))
            .map(|c| (c.calor, c.flags))
    );

    let de = Vec3::new(6.0, 0.0, 32.0);
    let para = Vec3::new(58.0, 0.0, 32.0);
    let humano = AgentProfile::humano();
    let bombeiro = AgentProfile::bombeiro();
    let ph = relatorio(&nav, de, para, &humano);
    let _pb = relatorio(&nav, de, para, &bombeiro);
    if let Some(p) = &ph {
        mapa(&nav, &humano, p);
    }

    // 200 NPCs indo ao mesmo alvo por um campo de fluxo
    let t0 = Instant::now();
    let mut campo = FlowField::build(&nav, para, &humano, None).expect("alvo navegável");
    println!(
        "\ncampo de fluxo: {} células alcançam o alvo, calculado em {:.1} ms",
        campo.celulas_alcancadas(),
        t0.elapsed().as_secs_f64() * 1e3
    );
    let mut npcs: Vec<Vec3> = Vec::new();
    for i in 0..20 {
        for j in 0..10 {
            npcs.push(Vec3::new(2.0 + j as f32 * 1.2, 0.0, 8.0 + i as f32 * 2.5));
        }
    }
    let (chegaram, passos, no_fogo, ms) = simular(&nav, &campo, &mut npcs, para, &humano, 500);
    println!(
        "200 NPCs: {chegaram} chegaram, até {passos} passos de 0,2 s, {no_fogo} passos dentro do fogo, {ms:.1} ms no total ({:.1} µs por NPC por passo)",
        ms * 1e3 / (200.0 * passos.max(1) as f64)
    );

    // o fogo se espalha para z maior: o campo fica desatualizado e é recalculado
    let nb2 = brasas(&mut sim, brasa, 32.0, 46.0, 6.0);
    let rel = nav.update_from_sim(&sim, Orcamento::ilimitado());
    println!(
        "\nfogo se espalhou ({nb2} brasas novas): {} colunas alteradas em {:.1} ms; campo desatualizado: {}",
        rel.colunas_alteradas,
        rel.tempo_ms,
        campo.desatualizado(&nav)
    );
    let t0 = Instant::now();
    campo = FlowField::build(&nav, para, &humano, None).expect("alvo navegável");
    println!(
        "campo recalculado em {:.1} ms",
        t0.elapsed().as_secs_f64() * 1e3
    );
    let mut npcs: Vec<Vec3> = (0..200)
        .map(|k| {
            Vec3::new(
                2.0 + (k % 10) as f32 * 1.2,
                0.0,
                8.0 + (k / 10) as f32 * 2.5,
            )
        })
        .collect();
    let (chegaram, passos, no_fogo, ms) = simular(&nav, &campo, &mut npcs, para, &humano, 500);
    println!(
        "200 NPCs de novo: {chegaram} chegaram, até {passos} passos, {no_fogo} passos dentro do fogo, {ms:.1} ms"
    );
    if let Some(p) = relatorio(&nav, de, para, &humano) {
        mapa(&nav, &humano, &p);
    }
}

fn simular(
    nav: &NavWorld,
    campo: &FlowField,
    npcs: &mut [Vec3],
    alvo: Vec3,
    perfil: &AgentProfile,
    max_passos: usize,
) -> (usize, usize, usize, f64) {
    let t0 = Instant::now();
    let dt = 0.2;
    let mut chegou = vec![false; npcs.len()];
    let mut passos = 0;
    let mut no_fogo = 0;
    for passo in 0..max_passos {
        let mut ativos = 0;
        for (k, p) in npcs.iter_mut().enumerate() {
            if chegou[k] {
                continue;
            }
            let d = Vec3::new(alvo.x - p.x, 0.0, alvo.z - p.z);
            if d.length() < 1.0 {
                chegou[k] = true;
                continue;
            }
            ativos += 1;
            let Some(dir) = campo.direcao(nav, *p) else {
                continue;
            };
            *p += dir * perfil.velocidade * dt;
            if let Some(c) = nav.celula_em(*p + Vec3::Y) {
                p.y = c.piso;
                if c.flags.contains(CellFlags::FOGO) {
                    no_fogo += 1;
                }
            }
        }
        passos = passo + 1;
        if ativos == 0 {
            break;
        }
    }
    (
        chegou.iter().filter(|c| **c).count(),
        passos,
        no_fogo,
        t0.elapsed().as_secs_f64() * 1e3,
    )
}

fn relatorio(nav: &NavWorld, de: Vec3, para: Vec3, p: &AgentProfile) -> Option<Path> {
    let t0 = Instant::now();
    let r = nav.find_path(de, para, p);
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    let Some(path) = r else {
        println!("[{}] sem caminho", p.nome);
        return None;
    };
    // distância mínima do caminho ao centro do fogo e metros dentro do fogo
    let mut dmin = f32::INFINITY;
    let mut dentro = 0.0;
    for w in path.pontos.windows(2) {
        let n = ((w[1] - w[0]).length() / 0.25).ceil().max(1.0) as usize;
        for k in 0..n {
            let q = w[0] + (w[1] - w[0]) * (k as f32 + 0.5) / n as f32;
            dmin = dmin.min(((q.x - FOGO.0).powi(2) + (q.z - FOGO.1).powi(2)).sqrt());
            if nav
                .celula_em(q + Vec3::Y * 0.3)
                .is_some_and(|c| c.flags.contains(CellFlags::FOGO))
            {
                dentro += (w[1] - w[0]).length() / n as f32;
            }
        }
    }
    println!(
        "\n[{} (tolera {:.0} °C)] custo {:.1}, comprimento {:.1} m, {} pontos, {:.2} ms; menor distância ao centro do fogo {:.1} m (raio 7 m); {:.1} m dentro do fogo",
        p.nome,
        p.tolerancia_calor,
        path.custo,
        path.comprimento,
        path.pontos.len(),
        ms,
        dmin,
        dentro
    );
    Some(path)
}

/// Mapa ASCII (2 m por caractere): `F` fogo, `f` vizinhança do fogo, `s` fumaça quente, `.`
/// livre, `*` caminho.
fn mapa(nav: &NavWorld, perfil: &AgentProfile, p: &Path) {
    let passo = 2.0f32;
    let n = (S / passo) as usize;
    let mut g = vec![vec!['.'; n]; n];
    for (rz, row) in g.iter_mut().enumerate() {
        for (cx, ch) in row.iter_mut().enumerate() {
            let q = Vec3::new(cx as f32 * passo + 1.0, 1.0, rz as f32 * passo + 1.0);
            if let Some(c) = nav.celula_em(q) {
                *ch = if c.flags.contains(CellFlags::FOGO) {
                    'F'
                } else if c.calor_gas > perfil.tolerancia_calor {
                    's'
                } else if c.flags.contains(CellFlags::FOGO_PROXIMO) {
                    'f'
                } else {
                    '.'
                };
            }
        }
    }
    for w in p.pontos.windows(2) {
        let k = ((w[1] - w[0]).length() / 0.5).ceil().max(1.0) as usize;
        for i in 0..=k {
            let q = w[0] + (w[1] - w[0]) * i as f32 / k as f32;
            let (cx, rz) = ((q.x / passo) as usize, (q.z / passo) as usize);
            if cx < n && rz < n {
                g[rz][cx] = '*';
            }
        }
    }
    println!("mapa do caminho do {} (2 m/caractere):", perfil.nome);
    for row in g {
        println!("  {}", row.into_iter().collect::<String>());
    }
}
