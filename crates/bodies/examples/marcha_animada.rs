//! Marcha animada (locomoção assistida por animação) de um humano e de um quadrúpede.
//!
//! A locomoção *treinada por músculos* (`GaitController`, IA) está em **alpha**; esta é a
//! assistida por animação, a dos personagens jogáveis (controlador `marcha_animada` do
//! `world`): cápsula de personagem conduzindo a raiz, ciclo de marcha procedural com IK de pé
//! pelo `AnimationDriver` com peso alto, física seguindo a pose.
//!
//! O humano fica parado, anda subindo e descendo um degrau de 15 cm, vira no lugar, corre até
//! um muro (para e fica encostado), leva um empurrão leve (cambaleia), leva um empurrão forte
//! (cai como boneco físico) e levanta sozinho; depois anda de novo. O quadrúpede anda, faz uma
//! curva e trota. Imprime distância, tempos, escorregamento dos pés plantados, erro de
//! rastreamento da raiz, quedas e custo por passo, e grava prints (a malha da pele deformada
//! pelos ossos, rasterizada em software) em `target/g-corpo/prints/marcha_animada_*.png`.
//!
//! `cargo run -p bodies --release --example marcha_animada`

use bodies::{
    AnimatedLocomotion, AnimationDriver, BodyInstance, BodyKinematics, BodyParams, LocomotionState,
    MuscleDriver, SkinMesh, SkinOptions, SpawnOptions, Species, ensure_body_materials, generate,
    recommended_sim_config, skin_for_def, spawn_body,
};
use materials::MaterialRegistry;
use sim_core::{BodyId, Collider, Quat, Sim, StaticCollider, Transform, Vec3};
use std::path::PathBuf;
use std::time::Instant;

// ------------------------------------------------------------------ cena

/// Caixa estática (degrau, muro) com cor.
#[derive(Clone, Copy)]
struct Caixa {
    centro: Vec3,
    meia: Vec3,
    cor: [f32; 3],
}

struct Cena {
    sim: Sim,
    inst: BodyInstance,
    loc: AnimatedLocomotion,
    anim: AnimationDriver,
    musculos: MuscleDriver,
    pele: SkinMesh,
    caixas: Vec<Caixa>,
    /// Tempo de parede: cinemática, controlador e passo inteiro, s.
    custo_kin: f64,
    custo_ctrl: f64,
    custo_total: f64,
    passos: u64,
    /// Maior salto da diferença de velocidade tronco × cápsula num passo (sem empurrão), m/s.
    salto_max: f32,
    /// Erro da raiz (física × alvo), soma e máximo, m.
    erro_soma: f64,
    erro_n: u64,
    erro_max: f32,
    /// Escorregamento dos pés plantados: (ponta quando o pé ficou chato, maior deriva dela até
    /// sair do chão) por pé.
    plantio: Vec<Option<(Vec3, f32)>>,
    derivas: Vec<f32>,
}

impl Cena {
    fn nova(params: BodyParams, seed: u64, caixas: Vec<Caixa>) -> Self {
        let mut registry = MaterialRegistry::builtin();
        ensure_body_materials(&mut registry);
        let mut sim = Sim::new(recommended_sim_config());
        sim.materials = registry.table();
        let terra = registry.id("terra");
        let pedra = registry.id("pedra");
        sim.colliders.push(StaticCollider {
            shape: Collider::Plane {
                normal: Vec3::Y,
                offset: 0.0,
            },
            material: terra,
        });
        for c in &caixas {
            sim.colliders.push(StaticCollider {
                shape: Collider::Box {
                    center: c.centro,
                    half: c.meia,
                    rotation: Quat::IDENTITY,
                },
                material: pedra,
            });
        }
        let def = generate(&params, seed);
        let inst = spawn_body(
            &def,
            &mut sim,
            &registry,
            &Transform::from_translation(Vec3::new(0.0, 0.003, 0.0)),
            BodyId(1),
            &SpawnOptions::default(),
        );
        let pele = skin_for_def(&def, &SkinOptions::default());
        let loc = AnimatedLocomotion::new(&inst);
        let musculos = MuscleDriver::for_body(&inst);
        let n = loc.feet.len();
        Self {
            sim,
            inst,
            loc,
            anim: AnimationDriver::new(1.0),
            musculos,
            pele,
            caixas,
            custo_kin: 0.0,
            custo_ctrl: 0.0,
            custo_total: 0.0,
            passos: 0,
            salto_max: 0.0,
            erro_soma: 0.0,
            erro_n: 0,
            erro_max: 0.0,
            plantio: vec![None; n],
            derivas: Vec::new(),
        }
    }

