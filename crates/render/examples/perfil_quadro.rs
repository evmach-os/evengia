//! Prints e tempos do quadro sem janela, pelo mesmo caminho do jogo: a engine numa thread própria
//! publica os quadros, e aqui se extrai, prepara e desenha em 1080p.
//!
//! ```text
//! perfil_quadro <projeto> [--cena cenas/x.scene.ron] [--qualidade alta] [--segundos 12]
//!     [--placa-solver compartilhada|separada|cpu] [--posicoes gpu|cpu] [--parado] [--marcar 400]
//! perfil_quadro <projeto> --prints <pasta> [--passos 90] [--horas 12,22] [--visao jogo|livre|geral]
//! ```
//!
//! Nos três modos, `--camera x,y,z,alvo_x,alvo_y,alvo_z` fixa a câmera e `--sem-agua-na-placa` desliga as alturas da água
//! na placa. `--jogador x,y,z` põe o jogador nesse ponto, e `--anda x,z` o faz andar enquanto se mede; com `--cintila`,
//! `--anda 1.4` move a câmera de lado a 1,4 m/s, e `--anda 0,1.4`, para a frente. De lado e
//! depressa, a folha que passa na frente do pixel também conta como piscar, até na imagem perfeita: com `--serrilhado`, a
//! mesma conta é feita na diferença para o quadro desenhado três vezes maior, e sobra só o defeito do desenho.
//! As línguas de fogo ficam de fora, porque mudam de forma de propósito; `--com-chamas` as inclui. Com `--tira <pasta>`, a medida de tempos também grava seis quadros seguidos, um a cada `--cada` (3).
//!
//! Nos prints, `--anda x,z` faz o jogador andar desde o passo 40, `--para N` o faz parar, e `--filme N` grava N quadros
//! seguidos no lugar das visões.
//!
//! `--vegetacao baixa|media|alta|ultra` desenha o gramado de folhas (padrão: `simples`, os tufos).
//!
//! A placa sai de `EVENGIA_PLACA`; sem ela, a mais potente. O projeto roda numa cópia temporária,
//! sem scripts.

