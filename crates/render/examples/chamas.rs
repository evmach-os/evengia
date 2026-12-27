//! Fotos, quadros e custo das chamas, sempre das mesmas câmeras.
//!
//! ```text
//! chamas --fogueira <pasta> [--sem] [--segundos 8]     seis toras, de dia e de noite, de perto e de longe
//! chamas --quadros <pasta> [--n 210] [--noite] [--vento 2]   quadros seguidos a 30 por segundo, para vídeo
//! chamas --fusao <pasta> [--n 210]     duas fogueiras pequenas que se aproximam
//! chamas --combustiveis <pasta> --materiais a,b,c [--projeto <raiz>]   blocos lado a lado
//! chamas --fardo <pasta> [--sem]       fardo de feno aceso numa ponta
//! chamas --copa <pasta> [--sem]        carvalho com o pé da copa aceso
//! chamas --casa <pasta> [--sem]        casa de madeira acesa num canto por dentro, e o custo do passo
//!     --lados: também pelo outro lado, e a quina de perto entre 20 e 30 s
//! chamas --fornalha <pasta> [--sem]    a fornalha do modelo de quebra-cabeça
//! chamas --encosta <pasta>             um fogo encostado numa parede e outro no pé de uma árvore
//! chamas --varias <pasta> --fogos 20   a câmera passa por entre as fogueiras
//! chamas --longe <pasta>               a câmera se afasta de 40 fogos
//! chamas --medir fogueira|copa|varias|nada|casa [--fogos 5] [--placas 3080,1660] [--qualidade alta]    tempo da placa por etapa em 2560 × 1440
//! chamas --apagar <pasta>              água sobre a fogueira
//! chamas --umida <pasta>               parede de madeira úmida e a mesma seca: fumaça e custo do passo
//! ```
//!
//! A placa sai de `EVENGIA_PLACA`; sem ela, a mais potente.

use glam::Vec3;
use render::{
    CameraPose, ExtractCache, ExtractOptions, ModoChamas, Projection, QualityPreset, Renderer,
    extract_scene,
};
use sim_core::{Aabb, Dim, ParticleFlags};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use world::{EntityKind, Scene, SceneEntity, Value, World, WorldOptions};

type Erro = Box<dyn std::error::Error>;

fn arg(nome: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let i = args.iter().position(|a| a == nome)?;
    args.get(i + 1).cloned()
}

fn tem(nome: &str) -> bool {
    std::env::args().any(|a| a == nome)
}

fn numero(nome: &str, padrao: f32) -> f32 {
    arg(nome).and_then(|v| v.parse().ok()).unwrap_or(padrao)
}

fn gerador(id: &str, tipo: &str, params: Value) -> SceneEntity {
    SceneEntity::new(
        id,
        EntityKind::Gerador {
            tipo: tipo.into(),
            params,
        },
    )
}

fn cena(nome: &str, lado: f32) -> Scene {
    let mut c = Scene::new(nome, Dim::D3);
    c.seed = 3;
    c.sim.bounds = Some(Aabb::new(
        Vec3::new(-lado, -2.0, -lado),
        Vec3::new(lado, 40.0, lado),
    ));
    c.ambiente.vento.direcao = Vec3::X;
    c.ambiente.vento.velocidade = numero("--vento", 0.4);
    c.entidades.push(gerador(
        "chao",
        "plano",
        Value::map_from([("material", "terra")]),
    ));
    c
}

fn mundo(c: Scene) -> Result<World, Erro> {
    let o = WorldOptions {
        raiz: arg("--projeto").map(PathBuf::from),
        ..WorldOptions::default()
    };
    let mut w = World::from_scene(c, o)?;
    w.step_n(30);
    Ok(w)
}

fn bloco(material: &str, tamanho: Vec3, raio: f32) -> Result<Value, Erro> {
    let mut v = BTreeMap::new();
    v.insert("material".to_string(), Value::from_serialize(&material)?);
    v.insert("tamanho".to_string(), Value::from_serialize(&tamanho)?);
    v.insert("raio".to_string(), Value::from_serialize(&raio)?);
    v.insert("rigido".to_string(), Value::from_serialize(&true)?);
    Ok(Value::from_serialize(&v)?)
}

fn acender(w: &mut World, t: f32, quem: impl Fn(Vec3) -> bool) {
    let v: Vec<u32> = (w.sim.particles.alive())
        .filter(|&i| quem(w.sim.particles.pos[i as usize]))
        .collect();
    for i in v {
        w.sim.wake(i);
        w.sim.particles.temperature[i as usize] = t;
    }
}

fn ardendo(w: &World) -> usize {
    let p = &w.sim.particles;
    (p.alive())
        .filter(|&i| p.flags[i as usize].contains(ParticleFlags::BURNING))
        .count()
}

