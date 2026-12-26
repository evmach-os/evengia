//! Exemplo: rotas entre regiões no nível agregado. Um mapa de 10 × 6 regiões de 64 m: planície
//! a oeste, uma serra de 120 m (x = 5) com dois passos — ao norte (z = 1), cuja entrada é um
//! lago de 3 m (x = 4, z = 1), e ao sul (z = 5), cuja saída é uma região em chamas — e neve funda
//! a leste. Quem não nada vai pelo sul atravessando o fogo (caro); o nadador cruza o lago e usa
//! o passo norte; o bombeiro (tolera calor) vai pelo sul mais barato. Só 3 × 3 regiões
//! perto do jogador estão ativas (partículas e colisores no `Sim`, campo de células); as outras
//! existem só como `RegionSummary` no `LodManager`. `NavWorld::sincronizar_lod` constrói as
//! ativas e lê os resumos; `find_path` até uma região agregada fica hierárquico: células até a
//! borda da última região ativa e centros de regiões dali em diante. Quando mais regiões ficam
//! ativas, o mesmo pedido refina mais longe.
//!
//! `cargo run -p nav --example nav_regioes --release`

use materials::MaterialRegistry;
use nav::{AgentProfile, Movimento, NavConfig, NavWorld, Path, TabelaCustos};
use sim_core::{Collider, Heightfield, Sim, SimConfig, StaticCollider, Vec3};
use sim_lod::{LodManager, LodPolicy, MaterialAggregate, RegionCoord, RegionGrid, RegionSummary};
use std::time::Instant;

const NX: i32 = 10;
const NZ: i32 = 6;
const TAM: f32 = 64.0;

fn elevacao(x: i32, z: i32) -> f64 {
    match x {
        5 if z == 1 || z == 5 => 25.0,
        5 => 120.0,
        6..=9 => 30.0,
        _ => 5.0,
    }
}

fn resumo(grid: &RegionGrid, reg: &MaterialRegistry, x: i32, z: i32) -> RegionSummary {
    let c = RegionCoord::new(x, 0, z);
    let mut s = RegionSummary::new(c, grid.bounds(c), grid.area());
    let area = s.area_m2;
    let mut add = |nome: &str, kg_m2: f64| {
        let d = reg.get(reg.id(nome));
        let mut a = MaterialAggregate::empty(
            d.physics.specific_heat as f64,
            d.physics.default_phase,
            0.05,
            0.5,
        );
        a.add(kg_m2 * area, 12.0);
        s.materials.insert(nome.to_string(), a);
    };
    add("terra", 300.0);
    add("grama", 1.0);
    if x == 4 && z == 1 {
        add("agua", 3000.0); // 3 m de água
    }
    if x >= 8 && z >= 3 {
        add("neve", 150.0); // 0,5 m de neve
    }
    s.elevation_mean = elevacao(x, z);
    s.elevation_initial = s.elevation_mean;
    s.roughness = if x == 5 { 25.0 } else { 1.5 };
    if x == 6 && z == 5 {
        s.burning_fraction = 0.7;
    }
    s
}