use api::{Engine, EngineConfig, EngineHandle, EngineMode, ScriptHostMode};
use glam::{Quat, Vec3};
use render::{
    CameraPose, CameraRig, CameraSwitcher, ExtractCache, ExtractOptions, QualityPreset,
    RenderScene, Renderer, TempoEtapas, active_camera_pose_quadro, extract_quadro,
    overview_pose_quadro,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use world::quadro::QuadroPar;

type Erro = Box<dyn std::error::Error>;

const LARGURA: u32 = 1920;
const ALTURA: u32 = 1080;
/// Quantas vezes maior é o quadro de comparação de `--serrilhado`.
const FINO: u32 = 3;

fn arg(nome: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == nome)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn tem(nome: &str) -> bool {
    std::env::args().any(|a| a == nome)
}

fn copiar(de: &Path, para: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(para)?;
    for e in std::fs::read_dir(de)? {
        let e = e?;
        let alvo = para.join(e.file_name());
        if e.file_name() == ".evengia" {
            continue;
        }
        if e.file_type()?.is_dir() {
            copiar(&e.path(), &alvo)?;
        } else {
            std::fs::copy(e.path(), &alvo)?;
        }
    }
    Ok(())
}

/// Média, p95, p99 e média do 1% pior, pelas contas do painel do jogo.
fn linha(nome: &str, v: &[f64]) {
    use api::medidas::{percentil, piores};
    let media = v.iter().sum::<f64>() / v.len().max(1) as f64;
    let (a, b) = (
        percentil(&mut v.to_vec(), 0.95),
        percentil(&mut v.to_vec(), 0.99),
    );
    let pior = piores(v, 0.01).map_or_else(|| "—".into(), |x| format!("{x:.2}"));
    println!("  {nome:<22} {media:7.2} {a:7.2} {b:7.2} {pior:>7}");
}

/// `N` números separados por vírgula de uma opção.
fn numeros<const N: usize>(nome: &str) -> Option<[f32; N]> {
    let v: Vec<f32> = arg(nome)?
        .split(',')
        .filter_map(|x| x.parse().ok())
        .collect();
    v.try_into().ok()
}

/// Câmera fixa pedida em `--camera`.
fn camera_fixa(p: &CameraPose) -> Option<CameraPose> {
    let v: Vec<f32> = arg("--camera")?
        .split(',')
        .filter_map(|x| x.parse().ok())
        .collect();
    let [a, b, c, d, e, f] = v[..] else {
        return None;
    };
    let (olho, alvo) = (Vec3::new(a, b, c), Vec3::new(d, e, f));
    Some(CameraPose::look_at(olho, alvo, Vec3::Y, p.projection))
}

struct Banca {
    renderer: Renderer,
    cache: ExtractCache,
    rig: CameraRig,
    switcher: CameraSwitcher,
    projeto: PathBuf,
    posicoes_cpu: bool,
    mao: Vec<render::NaMao>,
    /// Desenha maior, para comparar (`--serrilhado`).
    fino: Option<Renderer>,
}

impl Banca {
    fn camera(&mut self, par: &QuadroPar, alpha: f32, dt: f32) -> CameraPose {
        active_camera_pose_quadro(par, alpha, &mut self.rig, &mut self.switcher, dt)
    }

    /// Câmera da partida: a ativa, se já segue o jogador; na abertura, a de primeira ou terceira
    /// pessoa da cena. Devolve também quem a câmera vê por dentro.
    fn da_partida(par: &QuadroPar, alpha: f32) -> Option<(CameraPose, Option<String>)> {
        use world::camera::CameraMode as M;
        let segue = |m: &M| matches!(m, M::Head { .. } | M::ThirdPerson { .. });
        let q = &*par.atual;
        let def = q
            .camera_ativa()
            .filter(|c| segue(&c.mode))
            .or_else(|| q.cameras.lista.iter().find(|c| segue(&c.mode)))?;
        let (alvo, dentro) = match &def.mode {
            M::Head { entity } => (Some(entity), Some(entity.clone())),
            M::ThirdPerson { target, .. } => (Some(target), None),
            _ => (None, None),
        };
        let vista =
            render::QuadroCameraView::new(par, alpha).ignoring_entity(alvo.map(String::as_str));
        let mut rig = CameraRig::new();
        let mut p = CameraPose::default();
        for _ in 0..60 {
            p = rig.evaluate(def, &vista, 1.0 / 60.0);
        }
        Some((p, dentro))
    }

    fn extrair(
        &mut self,
        par: &QuadroPar,
        alpha: f32,
        pose: &CameraPose,
        print: bool,
        dentro: Option<&str>,
    ) -> RenderScene {
        let opts = ExtractOptions {
            alpha: Some(alpha),
            projeto: Some(&self.projeto),
            esperar: print,
            primeira_pessoa: dentro,
            na_mao: &self.mao,
            sangue: render::Sangue::Normal,
            vegetacao: arg("--vegetacao")
                .and_then(|v| render::Vegetacao::por_nome(&v))
                .unwrap_or_default(),
            ..ExtractOptions::default()
        }
        .with_camera(pose);
        let mut cena = extract_quadro(par, &opts, &mut self.cache);
        if self.posicoes_cpu {
            cena.posicoes = None;
        }
        cena
    }
}

/// Vista por outro ângulo do que a câmera do jogo olha.
fn livre(p: &CameraPose) -> CameraPose {
    let alvo = p.position + p.forward() * 7.0;
    let lado = Quat::from_rotation_y(1.9) * (p.position - alvo);
    let olho = alvo + Vec3::new(lado.x, lado.y.abs() + 2.5, lado.z);
    CameraPose::look_at(olho, alvo, Vec3::Y, p.projection)
}

fn main() -> Result<(), Erro> {
    api::init_tracing();
    // quadros gravados pelo jogo (canal de controle, pedido `sequencia`)
    if let Some(p) = arg("--sequencia") {
        return cintila_sequencia(Path::new(&p));
    }
    let origem = PathBuf::from(
        std::env::args()
            .nth(1)
            .filter(|a| !a.starts_with("--"))
            .ok_or("diga a pasta do projeto")?,
    );
    let projeto = std::env::temp_dir().join(format!("evengia-perfil-{}", std::process::id()));
    copiar(&origem, &projeto)?;
    let r = rodar(&projeto, &origem);
    let _ = std::fs::remove_dir_all(&projeto);
    r
}

fn rodar(projeto: &Path, origem: &Path) -> Result<(), Erro> {
    let ctx = render::criar_contexto(render::placa::nome_do_ambiente().as_deref())?;
    match arg("--placa-solver").as_deref() {
        // o solver cria o dispositivo dele, na mesma placa ou em outra
        Some("separada") => {}
        Some("cpu") => {
            let _ = sim_core::gpu::enable_shared(false);
        }
        _ => render::entregar(&ctx),
    }
    let mut cfg = EngineConfig::new(projeto, EngineMode::Headless);
    cfg.scripts = ScriptHostMode::Off;
    cfg.cena = arg("--cena");
    let mut renderer = Renderer::novo(&ctx, wgpu::TextureFormat::Rgba8UnormSrgb);
    let q = arg("--qualidade").unwrap_or_else(|| "alta".into());
    renderer.set_quality(QualityPreset::por_nome(&q).ok_or("qualidade desconhecida")?);
    renderer.set_agua_na_placa(!tem("--sem-agua-na-placa"));
    let fino = tem("--serrilhado").then(|| {
        let mut r = Renderer::novo(&ctx, wgpu::TextureFormat::Rgba8UnormSrgb);
        r.set_quality(renderer.quality());
        r.set_sequencia(true);
        r
    });
    let banca = Banca {
        fino,
        renderer,
        cache: ExtractCache::new(),
        rig: CameraRig::new(),
        switcher: CameraSwitcher::new(""),
        projeto: projeto.to_path_buf(),
        posicoes_cpu: arg("--posicoes").as_deref() == Some("cpu"),
        // mãos e arma presas à câmera: --mao assets/maos_rifle.glb [--clipe parado --t 0.3]
        mao: arg("--mao")
            .map(|modelo| render::NaMao {
                modelo,
                local: glam::Mat4::from_translation(Vec3::new(0.18, -0.20, -0.35)),
                campo: 55f32.to_radians(),
                clipes: vec![render::ClipeNaMao {
                    nome: arg("--clipe").unwrap_or_else(|| "parado".into()),
                    t: arg("--t").and_then(|v| v.parse().ok()).unwrap_or(0.0),
                    repetir: true,
                    peso: 1.0,
                }],
            })
            .into_iter()
            .collect(),
    };
    let nome = format!(
        "{}{}",
        origem
            .file_name()
            .map_or("cena".into(), |n| n.to_string_lossy()),
        cfg.cena
            .as_deref()
            .and_then(|c| Path::new(c).file_name())
            .map(|c| format!("-{}", c.to_string_lossy().split('.').next().unwrap_or("")))
            .unwrap_or_default()
    );
    println!("== {nome} · {} · {q}", ctx.info.name);
    if let Some(p) = arg("--cintila") {
        return cintila(banca, cfg, &nome, Path::new(&p));
    }
    match arg("--prints") {
        Some(p) => prints(banca, cfg, &nome, Path::new(&p)),
        None => tempos(banca, cfg),
    }
}

/// A mesma medida nos quadros do jogo aberto: `--sequencia ARQUIVO.rgba --tamanho LxA`. O mapa de
/// calor sai ao lado do arquivo.
fn cintila_sequencia(arquivo: &Path) -> Result<(), Erro> {
    use render::cintilacao::MedidorCintilacao;
    use std::io::Read;
    let tamanho = arg("--tamanho").ok_or("diga --tamanho LxA")?;
    let (w, h) = tamanho.split_once('x').ok_or("--tamanho é LxA")?;
    let (w, h): (u32, u32) = (w.parse()?, h.parse()?);
    let mut f = std::io::BufReader::new(std::fs::File::open(arquivo)?);
    let mut m = MedidorCintilacao::default();
    let mut quadros = 0;
    let mut img = render::RgbaImage::new(w, h);
    while f.read_exact(&mut img).is_ok() {
        m.quadro(&img);
        quadros += 1;
    }
    if quadros < 3 {
        return Err("a sequência precisa de três quadros ou mais".into());
    }
    m.mapa().save(arquivo.with_extension("png"))?;
    println!(
        "  {quadros} quadros: {:.4}% dos pixels piscam",
        m.fracao() * 100.0
    );
    Ok(())
}

/// 60 quadros seguidos com o jogo andando, câmera parada e em movimento lento: mede os pixels que
/// vão e voltam e grava o mapa de calor de cada caso.
fn cintila(mut b: Banca, cfg: EngineConfig, nome: &str, pasta: &Path) -> Result<(), Erro> {
    use render::cintilacao::MedidorCintilacao;
    std::fs::create_dir_all(pasta)?;
    let limite: f64 = arg("--limite")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0005);
    let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
    let mut publicador = world::quadro::Publicador::new();
    for _ in 0..30 {
        eng.step(1);
    }
    publicador.publicar(eng.world(), Default::default(), None);
    let par = publicador.vitrine().par();
    let do_jogo = b.camera(&par, 1.0, 1.0 / 60.0);
    let (base, dentro) = Banca::da_partida(&par, 1.0).unwrap_or((do_jogo, None));
    let (base, dentro) = camera_fixa(&base).map_or((base, dentro), |c| (c, None));
    // monta tudo antes de medir
    drop(b.extrair(&par, 1.0, &base, true, dentro.as_deref()));
    // como na tela, com o acúmulo no tempo
    b.renderer.set_sequencia(true);
    let mut ruim = false;
    // `--quadros 40..43`: grava esses quadros de cada caso
    let guarda = arg("--quadros")
        .and_then(|v| {
            let (a, b) = v.split_once("..")?;
            Some(a.parse().ok()?..b.parse().ok()?)
        })
        .unwrap_or(0..0);
    // `--anda 1.4`: de lado a esta velocidade, m/s, no lugar dos 4 mm por quadro; `--anda 0,1.4`: para a frente
    let passo = numeros::<1>("--anda").map_or(0.004, |[v]| v / 60.0);
    let (passo, frente) = numeros("--anda").map_or((passo, 0.0), |[l, f]| (l / 60.0, f / 60.0));
    let com_chamas = tem("--com-chamas");
    for (caso, anda) in [("parada", false), ("lenta", true)] {
        let mut m = MedidorCintilacao::default();
        let mut serrilha = MedidorCintilacao::default();
        let mut perfeita = MedidorCintilacao::default();
        for k in 0..60usize {
            // dois quadros por passo, como o jogo a 60 Hz com passo de 30
            if k.is_multiple_of(2) && !tem("--congelado") {
                eng.step(1);
                publicador.publicar(eng.world(), Default::default(), None);
            }
            let par = publicador.vitrine().par();
            let alpha = if k.is_multiple_of(2) { 0.5 } else { 1.0 };
            let mut pose = base;
            if anda {
                let reto = pose.forward().with_y(0.0).normalize_or_zero();
                pose.position += pose.right() * passo * k as f32 + Vec3::Y * 0.0015 * k as f32;
                pose.position += reto * frente * k as f32;
                pose.rotation = Quat::from_rotation_y(0.00025 * k as f32) * pose.rotation;
            }
            let mut cena = b.extrair(&par, alpha, &pose, false, dentro.as_deref());
            // riscos de chuva, estrelas e línguas de fogo mudam a cada quadro de propósito (`--com-chamas` as mede)
            cena.environment.rain = 0.0;
            if !com_chamas {
                cena.chamas.clear();
            }
            let img = b.renderer.render_to_rgba(&cena, &pose, 1280, 720)?;
            if let Some(r) = &mut b.fino {
                let grande = r.render_to_rgba(&cena, &pose, 1280 * FINO, 720 * FINO)?;
                let certo = image::imageops::thumbnail(&grande, 1280, 720);
                perfeita.quadro(&certo);
                let mut resto = img.clone();
                for (p, c) in resto.pixels_mut().zip(certo.pixels()) {
                    for k in 0..3 {
                        let d = i16::from(p.0[k]) - i16::from(c.0[k]);
                        p.0[k] = (128 + d).clamp(0, 255) as u8;
                    }
                }
                serrilha.quadro(&resto);
            }
            if guarda.contains(&k) {
                img.save(pasta.join(format!("{nome}-{caso}-q{k}.png")))?;
            }
            m.quadro(&img);
            b.cache.recycle(cena);
        }
        let f = m.fracao();
        ruim |= f > limite;
        println!(
            "  câmera {caso:<7} {:.4}% dos pixels piscam (limite {:.4}%)",
            f * 100.0,
            limite * 100.0
        );
        m.mapa().save(pasta.join(format!("{nome}-{caso}.png")))?;
        if b.fino.is_some() {
            println!(
                "  {:.4}% por serrilhado; a imagem perfeita pisca {:.4}%; {:.4}% piscam só aqui",
                serrilha.fracao() * 100.0,
                perfeita.fracao() * 100.0,
                m.fracao_so_aqui(&perfeita) * 100.0
            );
            serrilha
                .mapa()
                .save(pasta.join(format!("{nome}-{caso}-serrilhado.png")))?;
        }
    }
    if ruim {
        Err("cintilação acima do limite".into())
    } else {
        Ok(())
    }
}

