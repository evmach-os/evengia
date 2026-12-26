//! Criatura na lama (Fase 2): roda a cena com a extensão de políticas do crate `agents` (a que
//! executa `politicas/criatura.onnx` no corpo com controlador `ia:`), mede quanto cada criatura
//! andou (política treinada × marcha feita à mão), se caiu, e a lama que a chuva fez.

use super::{Checagem, checa, etapa};
use agents::politicas::{Inferencia, PolicyExtension};
use exemplos_verif::medidas::{caixa, resumir};
use exemplos_verif::sessao::Sessao;
use glam::Vec3;
use std::path::Path;

const DURACAO_S: f64 = 15.0;

fn horizontal(a: Vec3, b: Vec3) -> f32 {
    glam::Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// Roteiro de verificação.
pub fn rodar(pasta: &Path) -> anyhow::Result<Vec<Checagem>> {
    let mut c = Vec::new();
    etapa("criatura: política treinada × marcha feita à mão, na chuva");
    let politicas = PolicyExtension::new().with_inference(Inferencia::Cpu, 256);
    let mut s = Sessao::abrir_com(pasta, None, vec![Box::new(politicas)])?;
    s.imprimir = false;
    let controladas = s
        .engine
        .world()
        .extension::<PolicyExtension>()
        .map(|p| p.controlled())
        .unwrap_or_default();
    println!("    políticas carregadas: {controladas:?}");
    c.push(checa(
        controladas
            .iter()
            .any(|(_, ents)| ents.iter().any(|e| e == "criatura")),
        format!("a política ONNX controla a criatura: {controladas:?}"),
    ));
    let solo = caixa([-2.5, -3.0, -3.0], [2.5, 4.0, 4.5]);
    let lama0 = resumir(s.engine.world(), Some("lama"), Some(solo)).n;
    let terra0 = resumir(s.engine.world(), Some("terra"), Some(solo));
    let p0 = s.pos("criatura").unwrap_or(Vec3::NAN);
    let m0 = s.pos("criatura_manual").unwrap_or(Vec3::NAN);
    println!(
        "    início: {} partículas; terra no canteiro {} (umidade {:.2}), lama {lama0}",
        s.engine.world().sim.particles.alive_count(),
        terra0.n,
        terra0.umidade
    );
    let mut t = 0.0;
    while t < DURACAO_S {
        s.rodar(5.0);
        t += 5.0;
        let w = s.engine.world();
        let p = s.pos("criatura").unwrap_or(Vec3::NAN);
        let m = s.pos("criatura_manual").unwrap_or(Vec3::NAN);
        let lama = resumir(w, Some("lama"), Some(solo)).n;
        let terra = resumir(w, Some("terra"), Some(solo));
        println!(
            "    t={:>4.0}s política andou {:>5.2} m (y={:.2}) | manual {:>5.2} m (y={:.2}) | terra {} (umid {:.2}) lama {} | {:.0} passos/s",
            w.sim.time,
            horizontal(p, p0),
            p.y,
            horizontal(m, m0),
            m.y,
            terra.n,
            terra.umidade,
            lama,
            s.vazao()
        );
    }
    let w = s.engine.world();
    let p = s.pos("criatura").unwrap_or(Vec3::NAN);
    let m = s.pos("criatura_manual").unwrap_or(Vec3::NAN);
    let d_pol = horizontal(p, p0);
    let d_man = horizontal(m, m0);
    let lama = resumir(w, Some("lama"), Some(solo)).n;
    let quedas = s
        .eventos("body.fell")
        .filter(|e| e.origem == "criatura")
        .count();
    c.push(checa(
        d_pol > 0.5,
        format!(
            "a criatura da política andou {d_pol:.2} m em {DURACAO_S:.0} s ({quedas} queda(s)); a da marcha feita à mão, {d_man:.2} m"
        ),
    ));
    c.push(checa(
        lama > lama0,
        format!("a chuva transformou a terra em lama: {lama0} → {lama} partículas de lama"),
    ));
    c.push(checa(
        s.n("body.step") > 0,
        format!(
            "passos dos pés no chão (eventos body.step): {}",
            s.n("body.step")
        ),
    ));
    Ok(c)
}