/// Seis toras cruzadas, com as de baixo a 700 °C.
fn toras(c: &mut Scene, onde: Vec3, nome: &str) -> Result<(), Erro> {
    for k in 0..6 {
        let lado = if k % 2 == 0 { -0.25 } else { 0.25 };
        let ao_longo = (k / 2) % 2 == 0;
        let y = 0.1 + (k / 2) as f32 * 0.2;
        let mut e = gerador(
            &format!("{nome}{k}"),
            "bloco",
            bloco("madeira", Vec3::new(1.01, 0.21, 0.21), 0.05)?,
        )
        .at(onde
            + if ao_longo {
                Vec3::new(0.0, y, lado)
            } else {
                Vec3::new(lado, y, 0.0)
            });
        if !ao_longo {
            e.transform.rotation = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        }
        c.entidades.push(e);
    }
    Ok(())
}

fn fogueira(segundos: f32) -> Result<World, Erro> {
    let mut c = cena("Fogueira", 12.0);
    toras(&mut c, Vec3::ZERO, "tora")?;
    let mut w = mundo(c)?;
    acender(&mut w, 700.0, |p| p.y > 0.0 && p.y < 0.2);
    w.step_n((segundos * 60.0) as u32);
    Ok(w)
}

fn copa(segundos: f32) -> Result<World, Erro> {
    let mut c = cena("Copa", 40.0);
    let t = generators::TreeParams {
        especie: generators::TreeSpecies::Carvalho,
        idade_anos: 8.0,
        seed: 21,
        folhas_por_ponta: 1,
        ..Default::default()
    };
    c.entidades
        .push(gerador("arvore", "arvore", Value::from_serialize(&t)?));
    let mut w = mundo(c)?;
    let folha = w.materiais.id("folha");
    let p = &w.sim.particles;
    let folhas: Vec<u32> = (p.alive())
        .filter(|&i| p.material[i as usize] == folha)
        .collect();
    // a copa inteira: é o caso mais caro
    for i in folhas {
        w.sim.wake(i);
        let (p, i) = (&mut w.sim.particles, i as usize);
        p.temperature[i] = 850.0;
        p.moisture[i] = 0.0;
        p.fuel[i] = 0.95 / p.inv_mass[i].max(1e-6);
        p.flags[i].insert(ParticleFlags::BURNING);
    }
    w.step_n((segundos * 60.0) as u32);
    Ok(w)
}

fn camera(olho: Vec3, alvo: Vec3) -> CameraPose {
    CameraPose::look_at(
        olho,
        alvo,
        Vec3::Y,
        Projection::Perspectiva {
            fov: 50f32.to_radians(),
            near: 0.05,
            far: 2000.0,
        },
    )
}

fn renderer() -> Result<Renderer, Erro> {
    renderer_em(render::placa::nome_do_ambiente().as_deref())
}

fn renderer_em(placa: Option<&str>) -> Result<Renderer, Erro> {
    let ctx = render::criar_contexto(placa)?;
    println!("placa: {}", ctx.info.name);
    let mut r = Renderer::novo(&ctx, wgpu::TextureFormat::Rgba8UnormSrgb);
    let q = arg("--qualidade").and_then(|q| QualityPreset::por_nome(&q));
    r.set_quality(q.unwrap_or(QualityPreset::Alta));
    Ok(r)
}

/// Extrai o quadro de agora, na hora do dia dada.
fn quadro(
    w: &World,
    pose: &CameraPose,
    cache: &mut ExtractCache,
    hora: f32,
) -> render::RenderScene {
    let opts = ExtractOptions {
        esperar: true,
        chamas: match (tem("--sem"), tem("--simples")) {
            (true, _) => ModoChamas::Desligadas,
            (_, true) => ModoChamas::Simples,
            _ => ModoChamas::Completas,
        },
        projeto: PROJETO.get().map(PathBuf::as_path),
        ..ExtractOptions::default()
    }
    .with_camera(pose);
    let mut q = extract_scene(w, &opts, cache);
    q.environment.time_of_day = hora;
    q.environment.cloud_cover = 0.2;
    q
}

/// Projeto aberto, de onde saem os modelos.
static PROJETO: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

const DIA: f32 = 11.0;
const NOITE: f32 = 23.0;

/// Anda 12 passos com a extração a cada um: a potência sai da diferença entre quadros.
fn assentar(w: &mut World, pose: &CameraPose, cache: &mut ExtractCache) {
    aquecer(w, pose, cache, None, 12).expect("sem desenho não há erro");
}

/// Anda passo a passo; com o desenho, o ar do fogo também anda.
fn aquecer(
    w: &mut World,
    pose: &CameraPose,
    cache: &mut ExtractCache,
    mut r: Option<&mut Renderer>,
    passos: u32,
) -> Result<(), Erro> {
    for _ in 0..passos {
        w.step_n(1);
        let q = quadro(w, pose, cache, DIA);
        if let Some(r) = r.as_mut() {
            r.render_to_rgba(&q, pose, 64, 64)?;
        }
        cache.recycle(q);
    }
    Ok(())
}

