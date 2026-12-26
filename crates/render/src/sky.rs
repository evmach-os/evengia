//! Sol, lua e cores do céu a partir da hora do dia, do dia do ano, da latitude e do clima.
//!
//! Eixos do mundo: Y para cima, leste = +X, norte = -Z.

use crate::scene::Environment;
use glam::Vec3;

/// Estado do céu e das luzes para um quadro (cores lineares, unidades relativas de radiância).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyState {
    /// Direção unitária para o sol.
    pub sun_dir: Vec3,
    /// Radiância do sol que chega ao chão (já atenuada pela atmosfera e pelas nuvens).
    pub sun_radiance: Vec3,
    /// Elevação do sol, rad.
    pub sun_elevation: f32,
    /// Direção unitária para a lua.
    pub moon_dir: Vec3,
    /// Radiância da lua.
    pub moon_radiance: Vec3,
    /// Fração iluminada da lua, 0..1.
    pub moon_illumination: f32,
    /// Luz principal (a que projeta sombras): direção para ela.
    pub light_dir: Vec3,
    /// Radiância da luz principal.
    pub light_radiance: Vec3,
    /// Luz do sol ou da lua que o céu fechado espalha num chão plano, em vezes a direta que sobra: vem de cima, sem
    /// sombra.
    pub espalhada: f32,
    /// Cor do céu no zênite.
    pub zenith: Vec3,
    /// Cor do céu no horizonte.
    pub horizon: Vec3,
    /// Cor do horizonte que se vê (céu e névoa): com tempo fechado, a da base das nuvens.
    pub horizonte_visto: Vec3,
    /// Luz ambiente refletida pelo chão.
    pub ground: Vec3,
    /// Visibilidade das estrelas, 0..1.
    pub stars: f32,
    /// Exposição automática sugerida.
    pub exposure: f32,
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// Direção de um astro com declinação `dec` e ângulo horário `ha` (rad), vista da latitude
/// `lat` (rad).
fn direcao(lat: f32, dec: f32, ha: f32) -> Vec3 {
    let east = -dec.cos() * ha.sin();
    let north = dec.sin() * lat.cos() - dec.cos() * ha.cos() * lat.sin();
    let up = dec.sin() * lat.sin() + dec.cos() * ha.cos() * lat.cos();
    Vec3::new(east, up, -north).normalize_or(Vec3::Y)
}

/// Transmitância da atmosfera para um astro com seno da elevação `mu`.
fn transmitancia(mu: f32) -> Vec3 {
    let alt_deg = mu.clamp(-1.0, 1.0).asin().to_degrees();
    // massa de ar de Kasten-Young
    let m = if alt_deg > -3.0 {
        1.0 / (mu.max(0.0) + 0.50572 * (alt_deg + 6.07995).max(0.1).powf(-1.6364))
    } else {
        40.0
    };
    let beta = Vec3::new(0.025, 0.06, 0.14);
    Vec3::new(
        (-beta.x * m).exp(),
        (-beta.y * m).exp(),
        (-beta.z * m).exp(),
    )
}

