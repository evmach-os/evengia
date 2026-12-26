//! Exemplo: eras no nível agregado. Uma grade de 32 × 32 regiões de 500 m (um vale com um
//! planalto seco a leste e montanhas chuvosas ao norte e ao sul) avança 100 anos: o primeiro
//! ano com passo de 7 dias e o resto com passo de 30 dias. No começo um temporal nas cabeceiras provoca uma enchente que desce o vale e
//! enche a bacia, e um incêndio começa no planalto seco com vento soprando para oeste.
//! Imprime o avanço do fogo e da água no primeiro ano, estatísticas por década, a
//! conferência de massa e energia (fluxos externos) e o tempo gasto.
//!
//! `cargo run -p sim-lod --example eras_agregado --release`

use materials::MaterialRegistry;
use sim_core::Vec3;
use sim_lod::{
    AggregateWorld, ClimateFn, DAY_S, MaterialAggregate, PopulationGroup, RegionClimate,
    RegionCoord, RegionGrid, RegionSummary, SpeciesParams, YEAR_S, water_of,
};
use std::time::Instant;

const N: i32 = 32;
/// Pontos do eixo do vale (x) onde a profundidade da água é acompanhada, de leste a oeste.
const EIXO: [i32; 5] = [28, 22, 16, 8, 2];
const SIZE: f32 = 500.0;

/// Elevação do terreno no centro da região (m): vale no meio (z), subindo para as bordas,
/// descendo para oeste, com uma bacia fechada perto de x = 8.
fn elevacao(x: i32, z: i32) -> f64 {
    let xn = x as f64 / (N - 1) as f64;
    let zn = (z as f64 / (N - 1) as f64) * 2.0 - 1.0;
    let vale = 140.0 * zn * zn;
    let rampa = 60.0 * xn;
    let bacia = -35.0 * (-(((xn - 0.25) / 0.08).powi(2) + (zn / 0.25).powi(2))).exp();
    vale + rampa + bacia + 10.0 * (xn * 17.0).sin() * 0.3
}

fn seco(x: i32, z: i32) -> bool {
    x >= 20 && (z - N / 2).abs() <= 9
}

fn resumo(grid: &RegionGrid, reg: &MaterialRegistry, x: i32, z: i32) -> RegionSummary {
    let c = RegionCoord::new(x, 0, z);
    let mut s = RegionSummary::new(c, grid.bounds(c), grid.area());
    let area = s.area_m2;
    let t0 = 14.0;
    let mut add = |name: &str, kg_m2: f64, moist: f64| {
        let d = reg.get(reg.id(name));
        let cp = d.physics.specific_heat as f64;
        let r = 0.05f64;
        let pm = d.physics.density as f64 * 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
        let mut a = MaterialAggregate::empty(cp, d.physics.default_phase, r, pm);
        a.add(kg_m2 * area, t0);
        a.water = water_of(moist, a.mass);
        if d.physics.heat_value > 0.0 {
            a.fuel = (a.mass - a.water) * 0.8;
        }
        s.materials.insert(name.to_string(), a);
    };
    let z0 = (z - N / 2).abs();
    let floresta = if seco(x, z) {
        6.0
    } else if z0 < 12 {
        14.0
    } else {
        9.0
    };
    add("terra", 400.0, 0.25);
    add(
        "madeira",
        floresta * 0.7,
        if seco(x, z) { 0.12 } else { 0.45 },
    );
    add("folha", floresta * 0.1, if seco(x, z) { 0.10 } else { 0.5 });
    add("grama", floresta * 0.2, if seco(x, z) { 0.08 } else { 0.5 });
    if (x - 8).abs() <= 1 && z0 <= 2 {
        add("agua", 300.0, 0.0);
    }
    if x % 4 == 0 && z % 4 == 0 {
        s.population.insert(
            "cervo".to_string(),
            PopulationGroup {
                count: 6.0,
                mass_per_individual: 70.0,
                temperature: 38.0,
                specific_heat: 3500.0,
            },
        );
    }
    s.elevation_mean = elevacao(x, z);
    s.elevation_initial = s.elevation_mean;
    s.roughness = 4.0;
    s
}