fn fotografar(
    w: &World,
    r: &mut Renderer,
    cache: &mut ExtractCache,
    pose: &CameraPose,
    arquivo: &Path,
    (l, a): (u32, u32),
    hora: f32,
) -> Result<(), Erro> {
    let q = quadro(w, pose, cache, hora);
    std::fs::write(arquivo, r.render_to_png(&q, pose, l, a)?)?;
    let kw: f32 = q.chamas.iter().map(|c| c.potencia_kw).sum();
    let alto = q.chamas.iter().map(|c| c.altura).fold(0.0, f32::max);
    println!(
        "{};ardendo {};volumes {};{kw:.0} kW;altura {alto:.2} m",
        arquivo.display(),
        ardendo(w),
        q.chamas.len()
    );
    cache.recycle(q);
    Ok(())
}

fn foto_fogueira(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut w = fogueira(numero("--segundos", 8.0))?;
    let mut cache = ExtractCache::new();
    let perto = camera(Vec3::new(1.5, 0.95, 2.3), Vec3::Y * 0.65);
    let longe = camera(Vec3::new(8.0, 2.2, 12.0), Vec3::Y * 0.6);
    aquecer(&mut w, &perto, &mut cache, Some(&mut r), 100)?;
    for (nome, pose) in [("perto", &perto), ("longe", &longe)] {
        for (luz, hora) in [("dia", DIA), ("noite", NOITE)] {
            let f = pasta.join(format!("fogueira-{nome}-{luz}.png"));
            fotografar(&w, &mut r, &mut cache, pose, &f, (960, 840), hora)?;
        }
    }
    Ok(())
}

fn quadros(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut w = fogueira(numero("--segundos", 8.0))?;
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(1.5, 0.95, 2.3), Vec3::Y * 0.65);
    assentar(&mut w, &pose, &mut cache);
    aquecer(&mut w, &pose, &mut cache, Some(&mut r), 90)?;
    let hora = if tem("--noite") { NOITE } else { DIA };
    for k in 0..numero("--n", 210.0) as u32 {
        w.step_n(2);
        let q = quadro(&w, &pose, &mut cache, hora);
        let f = pasta.join(format!("q{k:04}.png"));
        std::fs::write(f, r.render_to_png(&q, &pose, 800, 720)?)?;
        cache.recycle(q);
    }
    Ok(())
}

/// Duas fogueiras de quatro achas, de 2,4 m até 0,64 m uma da outra.
fn fusao(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut c = cena("Fusão", 12.0);
    for (nome, x) in [("a", -1.2f32), ("b", 1.2)] {
        for k in 0..4 {
            let lado = if k % 2 == 0 { -0.13 } else { 0.13 };
            let deitada = k < 2;
            let mut e = gerador(
                &format!("{nome}{k}"),
                "bloco",
                bloco("madeira", Vec3::new(0.51, 0.11, 0.11), 0.05)?,
            )
            .at(if deitada {
                Vec3::new(x, 0.06, lado)
            } else {
                Vec3::new(x + lado, 0.17, 0.0)
            });
            if !deitada {
                e.transform.rotation = glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
            }
            c.entidades.push(e);
        }
    }
    let mut w = mundo(c)?;
    acender(&mut w, 700.0, |p| p.y > 0.0);
    w.step_n(120);
    let madeira = w.materiais.id("madeira");
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(0.0, 1.0, 3.3), Vec3::Y * 0.6);
    aquecer(&mut w, &pose, &mut cache, Some(&mut r), 90)?;
    let n = numero("--n", 210.0) as u32;
    let hora = if tem("--noite") { NOITE } else { DIA };
    for k in 0..n {
        // parte e chega devagar, e fica parada nos últimos 40%
        let t = (k as f32 / (0.6 * n as f32)).min(1.0);
        let v = 0.88 * 6.0 * t * (1.0 - t) / (0.6 * n as f32) * 0.5;
        for _ in 0..2 {
            for i in 0..w.sim.particles.len() {
                let p = &mut w.sim.particles;
                if p.phase[i] == sim_core::Phase::Solid
                    && (p.material[i] == madeira || p.flags[i].contains(ParticleFlags::BURNING))
                {
                    p.pos[i].x -= v * p.pos[i].x.signum();
                    w.sim.wake(i as u32);
                }
            }
            w.step_n(1);
        }
        let q = quadro(&w, &pose, &mut cache, hora);
        let f = pasta.join(format!("q{k:04}.png"));
        std::fs::write(f, r.render_to_png(&q, &pose, 960, 640)?)?;
        cache.recycle(q);
    }
    Ok(())
}

