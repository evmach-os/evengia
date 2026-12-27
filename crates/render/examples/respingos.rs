//! Fotos seguidas e custo do que salta do chão e das coisas ([`render::combate`]), sem janela e a passo certo.
//!
//! ```text
//! respingos <projeto> <pasta> [--cena cenas/x.scene.ron] [--ate 6] [--foto 2.0..2.5] [--cada 2] [--tamanho 1280x720]
//!     [--acao "id;mover;0.5;1,0" ...] [--segue id;0,1.2,4;0,0.4,0] [--camera x,y,z,alvo_x,alvo_y,alvo_z] [--desligado]
//! ```
//!
//! `--acao` = entidade; ação; instante, s; eixo (x,z). `--segue` = entidade; olho e alvo em volta dela. Sem `--foto`,
//! mede o quadro com respingos e sem, em blocos alternados.

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::{Vec2, Vec3};
use render::combate::{Acontecimento, Combate, SituacaoMaos};
use render::{CameraPose, ExtractCache, ExtractOptions, QualityPreset, Renderer, Sangue};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Quadros seguidos com respingos, e depois sem, na medida.
const BLOCO: usize = 24;

type Erro = Box<dyn std::error::Error>;

fn arg(nome: &str) -> Option<String> {
    todos(nome).pop()
}

fn todos(nome: &str) -> Vec<String> {
    let a: Vec<String> = std::env::args().collect();
    a.windows(2)
        .filter(|w| w[0] == nome)
        .map(|w| w[1].clone())
        .collect()
}

fn numeros(t: &str) -> Vec<f32> {
    t.split(',').filter_map(|x| x.trim().parse().ok()).collect()
}

fn vetor(t: &str) -> Option<Vec3> {
    let [x, y, z] = numeros(t)[..] else {
        return None;
    };
    Some(Vec3::new(x, y, z))
}