    fn tempo(&self) -> f32 {
        self.sim.time as f32
    }

    /// Um passo: controlador + `Sim::step`; mede erro da raiz e escorregamento dos pés.
    fn passo(&mut self) {
        let tk = Instant::now();
        let kin = BodyKinematics::compute(&self.inst, &self.sim);
        let t0 = Instant::now();
        self.custo_kin += (t0 - tk).as_secs_f64();
        let dt = self.sim.config.dt;
        let ex = self
            .loc
            .update(&self.inst, &mut self.sim, &kin, &mut self.anim, dt)
            .to_vec();
        self.musculos.drive(&self.inst, &mut self.sim, &ex, dt);
        let t1 = Instant::now();
        self.sim.step();
        let t2 = Instant::now();
        for e in &self.loc.events {
            if e.starts_with("caiu") {
                println!("    [t = {:.2} s] {e}", self.sim.time);
            }
        }
        self.custo_ctrl += (t1 - t0).as_secs_f64();
        self.custo_total += (t2 - tk).as_secs_f64();
        self.passos += 1;
        // medidas (só conduzido pela cápsula, no chão)
        let ativo = matches!(self.loc.state, LocomotionState::Active) && self.loc.grounded;
        if ativo && self.loc.settle <= 0.0 {
            self.salto_max = self.salto_max.max(self.loc.diag[0]);
        }
        if ativo && let Some(alvo) = self.loc.last_root {
            let raiz = self.inst.bone_frame(&self.sim, self.inst.root);
            let e = (raiz.centroid - alvo.centroid).length();
            self.erro_soma += e as f64;
            self.erro_n += 1;
            self.erro_max = self.erro_max.max(e);
        }
        // escorregamento: com o pé chato no chão a ponta não deve andar até ele sair (o
        // calcanhar sobe na saída do apoio, a ponta fica)
        let fwd = self.loc.forward;
        for k in 0..self.loc.feet.len() {
            let f = &self.loc.feet[k];
            let lc = &self.inst.legs[f.geom.leg];
            let bone = &self.inst.bones[lc.foot];
            let fr = self.inst.bone_frame(&self.sim, lc.foot);
            let base = f.geom.end_rest - Vec3::Y * f.end_height;
            let ponta = fr.to_world(bone, base + fwd * f.toe);
            let plantado = ativo && f.swing.is_none() && self.loc.speed.abs() > 0.05;
            match (&mut self.plantio[k], plantado) {
                (Some((p0, max)), true) => {
                    let d = Vec3::new(ponta.x - p0.x, 0.0, ponta.z - p0.z).length();
                    *max = max.max(d);
                }
                (slot @ None, true) => {
                    if f.roll.abs() < 0.01 {
                        *slot = Some((ponta, 0.0));
                    }
                }
                (slot, false) => {
                    if let Some((_, max)) = slot.take() {
                        self.derivas.push(max);
                    }
                }
            }
        }
    }

    fn rodar(&mut self, s: f32) {
        let fim = self.tempo() + s;
        while self.tempo() < fim - 1e-4 {
            self.passo();
        }
    }

    fn raiz(&self) -> Vec3 {
        self.inst.bone_frame(&self.sim, self.inst.root).centroid
    }

    fn custo_ms(&self) -> (f64, f64, f64) {
        let n = self.passos.max(1) as f64;
        (
            1e3 * self.custo_kin / n,
            1e3 * self.custo_ctrl / n,
            1e3 * self.custo_total / n,
        )
    }

    fn escorregamento(&self) -> (f32, f32) {
        if self.derivas.is_empty() {
            return (0.0, 0.0);
        }
        let media = self.derivas.iter().sum::<f32>() / self.derivas.len() as f32;
        let max = self.derivas.iter().copied().fold(0.0, f32::max);
        (media, max)
    }