fn combustiveis(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let lista = arg("--materiais")
        .unwrap_or_else(|| "madeira,madeira@0.30,brasa,gordura,tecido,corda,grama".into());
    let nomes: Vec<&str> = lista.split(',').collect();
    let mut c = cena("Combustíveis", 12.0);
    let passo = 1.25;
    let x0 = -(nomes.len() as f32 - 1.0) * 0.5 * passo;
    for (k, m) in nomes.iter().enumerate() {
        let material = m.split('@').next().unwrap_or(m);
        c.entidades.push(
            gerador(
                &format!("c{k}"),
                "bloco",
                bloco(material, Vec3::new(0.41, 0.21, 0.41), 0.05)?,
            )
            .at(Vec3::new(x0 + k as f32 * passo, 0.11, 0.0)),
        );
    }
    let mut w = mundo(c)?;
    // quem tem umidade começa molhado e aceso só por cima: o resto seca enquanto queima
    for i in 0..w.sim.particles.len() {
        let p = &mut w.sim.particles;
        let k = ((p.pos[i].x - x0) / passo)
            .round()
            .clamp(0.0, nomes.len() as f32 - 1.0) as usize;
        if p.phase[i] == sim_core::Phase::Solid
            && let Some(u) = nomes[k].split('@').nth(1).and_then(|u| u.parse().ok())
        {
            p.moisture[i] = u;
        }
    }
    acender(&mut w, 800.0, |p| p.y > 0.12);
    w.step_n((numero("--segundos", 3.0) * 60.0) as u32);
    let mut cache = ExtractCache::new();
    let largo = nomes.len() as f32 * passo;
    let pose = camera(Vec3::new(0.0, 1.1, largo * 0.6), Vec3::Y * 0.62);
    aquecer(&mut w, &pose, &mut cache, Some(&mut r), 90)?;
    for (luz, hora) in [("dia", DIA), ("noite", NOITE)] {
        let f = pasta.join(format!("combustiveis-{luz}.png"));
        fotografar(&w, &mut r, &mut cache, &pose, &f, (1600, 640), hora)?;
    }
    for k in 0..numero("--n", 0.0) as u32 {
        w.step_n(2);
        let q = quadro(&w, &pose, &mut cache, DIA);
        let f = pasta.join(format!("q{k:04}.png"));
        std::fs::write(f, r.render_to_png(&q, &pose, 1600, 640)?)?;
        cache.recycle(q);
    }
    Ok(())
}

fn fardo(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut c = cena("Fardo", 12.0);
    c.entidades.push(
        gerador(
            "fardo",
            "bloco",
            bloco("grama", Vec3::new(2.41, 0.81, 0.61), 0.1)?,
        )
        .at(Vec3::Y * 0.41),
    );
    let mut w = mundo(c)?;
    acender(&mut w, 450.0, |p| p.y > 0.0 && p.x < -1.05);
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(0.0, 1.5, 4.6), Vec3::Y * 0.9);
    for s in [2, 6, 12, 20] {
        while w.sim.time < f64::from(s) {
            w.step_n(1);
        }
        aquecer(&mut w, &pose, &mut cache, Some(&mut r), 60)?;
        let f = pasta.join(format!("fardo-{s:02}.png"));
        fotografar(&w, &mut r, &mut cache, &pose, &f, (900, 700), DIA)?;
    }
    Ok(())
}

fn foto_copa(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut w = copa(numero("--segundos", 4.0))?;
    let mut cache = ExtractCache::new();
    let alto = generators::TreeSpecies::Carvalho.height_at_age(8.0);
    let pose = camera(
        Vec3::new(alto * 0.4, alto * 0.45, alto * 2.0),
        Vec3::Y * alto * 0.75,
    );
    aquecer(&mut w, &pose, &mut cache, Some(&mut r), 90)?;
    for (luz, hora) in [("dia", DIA), ("noite", NOITE)] {
        let f = pasta.join(format!("copa-{luz}.png"));
        fotografar(&w, &mut r, &mut cache, &pose, &f, (900, 1000), hora)?;
    }
    Ok(())
}

/// Partículas da parede da quina acesa, vivas e ardendo, por palmo de altura, e as malhas desenhadas.
fn camadas(w: &World, q: &render::RenderScene) {
    let p = &w.sim.particles;
    let mut n = [[0u32; 4]; 14];
    for i in p.alive() {
        let (k, x) = (i as usize, p.pos[i as usize]);
        let y = (x.y / 0.2) as usize;
        if p.phase[k] != sim_core::Phase::Solid || x.y < 0.0 || y >= n.len() {
            continue;
        }
        let frente = x.z > 1.85 && x.x < -1.0;
        let lado = x.x < -2.05 && x.z > 0.8;
        if frente || lado {
            let arde = u32::from(p.flags[k].contains(ParticleFlags::BURNING));
            n[y][usize::from(!frente) * 2] += 1;
            n[y][usize::from(!frente) * 2 + 1] += arde;
        }
    }
    if let Some(a) = q.chamas.iter().filter_map(|c| c.ar.as_ref()).next() {
        println!("célula {:.3} m; {} malhas", a.celula, q.solidos.lista.len());
    }
    for (y, [f, fa, l, la]) in n.iter().enumerate() {
        println!(
            "  y {:.1}: frente {f} (ardem {fa}), lado {l} (ardem {la})",
            y as f32 * 0.2
        );
    }
}

