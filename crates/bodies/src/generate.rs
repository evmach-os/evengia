//! Gerador de corpos por parâmetros: humanoide (17 ossos, 46 músculos), quadrúpede,
//! criatura simples (2 a 4 patas) e verme segmentado. Escala com altura, idade, massa,
//! gordura, força e proporções; o `seed` dá pequenas variações individuais determinísticas.
//!
//! Proporções reconhecidas (`BodyParams::proportions`, 1 = média): `leg_length`, `arm_length`,
//! `torso_length`, `shoulder_width`, `hip_width`, `head_size`, `foot_length`, `body_length`;
//! criatura: `legs` (2 a 4); verme: `segments` (3 a 24), `thickness` (diâmetro / comprimento).
//! No verme, `height` é o comprimento total.

use crate::def::{
    BodyDef, BodyParams, BoneDef, FleshDef, FleshLayer, JointDef, JointKind, MuscleDef,
    MusclePoint, Species,
};
use glam::Vec3;
use sim_core::DetRng;
use std::collections::BTreeMap;

const G: f32 = 9.81;

/// Ativação que mantém o comprimento de repouso dos músculos gerados (com a contração máxima
/// padrão do spawn, 0,5): a fibra ótima é `fibra_repouso / (1 − 0,3 × 0,5)`.
pub const REST_ACTIVATION: f32 = 0.3;
/// Contração máxima assumida pelo gerador (igual ao padrão de `SpawnOptions::max_contraction`).
pub const REST_CONTRACTION: f32 = 0.5;

/// Genes reconhecidos por [`apply_genes`], na ordem do vetor de genes.
pub const GENE_KEYS: [&str; 12] = [
    "height",
    "mass",
    "muscle_strength",
    "fat",
    "metabolism",
    "leg_length",
    "arm_length",
    "torso_length",
    "shoulder_width",
    "hip_width",
    "head_size",
    "body_length",
];

/// Fator de força pela idade (pico entre 18 e 30 anos).
pub fn age_strength(age: f32) -> f32 {
    if age < 18.0 {
        0.3 + 0.7 * (age.max(0.0) / 18.0).powf(1.5)
    } else if age <= 30.0 {
        1.0
    } else {
        (1.0 - 0.008 * (age - 30.0)).max(0.45)
    }
}

fn finite_or(x: f32, d: f32) -> f32 {
    if x.is_finite() { x } else { d }
}

/// Prende os parâmetros em faixas viáveis (genomas mutados podem sair delas).
pub fn sanitize_params(p: &BodyParams) -> BodyParams {
    let d = BodyParams::default();
    let mut out = p.clone();
    out.height = finite_or(p.height, d.height).clamp(0.05, 5.0);
    out.mass = finite_or(p.mass, d.mass).clamp(0.05, 2000.0);
    out.age = finite_or(p.age, d.age).clamp(0.5, 120.0);
    out.muscle_strength = finite_or(p.muscle_strength, 1.0).clamp(0.05, 5.0);
    out.fat = finite_or(p.fat, 1.0).clamp(0.1, 4.0);
    out.metabolism = finite_or(p.metabolism, 1.0).clamp(0.1, 5.0);
    for (k, v) in out.proportions.iter_mut() {
        let (lo, hi, def) = match k.as_str() {
            "legs" => (2.0, 4.0, 4.0),
            "segments" => (3.0, 24.0, 8.0),
            "thickness" => (0.02, 0.3, 0.08),
            // aparência (pele do MakeHuman): gênero e etnias em 0..1
            "gender" => (0.0, 1.0, 0.5),
            "african" | "asian" | "caucasian" => (0.0, 1.0, 1.0 / 3.0),
            _ => (0.3, 3.0, 1.0),
        };
        *v = finite_or(*v, def).clamp(lo, hi);
    }
    out
}

/// Aplica um vetor de genes (cada um em [−1, 1], ver [`GENE_KEYS`]) sobre parâmetros base,
/// como multiplicadores exponenciais; o resultado já sai saneado.
pub fn apply_genes(base: &BodyParams, genes: &[f32]) -> BodyParams {
    let mut p = base.clone();
    for (k, &g) in GENE_KEYS.iter().zip(genes) {
        let g = finite_or(g, 0.0).clamp(-1.0, 1.0);
        match *k {
            "height" => p.height *= (0.15 * g).exp(),
            "mass" => p.mass *= (0.3 * g).exp(),
            "muscle_strength" => p.muscle_strength *= (0.3 * g).exp(),
            "fat" => p.fat *= (0.4 * g).exp(),
            "metabolism" => p.metabolism *= (0.3 * g).exp(),
            key => {
                let v = p.proportions.get(key).copied().unwrap_or(1.0);
                p.proportions.insert(key.to_string(), v * (0.2 * g).exp());
            }
        }
    }
    sanitize_params(&p)
}

/// Gera um corpo a partir de parâmetros já mutados pelo genoma (crate `agents`): saneia e
/// chama [`generate`].
pub fn generate_from_genome(params: &BodyParams, seed: u64) -> BodyDef {
    generate(&sanitize_params(params), seed)
}

/// Gera a definição de corpo da espécie dos parâmetros.
pub fn generate(params: &BodyParams, seed: u64) -> BodyDef {
    let p = sanitize_params(params);
    let mut rng = DetRng::new(seed ^ 0xB0D1_E5B0_D1E5_0000);
    let mut def = match p.species {
        Species::Humanoid => humanoid(&p, &mut rng),
        Species::Quadruped => quadruped(&p, &mut rng),
        Species::Critter => critter(&p, &mut rng),
        Species::Worm => worm(&p, &mut rng),
    };
    def.version = crate::BODY_FORMAT_VERSION;
    def.params = p;
    def
}

