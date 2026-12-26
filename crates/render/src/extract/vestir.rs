//! Aparência dos corpos: um modelo com malha e textura vestido no corpo simulado.
//!
//! O corpo continua mandando: cada osso tira a pose das próprias partículas (as mesmas do quadro interpolado) e
//! gira a junta de mesmo nome. As medidas são as do modelo, em um só tamanho: a cadeia de juntas sai do quadril e
//! cada uma nasce onde a de cima a deixou, para o corpo não repuxar nem abrir nas emendas. Só os membros esticam no
//! comprimento, para mãos e pés chegarem aonde estão. Com o corpo em repouso, os braços ficam como no clipe `parado`
//! do modelo, em que o ombro foi conferido; dali em diante seguem os ossos. Braço que o corpo não simula pende do
//! ombro. Nada volta para a simulação.

use bodies::skin::osso_equivalente;
use bodies::{BodyDef, BodyInstance};
use glam::{Mat4, Quat, Vec3};
use visual::Modelo;

use crate::hibridos::globais_dos_nos;

/// Quanto um membro do modelo pode esticar ou encolher, além da altura, antes de a aparência ser recusada.
const PROPORCAO: std::ops::RangeInclusive<f32> = 0.6..=1.6;

/// Junta seguinte de cada osso que muda de rumo e de comprimento.
const MEMBROS: [(&str, &str); 4] = [
    ("upperarm", "lowerarm"),
    ("lowerarm", "hand"),
    ("thigh", "calf"),
    ("calf", "foot"),
];

/// Junta de cima de cada junta, dos quadris para as pontas: quem vem antes já tem lugar.
const CADEIA: [(&str, &str); 17] = [
    ("pelvis", ""),
    ("spine_01", "pelvis"),
    ("spine_02", "spine_01"),
    ("neck_01", "spine_02"),
    ("head", "neck_01"),
    ("upperarm_l", "spine_02"),
    ("lowerarm_l", "upperarm_l"),
    ("hand_l", "lowerarm_l"),
    ("upperarm_r", "spine_02"),
    ("lowerarm_r", "upperarm_r"),
    ("hand_r", "lowerarm_r"),
    ("thigh_l", "pelvis"),
    ("calf_l", "thigh_l"),
    ("foot_l", "calf_l"),
    ("thigh_r", "pelvis"),
    ("calf_r", "thigh_r"),
    ("foot_r", "calf_r"),
];

/// Quanto uma articulação do corpo pode abrir, m, sem o modelo acompanhar: o solver sempre deixa uma folga.
const FOLGA: f32 = 0.05;

/// Quanto do prumo os braços sem osso no corpo buscam quando o tronco inclina, e até que ângulo, rad.
const PRUMO: f32 = 0.7;
const PRUMO_MAX: f32 = 0.7;

/// Um elo da cadeia de juntas, no repouso.
#[derive(Clone, Debug)]
struct Elo {
    osso: usize,
    /// Elo de cima.
    pai: Option<usize>,
    /// Giro e escala do modelo para o corpo em repouso.
    linear: Mat4,
    /// Lugar da junta no modelo.
    junta: Vec3,
    /// Articulação com o osso do elo de cima, no espaço do corpo.
    articulacao: Option<Vec3>,
    /// Braço que o corpo não simula: pende do ombro em vez de ir duro com o tronco.
    pende: bool,
}

/// Modelo ajustado a um corpo.
#[derive(Clone, Debug)]
pub(super) struct Vestido {
    /// Lugar da pelve do modelo no corpo em repouso.
    raiz: Vec3,
    elos: Vec<Elo>,
    /// Para cada junta do modelo, o elo e a matriz dela em repouso.
    juntas: Vec<(usize, Mat4)>,
}