fn casa_acesa() -> Result<(World, CameraPose), Erro> {
    let mut c = cena("Casa", 14.0);
    c.entidades.push(gerador(
        "casa",
        "construcao",
        Value::map_from([("montagem", "casa"), ("material", "madeira")]),
    ));
    let mut w = mundo(c)?;
    acender(&mut w, 700.0, |p| {
        p.x < -1.2 && p.z > 1.0 && p.y > 0.1 && p.y < 1.4
    });
    let pose = camera(Vec3::new(-5.2, 2.6, 7.4), Vec3::new(0.0, 1.5, 0.0));
    Ok((w, pose))
}

/// Casa de madeira de 4,4 × 4 m, acesa por dentro num canto.
fn casa(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let (mut w, pose) = casa_acesa()?;
    let outro = camera(Vec3::new(-7.6, 2.6, -4.2), Vec3::new(-0.8, 1.4, 0.4));
    let quina = camera(Vec3::new(-4.3, 1.9, 5.6), Vec3::new(-1.5, 1.35, 1.4));
    let mut cache = ExtractCache::new();
    let mut passos = Vec::new();
    let quando = [2u32, 7, 15, 30];
    for k in 1..=quando[3] * 60 {
        let t = Instant::now();
        w.step_n(1);
        passos.push(t.elapsed().as_secs_f64() * 1e3);
        if quando.contains(&(k / 60)) && k % 60 == 0 {
            aquecer(&mut w, &pose, &mut cache, Some(&mut r), 75)?;
            for (luz, hora) in [("dia", DIA), ("noite", NOITE)] {
                let f = pasta.join(format!("casa-{:02}-{luz}.png", k / 60));
                fotografar(&w, &mut r, &mut cache, &pose, &f, (960, 720), hora)?;
                if tem("--lados") {
                    let f = pasta.join(format!("casa-{:02}-outro-lado-{luz}.png", k / 60));
                    fotografar(&w, &mut r, &mut cache, &outro, &f, (960, 720), hora)?;
                }
            }
            let q = quadro(&w, &pose, &mut cache, DIA);
            camadas(&w, &q);
            cache.recycle(q);
        }
        if tem("--lados") && k > 1200 && k % 2 == 0 {
            let q = quadro(&w, &quina, &mut cache, DIA);
            let f = pasta.join(format!("quina-{:04}.png", (k - 1202) / 2));
            std::fs::write(f, r.render_to_png(&q, &quina, 960, 720)?)?;
            cache.recycle(q);
        }
    }
    for k in 0..numero("--n", 0.0) as u32 {
        w.step_n(2);
        let q = quadro(&w, &pose, &mut cache, DIA);
        let f = pasta.join(format!("casa-q{k:04}.png"));
        std::fs::write(f, r.render_to_png(&q, &pose, 960, 720)?)?;
        cache.recycle(q);
    }
    let (meio, p95) = mediana(&mut passos);
    println!(
        "casa: {} partículas, passo {meio:.1} ms (p95 {p95:.1})",
        w.sim.particles.alive_count()
    );
    Ok(())
}

fn copiar(de: &Path, para: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(para)?;
    for e in std::fs::read_dir(de)? {
        let (e, p) = (e?, para);
        let p = p.join(e.file_name());
        if e.file_type()?.is_dir() {
            copiar(&e.path(), &p)?;
        } else {
            std::fs::copy(e.path(), p)?;
        }
    }
    Ok(())
}

/// A sala da fornalha, numa cópia do modelo com o fogo já ligado.
fn fornalha(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../templates/jogos/quebra-cabeca-particulas");
    let projeto = pasta.join("projeto");
    copiar(&raiz, &projeto)?;
    let arquivo = projeto.join("cenas/fase1.scene.ron");
    let texto: String = (std::fs::read_to_string(&arquivo)?.lines())
        .map(|l| {
            if l.contains("\"fogo_fornalha\", transform") {
                l.replace("desligado: true", "desligado: false") + "\n"
            } else {
                l.to_string() + "\n"
            }
        })
        .collect();
    // as regras do jogo têm tipo próprio, que a cena sozinha não conhece
    let corte = texto
        .find("\n    game: (")
        .ok_or("a cena não tem a parte do jogo")?;
    std::fs::write(&arquivo, format!("{}\n)\n", &texto[..corte]))?;
    let mut c = Scene::load(&arquivo)?;
    c.ambiente.vento.velocidade = 0.0;
    PROJETO.set(projeto.clone()).ok();
    let o = WorldOptions {
        raiz: Some(projeto),
        ..WorldOptions::default()
    };
    let mut w: World = World::from_scene(c, o)?;
    let pose = camera(Vec3::new(-1.6, 1.9, -25.2), Vec3::new(1.0, 1.2, -28.2));
    let mut cache = ExtractCache::new();
    w.step_n(30);
    aquecer(&mut w, &pose, &mut cache, Some(&mut r), 90)?;
    for (luz, hora) in [("dia", DIA), ("noite", NOITE)] {
        let f = pasta.join(format!("fornalha-{luz}.png"));
        fotografar(&w, &mut r, &mut cache, &pose, &f, (960, 720), hora)?;
    }
    Ok(())
}

