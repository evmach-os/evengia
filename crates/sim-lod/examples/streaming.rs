//! Exemplo: streaming de regiões num mundo 2D (regiões só em X). Uma câmera atravessa 40
//! regiões de 20 m; perto dela as regiões viram partículas (ativo/reduzido), longe ficam
//! agregadas e, mais longe ainda, vão para o disco (`region_<x>_<y>_<z>.evreg`). Uma região
//! com incêndio fica em disco enquanto o mundo avança 20 dias e, quando a câmera volta, é
//! carregada e alcança o tempo do mundo: o incêndio continuou.
//!
//! `cargo run -p sim-lod --example streaming`

use materials::MaterialRegistry;
use sim_core::{Collider, Dim, MaterialId, Sim, SimConfig, StaticCollider, Vec3};
use sim_lod::{
    ConstantClimate, DAY_S, FlatTerrain, LodContext, LodLevel, LodManager, LodPolicy,
    MaterialAggregate, RegionClimate, RegionCoord, RegionGrid, RegionStore, RegionSummary,
    decode_region, water_of,
};

fn regiao(grid: &RegionGrid, reg: &MaterialRegistry, x: i32) -> RegionSummary {
    let c = RegionCoord::new(x, 0, 0);
    let mut s = RegionSummary::new(c, grid.bounds(c), grid.area());
    let mut add = |name: &str, kg: f64, t: f64, moist: f64, r: f64| {
        let d = reg.get(reg.id(name));
        let pm = d.physics.density as f64 * 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
        let mut a = MaterialAggregate::empty(
            d.physics.specific_heat as f64,
            d.physics.default_phase,
            r,
            pm,
        );
        a.add(kg, t);
        a.water = water_of(moist, kg);
        s.materials.insert(name.to_string(), a);
    };
    add("terra", 6000.0, 16.0, 0.15, 0.12);
    if x % 3 == 0 {
        add("agua", 900.0, 14.0, 0.0, 0.1);
    }
    add("grama", 120.0, 16.0, 0.12, 0.08);
    add("madeira", 300.0, 16.0, 0.12, 0.1);
    s.elevation_mean = 0.0;
    s.elevation_initial = 0.0;
    s
}