/// Escala só ao longo de `eixo` (unitário), com `resto` nas outras duas direções.
fn escala_no_eixo(eixo: Vec3, no_eixo: f32, resto: f32) -> Mat4 {
    let d = no_eixo - resto;
    Mat4::from_cols(
        (Vec3::X * resto + eixo * (eixo.x * d)).extend(0.0),
        (Vec3::Y * resto + eixo * (eixo.y * d)).extend(0.0),
        (Vec3::Z * resto + eixo * (eixo.z * d)).extend(0.0),
        glam::Vec4::W,
    )
}

/// Ajusta o modelo às medidas do corpo. O erro diz o que não serve.
pub(super) fn ajustar(
    modelo: &Modelo,
    inst: &BodyInstance,
    def: &BodyDef,
) -> Result<Vestido, String> {
    if modelo.esqueletos.is_empty() {
        return Err("o modelo não tem esqueleto".into());
    }
    if let Some(n) = (modelo.nos.iter()).find(|n| n.malha.is_some() && n.esqueleto.is_none()) {
        return Err(format!("a malha '{}' não está presa ao esqueleto", n.nome));
    }
    // esqueleto sem braços nem cabeça (o de marcha do OpenSim): o que falta tem as medidas do humanoide completo
    // de mesmos parâmetros, posto na pelve dele, e segue o tronco
    let completo = (def.bone("head").is_none()).then(|| bodies::generate(&def.params, 0));
    // no corpo, o lugar da junta é a articulação com o osso de cima
    let articulacao = |d: &BodyDef, b: usize| {
        (d.joints.iter().find(|j| j.child == b)).map_or(d.bones[b].head, |j| j.anchor)
    };
    let no_def = |nome: &str| -> Option<Vec3> {
        let perna = ["pelvis", "thigh", "calf", "foot"];
        let b = match &completo {
            None => def.bone(nome),
            Some(_) if perna.iter().any(|p| nome.starts_with(p)) => osso_equivalente(def, nome),
            Some(_) => None,
        }?;
        Some(articulacao(def, b))
    };
    let (Some(coxa_l), Some(coxa_r)) = (no_def("thigh_l"), no_def("thigh_r")) else {
        return Err("o corpo não tem as duas pernas".into());
    };
    let quadril = (coxa_l + coxa_r) * 0.5;
    // para onde o corpo nasce de frente: +Z no humanoide do gerador, +X no do OpenSim
    let rumo = bodies::skin::rumo(def).ok_or("o corpo não tem as duas pernas")?;
    let no_corpo = |nome: &str| -> Option<Vec3> {
        let p = no_def(nome).or_else(|| {
            let c = completo.as_ref()?;
            let junta = |nome: &str| Some(articulacao(c, c.bone(nome)?));
            let meio = (junta("thigh_l")? + junta("thigh_r")?) * 0.5;
            Some(quadril + rumo * (junta(nome)? - meio))
        })?;
        Some(p * inst.spawn.scale)
    };
    // o importador deixa o modelo de frente para -Z
    let virar = Mat4::from_quat(rumo * Quat::from_rotation_y(std::f32::consts::PI));
    let globais: Vec<Mat4> = (globais_dos_nos(modelo, None).into_iter())
        .map(|g| virar * g)
        .collect();
    let no_modelo = |nome: &str| -> Option<Vec3> {
        let k = modelo.no(nome)?;
        Some(globais.get(k)?.w_axis.truncate())
    };
    let par = |nome: &str| -> Result<(Vec3, Vec3), String> {
        let m = no_modelo(nome).ok_or_else(|| format!("falta a junta '{nome}' no modelo"))?;
        let c = no_corpo(nome).ok_or_else(|| format!("falta o osso '{nome}' no corpo"))?;
        Ok((m, c))
    };
    // altura: da cabeça aos tornozelos, que os dois têm
    let ((cab_m, cab_c), (pe_m, pe_c)) = (par("head")?, par("foot_l")?);
    let altura = (cab_c.y - pe_c.y) / (cab_m.y - pe_m.y).max(1e-3);
    if !(altura.is_finite() && altura > 0.05) {
        return Err("a cabeça não está acima dos pés".into());
    }
    let conferir = |nome: &str, s: f32| {
        if PROPORCAO.contains(&(s / altura)) {
            Ok(())
        } else {
            Err(format!(
                "proporção fora em '{nome}': o corpo tem {:.0}% do tamanho do modelo ali",
                s / altura * 100.0
            ))
        }
    };
    // os braços do corpo nascem quase no prumo, e nesse ângulo o ombro do modelo sobe e fica quadrado
    let parado = modelo.clipes.iter().find(|c| c.nome == "parado");
    let solto = (parado.is_some() || completo.is_some()).then(|| {
        let mut pose = visual::PoseLocal::repouso(modelo);
        if let Some(c) = parado {
            visual::amostrar_clipe(c, 0.0, true, &mut pose);
        }
        globais_dos_nos(modelo, Some(&pose))
    });
    let giro_solto = |nome: &str| -> Option<Quat> {
        let k = modelo.no(nome)?;
        let parado = virar * *solto.as_ref()?.get(k)?;
        let giro = |m: &Mat4| m.to_scale_rotation_translation().1;
        Some((giro(&parado) * giro(&globais[k]).inverse()).normalize())
    };
    // rotação e escala de cada osso, antes de levar a junta ao lugar
    let mut linear: Vec<(String, Mat4)> = Vec::new();
    let tronco = Mat4::from_scale(Vec3::splat(altura));
    for nome in ["pelvis", "spine_01", "spine_02", "neck_01", "head"] {
        linear.push((nome.into(), tronco));
    }
    for lado in ["l", "r"] {
        let mut giro = Quat::IDENTITY;
        for (osso, ponta) in MEMBROS {
            if osso == "thigh" {
                giro = Quat::IDENTITY;
            }
            let (osso, ponta) = (format!("{osso}_{lado}"), format!("{ponta}_{lado}"));
            if osso.contains("arm")
                && let Some(g) = giro_solto(&osso)
            {
                let mut m = tronco;
                if completo.is_none() {
                    let ((am, ac), (bm, bc)) = (par(&osso)?, par(&ponta)?);
                    let s = ac.distance(bc) / am.distance(bm).max(1e-4);
                    conferir(&osso, s)?;
                    m = escala_no_eixo((g * (bm - am)).normalize_or(Vec3::NEG_Y), s, altura);
                }
                linear.push((osso, m * Mat4::from_quat(g)));
                if ponta.starts_with("hand") {
                    let g = giro_solto(&ponta).unwrap_or(g);
                    linear.push((ponta, tronco * Mat4::from_quat(g)));
                }
                continue;
            }
            let ((am, ac), (bm, bc)) = (par(&osso)?, par(&ponta)?);
            let (dm, dc) = (bm - am, bc - ac);
            let s = dc.length() / dm.length().max(1e-4);
            conferir(&osso, s)?;
            let eixo = dc.normalize_or(Vec3::NEG_Y);
            giro = (Quat::from_rotation_arc((giro * dm).normalize_or(Vec3::NEG_Y), eixo) * giro)
                .normalize();
            linear.push((
                osso,
                escala_no_eixo(eixo, s, altura) * Mat4::from_quat(giro),
            ));
            if ponta.starts_with("hand") {
                linear.push((ponta, tronco * Mat4::from_quat(giro)));
            }
        }
        linear.push((format!("foot_{lado}"), tronco));
    }
    let mut elos: Vec<Elo> = Vec::with_capacity(CADEIA.len());
    for (nome, de_cima) in CADEIA {
        let pai = CADEIA.iter().position(|c| c.0 == de_cima);
        let osso = (inst.bone_index(nome))
            .or_else(|| osso_equivalente(def, nome))
            .unwrap_or(inst.root);
        let articulacao = pai.and_then(|p| {
            let j = (def.joints.iter()).find(|j| j.child == osso && j.parent == elos[p].osso)?;
            Some(j.anchor * inst.spawn.scale)
        });
        elos.push(Elo {
            osso,
            pai,
            linear: (linear.iter().find(|x| x.0 == nome)).map_or(tronco, |x| x.1),
            junta: no_modelo(nome).ok_or_else(|| format!("falta a junta '{nome}' no modelo"))?,
            articulacao,
            pende: completo.is_some()
                && ["upperarm", "lowerarm", "hand"]
                    .iter()
                    .any(|b| nome.starts_with(b)),
        });
    }
    // os quadris do modelo no lugar dos quadris do corpo
    let ((em, ec), (dm, dc)) = (par("thigh_l")?, par("thigh_r")?);
    let raiz = (ec + dc) * 0.5 + tronco.transform_vector3(elos[0].junta - (em + dm) * 0.5);
    let mut juntas = Vec::new();
    for e in &modelo.esqueletos {
        for (k, &j) in e.juntas.iter().enumerate() {
            let nome = modelo.nos.get(j as usize).map_or("", |n| n.nome.as_str());
            let elo = (CADEIA.iter().position(|c| c.0 == nome))
                .ok_or_else(|| format!("a junta '{nome}' não é de um corpo humano"))?;
            let repouso = globais[j as usize] * e.inversas.get(k).copied().unwrap_or_default();
            juntas.push((elo, repouso));
        }
    }
    Ok(Vestido { raiz, elos, juntas })
}