/// Um mostruário das marcas no chão, em volta da origem.
fn amostra_de_marcas(b: &mut Banca, agora: f64) {
    use render::{Marca, TipoMarca as T};
    let sangue = Vec3::new(0.28, 0.015, 0.012);
    let tipos = [
        (T::Bala, Vec3::splat(0.45), 0.12),
        (T::Lasca, Vec3::new(0.5, 0.32, 0.16), 0.2),
        (T::Amassado, Vec3::splat(0.4), 0.15),
        (T::Estilhaco, Vec3::splat(0.8), 0.35),
        (T::Queimado, Vec3::ZERO, 0.45),
        (T::Respingo, sangue, 0.4),
        (T::Poca, sangue, 0.45),
        (T::Pegada, Vec3::new(0.06, 0.04, 0.025), 0.14),
        (T::Pneu, Vec3::splat(0.02), 0.2),
    ];
    for (k, (tipo, cor, raio)) in tipos.into_iter().enumerate() {
        b.cache.marcas_mut().registrar(
            Marca {
                tipo,
                ponto: Vec3::new((k % 3) as f32 - 1.0, 0.0, (k / 3) as f32 - 1.0),
                normal: Vec3::Y,
                direcao: Vec3::new(0.3, 0.0, 1.0),
                raio,
                cor,
                ..Marca::default()
            },
            agora - 8.0,
        );
    }
}