fn acha(c: &mut Scene, nome: &str, onde: Vec3) -> Result<(), Erro> {
    c.entidades.push(
        gerador(
            nome,
            "bloco",
            bloco("madeira", Vec3::new(0.51, 0.11, 0.31), 0.05)?,
        )
        .at(onde),
    );
    Ok(())
}

fn encosta(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut c = cena("Encostados", 14.0);
    c.entidades.push(
        gerador(
            "parede",
            "caixa_estatica",
            Value::map_from([
                ("material", Value::from("pedra")),
                ("meia", Value::from_serialize(&Vec3::new(1.2, 1.3, 0.1))?),
            ]),
        )
        .at(Vec3::new(-2.0, 1.3, -0.3)),
    );
    acha(&mut c, "a", Vec3::new(-2.0, 0.06, 0.0))?;
    let t = generators::TreeParams {
        especie: generators::TreeSpecies::Carvalho,
        idade_anos: 25.0,
        seed: 21,
        ..Default::default()
    };
    c.entidades
        .push(gerador("arvore", "arvore", Value::from_serialize(&t)?).at(Vec3::new(2.0, 0.0, 0.0)));
    acha(&mut c, "b", Vec3::new(2.0, 0.06, 0.45))?;
    let mut w = mundo(c)?;
    acender(&mut w, 700.0, |p| {
        p.y > 0.0 && p.y < 0.2 && (p.x < 0.0 || p.z > 0.3)
    });
    let pose = camera(Vec3::new(0.4, 1.4, 4.4), Vec3::new(0.0, 0.9, 0.0));
    let mut cache = ExtractCache::new();
    aquecer(&mut w, &pose, &mut cache, Some(&mut r), 150)?;
    for k in 0..numero("--n", 60.0) as u32 {
        w.step_n(2);
        let q = quadro(&w, &pose, &mut cache, DIA);
        let f = pasta.join(format!("q{k:04}.png"));
        std::fs::write(f, r.render_to_png(&q, &pose, 960, 640)?)?;
        cache.recycle(q);
    }
    Ok(())
}

/// `n` montes de lenha acesos, a 2,6 m um do outro.
fn muitas(n: usize) -> Result<World, Erro> {
    let mut c = cena("Várias", 24.0);
    let lado = (n as f32).sqrt().ceil() as usize;
    for k in 0..n {
        let x = ((k % lado) as f32 - (lado - 1) as f32 * 0.5) * 2.6;
        let z = -((k / lado) as f32) * 2.6;
        acha(&mut c, &format!("m{k}"), Vec3::new(x, 0.06, z))?;
    }
    let mut w = mundo(c)?;
    acender(&mut w, 700.0, |p| p.y > 0.0);
    w.step_n(120);
    Ok(w)
}

fn varias(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut w = muitas(numero("--fogos", 20.0) as usize)?;
    let vista = |t: f32| {
        let x = -7.0 + 14.0 * t;
        camera(Vec3::new(x, 1.7, 3.6), Vec3::new(x * 0.4, 0.4, -3.0))
    };
    let mut cache = ExtractCache::new();
    aquecer(&mut w, &vista(0.0), &mut cache, Some(&mut r), 90)?;
    let n = numero("--n", 150.0) as u32;
    for k in 0..n {
        w.step_n(2);
        let pose = vista(k as f32 / n as f32);
        let q = quadro(&w, &pose, &mut cache, 19.5);
        let com = q
            .chamas
            .iter()
            .filter_map(|c| c.ar.as_ref())
            .filter(|a| a.ordem < 3)
            .count();
        if k % 30 == 0 {
            println!("quadro {k}: {} volumes, {com} com ar", q.chamas.len());
        }
        let f = pasta.join(format!("q{k:04}.png"));
        std::fs::write(f, r.render_to_png(&q, &pose, 960, 540)?)?;
        cache.recycle(q);
    }
    Ok(())
}