impl Vestido {
    /// Matrizes de pele no mundo, os esqueletos do modelo em sequência.
    pub(super) fn pele(
        &self,
        inst: &BodyInstance,
        pos: impl Fn(u32) -> Vec3,
        saida: &mut Vec<Mat4>,
    ) {
        let ossos: Vec<Mat4> = (inst.bone_frames_with(pos).iter())
            .zip(&inst.bones)
            .map(|(f, b)| {
                Mat4::from_rotation_translation(
                    f.rotation,
                    f.centroid - f.rotation * b.rest_centroid,
                )
            })
            .collect();
        let mut elos: Vec<Mat4> = Vec::with_capacity(self.elos.len());
        for e in &self.elos {
            let osso = ossos[e.osso];
            let lugar = match e.pai {
                None => osso.transform_point3(self.raiz),
                Some(p) => {
                    // articulação solta de verdade (deslocada, cortada): o membro vai com o osso dele
                    let abriu = e.articulacao.map_or(Vec3::ZERO, |a| {
                        osso.transform_point3(a) - ossos[self.elos[p].osso].transform_point3(a)
                    });
                    elos[p].transform_point3(e.junta) + abriu - abriu.clamp_length_max(FOLGA)
                }
            };
            let mut giro = Mat4 {
                w_axis: glam::Vec4::W,
                ..osso
            };
            if e.pende {
                let baixo = -osso.y_axis.truncate();
                let (eixo, angulo) =
                    Quat::from_rotation_arc(baixo.normalize_or(Vec3::NEG_Y), Vec3::NEG_Y)
                        .to_axis_angle();
                giro = Mat4::from_axis_angle(eixo, (angulo * PRUMO).min(PRUMO_MAX)) * giro;
            }
            elos.push(
                Mat4::from_translation(lugar) * giro * e.linear * Mat4::from_translation(-e.junta),
            );
        }
        saida.extend(self.juntas.iter().map(|(k, m)| elos[*k] * *m));
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::path::Path;

    fn visitante() -> Modelo {
        let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/projeto");
        let pasta = raiz.join("assets/pessoas");
        let bytes = std::fs::read(pasta.join("visitante.gltf")).expect("modelo do projeto novo");
        import::modelo::importar_glb(&bytes, "visitante", Some(&pasta), Some(&raiz))
            .expect("modelo")
            .0
    }

    /// Em pé, os pés do modelo ficam nos do corpo e o tronco não é achatado nem alargado: em gente de alturas
    /// diferentes e no esqueleto do OpenSim, que não tem braços nem cabeça.
    #[test]
    fn roupa_guarda_as_proporcoes_e_alcanca_os_pes() {
        let modelo = visitante();
        let osim = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../exemplos/humano/assets/humano_corpo.osim");
        let osim = import::load_osim(&osim)
            .and_then(|m| m.to_body_def(&import::OsimOptions::default()))
            .expect("esqueleto do exemplo humano");
        let gente = [1.45, 1.72, 1.9].map(|altura| {
            let p = bodies::BodyParams {
                height: altura,
                ..bodies::BodyParams::default()
            };
            (altura, bodies::generate(&p, 7), Vec3::X)
        });
        // o do OpenSim nasce de frente para +X: a esquerda dele é -Z
        for (altura, def, esquerda) in gente.into_iter().chain([(0.0, osim, Vec3::NEG_Z)]) {
            let mut sim = sim_core::Sim::new(sim_core::SimConfig::default());
            let inst = bodies::spawn_body(
                &def,
                &mut sim,
                &materials::MaterialRegistry::builtin(),
                &sim_core::Transform::IDENTITY,
                sim_core::BodyId(1),
                &bodies::SpawnOptions::default(),
            );
            let v = ajustar(&modelo, &inst, &def).expect("serve");
            let mut m = Vec::new();
            v.pele(&inst, |i| sim.particles.pos[i as usize], &mut m);
            let nomes: Vec<&str> = (modelo.esqueletos.iter())
                .flat_map(|e| {
                    e.juntas
                        .iter()
                        .map(|&j| modelo.nos[j as usize].nome.as_str())
                })
                .collect();
            let globais = globais_dos_nos(&modelo, None);
            let lugar = |nome: &str| {
                let k = nomes.iter().position(|n| *n == nome).expect(nome);
                let presa = modelo.esqueletos[0].inversas[k].inverse();
                (m[k] * presa).w_axis.truncate()
            };
            for pe in ["foot_l", "foot_r"] {
                let b = osso_equivalente(&def, pe).expect(pe);
                let j = def.joints.iter().find(|j| j.child == b).expect(pe);
                let d = lugar(pe) - j.anchor;
                assert!(
                    d.y.abs() < 0.03 && d.length() < 0.08,
                    "{altura} m, {pe}: {d}"
                );
            }
            // de frente para o mesmo lado: a esquerda dele é a do corpo
            for j in ["upperarm_l", "hand_l", "foot_l"] {
                assert!(
                    lugar(j).dot(esquerda) > 0.05,
                    "{altura} m, {j}: {}",
                    lugar(j)
                );
            }
            let no = |nome: &str| globais[modelo.no(nome).expect(nome)].w_axis.truncate();
            let ombros = lugar("upperarm_l").distance(lugar("upperarm_r"))
                / no("upperarm_l").distance(no("upperarm_r"));
            let tronco =
                lugar("neck_01").distance(lugar("pelvis")) / no("neck_01").distance(no("pelvis"));
            assert!(
                (ombros / tronco - 1.0).abs() < 0.01,
                "{altura} m: {ombros} {tronco}"
            );
            // tronco inclinado 40 graus: o braço que o corpo não simula busca o prumo; o que ele simula vai junto
            let queda = Quat::from_rotation_x(40f32.to_radians());
            let braco = |giro: Quat| {
                let mut m = Vec::new();
                v.pele(&inst, |i| giro * sim.particles.pos[i as usize], &mut m);
                let em = |nome: &str| {
                    let k = nomes.iter().position(|n| *n == nome).expect(nome);
                    let presa = modelo.esqueletos[0].inversas[k].inverse();
                    (m[k] * presa).w_axis.truncate()
                };
                (em("hand_l") - em("upperarm_l")).normalize()
            };
            let virou = (braco(Quat::IDENTITY))
                .angle_between(braco(queda))
                .to_degrees();
            if altura == 0.0 {
                assert!(virou < 25.0, "braço duro: virou {virou} graus com o tronco");
            } else {
                assert!(
                    (virou - 40.0).abs() < 8.0,
                    "{altura} m: virou {virou} graus"
                );
            }
        }
    }
}