fn main() -> Result<(), Erro> {
    api::init_tracing();
    let mut soltos = std::env::args().skip(1);
    let projeto = PathBuf::from(soltos.next().ok_or("diga a pasta do projeto")?);
    let pasta = PathBuf::from(soltos.next().ok_or("diga a pasta das fotos")?);
    std::fs::create_dir_all(&pasta)?;
    let ctx = render::criar_contexto(render::placa::nome_do_ambiente().as_deref())?;
    render::entregar(&ctx);
    let mut r = Renderer::novo(&ctx, wgpu::TextureFormat::Rgba8UnormSrgb);
    r.set_quality(QualityPreset::Alta);
    r.set_sequencia(true);
    let mut cfg = EngineConfig::new(&projeto, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    cfg.cena = arg("--cena");
    let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
    let ate: f64 = arg("--ate").and_then(|v| v.parse().ok()).unwrap_or(6.0);
    let foto = arg("--foto").and_then(|v| {
        let (a, b) = v.split_once("..")?;
        Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?))
    });
    let cada: usize = arg("--cada").and_then(|v| v.parse().ok()).unwrap_or(2);
    let (w, h) = arg("--tamanho")
        .and_then(|t| {
            let (w, h) = t.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((1280, 720));
    let mut acoes: Vec<(f64, String, String, Vec2)> = todos("--acao")
        .iter()
        .filter_map(|a| {
            let p: Vec<&str> = a.split(';').collect();
            let [id, acao, t, eixo] = p[..] else {
                return None;
            };
            let e = numeros(eixo);
            let eixo = Vec2::new(*e.first()?, *e.get(1)?);
            Some((t.parse().ok()?, id.into(), acao.into(), eixo))
        })
        .collect();
    let device = r.device().clone();
    let vista = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("respingos"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default());
    let mut publicador = world::quadro::Publicador::new();
    let mut cache = ExtractCache::new();
    let mut combate = Combate::default();
    let ligado = !std::env::args().any(|a| a == "--desligado");
    combate.ligar_respingos(ligado);
    // o mesmo combate sem respingos: o que ele gasta é o que se desconta na medida
    let mut mudo = Combate::default();
    mudo.ligar_respingos(false);
    let mostrar = std::env::args().any(|a| a == "--eventos");
    let dt = eng.dt();
    let por_quadro = ((1.0 / 60.0) / dt).round().max(1.0) as u32;
    let (mut n, mut fotos) = (0usize, 0usize);
    let mut custo: [Vec<(f64, f64)>; 2] = Default::default();
    let mut na_tela = 0;
    loop {
        let t = eng.world().sim.time;
        if t > ate {
            break;
        }
        acoes.retain(|(quando, id, acao, eixo)| {
            if *quando > t {
                return true;
            }
            let e = eng.apply_input(world::InputEvent::Acao {
                entidade: id.clone(),
                acao: acao.clone(),
                valor: 1.0,
                eixo: *eixo,
                params: Default::default(),
            });
            if let Err(e) = e {
                println!("{id} {acao}: {e}");
            }
            false
        });
        for _ in 0..por_quadro {
            eng.step(1);
            for e in &eng.world().events {
                if Combate::interessa(&e.tipo) {
                    if mostrar {
                        println!("{:.2} {} {} {:?}", e.tempo_s, e.tipo, e.origem, e.dados);
                    }
                    let a = Acontecimento {
                        tipo: e.tipo.clone(),
                        tempo_s: e.tempo_s,
                        origem: e.origem.clone(),
                        alvo: e.alvo.clone(),
                        dados: e.dados.clone(),
                    };
                    mudo.receber(a.clone());
                    combate.receber(a);
                }
            }
        }
        publicador.publicar(eng.world(), Default::default(), None);
        let par = publicador.vitrine().par();
        let pose = camera(&par.atual).unwrap_or_default();
        let com = foto.is_some() || (n / BLOCO).is_multiple_of(2);
        let s = SituacaoMaos::default();
        let mut tempos = [Duration::ZERO; 2];
        for (k, x) in [&mut mudo, &mut combate].into_iter().enumerate() {
            let t0 = Instant::now();
            x.preparar(&par, &pose, &s, Sangue::Reduzido, 1.0 / 60.0, &mut cache);
            tempos[k] = t0.elapsed();
        }
        let mut cpu = tempos[usize::from(com)];
        let opts = ExtractOptions {
            alpha: Some(1.0),
            projeto: Some(&projeto),
            esperar: n < 3,
            ..ExtractOptions::default()
        }
        .with_camera(&pose);
        let mut cena = render::extract_quadro(&par, &opts, &mut cache);
        let t0 = Instant::now();
        let x = if com { &mut combate } else { &mut mudo };
        x.completar(&pose, &cache, &mut cena);
        cpu += t0.elapsed();
        na_tela = na_tela.max(cena.emissores.len());
        for e in cena.emissores.iter().filter(|_| mostrar) {
            println!(
                "{t:.2} {:?} idade {:.2} {:?} {:?}",
                e.transform.translation,
                t - e.rajadas.first().copied().unwrap_or(t),
                e.def.rajada,
                e.def.cor_inicio
            );
        }
        if foto.is_none() {
            r.render(&cena, &pose, &vista, w, h)?;
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            let st = r.last_stats();
            // o tempo da placa chega alguns quadros depois: o começo de cada bloco não conta
            if let Some(e) = st.etapas.filter(|_| t > 2.0 && n % BLOCO > 10) {
                let cpu = cpu.as_secs_f64() * 1000.0 + st.cpu_ms;
                custo[usize::from(com)].push((cpu, e.transparente));
            }
            cache.recycle(cena);
            n += 1;
            continue;
        }
        let img = r.render_to_rgba(&cena, &pose, w, h)?;
        if let Some((a, b)) = foto
            && (a..=b).contains(&t)
        {
            if fotos % cada == 0 {
                img.save(pasta.join(format!("q{:04}.png", fotos / cada)))?;
            }
            fotos += 1;
        }
        cache.recycle(cena);
        n += 1;
    }
    let media = |v: &[(f64, f64)]| {
        let k = v.len().max(1) as f64;
        let s = v.iter().fold((0.0, 0.0), |s, x| (s.0 + x.0, s.1 + x.1));
        (s.0 / k, s.1 / k)
    };
    let ([sem, com], quantos) = (custo.each_ref().map(|v| media(v)), custo[1].len());
    println!(
        "{quantos} quadros, até {na_tela} emissores: preparo {:.3} ms, sem {:.3}; transparentes na placa {:.3} ms, sem {:.3}",
        com.0, sem.0, com.1, sem.1
    );
    Ok(())
}

/// A câmera pedida na linha de comando.
fn camera(q: &world::quadro::QuadroMundo) -> Option<CameraPose> {
    let base = CameraPose::default().projection;
    if let Some(v) = arg("--camera") {
        let [a, b, c, d, e, f] = numeros(&v)[..] else {
            return None;
        };
        let (olho, alvo) = (Vec3::new(a, b, c), Vec3::new(d, e, f));
        return Some(CameraPose::look_at(olho, alvo, Vec3::Y, base));
    }
    let v = arg("--segue")?;
    let p: Vec<&str> = v.split(';').collect();
    let [id, olho, alvo] = p[..] else {
        return None;
    };
    // o balanço do corpo não entra na câmera
    let e = q.posicao(id)?;
    let e = e.with_y(e.y.round());
    let (olho, alvo) = (e + vetor(olho)?, e + vetor(alvo)?);
    Some(CameraPose::look_at(olho, alvo, Vec3::Y, base))
}