fn prop(p: &BodyParams, key: &str, default: f32) -> f32 {
    p.proportions.get(key).copied().unwrap_or(default)
}

fn vary(rng: &mut DetRng, sigma: f32) -> f32 {
    1.0 + (rng.normal() * sigma).clamp(-2.0 * sigma, 2.0 * sigma)
}

struct Builder {
    def: BodyDef,
    thickness: BTreeMap<String, f32>,
}

impl Builder {
    fn new(name: &str) -> Self {
        Self {
            def: BodyDef {
                version: crate::BODY_FORMAT_VERSION,
                name: name.into(),
                ..BodyDef::default()
            },
            thickness: BTreeMap::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bone(
        &mut self,
        name: &str,
        parent: Option<usize>,
        head: Vec3,
        tail: Vec3,
        r_bone: f32,
        r_total: f32,
        mass: f32,
    ) -> usize {
        let r_bone = r_bone.min(r_total).max(0.002);
        self.def.bones.push(BoneDef {
            name: name.into(),
            parent,
            head,
            tail,
            radius: r_bone,
            mass,
            material: "osso".into(),
        });
        self.thickness
            .insert(name.into(), (r_total - r_bone).max(0.0));
        self.def.bones.len() - 1
    }

    fn joint(&mut self, name: &str, parent: usize, child: usize, anchor: Vec3, kind: JointKind) {
        self.def.joints.push(JointDef {
            name: name.into(),
            parent,
            child,
            anchor,
            kind,
        });
    }

    fn muscle(&mut self, name: &str, pts: &[(usize, Vec3)], fmax: f32, tendon_frac: f32) {
        if pts.len() < 2 {
            return;
        }
        let rest: f32 = pts.windows(2).map(|w| (w[1].1 - w[0].1).length()).sum();
        let tendon = rest * tendon_frac.clamp(0.0, 0.8);
        let mp = |&(bone, pos): &(usize, Vec3)| MusclePoint { bone, pos };
        self.def.muscles.push(MuscleDef {
            name: name.into(),
            origin: mp(&pts[0]),
            insertion: mp(&pts[pts.len() - 1]),
            via: pts[1..pts.len() - 1].iter().map(mp).collect(),
            max_isometric_force: fmax.max(1.0),
            // a fibra ótima é maior que a de repouso: segurar a pose de repouso pede ativação
            // REST_ACTIVATION (teto de força útil) e a fibra trabalha perto do pico de f_l
            optimal_fiber_length: ((rest - tendon) / (1.0 - REST_ACTIVATION * REST_CONTRACTION))
                .max(1e-3),
            tendon_slack_length: tendon,
            pennation: 0.0,
            max_contraction_velocity: 10.0,
        });
    }

    fn finish(
        mut self,
        spacing: f32,
        stiffness: f32,
        layers: Vec<FleshLayer>,
        head: Option<usize>,
        eye: Vec3,
    ) -> BodyDef {
        self.def.flesh = Some(FleshDef {
            composite: "corpo_humano".into(),
            thickness: self.thickness,
            default_thickness: 0.0,
            spacing,
            stiffness,
            layers,
        });
        self.def.head_bone = head;
        self.def.eye_offset = eye;
        self.def
    }
}

fn layers_for(fat: f32, scale: f32) -> Vec<FleshLayer> {
    vec![
        FleshLayer {
            max_depth: 0.003 * scale,
            material: "pele".into(),
        },
        FleshLayer {
            max_depth: (0.003 + 0.010 * fat) * scale,
            material: "gordura".into(),
        },
        FleshLayer {
            max_depth: f32::INFINITY,
            material: "musculo".into(),
        },
    ]
}

fn hinge(axis: Vec3, min: f32, max: f32) -> JointKind {
    JointKind::Hinge { axis, min, max }
}

fn ball(cone: f32) -> JointKind {
    JointKind::Ball { cone }
}

/// Humanoide: 17 ossos (pelve, lombar, tórax, pescoço, cabeça, braço/antebraço/mão ×2,
/// coxa/canela/pé ×2), 16 articulações e 46 músculos (inclui rotadores do quadril e do ombro,
/// sem os quais a torção das articulações esféricas fica sem controle).
fn humanoid(p: &BodyParams, rng: &mut DetRng) -> BodyDef {
    let h = p.height;
    let hs = h / 1.75;
    let child = ((18.0 - p.age) / 18.0).clamp(0.0, 1.0);
    let head_f = prop(p, "head_size", 1.0) * (1.0 + 0.7 * child * child);
    let leg_f = prop(p, "leg_length", 1.0) * (1.0 - 0.22 * child) * vary(rng, 0.015);
    let torso_f = prop(p, "torso_length", 1.0) * vary(rng, 0.015);
    let arm_f = prop(p, "arm_length", 1.0) * (1.0 - 0.1 * child) * vary(rng, 0.015);
    let sh_f = prop(p, "shoulder_width", 1.0) * vary(rng, 0.02);
    let hip_f = prop(p, "hip_width", 1.0) * vary(rng, 0.02);
    let foot_f = prop(p, "foot_length", 1.0);
    let bmi = p.mass / (h * h);
    let girth = ((bmi / 22.9).sqrt().clamp(0.7, 1.6)
        * (1.0 + 0.12 * (p.fat - 1.0)).clamp(0.8, 1.5)
        * vary(rng, 0.02))
    .clamp(0.6, 2.0);
    let total = 0.039 + 0.491 * leg_f + 0.288 * torso_f + 0.182 * head_f;
    let k = h / total;
    let y_ank = 0.039 * k;
    let y_knee = y_ank + 0.246 * leg_f * k;
    let y_hip = y_knee + 0.245 * leg_f * k;
    let tl = 0.288 * torso_f * k;
    let hd = 0.182 * head_f * k;
    let y_lumb = y_hip + 0.25 * tl;
    let y_thor = y_hip + 0.55 * tl;
    let y_c7 = y_hip + tl;
    let y_sh = y_hip + 0.92 * tl;
    let y_skull = y_c7 + 0.3 * hd;
    let y_top = y_c7 + hd;
    let xh = 0.05 * h * hip_f;
    let xs = 0.1 * h * sh_f;
    let o = |v: f32| v * hs;
    let rt = |r: f32| r * hs * girth;
    let rb = |r: f32| r * hs;
    let m = p.mass;
    let fs = p.muscle_strength * age_strength(p.age) * (p.mass / 70.0).powf(2.0 / 3.0);

    let mut b = Builder::new("humanoide");
    let r_pel = rt(0.150);
    let pelvis = b.bone(
        "pelvis",
        None,
        Vec3::new(0.0, y_hip, 0.0),
        Vec3::new(0.0, y_lumb, 0.0),
        rb(0.095).min(r_pel - 0.01),
        r_pel,
        0.142 * m,
    );
    let r_lum = rt(0.130);
    let sp1 = b.bone(
        "spine_01",
        Some(pelvis),
        Vec3::new(0.0, y_lumb, 0.0),
        Vec3::new(0.0, y_thor, 0.0),
        rb(0.035),
        r_lum,
        0.139 * m,
    );
    let r_tho = rt(0.155);
    let sp2 = b.bone(
        "spine_02",
        Some(sp1),
        Vec3::new(0.0, y_thor, 0.0),
        Vec3::new(0.0, (y_c7 - 0.8 * r_tho).max(y_thor + o(0.02)), 0.0),
        rb(0.11).min(r_tho - 0.01),
        r_tho,
        0.216 * m,
    );
    let neck = b.bone(
        "neck_01",
        Some(sp2),
        Vec3::new(0.0, y_c7, 0.0),
        Vec3::new(0.0, y_skull, 0.0),
        rb(0.025),
        rt(0.058),
        0.012 * m,
    );
    let r_head = 0.25 * hd;
    let zc = o(0.012);
    let head_y0 = y_skull - o(0.04) + r_head;
    let head = b.bone(
        "head",
        Some(neck),
        Vec3::new(0.0, head_y0, zc),
        Vec3::new(0.0, (y_top - r_head).max(head_y0 + o(0.01)), zc),
        r_head - o(0.007),
        r_head,
        0.069 * m,
    );
    b.joint(
        "lumbar",
        pelvis,
        sp1,
        Vec3::new(0.0, y_lumb, 0.0),
        ball(0.5),
    );
    b.joint(
        "thoracic",
        sp1,
        sp2,
        Vec3::new(0.0, y_thor, 0.0),
        ball(0.45),
    );
    b.joint("neck", sp2, neck, Vec3::new(0.0, y_c7, 0.0), ball(0.7));
    b.joint("head", neck, head, Vec3::new(0.0, y_skull, 0.0), ball(0.6));

    let lua = 0.186 * arm_f * h;
    let lfa = 0.146 * arm_f * h;
    let lha = 0.108 * arm_f * h;
    let foot_len = 0.152 * h * foot_f;
    let r_f = rt(0.028).max(rb(0.02));
    let mut ua = [0usize; 2];
    let mut fa = [0usize; 2];
    let mut th = [0usize; 2];
    let mut cf = [0usize; 2];
    let mut ft = [0usize; 2];
    let mut elbow = [Vec3::ZERO; 2];
    for (i, (sfx, s)) in [("l", 1.0f32), ("r", -1.0f32)].into_iter().enumerate() {
        let sh = Vec3::new(s * xs, y_sh, 0.0);
        let d_ua = Vec3::new(s * 0.1f32.sin(), -0.1f32.cos(), 0.0);
        let el = sh + d_ua * lua;
        let d_fa = Vec3::new(s * 0.12f32.sin(), -0.12f32.cos(), 0.0);
        let wr = el + d_fa * lfa;
        let r_hand = rt(0.028);
        elbow[i] = el;
        ua[i] = b.bone(
            &format!("upperarm_{sfx}"),
            Some(sp2),
            sh,
            el,
            rb(0.013),
            rt(0.045),
            0.028 * m,
        );
        fa[i] = b.bone(
            &format!("lowerarm_{sfx}"),
            Some(ua[i]),
            el,
            wr,
            rb(0.012),
            rt(0.037),
            0.016 * m,
        );
        let hand = b.bone(
            &format!("hand_{sfx}"),
            Some(fa[i]),
            wr,
            wr + d_fa * (lha - r_hand).max(o(0.02)),
            rb(0.01),
            r_hand,
            0.006 * m,
        );
        b.joint(&format!("shoulder_{sfx}"), sp2, ua[i], sh, ball(2.7));
        b.joint(
            &format!("elbow_{sfx}"),
            ua[i],
            fa[i],
            el,
            hinge(-Vec3::X, 0.0, 2.5),
        );
        b.joint(&format!("wrist_{sfx}"), fa[i], hand, wr, JointKind::Fixed);

        let hip = Vec3::new(s * xh, y_hip, 0.0);
        let knee = Vec3::new(s * xh, y_knee, 0.0);
        let ank = Vec3::new(s * xh, y_ank, 0.0);
        th[i] = b.bone(
            &format!("thigh_{sfx}"),
            Some(pelvis),
            hip,
            knee + Vec3::Y * o(0.02),
            rb(0.016),
            rt(0.075),
            0.100 * m,
        );
        cf[i] = b.bone(
            &format!("calf_{sfx}"),
            Some(th[i]),
            knee,
            ank + Vec3::Y * o(0.04),
            rb(0.015),
            rt(0.052),
            0.0465 * m,
        );
        let heel = -0.25 * foot_len;
        let toe = 0.75 * foot_len;
        ft[i] = b.bone(
            &format!("foot_{sfx}"),
            Some(cf[i]),
            Vec3::new(s * xh, r_f, heel + r_f),
            Vec3::new(s * xh * 1.05, r_f, toe - r_f),
            rb(0.012),
            r_f,
            0.0145 * m,
        );
        b.joint(&format!("hip_{sfx}"), pelvis, th[i], hip, ball(1.9));
        b.joint(
            &format!("knee_{sfx}"),
            th[i],
            cf[i],
            knee,
            hinge(Vec3::X, -0.05, 2.4),
        );
        b.joint(
            &format!("ankle_{sfx}"),
            cf[i],
            ft[i],
            ank,
            hinge(-Vec3::X, -0.8, 0.75),
        );
    }

    // ---- músculos ----
    let mut f = |b: &mut Builder, name: &str, pts: &[(usize, Vec3)], fmax: f32, tendon: f32| {
        let v = vary(rng, 0.03);
        b.muscle(name, pts, fmax * fs * v, tendon);
    };
    let y_nm = 0.5 * (y_c7 + y_skull);
    for (i, (sfx, s)) in [("l", 1.0f32), ("r", -1.0f32)].into_iter().enumerate() {
        let v = |x: f32, y: f32, z: f32| Vec3::new(s * o(x), y, o(z));
        // tronco
        f(
            &mut b,
            &format!("rect_abd_{sfx}"),
            &[
                (pelvis, v(0.04, y_hip + o(0.03), 0.11)),
                (sp1, v(0.05, y_lumb + o(0.06), 0.115)),
                (sp2, v(0.06, y_thor + o(0.08), 0.12)),
            ],
            700.0,
            0.15,
        );
        f(
            &mut b,
            &format!("ercspn_{sfx}"),
            &[
                (pelvis, v(0.035, y_lumb - o(0.04), -0.07)),
                (sp1, v(0.035, y_lumb + o(0.07), -0.06)),
                (sp2, v(0.04, y_thor + o(0.12), -0.075)),
            ],
            2000.0,
            0.2,
        );
        f(
            &mut b,
            &format!("extobl_{sfx}"),
            &[
                (pelvis, v(0.03, y_hip + o(0.05), 0.11)),
                (sp1, v(0.09, y_lumb + o(0.05), 0.08)),
                (sp2, v(0.13, y_thor + o(0.04), 0.02)),
            ],
            900.0,
            0.15,
        );
        // pescoço
        f(
            &mut b,
            &format!("scm_{sfx}"),
            &[
                (sp2, v(0.025, y_c7 - o(0.02), 0.07)),
                (neck, v(0.035, y_nm, 0.03)),
                (head, v(0.05, y_skull + o(0.02), -0.03)),
            ],
            350.0,
            0.2,
        );
        f(
            &mut b,
            &format!("splen_{sfx}"),
            &[
                (sp2, v(0.04, y_c7 - o(0.04), -0.07)),
                (neck, v(0.025, y_nm, -0.04)),
                (head, v(0.035, y_skull + o(0.03), -0.07)),
            ],
            500.0,
            0.2,
        );
        // ombro
        let xsr = xs / hs;
        f(
            &mut b,
            &format!("delt_ant_{sfx}"),
            &[
                (sp2, v(xsr - 0.03, y_sh + o(0.03), 0.05)),
                (ua[i], v(xsr + 0.01, y_sh - o(0.12), 0.025)),
            ],
            700.0,
            0.15,
        );
        f(
            &mut b,
            &format!("delt_post_{sfx}"),
            &[
                (sp2, v(xsr - 0.04, y_sh + o(0.02), -0.07)),
                (ua[i], v(xsr + 0.01, y_sh - o(0.12), -0.025)),
            ],
            700.0,
            0.15,
        );
        f(
            &mut b,
            &format!("delt_mid_{sfx}"),
            &[
                (sp2, v(xsr + 0.02, y_sh + o(0.04), 0.0)),
                (ua[i], v(xsr + 0.035, y_sh - o(0.13), 0.0)),
            ],
            1100.0,
            0.15,
        );
        // manguito rotador: rotação externa (infraespinal) e interna (subescapular)
        f(
            &mut b,
            &format!("infrasp_{sfx}"),
            &[
                (sp2, v(xsr - 0.09, y_sh - o(0.05), -0.09)),
                (ua[i], v(xsr + 0.015, y_sh - o(0.01), -0.025)),
            ],
            700.0,
            0.15,
        );
        f(
            &mut b,
            &format!("subscap_{sfx}"),
            &[
                (sp2, v(xsr - 0.09, y_sh - o(0.05), 0.02)),
                (ua[i], v(xsr - 0.005, y_sh - o(0.015), 0.03)),
            ],
            700.0,
            0.15,
        );
        f(
            &mut b,
            &format!("lat_{sfx}"),
            &[
                (sp2, v(0.09, y_thor, -0.06)),
                (ua[i], v(xsr - 0.012, y_sh - o(0.08), 0.0)),
            ],
            900.0,
            0.2,
        );
        // cotovelo
        let el = elbow[i];
        let e = |dx: f32, dy: f32, dz: f32| el + Vec3::new(s * o(dx), o(dy), o(dz));
        f(
            &mut b,
            &format!("biceps_{sfx}"),
            &[
                (ua[i], v(xsr, y_sh - o(0.05), 0.03)),
                (fa[i], e(0.004, -0.045, 0.02)),
            ],
            900.0,
            0.25,
        );
        f(
            &mut b,
            &format!("triceps_{sfx}"),
            &[
                (ua[i], v(xsr - 0.005, y_sh - o(0.06), -0.03)),
                (fa[i], e(0.0, 0.012, -0.024)),
            ],
            1300.0,
            0.25,
        );
        // quadril
        let xhr = xh / hs;
        f(
            &mut b,
            &format!("iliopsoas_{sfx}"),
            &[
                (sp1, v(0.03, y_lumb + o(0.04), 0.02)),
                (pelvis, v(xhr - 0.01, y_hip + o(0.02), 0.06)),
                (th[i], v(xhr - 0.012, y_hip - o(0.07), 0.01)),
            ],
            1600.0,
            0.2,
        );
        f(
            &mut b,
            &format!("glut_max_{sfx}"),
            &[
                (pelvis, v(xhr - 0.05, y_hip + o(0.06), -0.10)),
                (th[i], v(xhr + 0.02, y_hip - o(0.11), -0.03)),
            ],
            2000.0,
            0.15,
        );
        f(
            &mut b,
            &format!("glut_med_{sfx}"),
            &[
                (pelvis, v(xhr + 0.06, y_hip + o(0.10), -0.01)),
                (th[i], v(xhr + 0.06, y_hip - o(0.02), 0.0)),
            ],
            2000.0,
            0.15,
        );
        // rotadores do quadril: externo (piriforme/obturadores) e interno (tensor da fáscia)
        f(
            &mut b,
            &format!("ext_rot_{sfx}"),
            &[
                (pelvis, v(0.02, y_hip, -0.07)),
                (th[i], v(xhr + 0.05, y_hip - o(0.01), -0.01)),
            ],
            1200.0,
            0.15,
        );
        f(
            &mut b,
            &format!("int_rot_{sfx}"),
            &[
                (pelvis, v(0.04, y_hip, 0.09)),
                (th[i], v(xhr + 0.05, y_hip - o(0.03), 0.01)),
            ],
            1200.0,
            0.15,
        );
        f(
            &mut b,
            &format!("adductors_{sfx}"),
            &[
                (pelvis, v(xhr - 0.065, y_hip - o(0.04), 0.04)),
                (th[i], v(xhr - 0.005, y_hip - o(0.22), -0.005)),
            ],
            1800.0,
            0.15,
        );
        // joelho
        f(
            &mut b,
            &format!("vasti_{sfx}"),
            &[
                (th[i], v(xhr, y_hip - o(0.12), 0.04)),
                (cf[i], v(xhr, y_knee + o(0.02), 0.055)),
                (cf[i], v(xhr, y_knee - o(0.07), 0.045)),
            ],
            6000.0,
            0.3,
        );
        f(
            &mut b,
            &format!("hamstrings_{sfx}"),
            &[
                (pelvis, v(xhr - 0.02, y_hip - o(0.045), -0.07)),
                (cf[i], v(xhr, y_knee - o(0.05), -0.04)),
            ],
            2500.0,
            0.3,
        );
        // tornozelo
        f(
            &mut b,
            &format!("soleus_{sfx}"),
            &[
                (cf[i], v(xhr, y_knee - o(0.08), -0.04)),
                (ft[i], v(xhr, y_ank - o(0.03), -0.055)),
            ],
            4500.0,
            0.5,
        );
        f(
            &mut b,
            &format!("tib_ant_{sfx}"),
            &[
                (cf[i], v(xhr + 0.01, y_knee - o(0.08), 0.03)),
                (ft[i], Vec3::new(s * xh, 1.6 * r_f, o(0.06))),
            ],
            2000.0,
            0.4,
        );
    }
    let eye = Vec3::new(0.0, y_skull + 0.45 * (y_top - y_skull), zc + 0.9 * r_head);
    b.finish(
        (0.04 * hs).clamp(0.012, 0.06),
        0.25,
        layers_for(p.fat, 1.0),
        Some(head),
        eye,
    )
}

/// Criatura simples: tronco horizontal, cabeça soldada e 2 a 4 patas de dois segmentos com
/// quadril e joelho em dobradiça (flexor/extensor em cada um). Com 2 patas ganha uma cauda de
/// apoio.
fn critter(p: &BodyParams, rng: &mut DetRng) -> BodyDef {
    let h = p.height;
    let legs = prop(p, "legs", 4.0).round().clamp(2.0, 4.0) as usize;
    let leg_f = prop(p, "leg_length", 1.0) * vary(rng, 0.02);
    let body_f = prop(p, "body_length", 1.0) * vary(rng, 0.02);
    let girth = (1.0 + 0.1 * (p.fat - 1.0)).clamp(0.8, 1.4);
    let r_t = 0.22 * h * girth;
    let r_th = 0.07 * h;
    let r_sh = 0.05 * h;
    let leg_len = (h - r_t - r_sh).max(0.1 * h) * leg_f;
    let l_t = 0.5 * leg_len;
    let l_s = 0.5 * leg_len;
    let y_hip = r_sh + l_s + l_t;
    let lb = 1.3 * h * body_f;
    let m = p.mass;
    let fs = p.muscle_strength * age_strength(p.age) * vary(rng, 0.02);
    let mut b = Builder::new("criatura");
    let torso = b.bone(
        "torso",
        None,
        Vec3::new(0.0, y_hip, -0.5 * lb),
        Vec3::new(0.0, y_hip, 0.5 * lb),
        0.5 * r_t,
        r_t,
        0.6 * m,
    );
    let r_head = 0.6 * r_t;
    let hc = Vec3::new(0.0, y_hip + 0.3 * r_t, 0.5 * lb + 0.8 * r_t);
    let head = b.bone(
        "head",
        Some(torso),
        hc - Vec3::Z * 0.2 * r_head,
        hc + Vec3::Z * 0.2 * r_head,
        0.7 * r_head,
        r_head,
        0.08 * m,
    );
    b.joint(
        "neck",
        torso,
        head,
        Vec3::new(0.0, y_hip + 0.2 * r_t, 0.5 * lb + 0.2 * r_t),
        JointKind::Fixed,
    );
    // patas por fora do tronco: o quadril é dobradiça (sem abdução), a base lateral vem daqui
    let x_leg = 1.3 * r_t;
    let spots: Vec<(f32, f32, &str)> = match legs {
        2 => vec![(x_leg, 0.0, "l"), (-x_leg, 0.0, "r")],
        3 => vec![
            (x_leg, 0.4 * lb, "fl"),
            (-x_leg, 0.4 * lb, "fr"),
            (0.0, -0.4 * lb, "b"),
        ],
        _ => vec![
            (x_leg, 0.4 * lb, "fl"),
            (-x_leg, 0.4 * lb, "fr"),
            (x_leg, -0.4 * lb, "bl"),
            (-x_leg, -0.4 * lb, "br"),
        ],
    };
    let leg_mass = 0.32 * m / legs as f32;
    let w = m * G / legs as f32;
    for (x, z, sfx) in spots {
        let a_h = Vec3::new(x, y_hip, z);
        let a_k = Vec3::new(x, y_hip - l_t, z);
        let thigh = b.bone(
            &format!("thigh_{sfx}"),
            Some(torso),
            a_h,
            a_k,
            0.35 * r_th,
            r_th,
            0.6 * leg_mass,
        );
        let shin = b.bone(
            &format!("shin_{sfx}"),
            Some(thigh),
            a_k,
            Vec3::new(x, r_sh, z),
            0.35 * r_sh,
            r_sh,
            0.4 * leg_mass,
        );
        b.joint(
            &format!("hip_{sfx}"),
            torso,
            thigh,
            a_h,
            hinge(Vec3::X, -0.7, 0.7),
        );
        b.joint(
            &format!("knee_{sfx}"),
            thigh,
            shin,
            a_k,
            hinge(Vec3::X, -0.2, 0.9),
        );
        let up = |v: f32| Vec3::Y * v;
        let fz = |v: f32| Vec3::Z * v;
        b.muscle(
            &format!("hip_flex_{sfx}"),
            &[
                (torso, a_h + up(0.4 * r_t) + fz(0.55 * r_t)),
                (thigh, a_h - up(0.35 * l_t) + fz(0.7 * r_th)),
            ],
            8.0 * w * fs,
            0.2,
        );
        b.muscle(
            &format!("hip_ext_{sfx}"),
            &[
                (torso, a_h + up(0.4 * r_t) - fz(0.55 * r_t)),
                (thigh, a_h - up(0.35 * l_t) - fz(0.7 * r_th)),
            ],
            10.0 * w * fs,
            0.2,
        );
        b.muscle(
            &format!("knee_ext_{sfx}"),
            &[
                (thigh, a_k + up(0.55 * l_t) + fz(0.6 * r_th)),
                (shin, a_k + up(0.05 * l_t) + fz(0.9 * r_th)),
                (shin, a_k - up(0.3 * l_s) + fz(0.7 * r_sh)),
            ],
            16.0 * w * fs,
            0.25,
        );
        b.muscle(
            &format!("knee_flex_{sfx}"),
            &[
                (thigh, a_k + up(0.5 * l_t) - fz(0.6 * r_th)),
                (shin, a_k - up(0.3 * l_s) - fz(0.7 * r_sh)),
            ],
            8.0 * w * fs,
            0.25,
        );
    }
    if legs == 2 {
        let r_tail = 0.05 * h;
        let tail = b.bone(
            "tail",
            Some(torso),
            Vec3::new(0.0, y_hip - 0.3 * r_t, -0.5 * lb),
            Vec3::new(0.0, r_tail, -0.5 * lb - 0.8 * h),
            0.4 * r_tail,
            r_tail,
            0.05 * m,
        );
        b.joint(
            "tail",
            torso,
            tail,
            Vec3::new(0.0, y_hip - 0.3 * r_t, -0.5 * lb),
            ball(0.4),
        );
    }
    let eye = hc + Vec3::new(0.0, 0.3 * r_head, 0.85 * r_head);
    b.finish(
        (0.06 * h).clamp(0.012, 0.05),
        0.35,
        layers_for(p.fat, 0.5),
        Some(head),
        eye,
    )
}

/// Quadrúpede: pelve, lombar, peito, pescoço, cabeça e cauda; quatro pernas de três segmentos
/// (quadril/ombro esférico, joelho/cotovelo e tornozelo/punho em dobradiça).
fn quadruped(p: &BodyParams, rng: &mut DetRng) -> BodyDef {
    let h = p.height;
    let leg_f = prop(p, "leg_length", 1.0) * vary(rng, 0.02);
    let body_f = prop(p, "body_length", 1.0) * vary(rng, 0.02);
    let girth = (1.0 + 0.1 * (p.fat - 1.0)).clamp(0.8, 1.4);
    let r_t = 0.2 * h * girth;
    let r_u = 0.07 * h;
    let r_l = 0.045 * h;
    let r_f = 0.035 * h;
    let leg_len = (h - r_t - r_f).max(0.1 * h) * leg_f;
    let (l_u, l_l) = (0.4 * leg_len, 0.38 * leg_len);
    let y_b = r_f + leg_len;
    let lb = 1.2 * h * body_f;
    let m = p.mass;
    let fs = p.muscle_strength * age_strength(p.age) * vary(rng, 0.02);
    let mut b = Builder::new("quadrupede");
    let pelvis = b.bone(
        "pelvis",
        None,
        Vec3::new(0.0, y_b, -0.5 * lb),
        Vec3::new(0.0, y_b, -0.17 * lb),
        0.5 * r_t,
        r_t,
        0.18 * m,
    );
    let spine = b.bone(
        "spine",
        Some(pelvis),
        Vec3::new(0.0, y_b, -0.17 * lb),
        Vec3::new(0.0, y_b, 0.17 * lb),
        0.35 * r_t,
        r_t,
        0.2 * m,
    );
    let chest = b.bone(
        "chest",
        Some(spine),
        Vec3::new(0.0, y_b, 0.17 * lb),
        Vec3::new(0.0, y_b, 0.5 * lb),
        0.55 * r_t,
        r_t * 1.05,
        0.22 * m,
    );
    let neck_base = Vec3::new(0.0, y_b + 0.3 * r_t, 0.5 * lb + 0.3 * r_t);
    let neck_top = neck_base + Vec3::new(0.0, 0.35 * h, 0.2 * h);
    let neck = b.bone(
        "neck",
        Some(chest),
        neck_base,
        neck_top,
        0.25 * r_t,
        0.5 * r_t,
        0.05 * m,
    );
    let r_head = 0.45 * r_t;
    let head = b.bone(
        "head",
        Some(neck),
        neck_top + Vec3::new(0.0, 0.05 * h, 0.05 * h),
        neck_top + Vec3::new(0.0, 0.02 * h, 0.25 * h),
        0.7 * r_head,
        r_head,
        0.05 * m,
    );
    let r_tail = 0.04 * h;
    let tail_base = Vec3::new(0.0, y_b + 0.2 * r_t, -0.5 * lb - 0.5 * r_t);
    let tail = b.bone(
        "tail",
        Some(pelvis),
        tail_base,
        tail_base + Vec3::new(0.0, -0.3 * h, -0.2 * h),
        0.4 * r_tail,
        r_tail,
        0.02 * m,
    );
    b.joint(
        "lumbar",
        pelvis,
        spine,
        Vec3::new(0.0, y_b, -0.17 * lb),
        ball(0.35),
    );
    b.joint(
        "thoracic",
        spine,
        chest,
        Vec3::new(0.0, y_b, 0.17 * lb),
        ball(0.35),
    );
    b.joint("neck", chest, neck, neck_base, ball(0.8));
    b.joint("head", neck, head, neck_top, ball(0.6));
    b.joint("tail", pelvis, tail, tail_base, ball(0.8));
    let leg_mass = 0.28 * m / 4.0;
    let w = m * G / 4.0;
    for (x, z, sfx, parent) in [
        (0.75 * r_t, 0.4 * lb, "fl", chest),
        (-0.75 * r_t, 0.4 * lb, "fr", chest),
        (0.75 * r_t, -0.4 * lb, "bl", pelvis),
        (-0.75 * r_t, -0.4 * lb, "br", pelvis),
    ] {
        let a_h = Vec3::new(x, y_b, z);
        let a_k = Vec3::new(x, y_b - l_u, z);
        let a_a = Vec3::new(x, y_b - l_u - l_l, z);
        let upper = b.bone(
            &format!("upper_{sfx}"),
            Some(parent),
            a_h,
            a_k,
            0.35 * r_u,
            r_u,
            0.55 * leg_mass,
        );
        let lower = b.bone(
            &format!("lower_{sfx}"),
            Some(upper),
            a_k,
            a_a,
            0.35 * r_l,
            r_l,
            0.3 * leg_mass,
        );
        let foot = b.bone(
            &format!("foot_{sfx}"),
            Some(lower),
            Vec3::new(x, r_f, z - 0.3 * r_f),
            Vec3::new(x, r_f, z + 0.12 * h),
            0.35 * r_f,
            r_f,
            0.15 * leg_mass,
        );
        b.joint(&format!("hip_{sfx}"), parent, upper, a_h, ball(1.0));
        b.joint(
            &format!("knee_{sfx}"),
            upper,
            lower,
            a_k,
            hinge(Vec3::X, -0.2, 2.0),
        );
        b.joint(
            &format!("ankle_{sfx}"),
            lower,
            foot,
            a_a,
            hinge(-Vec3::X, -0.9, 0.9),
        );
        let up = |v: f32| Vec3::Y * v;
        let fz = |v: f32| Vec3::Z * v;
        let side = Vec3::X * x.signum();
        let mus = |b: &mut Builder, name: &str, pts: &[(usize, Vec3)], k: f32| {
            b.muscle(&format!("{name}_{sfx}"), pts, k * w * fs, 0.25);
        };
        mus(
            &mut b,
            "hip_flex",
            &[
                (parent, a_h + up(0.4 * r_t) + fz(0.5 * r_t)),
                (upper, a_h - up(0.35 * l_u) + fz(0.7 * r_u)),
            ],
            8.0,
        );
        mus(
            &mut b,
            "hip_ext",
            &[
                (parent, a_h + up(0.4 * r_t) - fz(0.5 * r_t)),
                (upper, a_h - up(0.35 * l_u) - fz(0.7 * r_u)),
            ],
            10.0,
        );
        mus(
            &mut b,
            "hip_abd",
            &[
                (parent, a_h + up(0.5 * r_t) + side * 0.2 * r_t),
                (upper, a_h - up(0.25 * l_u) + side * 0.9 * r_u),
            ],
            6.0,
        );
        mus(
            &mut b,
            "hip_add",
            &[
                (parent, a_h - up(0.3 * r_t) - side * 0.6 * r_t),
                (upper, a_h - up(0.4 * l_u) - side * 0.8 * r_u),
            ],
            6.0,
        );
        mus(
            &mut b,
            "knee_ext",
            &[
                (upper, a_k + up(0.55 * l_u) + fz(0.6 * r_u)),
                (lower, a_k + up(0.05 * l_u) + fz(0.9 * r_u)),
                (lower, a_k - up(0.3 * l_l) + fz(0.7 * r_l)),
            ],
            10.0,
        );
        mus(
            &mut b,
            "knee_flex",
            &[
                (upper, a_k + up(0.5 * l_u) - fz(0.6 * r_u)),
                (lower, a_k - up(0.3 * l_l) - fz(0.7 * r_l)),
            ],
            8.0,
        );
        mus(
            &mut b,
            "ankle_ext",
            &[
                (lower, a_a + up(0.6 * l_l) - fz(0.7 * r_l)),
                (foot, Vec3::new(x, 1.2 * r_f, z - 0.25 * r_f)),
            ],
            8.0,
        );
        mus(
            &mut b,
            "ankle_flex",
            &[
                (lower, a_a + up(0.6 * l_l) + fz(0.7 * r_l)),
                (foot, Vec3::new(x, 1.5 * r_f, z + 0.06 * h)),
            ],
            5.0,
        );
    }
    let ws = m * G;
    for (sfx, s) in [("l", 1.0f32), ("r", -1.0f32)] {
        let lat = Vec3::X * s * 0.3 * r_t;
        b.muscle(
            &format!("epaxial_{sfx}"),
            &[
                (pelvis, Vec3::new(0.0, y_b + 0.7 * r_t, -0.35 * lb) + lat),
                (spine, Vec3::new(0.0, y_b + 0.75 * r_t, 0.0) + lat),
                (chest, Vec3::new(0.0, y_b + 0.7 * r_t, 0.35 * lb) + lat),
            ],
            4.0 * ws * fs,
            0.2,
        );
        b.muscle(
            &format!("hypaxial_{sfx}"),
            &[
                (pelvis, Vec3::new(0.0, y_b - 0.7 * r_t, -0.35 * lb) + lat),
                (spine, Vec3::new(0.0, y_b - 0.75 * r_t, 0.0) + lat),
                (chest, Vec3::new(0.0, y_b - 0.7 * r_t, 0.35 * lb) + lat),
            ],
            3.0 * ws * fs,
            0.2,
        );
    }
    b.muscle(
        "neck_ext",
        &[
            (chest, Vec3::new(0.0, y_b + 0.8 * r_t, 0.35 * lb)),
            (neck, neck_base + Vec3::new(0.0, 0.2 * h, 0.0)),
            (head, neck_top + Vec3::new(0.0, 0.08 * h, 0.0)),
        ],
        2.0 * ws * fs,
        0.2,
    );
    b.muscle(
        "neck_flex",
        &[
            (chest, Vec3::new(0.0, y_b, 0.5 * lb + 0.5 * r_t)),
            (neck, neck_base + Vec3::new(0.0, 0.15 * h, 0.12 * h)),
            (head, neck_top + Vec3::new(0.0, -0.02 * h, 0.08 * h)),
        ],
        1.2 * ws * fs,
        0.2,
    );
    let eye = neck_top + Vec3::new(0.0, 0.07 * h, 0.15 * h);
    b.finish(
        (0.05 * h).clamp(0.012, 0.06),
        0.3,
        layers_for(p.fat, 1.0),
        Some(head),
        eye,
    )
}

/// Verme: segmentos esféricos ao longo de +Z (cabeça na frente), articulações esféricas e
/// quatro músculos por articulação (dorsal, ventral, esquerdo, direito).
fn worm(p: &BodyParams, rng: &mut DetRng) -> BodyDef {
    let len = p.height * prop(p, "body_length", 1.0) * vary(rng, 0.02);
    let n = prop(p, "segments", 8.0).round().clamp(3.0, 24.0) as usize;
    let girth = (1.0 + 0.1 * (p.fat - 1.0)).clamp(0.8, 1.4);
    let r = 0.5 * len * prop(p, "thickness", 0.08) * girth;
    let s = len / n as f32;
    let m = p.mass;
    let fs = p.muscle_strength * age_strength(p.age);
    let mut b = Builder::new("verme");
    let z_of = |i: usize| 0.5 * len - s * (i as f32 + 0.5);
    let mut segs = Vec::with_capacity(n);
    for i in 0..n {
        let z = z_of(i);
        let half = (0.5 * s - r).max(0.0);
        let parent = if i == 0 { None } else { Some(i - 1) };
        let seg = b.bone(
            &format!("seg_{i:02}"),
            parent,
            Vec3::new(0.0, r, z - half),
            Vec3::new(0.0, r, z + half),
            0.4 * r,
            r,
            m / n as f32,
        );
        segs.push(seg);
    }
    let fmax = 1.5 * m * G / n as f32 * fs;
    for i in 0..n - 1 {
        let a = Vec3::new(0.0, r, 0.5 * (z_of(i) + z_of(i + 1)));
        b.joint(&format!("j_{i:02}"), segs[i], segs[i + 1], a, ball(0.5));
        for (name, off) in [
            ("dorsal", Vec3::Y),
            ("ventral", -Vec3::Y),
            ("left", Vec3::X),
            ("right", -Vec3::X),
        ] {
            let o = off * 0.7 * r + Vec3::Y * r;
            b.muscle(
                &format!("{name}_{i:02}"),
                &[
                    (segs[i], Vec3::new(o.x, o.y, z_of(i) - 0.2 * s)),
                    (segs[i + 1], Vec3::new(o.x, o.y, z_of(i + 1) + 0.2 * s)),
                ],
                fmax,
                0.1,
            );
        }
    }
    let eye = Vec3::new(0.0, 1.5 * r, z_of(0) + 0.9 * r);
    b.finish(
        (0.5 * r).clamp(0.008, 0.04),
        0.3,
        layers_for(p.fat, 0.3),
        Some(segs[0]),
        eye,
    )
}