/// `n` marcas de todos os tipos no chão à frente da câmera, umas por cima das outras: o caso caro.
fn encher_de_marcas(b: &mut Banca, n: usize, pose: &CameraPose, agora: f64) {
    use render::{Marca, TipoMarca as T};
    let tipos = [
        (T::Bala, 0.12),
        (T::Lasca, 0.2),
        (T::Amassado, 0.15),
        (T::Estilhaco, 0.35),
        (T::Cova, 0.25),
        (T::Respingo, 0.4),
        (T::Poca, 0.45),
        (T::Queimado, 0.45),
    ];
    let frente = Vec3::new(pose.forward().x, 0.0, pose.forward().z).normalize_or(Vec3::NEG_Z);
    let lado = frente.cross(Vec3::Y);
    b.cache.marcas_mut().set_teto(n);
    for k in 0..n {
        let (tipo, raio) = tipos[k % tipos.len()];
        let ponto = pose.position - Vec3::Y * 1.6
            + frente * (1.5 + 0.3 * (k / 20) as f32)
            + lado * (0.3 * ((k % 20) as f32 - 9.5));
        b.cache.marcas_mut().registrar(
            Marca {
                tipo,
                ponto,
                raio,
                cor: Vec3::new(0.3, 0.1, 0.08),
                ..Marca::default()
            },
            agora,
        );
    }
}