impl SkyState {
    /// Calcula o céu do ambiente.
    pub fn compute(env: &Environment) -> Self {
        let lat = env.latitude_deg.clamp(-89.9, 89.9).to_radians();
        let dia = env.day_of_year;
        let hora = env.time_of_day.rem_euclid(24.0);
        let cover = env.cloud_cover.clamp(0.0, 1.0);
        let rain = env.rain.max(env.rain_sky).clamp(0.0, 1.0);

        // Sol: declinação pela época do ano, ângulo horário pela hora solar.
        let dec_sol =
            (-23.44f32).to_radians() * (std::f32::consts::TAU / 365.0 * (dia + 10.0)).cos();
        let ha_sol = (15.0 * (hora - 12.0)).to_radians();
        let sun_dir = direcao(lat, dec_sol, ha_sol);
        let mu = sun_dir.y;

        // Lua: fase pelo ciclo sinódico; atrasa em relação ao sol conforme a fase.
        let idade = (dia + hora / 24.0 + 8.0).rem_euclid(29.53);
        let fase = idade / 29.53 * std::f32::consts::TAU;
        let moon_illumination = (1.0 - fase.cos()) * 0.5;
        let dec_lua = -dec_sol * fase.cos() + 5.1f32.to_radians() * (fase * 0.93).sin();
        let moon_dir = direcao(lat, dec_lua, ha_sol - fase);

        // Atenuação por nuvens e chuva.
        let nublado = 1.0 - 0.72 * cover.powf(1.3) - 0.2 * rain;
        let nublado = nublado.max(0.08);

        let acima = smoothstep(-0.035, 0.04, mu);
        let sun_radiance = transmitancia(mu) * 3.2 * acima * nublado;

        let lua_acima = smoothstep(-0.03, 0.05, moon_dir.y);
        let noite = 1.0 - smoothstep(-0.15, 0.02, mu);
        let moon_radiance = Vec3::new(0.55, 0.65, 0.9)
            * 0.09
            * moon_illumination.max(0.05)
            * lua_acima
            * noite
            * nublado;

        // Cores do céu.
        let dia_f = smoothstep(-0.12, 0.28, mu);
        let crep = smoothstep(-0.22, 0.0, mu) * (1.0 - smoothstep(0.02, 0.35, mu));
        let z_dia = Vec3::new(0.07, 0.21, 0.66);
        let h_dia = Vec3::new(0.52, 0.68, 0.92);
        let z_noite = Vec3::new(0.006, 0.009, 0.024);
        let h_noite = Vec3::new(0.014, 0.019, 0.036);
        let z_crep = Vec3::new(0.10, 0.12, 0.28);
        let h_crep = Vec3::new(1.05, 0.48, 0.18);
        let mut zenith = z_noite.lerp(z_dia, dia_f);
        let mut horizon = h_noite.lerp(h_dia, dia_f);
        zenith = zenith.lerp(z_crep, crep * 0.6);
        horizon = horizon.lerp(h_crep, crep * 0.85);
        // Luar clareia um pouco o céu.
        let luar = moon_illumination * lua_acima * noite;
        zenith += Vec3::new(0.006, 0.009, 0.02) * luar;
        horizon += Vec3::new(0.008, 0.011, 0.02) * luar;
        if let Some(c) = env.sky_color {
            let c = Vec3::from_array(c);
            let l = luminance(zenith).max(1e-4) / luminance(c).max(1e-4);
            zenith = c * l.min(1.0).max(dia_f);
            horizon = zenith.lerp(horizon, 0.5);
        }
        // Nuvens e chuva: céu acinzentado e mais escuro.
        let cinza_z = Vec3::splat(luminance(zenith) * 1.15);
        let cinza_h = Vec3::splat(luminance(horizon) * 0.95);
        let enc = (cover.powf(1.5) * 0.85 + rain * 0.4).min(1.0);
        zenith = zenith.lerp(cinza_z, enc) * (1.0 - 0.45 * rain);
        horizon = horizon.lerp(cinza_h, enc) * (1.0 - 0.4 * rain);

        // tempo fechado: o horizonte toma a cor da base das nuvens, sem faixa clara entre elas e o chão. A luz
        // do lugar e a exposição continuam as de antes
        let fechado = smoothstep(0.4, 1.0, cover) * smoothstep(0.0, 0.6, rain);
        let base = (zenith * 0.7 + horizon * 0.5 + sun_radiance * 0.27) * 0.45 * (1.0 - 0.6 * rain);
        let horizonte_visto = horizon.lerp(base.min(horizon) * 1.3, 0.9 * fechado);

        let ground = Vec3::new(0.22, 0.20, 0.17)
            * (luminance(sun_radiance) * mu.max(0.0) * 0.35 + luminance(zenith) * 0.6);

        let (light_dir, light_radiance) = if luminance(sun_radiance) >= luminance(moon_radiance) {
            (sun_dir, sun_radiance)
        } else {
            (moon_dir, moon_radiance)
        };

        let stars = (1.0 - smoothstep(-0.18, -0.02, mu)) * (1.0 - cover).powf(1.5) * (1.0 - rain);

        // Exposição automática: mantém o meio-dia neutro e deixa a noite escura e azulada.
        let ambiente = luminance(zenith) * 0.6 + luminance(horizon) * 0.4;
        let chave = luminance(light_radiance) * light_dir.y.max(0.0) * 0.45 + ambiente;
        let exposure = (0.70 / chave.max(1e-4).powf(0.75)).clamp(0.35, 9.0);

        // céu fechado quase não faz sombra: a luz que chegaria direto vem espalhada, e a do chão fica a mesma
        let espalha = 0.92 * smoothstep(0.6, 0.92, cover);
        let espalhada = 0.8 * espalha / (1.0 - espalha) * light_dir.y.max(0.0);
        let light_radiance = light_radiance * (1.0 - espalha);

        Self {
            sun_dir,
            sun_radiance,
            sun_elevation: mu.clamp(-1.0, 1.0).asin(),
            moon_dir,
            moon_radiance,
            moon_illumination,
            light_dir,
            light_radiance,
            espalhada,
            zenith,
            horizon,
            horizonte_visto,
            ground,
            stars,
            exposure,
        }
    }
}