fn clima(c: RegionCoord, t: f64) -> RegionClimate {
    let ano = t / YEAR_S;
    let fase = (ano.fract() * std::f64::consts::TAU) as f32;
    let elev = elevacao(c.x, c.z) as f32;
    // estações: verão em meados do ano
    let temp = 15.0 + 9.0 * (fase - std::f32::consts::FRAC_PI_2).sin() - 0.0065 * elev;
    let mut chuva = 2.6 + 1.6 * (fase + 0.6).cos();
    let mut umid = 0.62;
    if seco(c.x, c.z) {
        chuva *= 0.25;
        umid = 0.30;
    }
    if (c.z - N / 2).abs() > 10 {
        chuva *= 1.5;
    }
    // temporal nas cabeceiras (leste do vale) nos primeiros 25 dias
    let dia = t / DAY_S;
    if dia < 25.0 && c.x >= 26 && (c.z - N / 2).abs() <= 12 && !seco(c.x, c.z) {
        chuva = 180.0;
    }
    // secas de vez em quando (anos múltiplos de 13 a partir do 9º)
    let a = ano.floor() as i64;
    if a >= 9 && (a - 9) % 13 == 0 {
        chuva *= 0.5;
        umid *= 0.8;
    }
    RegionClimate {
        air_temperature: temp,
        humidity: umid,
        precipitation_mm_day: chuva.max(0.0),
        wind: Vec3::new(-6.0, 0.0, 1.0),
        growth_season: (0.5 + 0.5 * (fase - std::f32::consts::FRAC_PI_2).sin()).max(0.0),
        lightning_per_year: if seco(c.x, c.z) { 0.08 } else { 0.01 },
    }
}

struct Estado {
    biomassa: f64,
    agua: f64,
    queimando: usize,
    ja_queimadas: usize,
    inundadas: usize,
    prof_max: f64,
    eixo: [f64; 5],
    cervos: f64,
    erosao_max: f64,
    deposicao_max: f64,
}

fn estado(w: &AggregateWorld) -> Estado {
    let mut e = Estado {
        biomassa: 0.0,
        agua: 0.0,
        queimando: 0,
        ja_queimadas: 0,
        inundadas: 0,
        prof_max: 0.0,
        eixo: [0.0; 5],
        cervos: 0.0,
        erosao_max: 0.0,
        deposicao_max: 0.0,
    };
    for s in w.regions.values() {
        e.biomassa += s.biomass;
        e.agua += s.material_mass("agua");
        if s.burning_fraction > 0.0 {
            e.queimando += 1;
        }
        if s.burned_total_kg > 0.0 {
            e.ja_queimadas += 1;
        }
        if s.water_depth_m > 0.3 {
            e.inundadas += 1;
        }
        e.prof_max = e.prof_max.max(s.water_depth_m);
        if s.coord.z == N / 2
            && let Some(k) = EIXO.iter().position(|&x| x == s.coord.x)
        {
            e.eixo[k] = s.water_depth_m;
        }
        e.cervos += s.population.get("cervo").map(|g| g.count).unwrap_or(0.0);
        let dz = s.elevation_mean - s.elevation_initial;
        e.erosao_max = e.erosao_max.min(dz);
        e.deposicao_max = e.deposicao_max.max(dz);
    }
    e
}