fn prints(mut b: Banca, cfg: EngineConfig, nome: &str, pasta: &Path) -> Result<(), Erro> {
    std::fs::create_dir_all(pasta)?;
    let passos: usize = arg("--passos").and_then(|v| v.parse().ok()).unwrap_or(90);
    let mut eng = Engine::open(cfg).map_err(|e| e.to_string())?;
    let jogador = eng.scene().game.jogador.clone();
    if let (Some(id), Some([x, y, z])) = (&jogador, numeros("--jogador")) {
        let t = sim_core::Transform {
            translation: Vec3::new(x, y, z),
            ..Default::default()
        };
        eng.apply_input(api::ext::comando_mover(id, &t))
            .map_err(|e| e.to_string())?;
    }
    let mut publicador = world::quadro::Publicador::new();
    // `--acelera 0.45`: o carro do jogador anda pela cena (sem scripts, ninguém mais o dirige)
    let acelera: Option<f32> = arg("--acelera").and_then(|v| v.parse().ok());
    let anda = numeros::<2>("--anda");
    let mover = |eng: &mut Engine, [x, z]: [f32; 2]| {
        let Some(id) = &jogador else {
            return Ok(());
        };
        eng.apply_input(world::InputEvent::Acao {
            entidade: id.clone(),
            acao: "mover".into(),
            valor: 1.0,
            eixo: glam::Vec2::new(x, z),
            params: Default::default(),
        })
        .map_err(|e| e.to_string())
    };
    for k in 0..passos {
        // assentado no chão, começa a andar; `--para 200` o faz parar nesse passo
        if let Some(a) = anda.filter(|_| k == 40) {
            mover(&mut eng, a)?;
        }
        if arg("--para").and_then(|v| v.parse().ok()) == Some(k) {
            mover(&mut eng, [0.0; 2])?;
        }
        if let Some(valor) = acelera.filter(|_| k == 60) {
            eng.apply_input(world::InputEvent::Acao {
                entidade: "jogador".into(),
                acao: "acelerar".into(),
                valor,
                eixo: glam::Vec2::ZERO,
                params: Default::default(),
            })
            .map_err(|e| e.to_string())?;
        }
        eng.step(1);
        if k + 2 >= passos {
            publicador.publicar(eng.world(), Default::default(), None);
        }
    }
    let par = publicador.vitrine().par();
    let alpha = 0.5;
    if tem("--marcas") {
        amostra_de_marcas(&mut b, par.atual.tempo_s);
    }
    let mut do_jogo = b.camera(&par, alpha, 0.0);
    for _ in 0..90 {
        do_jogo = b.camera(&par, alpha, 1.0 / 60.0);
    }
    let (na_partida, dentro) = Banca::da_partida(&par, alpha).unwrap_or((do_jogo, None));
    let (na_partida, dentro) = camera_fixa(&na_partida).map_or((na_partida, dentro), |c| (c, None));
    // `--filme 300`: tantos quadros seguidos, dois passos por quadro (30 por segundo), numerados na pasta
    if let Some(n) = arg("--filme").and_then(|v| v.parse::<usize>().ok()) {
        let para: Option<usize> = arg("--para").and_then(|v| v.parse().ok());
        let hora: Option<f32> = arg("--horas").and_then(|h| h.parse().ok());
        // `--camera-anda 1.4,0`: a câmera anda (lado, frente), m/s, à mesma altura do chão, um passo por quadro a 60
        if let Some([lado, frente]) = numeros::<2>("--camera-anda") {
            let mut par = publicador.vitrine().par();
            let altura = |par: &QuadroPar, p: Vec3| par.atual.chao_abaixo(p + Vec3::Y * 3.0, 40.0);
            let olhos = na_partida.position.y
                - altura(&par, na_partida.position).ok_or("sem chão debaixo da câmera")?;
            drop(b.extrair(&par, 1.0, &na_partida, true, None));
            b.renderer.set_sequencia(true);
            let reto = na_partida.forward().with_y(0.0).normalize_or_zero();
            for q in 0..n {
                eng.step(1);
                publicador.publicar(eng.world(), Default::default(), None);
                par = publicador.vitrine().par();
                let mut pose = na_partida;
                pose.position += (pose.right() * lado + reto * frente) * (q as f32 / 60.0);
                pose.position.y =
                    altura(&par, pose.position).map_or(pose.position.y, |y| y + olhos);
                let mut cena = b.extrair(&par, 1.0, &pose, true, None);
                if let Some(h) = hora {
                    cena.environment.time_of_day = h;
                }
                let img = b.renderer.render_to_rgba(&cena, &pose, LARGURA, ALTURA)?;
                img.save(pasta.join(format!("q{q:04}.png")))?;
                b.cache.recycle(cena);
            }
            return Ok(());
        }
        for q in 0..n {
            if para.is_some_and(|p| p >= passos && (p - passos) / 2 == q) {
                mover(&mut eng, [0.0; 2])?;
            }
            for _ in 0..2 {
                eng.step(1);
                publicador.publicar(eng.world(), Default::default(), None);
            }
            let par = publicador.vitrine().par();
            let mut cena = b.extrair(&par, 1.0, &na_partida, true, None);
            if let Some(h) = hora {
                cena.environment.time_of_day = h;
            }
            let png = (b.renderer).render_to_png(&cena, &na_partida, LARGURA, ALTURA)?;
            std::fs::write(pasta.join(format!("q{q:04}.png")), png)?;
            b.cache.recycle(cena);
        }
        return Ok(());
    }
    let visoes = arg("--visao").unwrap_or_else(|| "jogo,livre".into());
    let horas = arg("--horas").unwrap_or_default();
    for v in visoes.split(',') {
        let pose = match v {
            "livre" => livre(&na_partida),
            "geral" => overview_pose_quadro(&par.atual),
            "abertura" => do_jogo,
            _ => na_partida,
        };
        for h in horas.split(',') {
            let mut cena = b.extrair(
                &par,
                alpha,
                &pose,
                true,
                dentro.as_deref().filter(|_| v == "jogo"),
            );
            if let Ok(h) = h.parse::<f32>() {
                cena.environment.time_of_day = h;
            }
            let png = b.renderer.render_to_png(&cena, &pose, LARGURA, ALTURA)?;
            let st = *b.renderer.last_stats();
            let arq = pasta.join(format!(
                "{nome}-{v}{}{h}.png",
                if h.is_empty() { "" } else { "-h" }
            ));
            std::fs::write(&arq, png)?;
            println!(
                "{}: {} partículas ({} gás, {} líquidas, solver {}), {} objetos (+{} fora), {} modelos, {} sprites, {} emissores, {} luzes, câmera {:.1}, {} blocos com memória",
                arq.display(),
                st.opaque_particles,
                st.gas_particles,
                st.liquid_particles,
                st.gpu_positions,
                st.visual_meshes,
                st.culled_meshes,
                st.model_parts,
                st.sprites,
                st.emitters,
                st.lights,
                pose.position,
                par.atual.memoria.blocos().len()
            );
            b.cache.recycle(cena);
        }
    }
    Ok(())
}

