//! Humano anda (critério v1.0: "um humano importado do MPFB com músculos do OpenSim, andando por
//! controlador treinado"): confere que o corpo veio dos dois arquivos (músculos do OpenSim, altura
//! e massa do MPFB), roda com a extensão de políticas do crate `agents` e mede quanto o humano
//! andou para a frente (+X), se caiu, e o humano do MPFB em pé ao lado.

use super::{Checagem, checa, etapa};
use agents::politicas::{Inferencia, PolicyExtension};
use exemplos_verif::sessao::Sessao;
use glam::Vec3;
use std::path::Path;

const DURACAO_S: f64 = 12.0;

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
    let p0 = s.pos("humano").unwrap_or(Vec3::NAN);
    let mut t = 0.0;
    let mut y_min = f32::INFINITY;
    while t < DURACAO_S {
        s.rodar(2.0);
        t += 2.0;
        let i = s.engine.inspect_body("humano").ok();
        let com = i.as_ref().map_or(Vec3::NAN, |i| i.centro_massa);
        y_min = y_min.min(com.y);
        let mpfb = s
            .engine
            .inspect_body("humano_mpfb")
            .map(|i| i.centro_massa.y)
            .unwrap_or(f32::NAN);
        println!(
            "    t={:>4.0}s humano: x {:>6.2} m (andou {:>5.2}), centro de massa y {:.2} | humano do MPFB em pé: y {:.2} | {:.0} passos/s",
            s.tempo(),
            com.x,
            com.x - p0.x,
            com.y,
            mpfb,
            s.vazao()
        );
    }
    let p = s.pos("humano").unwrap_or(Vec3::NAN);
    let quedas = s
        .eventos("body.fell")
        .filter(|e| e.origem == "humano")
        .count();
    c.push(checa(
        p.x - p0.x > 1.0,
        format!(
            "o humano andou {:.2} m para a frente em {DURACAO_S:.0} s pelo controlador treinado ({} queda(s); centro de massa mínimo {:.2} m)",
            p.x - p0.x,
            quedas,
            y_min
        ),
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