fn longe(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut c = cena("Muitos fogos", 60.0);
    for k in 0..40 {
        let p = Vec3::new((k % 8) as f32 * 6.0 - 21.0, 0.06, (k / 8) as f32 * -8.0);
        c.entidades.push(
            gerador(
                &format!("b{k}"),
                "bloco",
                bloco("madeira", Vec3::new(0.61, 0.11, 0.61), 0.05)?,
            )
            .at(p),
        );
    }
    let mut w = mundo(c)?;
    acender(&mut w, 800.0, |p| p.y > 0.0);
    w.step_n(180);
    let mut cache = ExtractCache::new();
    let vista = |d: f32| camera(Vec3::new(0.0, 1.0 + d * 0.15, d), Vec3::new(0.0, 0.5, -8.0));
    assentar(&mut w, &vista(6.0), &mut cache);
    let n = numero("--n", 60.0) as u32;
    for k in 0..n {
        let pose = vista(6.0 * (20f32).powf(k as f32 / (n - 1) as f32));
        let f = pasta.join(format!("l{k:04}.png"));
        fotografar(&w, &mut r, &mut cache, &pose, &f, (960, 540), 19.0)?;
    }
    Ok(())
}

fn apagar(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let mut w = fogueira(8.0)?;
    let mut cache = ExtractCache::new();
    let pose = camera(Vec3::new(1.5, 1.1, 2.6), Vec3::Y * 0.75);
    assentar(&mut w, &pose, &mut cache);
    let agua = w.materiais.id("agua");
    let conta = |w: &World, nome: &str| {
        let (id, p) = (w.materiais.id(nome), &w.sim.particles);
        p.alive().filter(|&i| p.material[i as usize] == id).count()
    };
    for k in 0..3000 {
        let p = Vec3::new(
            (k % 10) as f32 * 0.1 - 0.45,
            1.0 + (k / 100) as f32 * 0.09,
            ((k / 10) % 10) as f32 * 0.1 - 0.45,
        );
        w.sim.spawn_particle(sim_core::ParticleDesc {
            pos: p,
            radius: 0.045,
            material: agua,
            phase: sim_core::Phase::Liquid,
            ..Default::default()
        });
    }
    for k in 0..6 {
        let f = pasta.join(format!("apagar-{k}.png"));
        fotografar(&w, &mut r, &mut cache, &pose, &f, (800, 700), DIA)?;
        println!("  vapor {}, água {}", conta(&w, "vapor"), conta(&w, "agua"));
        for _ in 0..30 {
            w.step_n(1);
            let q = quadro(&w, &pose, &mut cache, DIA);
            cache.recycle(q);
        }
    }
    Ok(())
}

/// Uma parede de 2,4 × 2 m com o pé aceso, úmida e seca.
fn umida(pasta: &Path) -> Result<(), Erro> {
    let mut r = renderer()?;
    let pose = camera(Vec3::new(1.5, 1.8, 6.0), Vec3::Y * 1.6);
    for (nome, agua) in [("seca", 0.03f32), ("umida", 0.30)] {
        let mut c = cena("Parede", 12.0);
        c.entidades.push(
            gerador(
                "parede",
                "bloco",
                bloco("madeira", Vec3::new(2.41, 2.01, 0.21), 0.05)?,
            )
            .at(Vec3::Y * 1.01),
        );
        let mut w = mundo(c)?;
        let madeira = w.materiais.id("madeira");
        for i in 0..w.sim.particles.len() {
            if w.sim.particles.material[i] == madeira {
                w.sim.particles.moisture[i] = agua;
            }
        }
        acender(&mut w, 700.0, |p| p.y > 0.0 && p.y < 0.4);
        let mut cache = ExtractCache::new();
        let (mut passos, mut pico) = (Vec::new(), 0);
        let branca = w.materiais.id("fumaca_branca");
        let mut brancas = 0;
        for k in 1..=1800 {
            let t = Instant::now();
            w.step_n(1);
            passos.push(t.elapsed().as_secs_f64() * 1e3);
            let p = &w.sim.particles;
            let gas = (p.alive())
                .filter(|&i| p.phase[i as usize] == sim_core::Phase::Gas)
                .count();
            pico = pico.max(gas);
            let b = p.alive().filter(|&i| p.material[i as usize] == branca);
            brancas = brancas.max(b.count());
            if [180, 360, 1800].contains(&k) {
                assentar(&mut w, &pose, &mut cache);
                let f = pasta.join(format!("parede-{nome}-{:02}.png", k / 60));
                fotografar(&w, &mut r, &mut cache, &pose, &f, (800, 800), DIA)?;
            }
        }
        let (meio, p95) = mediana(&mut passos);
        println!(
            "parede {nome}: passo {meio:.2} ms (p95 {p95:.2}), até {pico} partículas de fumaça, {brancas} delas brancas"
        );
    }
    Ok(())
}