fn main() {
    let reg = MaterialRegistry::builtin();
    let dir = std::env::temp_dir().join(format!("evengia_streaming_{}", std::process::id()));
    let store = match RegionStore::new(&dir) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return;
        }
    };
    let mut sim = Sim::new(SimConfig {
        dim: Dim::D2,
        dt: 1.0 / 30.0,
        substeps: 2,
        ..SimConfig::default()
    });
    sim.materials = reg.table();
    sim.colliders.push(StaticCollider {
        shape: Collider::Plane {
            normal: Vec3::Y,
            offset: 0.0,
        },
        material: MaterialId::UNKNOWN,
    });
    let grid = RegionGrid::new_2d(20.0);
    let policy = LodPolicy {
        active_radius: 12.0,
        reduced_radius: 40.0,
        hysteresis: 4.0,
        reduced_every: 4,
        merge_factor: 2.0,
        unload_radius: 160.0,
        load_radius: 120.0,
        stray_check_every: 15,
        aggregate_interval_s: 1.0,
    };
    let mut man = LodManager::new(grid.clone(), policy, &reg, 99);
    man.set_store(store);
    for x in 0..40 {
        man.register_aggregated(regiao(&grid, &reg, x));
    }
    let fogo = RegionCoord::new(30, 0, 0);
    man.aggregate.ignite(fogo, 0.1);
    let terreno = FlatTerrain(0.0);
    let clima = ConstantClimate(RegionClimate {
        air_temperature: 24.0,
        humidity: 0.3,
        precipitation_mm_day: 0.0,
        wind: Vec3::ZERO,
        growth_season: 0.6,
        lightning_per_year: 0.0,
    });
    let ctx = LodContext {
        registry: &reg,
        terrain: &terreno,
        climate: &clima,
        important_bodies: &[],
        population: None,
    };
    let resumo_estado = |man: &LodManager, sim: &Sim| {
        let mut n = [0usize; 3];
        for l in man.levels().values() {
            n[l.detail() as usize] += 1;
        }
        format!(
            "ativas {:>2}, reduzidas {:>2}, agregadas {:>2} (na memória {:>2}, em disco {:>2}); \
             partículas no Sim {}",
            n[2],
            n[1],
            n[0],
            man.aggregate.regions.len(),
            man.on_disk().len(),
            sim.particles.alive_count()
        )
    };
    println!("pasta de streaming: {}", dir.display());
    println!("início: {}", resumo_estado(&man, &sim));
    // câmera indo de x = 10 até x = 850 a 4 m por passo
    let mut cam = 10.0f32;
    let mut passos = 0;
    let mut fogo_queimado_ao_salvar = None;
    while cam < 850.0 {
        sim.step();
        let rep = man.update(&mut sim, &[Vec3::new(cam, 1.0, 0.0)], &ctx);
        passos += 1;
        let mut msgs = Vec::new();
        for t in &rep.transitions {
            msgs.push(format!("{} {}→{}", t.coord.x, t.from, t.to));
        }
        for c in &rep.saved {
            msgs.push(format!("{} salva", c.x));
            if *c == fogo {
                fogo_queimado_ao_salvar = man
                    .store()
                    .and_then(|s| s.load(fogo).ok().flatten())
                    .map(|s| (s.burned_total_kg, s.burning_fraction, s.time_s));
            }
        }
        for c in &rep.loaded {
            msgs.push(format!("{} carregada", c.x));
        }
        for e in &rep.errors {
            msgs.push(format!("ERRO {e}"));
        }
        if !msgs.is_empty() {
            println!("  câmera x = {cam:>5.0} m: {}", msgs.join(", "));
        }
        if passos % 50 == 0 {
            println!("  câmera x = {cam:>5.0} m: {}", resumo_estado(&man, &sim));
        }
        cam += 4.0;
    }
    println!("fim da ida: {}", resumo_estado(&man, &sim));
    if let Some(store) = man.store() {
        let lista = store.list().unwrap_or_default();
        let bytes: u64 = lista.iter().filter_map(|&c| store.file_size(c)).sum();
        println!(
            "{} arquivos .evreg em disco, {} bytes no total (média {} bytes)",
            lista.len(),
            bytes,
            bytes / lista.len().max(1) as u64
        );
        let p = store.path_of(fogo);
        if let Ok(b) = std::fs::read(&p) {
            let versao = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            let ok = decode_region(&b).map(|s| s.coord == fogo).unwrap_or(false);
            println!(
                "{}: cabeçalho `{}`, versão {versao}, {} bytes, decodifica: {ok}",
                p.file_name().and_then(|n| n.to_str()).unwrap_or_default(),
                String::from_utf8_lossy(&b[..4]),
                b.len()
            );
        }
    }
    if let Some((q, f, t)) = fogo_queimado_ao_salvar {
        println!(
            "região do incêndio ({}) salva com {:.1} kg queimados, {:.1}% em chamas, t = {:.0} s",
            fogo.x,
            q,
            f * 100.0,
            t
        );
    }
    // o mundo avança 20 dias com a região do fogo em disco
    man.aggregate.advance(20.0 * DAY_S, &clima);
    println!(
        "mundo avançou 20 dias (t = {:.1} dias); região {} continua em disco: {}",
        man.aggregate.time_s / DAY_S,
        fogo.x,
        man.on_disk().contains(&fogo)
    );
    // câmera volta para perto do incêndio
    let alvo = 30.0 * 20.0 + 10.0 + 100.0;
    for _ in 0..5 {
        sim.step();
        let rep = man.update(&mut sim, &[Vec3::new(alvo, 1.0, 0.0)], &ctx);
        for c in &rep.loaded {
            if *c == fogo
                && let Some(s) = man.aggregate.get(fogo)
            {
                println!(
                    "região {} carregada e alcançou o tempo do mundo (t = {:.1} dias): {:.1} kg \
                     queimados, {:.1}% em chamas, biomassa {:.1} kg, cinza {:.1} kg",
                    fogo.x,
                    s.time_s / DAY_S,
                    s.burned_total_kg,
                    s.burning_fraction * 100.0,
                    s.biomass,
                    s.material_mass("cinza")
                );
            }
        }
    }
    println!(
        "nível da região {}: {}; {}",
        fogo.x,
        man.level(fogo),
        resumo_estado(&man, &sim)
    );
    let ativos: Vec<i32> = man
        .levels()
        .iter()
        .filter(|(_, l)| **l == LodLevel::Ativo)
        .map(|(c, _)| c.x)
        .collect();
    println!("regiões ativas agora: {ativos:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
