//! Rosto: visemas de uma frase em português com os tempos, expressões com transição suave e os
//! pesos de blendshape resultantes ao longo da fala.
//!
//! `cargo run -p bodies --example rosto`

use bodies::{Expression, FaceState, visemes_from_text};

fn main() {
    let frase = "Olá! Bem-vindo à vila, viajante. Quer pão quente?";
    let inicio = 0.5;
    let duracao = 3.2;
    let keys = visemes_from_text(frase, inicio, duracao);
    println!(
        "frase: \"{frase}\" ({} visemas, {inicio:.1} s a {:.1} s)",
        keys.len(),
        inicio + duracao
    );
    for k in &keys {
        println!(
            "  {:>5.2} s  +{:.3} s  {:<3}  peso {:.2}",
            k.time,
            k.duration,
            k.viseme.name(),
            k.weight
        );
    }

    let mut face = FaceState::new(42);
    face.set_expression(Expression::Happy, 0.8, 0.4);
    face.set_visemes(keys);
    let dt = 1.0 / 30.0;
    println!("rosto ao longo da fala (expressão feliz, transição de 0,4 s):");
    let mut t = 0.0f32;
    let mut frame = 0;
    while t < inicio + duracao + 0.6 {
        face.update(dt);
        t = face.time;
        if frame % 6 == 0 {
            let top: Vec<String> = {
                let mut v: Vec<(&String, &f32)> = face.weights().iter().collect();
                v.sort_by(|a, b| b.1.total_cmp(a.1).then(a.0.cmp(b.0)));
                v.into_iter()
                    .take(4)
                    .map(|(n, w)| format!("{n}={w:.2}"))
                    .collect()
            };
            println!(
                "  t = {:.2} s  visema {:<3}  jawOpen {:.2}  sorriso {:.2}  [{}]",
                t,
                face.viseme_at(t).name(),
                face.weight("jawOpen"),
                face.weight("mouthSmileLeft"),
                top.join(", ")
            );
        }
        if (t - 2.0).abs() < dt * 0.5 {
            face.set_expression(Expression::Surprised, 1.0, 0.3);
            println!("  t = {:.2} s  -> expressão surpresa", t);
        }
        frame += 1;
    }
    println!("expressões disponíveis:");
    for e in Expression::ALL {
        let mut f = FaceState::new(1);
        f.auto_blink = false;
        f.set_expression(e, 1.0, 0.0);
        f.update(0.0);
        println!("  {:<9} {} blendshapes", e.name(), f.weights().len());
    }
}