    fn print(&self, nome: &str, olho: Vec3, alvo: Vec3) {
        let mut img = Imagem::nova(640, 400);
        let cam = Camera::olhando(olho, alvo, img.w, img.h, 50.0);
        let com = self.inst.center_of_mass(&self.sim);
        img.fundo(&cam, &[(com, 0.3)]);
        for c in &self.caixas {
            img.caixa(&cam, c);
        }
        let frames = self
            .inst
            .bone_frames_with(|i| self.sim.particles.pos[i as usize]);
        let (mut pos, mut nrm) = (Vec::new(), Vec::new());
        self.pele.deform(&self.inst, &frames, &mut pos, &mut nrm);
        img.malha(&cam, &pos, &nrm, &self.pele.colors, &self.pele.triangles);
        let caminho = pasta_prints().join(format!("marcha_animada_{nome}.png"));
        match img.gravar(&caminho) {
            Ok(()) => println!("    print {}", caminho.display()),
            Err(e) => println!("    (print {nome} falhou: {e})"),
        }
    }
}

fn pasta_prints() -> PathBuf {
    let base = std::env::var("CARGO_TARGET_DIR").map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/g-corpo"),
        PathBuf::from,
    );
    let p = base.join("prints");
    let _ = std::fs::create_dir_all(&p);
    p
}

