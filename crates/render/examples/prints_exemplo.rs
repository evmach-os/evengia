//! Sequência de prints de um projeto sem janela: abre o projeto (cópia, scripts desligados),
//! tira um print do mundo como abre (o que o editor mostra antes de tocar) e depois toca a
//! simulação tirando 1 print a cada N quadros (1 quadro = 1 passo da simulação, como no jogo a
//! 60 quadros/s). A câmera é a câmera ativa da cena (ou o enquadramento do mundo), como no
//! editor; extração e render são os do viewport. Além dos PNG, monta uma folha de contato com
//! todos os prints numa imagem só (`folha.png`) e um `prints.md` com o que cada um mostra e um
//! diagnóstico da partida: a velocidade máxima das partículas de cada entidade nos quadros 1, 3
//! e 10 (algo que nasce parado e sai a metros por segundo está sendo expulso de uma
//! sobreposição — com o chão, o terreno ou outra entidade).
//!
//! ```text
//! cargo run -p render --release --example prints_exemplo -- [projeto ...] [--prints 30]
//!     [--cada 3] [--largura 1280] [--altura 720] [--saida PASTA] [--orbita]
//!     [--sonda ENTIDADE]
//! ```
//!
//! Sem projeto: todos os de `exemplos/`. Saída padrão: `<alvo>/prints-exemplos/<nome>/`.
//! `--orbita` gira a câmera em volta do centro da cena (para ver por todos os lados).
//! `--sonda ENTIDADE` acrescenta ao `prints.md` as 12 partículas mais rápidas dessa entidade no
//! quadro 1, com a vizinha mais próxima de cada uma no quadro 0 (de que entidade e quanto se
//! sobrepõem) e a distância até o colisor estático mais perto — para achar o que expulsa.

use api::{Engine, EngineConfig, EngineMode, ScriptHostMode};
use glam::Vec3;
use render::{
    CameraPose, CameraRig, ExtractCache, ExtractOptions, Projection, Renderer, WorldCameraView,
    extract_scene,
};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn arg(nome: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == nome)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn copiar(de: &Path, para: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(para)?;
    for e in std::fs::read_dir(de)? {
        let e = e?;
        let nome = e.file_name();
        if nome == ".evengia" {
            continue;
        }
        let alvo = para.join(&nome);
        if e.file_type()?.is_dir() {
            copiar(&e.path(), &alvo)?;
        } else {
            std::fs::copy(e.path(), &alvo)?;
        }
    }
    Ok(())
}

/// Projetos pedidos (argumentos sem `--` e que não são valor de opção).
fn projetos(raiz: &Path) -> Vec<PathBuf> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut v = Vec::new();
    let mut pular = false;
    for a in &args {
        if pular {
            pular = false;
            continue;
        }
        if a.starts_with("--") {
            pular = a != "--orbita";
            continue;
        }
        let p = PathBuf::from(a);
        v.push(if p.exists() {
            p
        } else {
            raiz.join("exemplos").join(a)
        });
    }
    if v.is_empty() {
        let mut todos: Vec<PathBuf> = std::fs::read_dir(raiz.join("exemplos"))
            .map(|r| {
                r.filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.join("projeto.evengia.ron").exists())
                    .collect()
            })
            .unwrap_or_default();
        todos.sort();
        v = todos;
    }
    v
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let raiz = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let prints: usize = arg("--prints").and_then(|v| v.parse().ok()).unwrap_or(30);
    let cada: usize = arg("--cada")
        .and_then(|v| v.parse().ok())
        .unwrap_or(3)
        .max(1);
    let largura: u32 = arg("--largura")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1280);
    let altura: u32 = arg("--altura").and_then(|v| v.parse().ok()).unwrap_or(720);
    let orbita = std::env::args().any(|a| a == "--orbita");
    let alvo = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| raiz.join("target"));
    let saida = arg("--saida")
        .map(PathBuf::from)
        .unwrap_or_else(|| alvo.join("prints-exemplos"));
    let mut renderer = Renderer::new_headless()?;
    for origem in projetos(&raiz) {
        let nome = origem
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "projeto".into());
        if let Err(e) = um_projeto(
            &origem,
            &nome,
            &saida.join(&nome),
            &mut renderer,
            (prints, cada, largura, altura, orbita),
        ) {
            eprintln!("{nome}: {e}");
        }
    }
    Ok(())
}

