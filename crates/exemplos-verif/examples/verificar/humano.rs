//! Humano anda (critério v1.0: "um humano importado do MPFB com músculos do OpenSim, andando por
//! controlador treinado"): confere que o corpo veio dos dois arquivos (músculos do OpenSim, altura
//! e massa do MPFB), roda com a extensão de políticas do crate `agents` e mede quanto o humano
//! andou para a frente (+X) antes de tombar, quando tombou, e o humano do MPFB em pé ao lado.

use super::{Checagem, checa, etapa};
use agents::politicas::{Inferencia, PolicyExtension};
use exemplos_verif::sessao::Sessao;
use glam::{Quat, Vec3};
use std::path::Path;

const DURACAO_S: f64 = 12.0;
/// De quanto em quanto tempo olha a postura, s.
const INTERVALO_S: f64 = 0.05;
/// Meta: andar pelo menos isto em pé, m. A política de hoje não chega (ver o README do exemplo).
const ANDAR_MIN_M: f32 = 1.0;
/// O que a política de hoje anda em pé, m (medido em 25/12/2026: 0,72 m, tombo aos 1,40 s). Bem
/// abaixo disto já não é só falta de treino.
const ANDA_HOJE_M: f32 = 0.72;

/// Centro de massa e rotação do osso da raiz (o tronco) do `humano`.
fn postura(s: &Sessao) -> (Vec3, Quat) {
    s.engine
        .inspect_body("humano")
        .ok()
        .and_then(|i| i.ossos.first().map(|o| (i.centro_massa, o.2)))
        .unwrap_or((Vec3::NAN, Quat::IDENTITY))
}