fn main() {
    let reg = MaterialRegistry::builtin();
    let grid = RegionGrid::new_columns(TAM);

    // Sim com o terreno da planície (x 0..320 m, z 0..384 m), plano a 5 m com ondulação leve
    let mut sim = Sim::new(SimConfig::default());
    sim.materials = reg.table();
    let (nx, nz) = (161u32, 193u32);
    let mut heights = Vec::with_capacity((nx * nz) as usize);
    for iz in 0..nz {
        for ix in 0..nx {
            let (x, z) = (ix as f32 * 2.0, iz as f32 * 2.0);
            heights.push(5.0 + 0.4 * (x * 0.05).sin() * (z * 0.04).cos());
        }
    }
    sim.colliders.push(StaticCollider {
        shape: Collider::Heightfield(Heightfield {
            origin: Vec3::ZERO,
            cell: 2.0,
            nx,
            nz,
            heights,
        }),
        material: reg.id("grama"),
    });

    let mut lod = LodManager::new(grid.clone(), LodPolicy::default(), &reg, 7);
    let ativa = |x: i32, z: i32, x1: i32| (0..=x1).contains(&x) && (1..=3).contains(&z);
    for z in 0..NZ {
        for x in 0..NX {
            if ativa(x, z, 2) {
                lod.register_active(RegionCoord::new(x, 0, z));
            } else {
                lod.register_aggregated(resumo(&grid, &reg, x, z));
            }
        }
    }

    let mut nav = NavWorld::new(
        grid.clone(),
        NavConfig {
            celula: 1.0,
            ..NavConfig::default()
        },
        &TabelaCustos::default(),
        &reg,
    )
    .expect("configuração válida");
    let rel = nav.sincronizar_lod(&sim, &lod);
    println!(
        "sincronizar_lod: {} regiões ativas com células ({} colunas, {:.1} ms); {} regiões no grafo",
        rel.regioes.len(),
        rel.colunas,
        rel.tempo_ms,
        nav.grafo_regioes().regioes().len()
    );
    mapa(&nav, &[]);

    let de = Vec3::new(20.0, 5.0, 150.0);
    let para = Vec3::new(600.0, f32::NAN, 300.0);
    let humano = AgentProfile::humano();
    let p = mostrar(&nav, de, para, &humano, "humano → região (9, 4) agregada");
    if let Some(p) = &p {
        mapa(&nav, &p.regioes);
    }
    mostrar(
        &nav,
        de,
        para,
        &AgentProfile::nadador(),
        "nadador → região (9, 4)",
    );
    mostrar(
        &nav,
        de,
        para,
        &AgentProfile::bombeiro(),
        "bombeiro → região (9, 4)",
    );

    // NPC numa região agregada (sem células): rota só entre regiões
    let npc = Vec3::new(550.0, 30.0, 20.0);
    mostrar(
        &nav,
        npc,
        Vec3::new(80.0, 5.0, 300.0),
        &humano,
        "NPC agregado (8, 0) → (1, 4)",
    );
    let t0 = Instant::now();
    match nav.rota_regioes(npc, Vec3::new(80.0, 5.0, 300.0), &humano) {
        Ok(r) => println!(
            "   rota_regioes: {} regiões, custo {:.0}, {} expandidas, {:.3} ms",
            r.regioes.len(),
            r.custo,
            r.expandidas,
            t0.elapsed().as_secs_f64() * 1e3
        ),
        Err(e) => println!("   rota_regioes: {e}"),
    }

    // o jogador anda para sudeste: as regiões x = 3..4 (z = 2..4) ficam ativas
    for z in 2..=4 {
        for x in 3..=4 {
            lod.register_active(RegionCoord::new(x, 0, z));
        }
    }
    let rel = nav.sincronizar_lod(&sim, &lod);
    println!(
        "\nmais regiões ativas: +{} construídas em {:.1} ms (total {} com células)",
        rel.regioes.len(),
        rel.tempo_ms,
        nav.regioes().len()
    );
    if let Some(p2) = mostrar(
        &nav,
        de,
        para,
        &humano,
        "humano → região (9, 4), refinado mais longe",
    ) && let Some(p) = &p
    {
        println!(
            "   pontos refinados em células: {} → {} (último refinado em x = {:.0} m → {:.0} m)",
            p.refinado_ate + 1,
            p2.refinado_ate + 1,
            p.pontos[p.refinado_ate].x,
            p2.pontos[p2.refinado_ate].x
        );
    }
}

fn mostrar(
    nav: &NavWorld,
    de: Vec3,
    para: Vec3,
    perfil: &AgentProfile,
    nome: &str,
) -> Option<Path> {
    let t0 = Instant::now();
    let r = nav.try_find_path(de, para, perfil);
    let ms = t0.elapsed().as_secs_f64() * 1e3;
    match r {
        Ok(p) => {
            let agregados = p
                .movimentos
                .iter()
                .filter(|m| **m == Movimento::Regiao)
                .count();
            println!(
                "\n[{nome}] custo {:.0}, comprimento {:.0} m, {} pontos ({} em células, {} trechos agregados), completo: {}, {} nós, {:.2} ms",
                p.custo,
                p.comprimento,
                p.pontos.len(),
                p.refinado_ate + 1,
                agregados,
                p.completo,
                p.nos_expandidos,
                ms
            );
            println!(
                "   regiões: {}",
                p.regioes
                    .iter()
                    .map(|c| format!("({},{})", c.x, c.z))
                    .collect::<Vec<_>>()
                    .join(" → ")
            );
            Some(p)
        }
        Err(e) => {
            println!("\n[{nome}] sem caminho: {e} ({ms:.2} ms)");
            None
        }
    }
}

/// Mapa das regiões: `A` ativa, `.` planície, `S` serra, `p` passo, `~` lago, `F` fogo, `n`
/// neve; `*` regiões da rota.
fn mapa(nav: &NavWorld, rota: &[RegionCoord]) {
    println!("   mapa de regiões (x →, z ↓):");
    for z in 0..NZ {
        let mut linha = String::from("     ");
        for x in 0..NX {
            let c = RegionCoord::new(x, 0, z);
            let ch = if rota.contains(&c) {
                '*'
            } else if nav.tem_regiao(c) {
                'A'
            } else {
                match nav.grafo_regioes().resumo(c) {
                    Some(r) if r.fracao_agua_funda > 0.5 => '~',
                    Some(r) if r.fracao_fogo > 0.1 => 'F',
                    Some(r) if r.elevacao > 100.0 => 'S',
                    Some(r) if x == 5 && r.elevacao < 100.0 => 'p',
                    Some(r) if r.multiplicador > 1.5 => 'n',
                    Some(_) => '.',
                    None => '?',
                }
            };
            linha.push(ch);
            linha.push(' ');
        }
        println!("{linha}");
    }
}