fn mediana(v: &mut [f64]) -> (f64, f64) {
    v.sort_by(f64::total_cmp);
    (v[v.len() / 2], v[v.len() * 95 / 100])
}

/// Quanto as chamas de uma cena custam na placa e na extração.
fn medir(o_que: &str) -> Result<(), Erro> {
    if o_que == "casa" {
        let (mut w, pose) = casa_acesa()?;
        let placas = arg("--placas").unwrap_or_else(|| "3080,1660".into());
        for s in [15, 30] {
            while w.sim.time < f64::from(s) {
                w.step_n(1);
            }
            for p in placas.split(',') {
                let mut r = renderer_em(Some(p))?;
                custo(&format!("casa aos {s} s"), &mut w, &mut r, &pose)?;
            }
        }
        return Ok(());
    }
    let mut r = renderer()?;
    let (mut w, pose) = match o_que {
        "copa" => (copa(4.0)?, camera(Vec3::new(1.5, 3.0, 9.0), Vec3::Y * 4.0)),
        "varias" => (
            muitas(numero("--fogos", 5.0) as usize)?,
            camera(Vec3::new(0.5, 1.7, 3.6), Vec3::new(0.0, 0.4, -3.0)),
        ),
        "nada" => {
            let mut c = cena("Nada", 12.0);
            toras(&mut c, Vec3::ZERO, "tora")?;
            (mundo(c)?, camera(Vec3::new(1.5, 0.95, 2.3), Vec3::Y * 0.65))
        }
        _ => (
            fogueira(8.0)?,
            camera(Vec3::new(1.5, 0.95, 2.3), Vec3::Y * 0.65),
        ),
    };
    custo(o_que, &mut w, &mut r, &pose)
}

/// O mesmo mundo andando: a primeira metade com as chamas, a segunda sem.
fn custo(o_que: &str, w: &mut World, r: &mut Renderer, pose: &CameraPose) -> Result<(), Erro> {
    let (l, a) = (2560, 1440);
    let alvo = r.device().create_texture(&wgpu::TextureDescriptor {
        label: Some("medida"),
        size: wgpu::Extent3d {
            width: l,
            height: a,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let vista = alvo.create_view(&Default::default());
    let mut cache = ExtractCache::new();
    assentar(w, pose, &mut cache);
    let mut v = [const { Vec::new() }; 4];
    let (mut volumes, mut ar) = (0, Vec::new());
    let total = numero("--n", 240.0) as usize;
    // antes de contar: a troca para o ar leva meio segundo e desenha as duas formas
    let antes = 60;
    for k in 0..antes + total {
        w.step_n(1);
        let com = k < antes + total / 2;
        let t = Instant::now();
        let mut q = quadro(w, pose, &mut cache, DIA);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        volumes = volumes.max(q.chamas.len());
        if !com {
            q.chamas.clear();
        }
        r.render(&q, pose, &vista, l, a)?;
        let fim = r.queue().submit([]);
        let _ = r.device().poll(wgpu::PollType::Wait {
            submission_index: Some(fim),
            timeout: None,
        });
        // e os primeiros quadros sem chama ainda trazem a medida dos com
        if k < antes || (!com && k < antes + total / 2 + 4) {
            cache.recycle(q);
            continue;
        }
        if let Some(e) = r.last_stats().etapas {
            v[usize::from(com)].push(e.transparente + e.fogo);
            if com {
                ar.push(e.fogo);
            }
        }
        v[2 + usize::from(com)].push(ms);
        cache.recycle(q);
    }
    let (sem, com) = (mediana(&mut v[0]), mediana(&mut v[1]));
    println!(
        "{o_que};volumes {volumes};ardendo {};transparente sem {:.3} ms, com {:.3} ms (p95 {:.3}): chama {:.3} ms",
        ardendo(w),
        sem.0,
        com.0,
        com.1,
        com.0 - sem.0
    );
    println!(
        "  o ar {:.3} ms; extração inteira {:.2} ms",
        mediana(&mut ar).0,
        mediana(&mut v[3]).0
    );
    Ok(())
}

fn main() -> Result<(), Erro> {
    type Modo = fn(&Path) -> Result<(), Erro>;
    let modos: [(&str, Modo); 13] = [
        ("--fogueira", foto_fogueira),
        ("--quadros", quadros),
        ("--fusao", fusao),
        ("--combustiveis", combustiveis),
        ("--fardo", fardo),
        ("--copa", foto_copa),
        ("--longe", longe),
        ("--casa", casa),
        ("--fornalha", fornalha),
        ("--encosta", encosta),
        ("--varias", varias),
        ("--apagar", apagar),
        ("--umida", umida),
    ];
    for (nome, f) in modos {
        if let Some(p) = arg(nome) {
            std::fs::create_dir_all(&p)?;
            return f(Path::new(&p));
        }
    }
    medir(&arg("--medir").ok_or("diga o modo (veja o começo do arquivo)")?)
}