/// Roteiro de verificação.
pub fn rodar(pasta: &Path) -> anyhow::Result<Vec<Checagem>> {
    let mut c = Vec::new();
    etapa("humano do MPFB com músculos do OpenSim, controlador treinado");
    let politicas = PolicyExtension::new().with_inference(Inferencia::Cpu, 256);
    let mut s = Sessao::abrir_com(pasta, None, vec![Box::new(politicas)])?;
    s.imprimir = false;
    let info = s
        .engine
        .inspect_body("humano")
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    println!(
        "    corpo '{}' ({}): {} ossos, {} músculos [{}], {:.1} kg, {:.2} m, controle {}",
        info.nome,
        info.especie,
        info.ossos.len(),
        info.musculos.len(),
        info.musculos.join(", "),
        info.massa,
        info.altura,
        info.controle
    );
    c.push(checa(
        info.musculos.len() >= 10
            && info
                .musculos
                .iter()
                .any(|m| m.contains("glut") || m.contains("vasti")),
        format!(
            "músculos do OpenSim no corpo do MPFB: {} músculos, {:.1} kg, {:.2} m",
            info.musculos.len(),
            info.massa,
            info.altura
        ),
    ));
    let controladas = s
        .engine
        .world()
        .extension::<PolicyExtension>()
        .map(|p| p.controlled())
        .unwrap_or_default();
    c.push(checa(
        controladas
            .iter()
            .any(|(_, e)| e.iter().any(|x| x == "humano")),
        format!("a política ONNX controla o humano: {controladas:?}"),
    ));
    let (com0, tronco0) = postura(&s);
    let (mut t, mut longe) = (0.0, 0.0f32);
    let mut tombo: Option<f64> = None;
    let mut linha = 2.0;
    while t < DURACAO_S {
        s.rodar(INTERVALO_S);
        t += INTERVALO_S;
        let (com, tronco) = postura(&s);
        let andou = com.x - com0.x;
        // os mesmos limites de queda do treino (`agents::envs::CorpoEnvConfig::humano`): tronco a
        // mais de 60° da pose inicial ou centro de massa abaixo de 60% da altura inicial
        let cima = (tronco * tronco0.inverse() * Vec3::Y).y;
        if tombo.is_none() {
            if !com.is_finite() || cima < 0.5 || com.y < 0.6 * com0.y {
                println!(
                    "    t={:>5.2}s o humano tombou: andou {andou:.2} m, centro de massa y {:.2}, tronco a {:.0}° da pose inicial",
                    t,
                    com.y,
                    cima.clamp(-1.0, 1.0).acos().to_degrees()
                );
                tombo = Some(t);
            } else {
                longe = longe.max(andou);
            }
        }
        if t + 1e-6 >= linha {
            linha += 2.0;
            let mpfb = s
                .engine
                .inspect_body("humano_mpfb")
                .map(|i| i.centro_massa.y)
                .unwrap_or(f32::NAN);
            println!(
                "    t={:>4.0}s humano: x {:>6.2} m (andou {andou:>5.2}), centro de massa y {:.2} | humano do MPFB em pé: y {:.2} | {:.0} passos/s",
                s.tempo(),
                com.x,
                com.y,
                mpfb,
                s.vazao()
            );
        }
    }
    // Só vale o que ele andou em pé: depois do tombo o corpo ainda desliza e rola no chão, para a
    // frente ou para trás, e isso não é andar.
    let queda = match tombo {
        Some(quando) => format!("tomba aos {quando:.2} s"),
        None => format!("não tomba em {DURACAO_S:.0} s"),
    };
    let motivo = if longe >= ANDAR_MIN_M {
        String::new()
    } else if longe >= ANDA_HOJE_M * 0.85 {
        format!("; falta treino da política (ela já andava {ANDA_HOJE_M:.2} m, não é regressão)")
    } else {
        format!("; menos que os {ANDA_HOJE_M:.2} m desta política: procure uma regressão")
    };
    c.push(checa(
        longe >= ANDAR_MIN_M,
        format!("o humano anda {longe:.2} m em pé e {queda} (mínimo {ANDAR_MIN_M:.1} m){motivo}"),
    ));
    let mpfb = s
        .engine
        .inspect_body("humano_mpfb")
        .map(|i| i.centro_massa.y)
        .unwrap_or(0.0);
    c.push(checa(
        mpfb > 0.6,
        format!("o humano do MPFB (gerador de corpos) ficou em pé pelo equilíbrio: centro de massa a {mpfb:.2} m"),
    ));
    drop(s);

    // Músculos do OpenSim recalibrados na importação (`OsimOptions::recalibrar_musculos`): o mesmo
    // humano, agora com o controlador de postura `equilibrio`, tem que ficar em pé (antes ele
    // sentava em ~1,6 s: o caminho de repouso passava do comprimento ótimo e nenhuma ativação
    // segurava joelho e tornozelo).
    etapa("humano do OpenSim parado pelo equilíbrio (músculos recalibrados)");
    let cena = std::fs::read_to_string(pasta.join("cenas/humano.scene.ron"))?;
    let cena = cena
        .replace(
            "controlador: Some(\"ia:politicas/humano.onnx\")",
            "controlador: Some(\"equilibrio\")",
        )
        .replace(", \"recalibrar_musculos\": false", "");
    std::fs::write(pasta.join("cenas/humano_equilibrio.scene.ron"), cena)?;
    let mut s = Sessao::abrir_com(pasta, Some("cenas/humano_equilibrio.scene.ron"), Vec::new())?;
    s.imprimir = false;
    let y0 = s
        .engine
        .inspect_body("humano")
        .map(|i| i.centro_massa.y)
        .unwrap_or(f32::NAN);
    let mut y_min = f32::INFINITY;
    for _ in 0..6 {
        s.rodar(1.0);
        let y = s
            .engine
            .inspect_body("humano")
            .map(|i| i.centro_massa.y)
            .unwrap_or(f32::NAN);
        y_min = y_min.min(y);
        println!(
            "    t={:>4.0}s humano do OpenSim pelo equilíbrio: centro de massa y {y:.2} (início {y0:.2})",
            s.tempo()
        );
    }
    c.push(checa(
        y_min > 0.75 * y0,
        format!(
            "o humano do OpenSim ficou em pé pelo equilíbrio por 6 s: centro de massa mínimo {y_min:.2} m (início {y0:.2} m)"
        ),
    ));
    Ok(c)
}
