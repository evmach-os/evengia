//! Toca no dispositivo de saída real por 3 s: música de exploração, uma fala, passos, fogo,
//! vento, impactos e um som de interface. Sem dispositivo (ou se ele falhar ao abrir), informa
//! o motivo e sai com sucesso — o motor cai para o backend nulo e nunca entra em pânico.
//!
//! ```text
//! cargo run -p audio --example ao_vivo
//! ```

use audio::{
    AudioEngine, AudioEvent, BackendAtivo, Canal, CategoriaMaterial, ConfigAudio, EstadoMusica,
    FonteId, Listener, OrigemVento,
};
use glam::Vec3;
use std::path::Path;
use std::time::{Duration, Instant};

fn main() {
    if let Err(e) = executar() {
        eprintln!("erro: {e}");
        std::process::exit(1);
    }
}

fn executar() -> Result<(), audio::AudioError> {
    let t_abrir = Instant::now();
    let mut motor = AudioEngine::novo(ConfigAudio::default());
    let abrir_s = t_abrir.elapsed().as_secs_f32();
    match motor.backend() {
        BackendAtivo::Cpal {
            dispositivo,
            taxa,
            canais,
            formato,
        } => println!(
            "Tocando em \"{dispositivo}\" ({taxa} Hz, {canais} canais, {formato}); aberto em {abrir_s:.2} s"
        ),
        BackendAtivo::Nulo { motivo } => {
            println!("Sem dispositivo de áudio utilizável: {motivo}");
            println!("O motor seguiu com o backend nulo; nada a tocar. Saindo com sucesso.");
            return Ok(());
        }
        BackendAtivo::Offline { .. } => {
            println!("Backend offline inesperado; nada a tocar.");
            return Ok(());
        }
    }

    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/audio");
    let regras = assets.join("musica.rules.ron");
    let tem_amostras = regras.exists();
    motor.definir_ouvinte(Listener::default())?;
    motor.definir_volume(Canal::Musica, 0.6);
    if tem_amostras {
        let t_carga = Instant::now();
        motor.musica().carregar_regras(&regras)?;
        println!(
            "Músicas carregadas e reamostradas para {} Hz em {:.2} s",
            motor.taxa(),
            t_carga.elapsed().as_secs_f32()
        );
        motor.musica().set_state(EstadoMusica::Exploracao)?;
        motor.registrar_som_interface_arquivo(
            "confirmar",
            assets.join("interface/ui_confirmar.wav"),
        )?;
        motor
            .vozes()
            .play_line("ola", assets.join("falas/ola_viajante.wav").as_path(), 0.0)?;
    } else {
        println!(
            "(sem amostras em {}: só sons procedurais; rode `gerar_amostras` para ouvir música e fala)",
            assets.display()
        );
    }
    motor.emitir(AudioEvent::FogoInicio {
        fonte: FonteId(1),
        pos: Vec3::new(-2.0, 0.0, -3.0),
        intensidade: 0.6,
    })?;
    motor.emitir(AudioEvent::Vento {
        velocidade: 8.0,
        rajadas: 0.6,
        origem: OrigemVento::Global,
    })?;

    let inicio = Instant::now();
    let mut passo = 0;
    let mut impacto = 0;
    let mut ui_tocado = false;
    while inicio.elapsed() < Duration::from_secs(3) {
        let t = inicio.elapsed().as_secs_f32();
        if t >= passo as f32 * 0.45 + 0.3 {
            motor.emitir(AudioEvent::Passo {
                pos: Vec3::new(-2.0 + passo as f32 * 0.6, -1.6, -1.0),
                categoria: CategoriaMaterial::Terra,
                intensidade: 0.5,
            })?;
            passo += 1;
        }
        if t >= impacto as f32 * 0.9 + 0.6 {
            let cat = [
                CategoriaMaterial::Metal,
                CategoriaMaterial::Madeira,
                CategoriaMaterial::Vidro,
            ][impacto % 3];
            motor.emitir(AudioEvent::Impacto {
                pos: Vec3::new(2.0, 0.0, -2.0),
                impulso: 1.0,
                categoria: cat,
            })?;
            impacto += 1;
        }
        if !ui_tocado && t >= 2.0 {
            // Registrado a partir do WAV se houver amostras; senão, bipe sintetizado.
            motor.emitir(AudioEvent::Interface {
                nome: "confirmar".into(),
            })?;
            ui_tocado = true;
        }
        motor.manutencao();
        std::thread::sleep(Duration::from_millis(20));
    }
    let n = motor.niveis();
    println!(
        "3 s tocados (relógio do áudio: {:.2} s). Música pico {:.3}, efeitos pico {:.3}, vozes pico {:.3}, saída pico {:.3} ({:.2} dBFS)",
        motor.tempo_s(),
        n.musica.pico,
        n.efeitos.pico,
        n.vozes.pico,
        n.master.pico,
        n.master.pico_db()
    );
    if motor.dispositivo_falhou() {
        println!("Aviso: o dispositivo reportou erro durante a reprodução.");
    }
    let t_fechar = Instant::now();
    drop(motor);
    println!(
        "Dispositivo fechado em {:.2} s",
        t_fechar.elapsed().as_secs_f32()
    );
    Ok(())
}