fn um_projeto(
    origem: &Path,
    nome: &str,
    pasta: &Path,
    renderer: &mut Renderer,
    (prints, cada, largura, altura, orbita): (usize, usize, u32, u32, bool),
) -> Result<(), Box<dyn std::error::Error>> {
    let projeto = std::env::temp_dir().join(format!("evengia-prints-{nome}"));
    let _ = std::fs::remove_dir_all(&projeto);
    copiar(origem, &projeto)?;
    let _ = std::fs::remove_dir_all(pasta);
    std::fs::create_dir_all(pasta)?;
    let mut cfg = EngineConfig::new(&projeto, EngineMode::Editor);
    cfg.scripts = ScriptHostMode::Off;
    let t0 = Instant::now();
    let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
    let dt = eng.world().sim.config.dt;
    println!(
        "{nome}: aberto em {:.1} s, {} partículas; {prints} prints, 1 a cada {cada} quadros",
        t0.elapsed().as_secs_f64(),
        eng.world().sim.particles.alive_count()
    );
    let mut cache = ExtractCache::default();
    let mut rig = CameraRig::new();
    let b = eng.world().scene.sim.bounds;
    let centro = b.map_or(Vec3::ZERO, |b| (b.min + b.max) * 0.5);
    let raio = b.map_or(30.0, |b| (b.max - b.min).length() * 0.35);
    // partida: velocidade máxima por entidade nos quadros 1, 3 e 10
    let ents: Vec<(String, Vec<u32>)> = eng
        .world()
        .entities
        .values()
        .filter(|e| !e.particulas.is_empty())
        .map(|e| (e.id.clone(), e.particulas.clone()))
        .collect();
    let mut partida: Vec<[(f32, usize); 3]> = vec![[(0.0, 0); 3]; ents.len()];
    // posição de partida de cada partícula (para dizer de onde sai a mais rápida)
    let inicio: Vec<glam::Vec3> = eng.world().sim.particles.pos.clone();
    let mut mais_rapida: Vec<Option<u32>> = vec![None; ents.len()];
    let mut quadro_atual = 0usize;
    let raios: Vec<f32> = eng.world().sim.particles.radius.clone();
    let mut sonda = String::new();
    let mut miniaturas = Vec::with_capacity(prints);
    let mut md = format!(
        "# Prints de `{nome}`\n\n{prints} prints, 1 a cada {cada} quadros (1 quadro = 1 passo de {:.1} ms). O 0 é o mundo como abre (antes de tocar).\n\n| print | quadro | tempo, s | partículas | triângulos | extração, ms | folhas | sólidos reconstruídos |\n| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
        dt * 1000.0
    );
    for k in 0..prints {
        while quadro_atual < k * cada {
            eng.step(1);
            quadro_atual += 1;
            if let Some(m) = [1usize, 3, 10].iter().position(|&q| q == quadro_atual) {
                medir_partida(eng.world(), &ents, &mut partida, &mut mais_rapida, m);
                if m == 0
                    && let Some(alvo) = arg("--sonda")
                {
                    sonda = sondar(eng.world(), &ents, &alvo, &inicio, &raios);
                }
            }
        }
        let quadro = k * cada;
        let w = eng.world();
        let pose = if orbita {
            let ang = k as f32 * 0.21;
            let pos = centro + Vec3::new(ang.cos() * raio, raio * 0.45, ang.sin() * raio);
            CameraPose::look_at(pos, centro, Vec3::Y, Projection::default())
        } else {
            match w.active_camera() {
                Some(def) => {
                    let view = WorldCameraView::new(w);
                    rig.evaluate(def, &view, if k == 0 { 0.0 } else { cada as f32 * dt })
                }
                None => render::overview_pose(w),
            }
        };
        let t = Instant::now();
        let opts = ExtractOptions::default().with_camera(&pose);
        let cena = extract_scene(w, &opts, &mut cache);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let img = renderer.render_to_rgba(&cena, &pose, largura, altura)?;
        let st = *renderer.last_stats();
        let parts = cena.particles.len();
        let ms_malhas = cache.mesh_stats();
        cache.recycle(cena);
        let arq = pasta.join(format!("print_{k:02}.png"));
        img.save(&arq)?;
        let _ = writeln!(
            md,
            "| {k} | {quadro} | {:.2} | {parts} | {} | {ms:.1} | {} | {} |",
            quadro as f32 * dt,
            st.mesh_triangles + st.water_triangles + st.terrain_triangles,
            ms_malhas.leaves,
            ms_malhas.reconstructed_solids
        );
        miniaturas.push(image::imageops::thumbnail(&img, largura / 4, altura / 4));
    }
    // folha de contato: 6 colunas
    let (mw, mh) = (largura / 4, altura / 4);
    let cols = 6u32.min(miniaturas.len() as u32).max(1);
    let linhas = (miniaturas.len() as u32).div_ceil(cols);
    let mut folha = image::RgbaImage::new(cols * mw, linhas * mh);
    for (i, m) in miniaturas.iter().enumerate() {
        let (c, l) = (i as u32 % cols, i as u32 / cols);
        image::imageops::overlay(&mut folha, m, (c * mw) as i64, (l * mh) as i64);
    }
    folha.save(pasta.join("folha.png"))?;
    let _ = writeln!(md, "\n![folha de contato](folha.png)");
    md.push_str(&tabela_partida(
        &ents,
        &partida,
        &mais_rapida,
        &inicio,
        quadro_atual,
    ));
    md.push_str(&sonda);
    std::fs::write(pasta.join("prints.md"), md)?;
    println!("  {} prints em {}", prints, pasta.display());
    let _ = std::fs::remove_dir_all(&projeto);
    Ok(())
}