fn main() {
    let reg = MaterialRegistry::builtin();
    let grid = RegionGrid::new_columns(SIZE);
    let mut w = AggregateWorld::new(grid.clone(), &reg);
    w.params.seed = 2024;
    w.params.species.insert(
        "cervo".to_string(),
        SpeciesParams {
            growth_per_year: 0.35,
            food_kg_per_year: 700.0,
            biomass_per_individual: 60_000.0,
            mass_per_individual: 70.0,
            specific_heat: 3500.0,
            body_temperature: 38.0,
        },
    );
    for x in 0..N {
        for z in 0..N {
            w.insert(resumo(&grid, &reg, x, z));
        }
    }
    // incêndio no planalto seco, perto da borda leste
    w.ignite(RegionCoord::new(29, 0, N / 2 + 3), 0.3);
    let clima = ClimateFn(clima);
    let l0 = w.totals();
    let vol0 = w.elevation_volume();
    let e0 = estado(&w);
    println!(
        "{} regiões de {SIZE} m; massa total {:.4e} kg, energia {:.4e} J, biomassa {:.3e} kg, \
         água livre {:.3e} kg, cervos {:.0}",
        w.regions.len(),
        l0.total_mass,
        l0.total_energy(),
        e0.biomassa,
        e0.agua,
        e0.cervos
    );
    let t_ini = Instant::now();
    println!();
    println!("primeiro ano, a cada 15 dias:");
    for k in 1..=24 {
        w.advance(15.0 * DAY_S, &clima);
        let e = estado(&w);
        println!(
            "  dia {:>3}: fogo em {:>3} regiões (já queimaram {:>3}); água no eixo do vale \
             x=28/22/16/8/2: {:.2}/{:.2}/{:.2}/{:.2}/{:.2} m, inundadas {:>3}, água livre {:.3e} kg",
            k * 15,
            e.queimando,
            e.ja_queimadas,
            e.eixo[0],
            e.eixo[1],
            e.eixo[2],
            e.eixo[3],
            e.eixo[4],
            e.inundadas,
            e.agua
        );
    }
    // depois do primeiro ano, passo de 30 dias (o modelo é estável com passo grande)
    w.params.max_substep_s = 30.0 * DAY_S;
    println!();
    println!("por década (passo interno de 30 dias):");
    let mut ano = (w.time_s / YEAR_S).round() as i64;
    for dec in 1..=10 {
        let t = Instant::now();
        while ano < dec * 10 {
            w.advance(YEAR_S, &clima);
            ano += 1;
        }
        let e = estado(&w);
        let l = w.totals();
        let f = &w.fluxes;
        let erro_m = (l.total_mass - (l0.total_mass + f.mass_net())) / l0.total_mass;
        let erro_e = (l.total_energy() - (l0.total_energy() + f.energy_net_j)) / l0.total_energy();
        println!(
            "  ano {:>3}: biomassa {:.3e} kg, fogo em {:>3} (já queimaram {:>3}, raios {:>3}, \
             saltos {:>4}), inundadas {:>3} (prof. máx {:>5.2} m), cervos {:>6.0}, erosão \
             {:>6.2} m / deposição {:>5.2} m, erro de massa {:+.1e}, de energia {:+.1e} ({:.0} ms)",
            ano,
            e.biomassa,
            e.queimando,
            e.ja_queimadas,
            f.lightning_fires,
            f.spread_fires,
            e.inundadas,
            e.prof_max,
            e.cervos,
            e.erosao_max,
            e.deposicao_max,
            erro_m,
            erro_e,
            t.elapsed().as_secs_f64() * 1000.0
        );
    }
    let f = &w.fluxes;
    let l = w.totals();
    println!();
    println!(
        "fluxos em 100 anos: chuva {:.3e} kg, evaporação {:.3e} kg, crescimento {:.3e} kg, \
         queimado para o ar {:.3e} kg, respiração {:.3e} kg, saída pelos rios {:.3e} kg, água \
         escoada entre regiões {:.3e} kg, sedimento movido {:.3e} m³",
        f.precipitation_kg,
        f.evaporated_kg,
        f.biomass_growth_kg,
        f.combustion_to_air_kg,
        f.respiration_kg,
        f.outflow_kg,
        f.water_flow_kg,
        f.sediment_m3
    );
    println!(
        "massa: inicial {:.6e} + fluxos {:+.6e} = {:.6e}; medida {:.6e} (erro relativo {:.1e})",
        l0.total_mass,
        f.mass_net(),
        l0.total_mass + f.mass_net(),
        l.total_mass,
        ((l.total_mass - l0.total_mass - f.mass_net()) / l0.total_mass).abs()
    );
    println!(
        "energia: inicial {:.6e} + fluxos {:+.6e} = {:.6e}; medida {:.6e} (erro relativo {:.1e})",
        l0.total_energy(),
        f.energy_net_j,
        l0.total_energy() + f.energy_net_j,
        l.total_energy(),
        ((l.total_energy() - l0.total_energy() - f.energy_net_j) / l0.total_energy()).abs()
    );
    println!(
        "volume de terreno: {:.6e} → {:.6e} m³ (erosão e deposição só redistribuem)",
        vol0,
        w.elevation_volume()
    );
    println!(
        "100 anos ({} passos internos × {} regiões) em {:.2} s",
        w.steps,
        w.regions.len(),
        t_ini.elapsed().as_secs_f64()
    );
}