fn horiz(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

// ------------------------------------------------------------------ roteiro

fn humano() {
    println!("== humano (1,75 m, 72 kg, carne da pele) ==");
    let degrau = Caixa {
        centro: Vec3::new(0.0, 0.075, 4.0),
        meia: Vec3::new(1.5, 0.075, 1.0),
        cor: [0.35, 0.33, 0.3],
    };
    let muro = Caixa {
        centro: Vec3::new(0.0, 1.0, -4.3),
        meia: Vec3::new(5.0, 1.0, 0.25),
        cor: [0.45, 0.25, 0.2],
    };
    let params = BodyParams {
        species: Species::Humanoid,
        height: 1.75,
        mass: 72.0,
        ..BodyParams::default()
    };
    let mut c = Cena::nova(params, 11, vec![degrau, muro]);
    println!(
        "  {} ossos, {} músculos, {} partículas; caminhada {:.2} m/s, corrida {:.2} m/s, perna {:.2} m",
        c.inst.bones.len(),
        c.inst.muscles.len(),
        c.inst.particles.len(),
        c.loc.params.walk_speed,
        c.loc.params.run_speed,
        c.loc.leg_length
    );
    // parado
    c.rodar(1.0);
    let p0 = c.raiz();
    println!(
        "  parado 1 s: raiz em ({:.2}, {:.2}, {:.2})",
        p0.x, p0.y, p0.z
    );
    // anda 5,5 s (sobe e desce o degrau de 15 cm entre z = 3 e z = 5)
    c.loc.speed = 1.0;
    let t_ini = c.tempo();
    let mut y_max = 0.0f32;
    let mut printou = false;
    let debug = std::env::var("MARCHA_DEBUG").is_ok();
    while c.tempo() < t_ini + 5.5 {
        c.passo();
        y_max = y_max.max(c.loc.pos.y);
        if debug && c.tempo() > t_ini + 2.0 && c.tempo() < t_ini + 3.2 {
            let f = &c.loc.feet[0];
            let lc = &c.inst.legs[f.geom.leg];
            let ja = lc.joints[2];
            let fisico = c.inst.bone_frame(&c.sim, lc.foot);
            let base = f.geom.end_rest - Vec3::Y * f.end_height;
            let fwd = c.loc.forward;
            let toe = fisico.to_world(&c.inst.bones[lc.foot], base + fwd * f.toe);
            let tornozelo = c.sim.particles.pos[c.inst.joints[ja].anchor as usize];
            println!(
                "      pé0 {} roll {:+.2} alvo ({:.3}, {:.3}, {:.3}) tornozelo ({:.3}, {:.3}, {:.3}) ponta ({:.3}, {:.3}) plantado z {:.3}",
                if f.swing.is_some() {
                    "balanço"
                } else {
                    "apoio  "
                },
                f.roll,
                f.target.x,
                f.target.y,
                f.target.z,
                tornozelo.x,
                tornozelo.y,
                tornozelo.z,
                toe.y,
                toe.z,
                f.planted.z
            );
        }
        if debug && c.passos.is_multiple_of(15) {
            let r = c.raiz();
            println!(
                "    t {:.2} cápsula ({:.2}, {:.2}, {:.2}) raiz z {:.2} | dv {:.2} dx {:.3} v {:.2} quadril {:.3} | fase {:.2} pés {:?}",
                c.tempo(),
                c.loc.pos.x,
                c.loc.pos.y,
                c.loc.pos.z,
                r.z,
                c.loc.diag[0],
                c.loc.diag[1],
                c.loc.diag[2],
                c.loc.diag[3],
                c.loc.phase,
                c.loc
                    .feet
                    .iter()
                    .map(|f| (f.swing.is_some(), (f.roll * 100.0).round() / 100.0))
                    .collect::<Vec<_>>()
            );
        }
        if !printou && c.tempo() > t_ini + 2.2 {
            let r = c.raiz();
            c.print("andando", r + Vec3::new(3.4, 0.4, 0.4), r - Vec3::Y * 0.3);
            printou = true;
        }
    }
    let p1 = c.raiz();
    let andou = horiz(p1 - p0).length();
    println!(
        "  andou {andou:.2} m em 5,5 s ({:.2} m/s; pedido {:.2}), subiu o degrau (cápsula até y = {y_max:.2} m), desvio lateral {:.2} m",
        andou / 5.5,
        c.loc.params.walk_speed,
        (p1.x - p0.x).abs()
    );
    // vira no lugar 180° (para a esquerda)
    c.loc.speed = 0.0;
    c.rodar(0.6);
    let yaw0 = c.loc.yaw;
    let t_v = c.tempo();
    c.loc.turn = -1.0;
    let mut printou = false;
    let mut girou = 0.0f32;
    let mut yaw_ant = yaw0;
    while girou < std::f32::consts::PI - 0.05 && c.tempo() < t_v + 4.0 {
        c.passo();
        let d = (c.loc.yaw - yaw_ant + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        girou += d.abs();
        yaw_ant = c.loc.yaw;
        if !printou && girou > 1.4 {
            let r = c.raiz();
            c.print("virando", r + Vec3::new(2.6, 0.9, -1.6), r - Vec3::Y * 0.3);
            printou = true;
        }
    }
    c.loc.turn = 0.0;
    let t_virar = c.tempo() - t_v;
    c.rodar(0.4);
    let fr = c.loc.heading_world(&c.inst);
    println!(
        "  virou {:.0}° no lugar em {t_virar:.2} s ({:.0}°/s); frente agora ({:.2}, {:.2}); a raiz andou {:.2} m",
        girou.to_degrees(),
        girou.to_degrees() / t_virar.max(1e-3),
        fr.x,
        fr.z,
        horiz(c.raiz() - p1).length()
    );
    // corre até o muro
    let p2 = c.raiz();
    let t_c = c.tempo();
    c.loc.speed = 2.0;
    let mut bloqueado = 0.0f32;
    let mut v_max = 0.0f32;
    let mut printou = false;
    while c.tempo() < t_c + 7.0 && bloqueado < 0.6 {
        c.passo();
        v_max = v_max.max(horiz(c.loc.vel).length());
        if c.loc.blocked {
            bloqueado += c.sim.config.dt;
        }
        if !printou && c.tempo() > t_c + 2.4 {
            let r = c.raiz();
            c.print("correndo", r + Vec3::new(3.6, 0.5, -0.8), r - Vec3::Y * 0.3);
            printou = true;
        }
    }
    let p3 = c.raiz();
    println!(
        "  correu {:.2} m em {:.2} s (velocidade máxima da cápsula {v_max:.2} m/s); parou no muro: raiz em z = {:.2} (face do muro em z = {:.2}, raio da cápsula {:.2})",
        horiz(p3 - p2).length(),
        c.tempo() - t_c,
        p3.z,
        muro.centro.z + muro.meia.z,
        c.loc.params.radius
    );
    c.loc.speed = 0.0;
    c.rodar(1.2);
    let r = c.raiz();
    c.print("no_muro", r + Vec3::new(3.0, 0.6, 1.2), r - Vec3::Y * 0.3);
    println!(
        "  maior salto de velocidade do tronco num passo andando e correndo (sem empurrão): {:.2} m/s; empurrões lidos: {}",
        c.salto_max, c.loc.pushes
    );
    // empurrão leve: cambaleia, não cai
    let tronco: Vec<usize> = ["pelvis", "spine_01", "spine_02"]
        .iter()
        .filter_map(|n| c.inst.bone_index(n))
        .collect();
    let antes = c.raiz();
    let quedas0 = c.loc.falls;
    c.inst
        .apply_impulse(&mut c.sim, Vec3::X * 35.0, Some(&tronco));
    let mut desl = 0.0f32;
    let t_e = c.tempo();
    while c.tempo() < t_e + 1.5 {
        c.passo();
        desl = desl.max(horiz(c.raiz() - antes).length());
    }
    println!(
        "  empurrão leve (35 N·s de lado no tronco): deslocou até {desl:.2} m, caiu: {}",
        if c.loc.falls > quedas0 { "sim" } else { "não" }
    );
    // empurrão forte: cai e levanta
    c.rodar(0.5);
    let quedas1 = c.loc.falls;
    c.inst
        .apply_impulse(&mut c.sim, Vec3::new(-180.0, 20.0, 60.0), Some(&tronco));
    let t_q = c.tempo();
    let mut t_caiu = None;
    let mut t_levantando = None;
    let mut t_levantou = None;
    let mut prints = (false, false);
    while c.tempo() < t_q + 9.0 && t_levantou.is_none() {
        c.passo();
        let t = c.tempo() - t_q;
        if t_caiu.is_none() && c.loc.falls > quedas1 {
            t_caiu = Some(t);
        }
        match &c.loc.state {
            LocomotionState::Fallen { time, .. } if *time > 0.9 && !prints.0 => {
                let com = c.inst.center_of_mass(&c.sim);
                c.print("caido", com + Vec3::new(2.4, 1.6, 1.8), com);
                prints.0 = true;
            }
            LocomotionState::GettingUp { time, .. } => {
                if t_levantando.is_none() {
                    t_levantando = Some(t);
                }
                if *time > 0.75 && !prints.1 {
                    let com = c.inst.center_of_mass(&c.sim);
                    c.print("levantando", com + Vec3::new(2.4, 0.9, 1.6), com);
                    prints.1 = true;
                }
            }
            _ => {}
        }
        if t_levantando.is_some() && matches!(c.loc.state, LocomotionState::Active) {
            t_levantou = Some(t);
        }
    }
    println!(
        "  empurrão forte (190 N·s): caiu em {} s, começou a levantar em {} s, em pé em {} s; quedas {}",
        t_caiu.map_or("-".into(), |t| format!("{t:.2}")),
        t_levantando.map_or("-".into(), |t| format!("{t:.2}")),
        t_levantou.map_or("NÃO levantou".into(), |t| format!("{t:.2}")),
        c.loc.falls
    );
    c.rodar(0.8);
    // anda de novo (para longe do muro: vira e anda)
    let r = c.raiz();
    c.print(
        "em_pe_de_novo",
        r + Vec3::new(3.0, 0.6, 1.4),
        r - Vec3::Y * 0.3,
    );
    let p4 = c.raiz();
    c.loc.turn = 0.6;
    c.loc.speed = 1.0;
    c.rodar(3.0);
    c.loc.turn = 0.0;
    c.loc.speed = 0.0;
    c.rodar(1.0);
    println!(
        "  depois de levantar: andou {:.2} m em 3 s fazendo curva; caído agora: {}",
        horiz(c.raiz() - p4).length(),
        c.loc.is_down()
    );
    let (esc_m, esc_x) = c.escorregamento();
    let (kin, ctrl, total) = c.custo_ms();
    println!(
        "  pés plantados (ponta do pé, do pé chato até sair do chão): escorregamento médio {:.1} mm, máximo {:.1} mm ({} apoios)",
        esc_m * 1e3,
        esc_x * 1e3,
        c.derivas.len()
    );
    println!(
        "  raiz física × alvo: erro médio {:.1} mm, máximo {:.1} mm",
        1e3 * c.erro_soma / c.erro_n.max(1) as f64,
        c.erro_max * 1e3
    );
    println!(
        "  custo por passo: marcha animada {ctrl:.3} ms (+ cinemática do corpo {kin:.3} ms, que o mundo já calcula), passo inteiro {total:.2} ms ({} passos, {} subpassos × {} iterações)",
        c.passos, c.sim.config.substeps, c.sim.config.iterations
    );
}

fn quadrupede() {
    println!("== quadrúpede (0,9 m, 50 kg) ==");
    let params = BodyParams {
        species: Species::Quadruped,
        height: 0.9,
        mass: 50.0,
        ..BodyParams::default()
    };
    let mut c = Cena::nova(params, 5, Vec::new());
    println!(
        "  {} ossos, {} pernas, {} partículas; passo {:.2} m/s, trote {:.2} m/s",
        c.inst.bones.len(),
        c.loc.feet.len(),
        c.inst.particles.len(),
        c.loc.params.walk_speed,
        c.loc.params.run_speed
    );
    c.rodar(0.8);
    let p0 = c.raiz();
    c.loc.speed = 1.0;
    c.rodar(2.0);
    let r = c.raiz();
    c.print(
        "quadrupede_passo",
        r + Vec3::new(2.6, 0.5, 0.6),
        r - Vec3::Y * 0.2,
    );
    c.rodar(1.0);
    let p1 = c.raiz();
    c.loc.turn = 0.5;
    if std::env::var("MARCHA_DEBUG").is_ok() {
        let t0 = c.tempo();
        while c.tempo() < t0 + 3.0 {
            c.passo();
            if c.passos.is_multiple_of(10) {
                let r = c.raiz();
                println!(
                    "    t {:.2} {:?} empurrões {} cápsula ({:.2}, {:.2}, {:.2}) yaw {:.2} raiz ({:.2}, {:.2}, {:.2}) | dv {:.2} dx {:.3} v {:.2} quadril {:.3} | pés {:?}",
                    c.tempo(),
                    std::mem::discriminant(&c.loc.state),
                    c.loc.pushes,
                    c.loc.pos.x,
                    c.loc.pos.y,
                    c.loc.pos.z,
                    c.loc.yaw,
                    r.x,
                    r.y,
                    r.z,
                    c.loc.diag[0],
                    c.loc.diag[1],
                    c.loc.diag[2],
                    c.loc.diag[3],
                    c.loc
                        .feet
                        .iter()
                        .map(|f| f.swing.is_some())
                        .collect::<Vec<_>>()
                );
            }
        }
    } else {
        c.rodar(3.0);
    }
    c.loc.turn = 0.0;
    let p2 = c.raiz();
    c.loc.speed = 2.0;
    c.rodar(1.5);
    let r = c.raiz();
    c.print(
        "quadrupede_trote",
        r + Vec3::new(2.2, 0.6, -1.6),
        r - Vec3::Y * 0.2,
    );
    c.rodar(1.5);
    let p3 = c.raiz();
    c.loc.speed = 0.0;
    c.rodar(1.0);
    let (esc_m, esc_x) = c.escorregamento();
    let (_, ctrl, total) = c.custo_ms();
    println!(
        "  passo: {:.2} m em 3 s; curva: {:.2} m em 3 s; trote: {:.2} m em 3 s; quedas {}",
        horiz(p1 - p0).length(),
        horiz(p2 - p1).length(),
        horiz(p3 - p2).length(),
        c.loc.falls
    );
    println!(
        "  pés plantados: escorregamento médio {:.1} mm, máximo {:.1} mm; erro da raiz médio {:.1} mm; custo {ctrl:.3} ms (controlador) / {total:.2} ms (passo)",
        esc_m * 1e3,
        esc_x * 1e3,
        1e3 * c.erro_soma / c.erro_n.max(1) as f64
    );
}

fn main() {
    humano();
    quadrupede();
}

// ------------------------------------------------------------------ rasterização em software

struct Camera {
    olho: Vec3,
    f: Vec3,
    r: Vec3,
    u: Vec3,
    foco: f32,
    w: usize,
    h: usize,
}

impl Camera {
    fn olhando(olho: Vec3, alvo: Vec3, w: usize, h: usize, fov_deg: f32) -> Self {
        let f = (alvo - olho).normalize();
        let r = f.cross(Vec3::Y).normalize();
        let u = r.cross(f);
        let foco = 0.5 * h as f32 / (0.5 * fov_deg.to_radians()).tan();
        Self {
            olho,
            f,
            r,
            u,
            foco,
            w,
            h,
        }
    }

    /// Ponto na tela (x, y em pixels) e profundidade.
    fn proj(&self, p: Vec3) -> Option<Vec3> {
        let d = p - self.olho;
        let z = d.dot(self.f);
        if z < 0.05 {
            return None;
        }
        Some(Vec3::new(
            0.5 * self.w as f32 + self.foco * d.dot(self.r) / z,
            0.5 * self.h as f32 - self.foco * d.dot(self.u) / z,
            z,
        ))
    }

    fn raio(&self, px: f32, py: f32) -> Vec3 {
        (self.f + self.r * ((px - 0.5 * self.w as f32) / self.foco)
            - self.u * ((py - 0.5 * self.h as f32) / self.foco))
            .normalize()
    }
}

struct Imagem {
    w: usize,
    h: usize,
    cor: Vec<[f32; 3]>,
    z: Vec<f32>,
}

const LUZ: Vec3 = Vec3::new(0.45, 0.8, 0.4);

impl Imagem {
    fn nova(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            cor: vec![[0.0; 3]; w * h],
            z: vec![f32::INFINITY; w * h],
        }
    }

    /// Céu e chão quadriculado (1 m), com sombras redondas embaixo de `sombras` (centro, raio).
    fn fundo(&mut self, cam: &Camera, sombras: &[(Vec3, f32)]) {
        for y in 0..self.h {
            for x in 0..self.w {
                let d = cam.raio(x as f32 + 0.5, y as f32 + 0.5);
                let k = y * self.w + x;
                if d.y < -1e-4 {
                    let t = -cam.olho.y / d.y;
                    let p = cam.olho + d * t;
                    let xadrez = ((p.x.floor() + p.z.floor()) as i64).rem_euclid(2) == 0;
                    let mut c = if xadrez {
                        [0.30, 0.34, 0.26]
                    } else {
                        [0.22, 0.26, 0.19]
                    };
                    for (s, raio) in sombras {
                        let dd = Vec3::new(p.x - s.x, 0.0, p.z - s.z).length() / raio;
                        if dd < 1.0 {
                            let k = 0.45 + 0.55 * dd * dd;
                            c = [c[0] * k, c[1] * k, c[2] * k];
                        }
                    }
                    let nevoa = (t / 40.0).min(0.7);
                    for (ch, ceu) in c.iter_mut().zip([0.55, 0.62, 0.72]) {
                        *ch += (ceu - *ch) * nevoa;
                    }
                    self.cor[k] = c;
                    self.z[k] = t * d.dot(cam.f);
                } else {
                    let a = d.y.clamp(0.0, 1.0);
                    self.cor[k] = [0.55 - 0.25 * a, 0.62 - 0.2 * a, 0.72 + 0.1 * a];
                }
            }
        }
    }

    fn triangulo(&mut self, cam: &Camera, v: [Vec3; 3], c: [[f32; 3]; 3]) {
        let (Some(a), Some(b), Some(d)) = (cam.proj(v[0]), cam.proj(v[1]), cam.proj(v[2])) else {
            return;
        };
        let area = (b.x - a.x) * (d.y - a.y) - (b.y - a.y) * (d.x - a.x);
        if area.abs() < 1e-6 {
            return;
        }
        let x0 = a.x.min(b.x).min(d.x).floor().max(0.0) as usize;
        let x1 = (a.x.max(b.x).max(d.x).ceil() as usize).min(self.w.saturating_sub(1));
        let y0 = a.y.min(b.y).min(d.y).floor().max(0.0) as usize;
        let y1 = (a.y.max(b.y).max(d.y).ceil() as usize).min(self.h.saturating_sub(1));
        if x0 > x1 || y0 > y1 {
            return;
        }
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((b.x - px) * (d.y - py) - (b.y - py) * (d.x - px)) / area;
                let w1 = ((d.x - px) * (a.y - py) - (d.y - py) * (a.x - px)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                // profundidade com correção de perspectiva (interpola 1/z)
                let iz = w0 / a.z + w1 / b.z + w2 / d.z;
                let z = 1.0 / iz.max(1e-6);
                let k = y * self.w + x;
                if z < self.z[k] {
                    self.z[k] = z;
                    self.cor[k] = [
                        w0 * c[0][0] + w1 * c[1][0] + w2 * c[2][0],
                        w0 * c[0][1] + w1 * c[1][1] + w2 * c[2][1],
                        w0 * c[0][2] + w1 * c[1][2] + w2 * c[2][2],
                    ];
                }
            }
        }
    }

    fn sombreado(cor: [f32; 3], n: Vec3) -> [f32; 3] {
        let l = LUZ.normalize();
        let k = 0.32 + 0.75 * n.dot(l).max(0.0) + 0.1 * n.y.max(0.0);
        [cor[0] * k, cor[1] * k, cor[2] * k]
    }

    fn malha(
        &mut self,
        cam: &Camera,
        pos: &[Vec3],
        nrm: &[Vec3],
        cores: &[[f32; 3]],
        tris: &[[u32; 3]],
    ) {
        for t in tris {
            let (i, j, k) = (t[0] as usize, t[1] as usize, t[2] as usize);
            if i >= pos.len() || j >= pos.len() || k >= pos.len() {
                continue;
            }
            let face = (pos[j] - pos[i]).cross(pos[k] - pos[i]);
            if face.dot(pos[i] - cam.olho) > 0.0 {
                continue;
            }
            let cor = |x: usize| {
                let c = cores.get(x).copied().unwrap_or([0.6, 0.5, 0.45]);
                Self::sombreado(c, nrm.get(x).copied().unwrap_or(Vec3::Y))
            };
            self.triangulo(cam, [pos[i], pos[j], pos[k]], [cor(i), cor(j), cor(k)]);
        }
    }

    fn caixa(&mut self, cam: &Camera, c: &Caixa) {
        let h = c.meia;
        let v = |sx: f32, sy: f32, sz: f32| c.centro + Vec3::new(sx * h.x, sy * h.y, sz * h.z);
        let faces: [(Vec3, [Vec3; 4]); 6] = [
            (
                Vec3::Y,
                [
                    v(-1., 1., -1.),
                    v(-1., 1., 1.),
                    v(1., 1., 1.),
                    v(1., 1., -1.),
                ],
            ),
            (
                -Vec3::Y,
                [
                    v(-1., -1., -1.),
                    v(1., -1., -1.),
                    v(1., -1., 1.),
                    v(-1., -1., 1.),
                ],
            ),
            (
                Vec3::X,
                [
                    v(1., -1., -1.),
                    v(1., 1., -1.),
                    v(1., 1., 1.),
                    v(1., -1., 1.),
                ],
            ),
            (
                -Vec3::X,
                [
                    v(-1., -1., -1.),
                    v(-1., -1., 1.),
                    v(-1., 1., 1.),
                    v(-1., 1., -1.),
                ],
            ),
            (
                Vec3::Z,
                [
                    v(-1., -1., 1.),
                    v(1., -1., 1.),
                    v(1., 1., 1.),
                    v(-1., 1., 1.),
                ],
            ),
            (
                -Vec3::Z,
                [
                    v(-1., -1., -1.),
                    v(-1., 1., -1.),
                    v(1., 1., -1.),
                    v(1., -1., -1.),
                ],
            ),
        ];
        for (n, q) in faces {
            if n.dot(q[0] - cam.olho) > 0.0 {
                continue;
            }
            let cor = Self::sombreado(c.cor, n);
            self.triangulo(cam, [q[0], q[1], q[2]], [cor; 3]);
            self.triangulo(cam, [q[0], q[2], q[3]], [cor; 3]);
        }
    }

    fn gravar(&self, caminho: &std::path::Path) -> Result<(), String> {
        let srgb = |x: f32| (x.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8;
        let mut px = Vec::with_capacity(self.w * self.h * 3);
        for c in &self.cor {
            px.extend([srgb(c[0]), srgb(c[1]), srgb(c[2])]);
        }
        let f = std::fs::File::create(caminho).map_err(|e| e.to_string())?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), self.w as u32, self.h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().map_err(|e| e.to_string())?;
        w.write_image_data(&px).map_err(|e| e.to_string())?;
        w.finish().map_err(|e| e.to_string())
    }
}