/// Velocidade máxima e partículas acima de 2 m/s de cada entidade, na coluna `m`.
fn medir_partida<G: world::SceneGame>(
    w: &world::World<G>,
    ents: &[(String, Vec<u32>)],
    tab: &mut [[(f32, usize); 3]],
    mais_rapida: &mut [Option<u32>],
    m: usize,
) {
    let ps = &w.sim.particles;
    for ((_, ids), linha) in ents.iter().zip(tab.iter_mut()) {
        let mut vmax = 0.0f32;
        let mut rapidas = 0;
        let mut qual = None;
        for &i in ids {
            if (i as usize) < ps.len() && ps.is_alive(i) {
                let v = ps.vel[i as usize].length();
                if v > vmax {
                    vmax = v;
                    qual = Some(i);
                }
                rapidas += usize::from(v > 2.0);
            }
        }
        linha[m] = (vmax, rapidas);
        if m == 0 {
            mais_rapida[k_de(ents, ids)] = qual;
        }
    }
}

/// Tabela da partida em Markdown (entidades paradas ficam de fora).
fn k_de(ents: &[(String, Vec<u32>)], ids: &[u32]) -> usize {
    ents.iter()
        .position(|(_, v)| std::ptr::eq(v.as_slice(), ids))
        .unwrap_or(0)
}