fn tempos(mut b: Banca, cfg: EngineConfig) -> Result<(), Erro> {
    let segundos: f32 = arg("--segundos")
        .and_then(|v| v.parse().ok())
        .unwrap_or(12.0);
    // `--aquece 12`: segundos do começo que não contam, até as montagens assentarem
    let aquece: f32 =
        (arg("--aquece").and_then(|v| v.parse().ok())).unwrap_or(2.0f32.min(segundos * 0.3));
    let mut cfg = cfg;
    cfg.tocando = Some(!tem("--parado"));
    let h = EngineHandle::open(cfg).map_err(|e| e.to_string())?;
    let (device, queue) = (b.renderer.device().clone(), b.renderer.queue().clone());
    let alvo = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("banca"),
        size: wgpu::Extent3d {
            width: LARGURA,
            height: ALTURA,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let vista = alvo.create_view(&wgpu::TextureViewDescriptor::default());
    let quadro = Duration::from_secs_f64(1.0 / 60.0);
    let tira = arg("--tira");
    let cada: usize = (arg("--cada").and_then(|v| v.parse().ok()))
        .unwrap_or(3)
        .max(1);
    let (mut fotos, mut espera) = (Vec::new(), 0);
    // malhas da água trocadas, e desde quando (e de que conta da placa) se mede
    let (mut malhas_novas, mut desde) = (0, None);
    // `--jogador x,y,z` leva o jogador até lá; `--anda x,z` o faz andar para esse lado
    let jogador = h.with(|e| e.scene().game.jogador.clone());
    if let (Some(id), Some([x, y, z])) = (&jogador, numeros("--jogador")) {
        let t = sim_core::Transform {
            translation: Vec3::new(x, y, z),
            ..Default::default()
        };
        h.queue_input(api::ext::comando_mover(id, &t));
    }
    if let (Some(id), Some([x, z])) = (&jogador, numeros("--anda")) {
        h.queue_input(world::InputEvent::Acao {
            entidade: id.clone(),
            acao: "mover".into(),
            valor: 1.0,
            eixo: glam::Vec2::new(x, z),
            params: Default::default(),
        });
    }
    let mut m: [Vec<f64>; 8] = Default::default();
    let mut malhas: [Vec<f64>; 6] = Default::default();
    let mut gpu: [Vec<f64>; 10] = Default::default();
    let mut primeiro = 0.0;
    let mut relogio = world::RelogioExibicao::default();
    let ini = Instant::now();
    let passo_ini = h.quadro().atual.passo;
    let (mut n, mut pior) = (0usize, (0.0, String::new()));
    let mut na_gpu = 0usize;
    let marcar: Option<usize> = arg("--marcar").and_then(|v| v.parse().ok());
    let (mut marcada, mut na_cena) = (false, 0);
    while ini.elapsed().as_secs_f32() < segundos {
        let t0 = Instant::now();
        // sem sincronia vertical, como o jogo com a taxa livre
        let par = h.quadro_na_tela(&mut relogio, None);
        let alpha = par.alpha();
        let mut pose = b.camera(&par, alpha, 1.0 / 60.0);
        if let Some(n) = marcar {
            if let Some((p, _)) = Banca::da_partida(&par, alpha) {
                pose = p;
            }
            pose.rotation *= Quat::from_rotation_x(-0.35);
            if !marcada && ini.elapsed().as_secs_f32() > 0.5 {
                marcada = true;
                encher_de_marcas(&mut b, n, &pose, par.atual.tempo_s);
            }
        }
        let fixa = camera_fixa(&pose);
        pose = fixa.unwrap_or(pose);
        // a câmera varre a cena devagar: o descarte e as sombras mudam a cada quadro
        if fixa.is_none() && par.atual.dim == sim_core::Dim::D3 {
            pose.rotation = Quat::from_rotation_y((ini.elapsed().as_secs_f32() * 0.8).sin() * 0.5)
                * pose.rotation;
        }
        let t_camera = t0.elapsed();
        let cena = b.extrair(
            &par,
            alpha,
            &pose,
            false,
            render::entidade_em_primeira_pessoa(&par.atual).filter(|_| fixa.is_none()),
        );
        let t_extracao = t0.elapsed() - t_camera;
        na_cena = na_cena.max(cena.marcas.len());
        b.renderer.render(&cena, &pose, &vista, LARGURA, ALTURA)?;
        let t_cpu = t0.elapsed();
        let fim = queue.submit([]);
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: Some(fim),
            timeout: None,
        });
        let total = t0.elapsed();
        let st = *b.renderer.last_stats();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        n += 1;
        if ini.elapsed().as_secs_f32() > aquece {
            desde.get_or_insert((Instant::now(), st.surface_heights));
            malhas_novas += usize::from(!st.surface_cached);
        }
        if n == 1 {
            primeiro = ms(t_cpu);
        }
        // dois segundos para as montagens assentarem
        if ini.elapsed().as_secs_f32() > aquece {
            let ms_quadro = b.cache.mesh_stats();
            let ex = *b.cache.stats();
            for (v, x) in m.iter_mut().zip([
                ms(t_camera),
                ms(t_extracao),
                st.cpu_ms,
                st.encode_ms,
                st.submit_ms,
                ms(t_cpu),
                ms(total),
                st.surface_ms,
            ]) {
                v.push(x);
            }
            for (v, x) in malhas.iter_mut().zip([
                ex.particles_ms,
                ms_quadro.skin_ms,
                ms_quadro.pieces_ms,
                ms_quadro.outside_ms,
                ms_quadro.solids_ms,
                ex.static_ms,
            ]) {
                v.push(x);
            }
            if let Some(e) = st.etapas {
                let TempoEtapas {
                    agua,
                    sombras,
                    opaca,
                    fogo,
                    transparente,
                    temporal,
                    camadas,
                    bloom,
                    composicao,
                } = e;
                for (v, x) in gpu.iter_mut().zip([
                    agua,
                    sombras,
                    opaca,
                    fogo,
                    transparente,
                    temporal,
                    camadas,
                    bloom,
                    composicao,
                    e.total(),
                ]) {
                    v.push(x);
                }
            }
            na_gpu += usize::from(st.gpu_positions);
            if ms(total) > pior.0 {
                pior = (ms(total), format!("{:?} {ex:?} {ms_quadro:?}", st));
            }
        }
        b.cache.recycle(cena);
        // a cópia para a CPU atrasa um pouco o quadro seguinte: com `--tira` os tempos não valem
        if let Some(p) = tira.as_deref()
            && ini.elapsed().as_secs_f32() > segundos * 0.6
            && fotos.len() < 6
        {
            if espera == 0 {
                let mut c = render::CapturaQuadro::default();
                c.pedir(&device, &queue, &alvo)?;
                let img = c.pegar(&device, true).ok_or("sem captura")??;
                fotos.push((img, st.surface_heights, malhas_novas));
                espera = cada;
                if fotos.len() == 6 {
                    std::fs::create_dir_all(p)?;
                    for (k, (img, vezes, malhas)) in fotos.iter().enumerate() {
                        img.save(Path::new(p).join(format!("tira{k}.png")))?;
                        println!("  tira {k}: {vezes} alturas na placa, {malhas} malhas");
                    }
                }
            }
            espera -= 1;
        }
        if let Some(r) = quadro.checked_sub(t0.elapsed()) {
            std::thread::sleep(r);
        }
    }
    let st = *b.renderer.last_stats();
    let par = h.quadro();
    println!(
        "  {} partículas, {} quadros, {} passos, posições na GPU em {na_gpu}, primeiro quadro {primeiro:.1} ms",
        par.atual.particulas.vivas().count(),
        n,
        par.atual.passo - passo_ini
    );
    println!(
        "  {:<22} {:>7} {:>7} {:>7} {:>7}",
        "ms", "média", "p95", "p99", "1% pior"
    );
    for (nome, v) in [
        "câmera",
        "extração",
        "preparo",
        "gravação",
        "envio à fila",
        "CPU do quadro",
        "TOTAL (CPU + GPU)",
        "tarefa da água",
    ]
    .iter()
    .zip(&m)
    {
        linha(nome, v);
    }
    for (nome, v) in [
        "· partículas",
        "· corpos",
        "· peças e plantas",
        "· fora",
        "· folhas e soltos",
        "· terreno",
    ]
    .iter()
    .zip(&malhas)
    {
        linha(nome, v);
    }
    for (nome, v) in [
        "GPU alturas da água",
        "GPU sombras",
        "GPU opaca",
        "GPU ar do fogo",
        "GPU transparente",
        "GPU temporal",
        "GPU camadas",
        "GPU bloom",
        "GPU composição",
        "GPU total",
    ]
    .iter()
    .zip(&gpu)
    {
        linha(nome, v);
    }
    println!(
        "  {} desenhos, {} objetos (+{} fora), {} triângulos + {} terreno + {} água, {} modelos, {} luzes, {} KB de poses",
        st.draw_calls,
        st.visual_meshes,
        st.culled_meshes,
        st.visual_triangles,
        st.terrain_triangles,
        st.water_triangles,
        st.model_parts,
        st.lights,
        st.uploaded_pose_bytes / 1024
    );
    if let Some((t, antes)) = desde {
        let s = t.elapsed().as_secs_f64();
        println!(
            "  água por segundo: {:.1} malhas, {:.1} alturas na placa",
            malhas_novas as f64 / s,
            (st.surface_heights - antes) as f64 / s
        );
    }
    if marcar.is_some() {
        println!("  {na_cena} marcas na cena");
    }
    if tem("--pior") {
        println!("  pior: {:.1} ms {}", pior.0, pior.1);
    }
    h.shutdown();
    Ok(())
}
