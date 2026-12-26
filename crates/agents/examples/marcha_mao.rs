//! Controlador de marcha feito à mão nas cenas dos ambientes de corpo, sem IA: o ambiente no
//! modo residual com ação zero (`criatura`: a cena da lama com chuva; `humano`: o humano do MPFB
//! com músculos do OpenSim). Imprime a cada 2 s a distância, o desvio lateral, quedas e o custo
//! por passo — a linha de base que a política residual refina.
//!
//! `cargo run -p agents --release --example marcha_mao -- [criatura|humano] [segundos]
//!  [espaçamento_da_carne] [ajuda]`

use agents::AgentEnv;
use agents::envs::{CorpoEnv, CorpoEnvConfig};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let qual = args.first().map_or("criatura", String::as_str);
    let segundos: f32 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(10.0);
    let carne: f32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let mut cfg = match qual {
        "humano" => CorpoEnvConfig::humano(),
        // a criatura da Fase 2 no chão plano e firme da cena do humano (sem lama)
        "criatura_plana" => {
            let mut c = CorpoEnvConfig::criatura();
            c.cena = agents::envs::CENA_HUMANO.into();
            c.entidade = "humano".into();
            c.def_corpo = Some(world::Value::from_ron(
                r#"{"species": "Critter", "height": 0.5, "mass": 10.0, "proportions": {"legs": 4.0}, "seed": 3}"#,
            )?);
            c
        }
        _ => CorpoEnvConfig::criatura(),
    };
    if carne > 0.0 {
        cfg.espacamento_carne = Some(carne);
    }
    if let Some(a) = args.get(3).and_then(|s| s.parse::<f32>().ok()) {
        cfg.corpo.ajuda = a;
    }
    let ganhos: Vec<(String, f32)> = std::env::var("MARCHA_GANHOS")
        .unwrap_or_default()
        .split(',')
        .filter_map(|kv| {
            let mut it = kv.split('=');
            Some((
                it.next()?.trim().to_string(),
                it.next()?.trim().parse().ok()?,
            ))
        })
        .collect();
    for (k, v) in &ganhos {
        match k.as_str() {
            "vel" => cfg.corpo.residual.velocidade = *v,
            "lado" => cfg.corpo.residual.ajuda_so_lado = *v > 0.5,
            _ => {}
        }
    }
    // solo trocado: `MARCHA_SOLO=espaçamento,espessura`
    if let Ok(v) = std::env::var("MARCHA_SOLO") {
        let x: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        if x.len() == 2 {
            cfg.solo = Some((x[0], x[1]));
        }
    }
    cfg.segundos = segundos;
    let t = Instant::now();
    let mut env = CorpoEnv::new(cfg.clone())?;
    println!(
        "{qual}: mundo montado em {:.1} s; modo {}, ajuda {:.2}{}; ação {} valores (zero = marcha à mão)",
        t.elapsed().as_secs_f64(),
        cfg.corpo.modo.nome(),
        cfg.corpo.ajuda,
        if cfg.corpo.residual.ajuda_so_lado {
            " (só de lado)"
        } else {
            ""
        },
        env.action_spec().len()
    );
    let mut obs = vec![0.0; env.observation_spec().len()];
    env.reset_into(0, &mut obs);
    // ganhos da marcha à mão (`MARCHA_GANHOS=tornozelo=3,puxa=0.5,cd=0.5,cv=0.2,forca=0.6,...`)
    if let Some(g) = env.agent_mut().estado.marcha.as_mut() {
        for (k, v) in &ganhos {
            match k.as_str() {
                "tornozelo" => g.ankle_gain = *v,
                "puxa" => g.stance_pull = *v,
                "cd" => g.balance_cd = *v,
                "cv" => g.balance_cv = *v,
                "forca" => g.stance_strength = *v,
                "forca_balanco" => g.swing_strength = *v,
                "corpo" => g.body_strength = *v,
                "nivel" => g.level_gain = *v,
                "alt" => g.height_gain = *v,
                "agacha" => g.stance_knee = *v,
                "balanco" => g.duty_swing = *v,
                "amp" => g.hip_amplitude = *v,
                _ => {}
            }
        }
    }
    {
        // onde o corpo está em relação ao solo de partículas em volta
        let w = env.world();
        let com = env.agent().center_of_mass(w);
        let pe = env.agent().lowest_point(w);
        let terra = w.material_id("terra");
        let p = &w.sim.particles;
        let (mut topo, mut n) = (f32::NEG_INFINITY, 0);
        for i in p.alive() {
            let k = i as usize;
            let d = p.pos[k] - com;
            if p.material[k] == terra && d.x.abs() < 0.4 && d.z.abs() < 0.6 {
                topo = topo.max(p.pos[k].y + p.radius[k]);
                n += 1;
            }
        }
        println!(
            "  início: centro de massa ({:.2}, {:.3}, {:.2}), ponto mais baixo {:.3}; solo de terra em volta: {n} grãos, topo {:.3}",
            com.x, com.y, com.z, pe, topo
        );
    }
    if std::env::var("MARCHA_ASSENTA").is_ok() {
        let ent = env.config().entidade.clone();
        let dy = agents::envs::assentar_no_solo(env.world_mut(), &ent);
        println!("  assentar_no_solo agora: subiu {dy:.3} m");
    }
    if std::env::var("MARCHA_GEOM").is_ok()
        && let Some(g) = env.agent().estado.marcha.as_ref()
    {
        let inst = env.agent().instance();
        println!(
            "  marcha: frente {:.2}, {} pernas, freq {:.2} Hz, padrão {:?}",
            g.forward,
            g.legs.len(),
            g.frequency,
            g.pattern
        );
        for gl in &g.legs {
            let leg = &inst.legs[gl.leg];
            let nomes: Vec<String> = leg
                .joints
                .iter()
                .map(|&j| format!("{} {:?}", inst.joints[j].name, inst.joints[j].kind))
                .collect();
            println!(
                "    perna {} pé {} juntas [{}]\n      eixo {:.2} quadril {:.3} fim {:.3} L {:.3},{:.3} dirs {:.2},{:.2} dobra {}",
                gl.leg,
                inst.bones[leg.foot].name,
                nomes.join("; "),
                gl.plane_axis,
                gl.hip_anchor,
                gl.end_rest,
                gl.lengths[0],
                gl.lengths[1],
                gl.rest_dirs[0],
                gl.rest_dirs[1],
                gl.bend
            );
        }
    }
    if std::env::var("MARCHA_MUSCULOS").is_ok() {
        // ativação de ponto de equilíbrio de cada músculo na pose de repouso e na pose atual
        let w = env.world();
        let inst = env.agent().instance();
        let kin = bodies::BodyKinematics::compute(inst, &w.sim);
        let rest = vec![sim_core::Quat::IDENTITY; inst.joints.len()];
        let mut a = vec![0.0; inst.muscles.len()];
        bodies::control::equilibrium_activations(inst, &w.sim, &kin, &rest, 0.0, &mut a);
        let comp = inst.muscle_lengths(&w.sim);
        for (m, mi) in inst.muscles.iter().enumerate() {
            println!(
                "    {:14} F {:6.0} N | ótimo {:.3} folga {:.3} repouso {:.3} atual {:.3} | ativação p/ repouso {:.2}",
                mi.name,
                mi.max_force,
                mi.optimal_length,
                mi.tendon_slack,
                mi.rest_length,
                comp[m],
                a[m]
            );
        }
    }
    // ação constante opcional (`MARCHA_ACAO=u0,u1,...`, em [-1, 1]; o resto fica 0)
    let mut unit = vec![0.0; env.action_spec().len()];
    if let Ok(v) = std::env::var("MARCHA_ACAO") {
        for (u, x) in unit.iter_mut().zip(v.split(',')) {
            *u = x.trim().parse::<f32>().unwrap_or(0.0).clamp(-1.0, 1.0);
        }
    }
    let mut acao = vec![0.0; unit.len()];
    env.action_spec().from_unit(&unit, &mut acao);
    let passos = env.max_steps();
    let por_2s = std::env::var("MARCHA_INTERVALO")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
        .map_or(2.0, |x| x.max(0.02));
    let por_2s = (por_2s / env.world().sim.config.dt).round().max(1.0) as u32;
    let t = Instant::now();
    let mut caiu_em = None;
    for k in 1..=passos {
        let r = env.step_into(&acao, &mut obs);
        if r.terminated && caiu_em.is_none() {
            caiu_em = Some(env.world().sim.time);
        }
        if k % por_2s == 0 || k == passos || r.terminated {
            let w = env.world();
            println!(
                "  t {:5.1} s | andou {:+6.2} m | lateral {:+5.2} m | centro de massa a {:.3} m (pé {:+.3}) | lama {:4} | {:.0} ms/passo{}",
                w.sim.time,
                env.distance(),
                env.lateral(),
                env.agent().center_of_mass(w).y,
                env.agent().lowest_point(w),
                env.count_material("lama"),
                t.elapsed().as_secs_f64() * 1000.0 / k as f64,
                if r.terminated { " | CAIU" } else { "" }
            );
        }
        if r.terminated {
            break;
        }
    }
    println!(
        "resultado: {:+.2} m em {segundos} s{}",
        env.distance(),
        match caiu_em {
            Some(t) => format!(", caiu em {t:.1} s"),
            None => ", sem cair".into(),
        }
    );
    Ok(())
}