fn tabela_partida(
    ents: &[(String, Vec<u32>)],
    tab: &[[(f32, usize); 3]],
    mais_rapida: &[Option<u32>],
    inicio: &[glam::Vec3],
    quadros: usize,
) -> String {
    let mut s = String::from(
        "\n## Partida (velocidade máxima por entidade)\n\nAlgo que nasce parado e sai a metros por segundo nos primeiros quadros está sendo expulso de uma sobreposição.\n\n| entidade | partículas | quadro 1, m/s | quadro 3, m/s | quadro 10, m/s | > 2 m/s no quadro 3 | mais rápida no quadro 1 saiu de |\n| --- | ---: | ---: | ---: | ---: | ---: | --- |\n",
    );
    if quadros < 10 {
        s.push_str("| (sequência curta: menos de 10 quadros) | | | | | | |\n");
    }
    let mut ordem: Vec<usize> = (0..ents.len())
        .filter(|&k| tab[k].iter().any(|c| c.0 > 0.05))
        .collect();
    ordem.sort_by(|&a, &b| tab[b][1].0.total_cmp(&tab[a][1].0));
    for k in ordem {
        let (id, ids) = &ents[k];
        let t = &tab[k];
        let de = mais_rapida[k]
            .and_then(|i| inicio.get(i as usize))
            .map(|p| format!("({:.2}, {:.2}, {:.2})", p.x, p.y, p.z))
            .unwrap_or_default();
        let _ = writeln!(
            s,
            "| {id} | {} | {:.2} | {:.2} | {:.2} | {} | {de} |",
            ids.len(),
            t[0].0,
            t[1].0,
            t[2].0,
            t[1].1
        );
    }
    s
}

/// As 12 partículas mais rápidas de `alvo` no quadro 1, com a vizinha mais próxima no quadro 0
/// (posições de `inicio`) e a distância até o colisor estático mais perto (Markdown).
fn sondar<G: world::SceneGame>(
    w: &world::World<G>,
    ents: &[(String, Vec<u32>)],
    alvo: &str,
    inicio: &[Vec3],
    raios: &[f32],
) -> String {
    let Some((_, ids)) = ents.iter().find(|(id, _)| id == alvo) else {
        return format!("\n## Sonda\n\nEntidade '{alvo}' não encontrada.\n");
    };
    let ps = &w.sim.particles;
    let mut v: Vec<u32> = ids
        .iter()
        .copied()
        .filter(|&i| ps.is_alive(i) && (i as usize) < inicio.len())
        .collect();
    v.sort_by(|a, b| {
        ps.vel[*b as usize]
            .length()
            .total_cmp(&ps.vel[*a as usize].length())
    });
    let dono = |i: u32| {
        ents.iter()
            .find(|(_, l)| l.contains(&i))
            .map(|e| e.0.as_str())
            .unwrap_or("(sem entidade)")
    };
    let mut s = format!(
        "\n## Sonda: {alvo}\n\n| partícula | saiu de | raio | vel. no quadro 1 | vizinha mais perta (quadro 0) | sobreposição | colisor mais perto (distância − raio) |\n| --- | --- | ---: | --- | --- | ---: | --- |\n"
    );
    for &i in v.iter().take(12) {
        let k = i as usize;
        let p0 = inicio[k];
        let r = raios[k];
        let mut melhor: Option<(u32, f32)> = None;
        for (j, q) in inicio.iter().enumerate() {
            if j == k || j >= raios.len() || !ps.is_alive(j as u32) {
                continue;
            }
            let d = q.distance(p0) - (r + raios[j]);
            if melhor.is_none_or(|(_, m)| d < m) {
                melhor = Some((j as u32, d));
            }
        }
        let viz = melhor
            .map(|(j, d)| {
                (
                    format!(
                        "{j} ({}) a {:.3} m",
                        dono(j),
                        inicio[j as usize].distance(p0)
                    ),
                    d,
                )
            })
            .unwrap_or_default();
        let col = w
            .sim
            .colliders
            .iter()
            .map(|c| c.shape.signed_distance(p0).0 - r)
            .fold(f32::INFINITY, f32::min);
        let v1 = ps.vel[k];
        let _ = writeln!(
            s,
            "| {i} | ({:.2}, {:.2}, {:.2}) | {r:.3} | ({:.2}, {:.2}, {:.2}) | {} | {:.3} | {} |",
            p0.x,
            p0.y,
            p0.z,
            v1.x,
            v1.y,
            v1.z,
            viz.0,
            -viz.1,
            if col.is_finite() {
                format!("{col:.3}")
            } else {
                "—".into()
            }
        );
    }
    s
}
