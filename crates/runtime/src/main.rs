//! `evengia-runtime`: o jogo sem editor. Abre o projeto em modo Runtime (simulação, API gRPC local
//! e host de scripts C# em threads próprias), mostra a interface do projeto (`ui/*.ui.ron`,
//! recarga a quente) e liga entrada, render, áudio, saves e opções do jogador.
//!
//! ```text
//! evengia-runtime --projeto P [--cena C] [--janela 1280x720|tela-cheia]
//!                 [--qualidade baixa|media|alta|ultra|auto] [--placa NOME]
//!                 [--controle ANUNCIO] [--frames N] [--entrada roteiro.ron]
//!                 [--print-a-cada N PASTA] [--audio-offline saida.wav] [--porta N]
//!                 [--sem-scripts] [--dados-jogador PASTA] [--saves PASTA] [--desempenho]
//!                 [--sem-vsync] [--modbridge [ENDEREÇO]]
//! ```
//!
//! Com `jogo.ron` ao lado do executável, este é um jogo exportado ([`exportado`]): abre sozinho e
//! ignora as opções de desenvolvimento.
//!
//! No Windows, a versão de lançamento não abre console; a de desenvolvimento escreve no terminal
//! de quem a chamou.

#![warn(missing_docs)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod abertura;
mod aplicacao;
mod app;
mod args;
mod atendimento;
mod camera_salva;
mod captura;
mod carregamento;
mod combate;
mod controles;
mod dados;
mod entrada;
mod etapas;
mod exportado;
mod janela;
mod leitura;
mod medidas;
mod observador;
mod opcoes;
mod placa;
mod ponte;
mod prints;
mod reserva;
mod roteiro;
mod saves;
mod sequencia;
mod sobreposicao;
mod som;
mod ui_padrao;
mod versoes;
mod visao;

/// Marca de como este executável foi compilado: o exportador recusa o de desenvolvimento, que roda o jogo
/// mais de duas vezes mais devagar. `main` a usa, ou o ligador a tiraria do arquivo.
static PERFIL: &[u8] = if cfg!(debug_assertions) {
    b"evengia-runtime:perfil:desenvolvimento;"
} else {
    b"evengia-runtime:perfil:lancamento;"
};

use aplicacao::{Aplicacao, Inicio};
use args::{Args, Janela};
use clap::Parser;
use exportado::JogoExportado;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Liga a saída ao terminal de quem chamou. Só faz diferença na versão de lançamento, que não
/// tem console; saída redirecionada para arquivo ou canal continua valendo.
#[cfg(all(windows, not(debug_assertions)))]
fn usar_terminal_do_pai() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AttachConsole(processo: u32) -> i32;
    }
    const PAI: u32 = u32::MAX;
    // SAFETY: a função só recebe um número; sem terminal no pai, devolve 0 e nada muda.
    unsafe {
        AttachConsole(PAI);
    }
}

#[cfg(not(all(windows, not(debug_assertions))))]
fn usar_terminal_do_pai() {}

/// Arquivo de log do jogo exportado; o da execução anterior fica guardado ao lado.
fn arquivo_de_log(pasta: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(pasta)?;
    let atual = pasta.join("jogo.log");
    if atual.is_file() {
        std::fs::rename(&atual, pasta.join("jogo.anterior.log"))?;
    }
    std::fs::File::create(atual)
}

/// Assinante de logs: terminal (filtro `--log`/`RUST_LOG`) ou, no jogo exportado, um arquivo; e o
/// buffer de logs da `api`.
///
/// Se a sessão anterior caiu, as últimas linhas dela vão para o fim de `jogo.anterior.log` (jogo exportado) ou para
/// `<projeto>/.evengia/queda.log`.
fn iniciar_logs(filtro: Option<&str>, exportado: Option<&JogoExportado>, projeto: &Path) {
    use tracing_subscriber::Layer as _;
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let padrao =
        "info,wgpu_core=warn,wgpu_hal=warn,naga=warn,egui_wgpu=warn,eframe=warn,gilrs=warn";
    let texto = filtro
        .map(str::to_string)
        .or_else(|| {
            std::env::var("RUST_LOG")
                .ok()
                .filter(|_| exportado.is_none())
        })
        .unwrap_or_else(|| padrao.to_string());
    let filtro = tracing_subscriber::EnvFilter::try_new(&texto)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(padrao));
    let pasta = exportado.map_or_else(|| projeto.join(".evengia"), JogoExportado::logs);
    let anel = pasta.join("ultimas-linhas.log");
    let queda = api::saida::Fim::da_queda(&anel);
    // sem projeto nem jogo exportado não há onde guardar; e com outro jogo aberto na mesma pasta, o anel é dele
    let fim = pasta
        .parent()
        .filter(|p| exportado.is_some() || p.join(world::project::MANIFEST_FILE).is_file())
        .and_then(|_| api::saida::Fim::criar(&anel).ok());
    let arquivo = exportado.and_then(|j| arquivo_de_log(&j.logs()).ok());
    let mut avisar = None;
    if let Some(linhas) = queda.filter(|_| fim.is_some()) {
        let destino = pasta.join(match exportado {
            Some(_) => "jogo.anterior.log",
            None => "queda.log",
        });
        let r = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&destino)
            .and_then(|mut f| {
                use std::io::Write as _;
                write!(
                    f,
                    "\n--- últimas linhas antes de o jogo cair ou ser encerrado à força ---\n{linhas}"
                )
            });
        avisar = r.is_ok().then_some(destino);
    }
    let saida = match arquivo {
        Some(a) => tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(api::saida::Saida::nova(a, fim))
            .boxed(),
        None => tracing_subscriber::fmt::layer()
            .with_writer(api::saida::Saida::nova(std::io::stdout(), fim))
            .with_target(false)
            .boxed(),
    }
    .with_filter(filtro);
    let buffer = api::LogLayer::new(api::LogBuffer::global(), api::LogLevel::Trace).with_filter(
        tracing_subscriber::EnvFilter::new(
            "info,api=debug,world=debug,game=debug,evengia_runtime=debug",
        ),
    );
    let _ = tracing_subscriber::registry()
        .with(saida)
        .with(buffer)
        .try_init();
    if let Some(d) = avisar {
        tracing::warn!(
            "o jogo caiu, ou foi encerrado à força, na última vez; as últimas linhas estão em {}",
            d.display()
        );
    }
}

/// Põe os pânicos no log (e, por ele, nos erros do canal de controle).
fn registrar_panicos() {
    let padrao = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let onde = p.location().map(|l| format!("{}:{}", l.file(), l.line()));
        tracing::error!(
            "pânico em {}: {}",
            onde.unwrap_or_default(),
            abertura::texto_do_panico(p.payload())
        );
        api::saida::esvaziar(std::time::Duration::from_secs(2));
        padrao(p);
    }));
}

/// Opções do jogador, lidas antes de a janela nascer: a placa, a tela cheia e a sincronia vertical
/// são dela.
fn opcoes_de_janela(
    args: &Args,
    exportado: Option<&JogoExportado>,
    projeto: &str,
) -> opcoes::Opcoes {
    let pasta = exportado
        .map(|j| j.dados.clone())
        .or_else(|| args.dados_jogador.clone())
        .or_else(|| {
            game::ActionMap::player_path(projeto).and_then(|p| p.parent().map(Path::to_path_buf))
        });
    opcoes::Opcoes::carregar(opcoes::arquivo_opcoes(pasta.as_deref()).as_deref()).0
}

fn main() -> anyhow::Result<()> {
    std::hint::black_box(PERFIL);
    let _log = api::saida::EsvaziarNoFim;
    // antes de qualquer thread: a chave não pode passar para o host C# nem para outro filho
    let chave = std::env::var(runtime::controle::ENV_CHAVE).ok();
    // SAFETY: nenhuma outra thread existe ainda.
    unsafe { std::env::remove_var(runtime::controle::ENV_CHAVE) };

    let exportado = JogoExportado::procurar();
    let (args, ignoradas) = match &exportado {
        Ok(None) => {
            usar_terminal_do_pai();
            (Args::parse(), Vec::new())
        }
        // com o manifesto quebrado, nada da linha de comando vale
        Ok(Some(j)) => Args::do_jogo_exportado(&j.instalado_em, std::env::args().skip(1)),
        Err(_) => (Args::so_projeto(Path::new("")), Vec::new()),
    };
    let e_exportado = !matches!(exportado, Ok(None));
    iniciar_logs(
        args.log.as_deref(),
        exportado.as_ref().ok().and_then(Option::as_ref),
        &args.projeto,
    );
    registrar_panicos();
    tracing::info!("dados do usuário em {}", pastas::pastas());
    scripts::registrar();
    if !ignoradas.is_empty() {
        tracing::warn!(
            "opções ignoradas no jogo exportado: {}",
            ignoradas.join(" ")
        );
    }
    let janela = args.janela()?;
    args.prints()?;
    args.ritmo()?;
    let (nome, erro, exportado) = match exportado {
        Ok(Some(j)) => (j.manifesto.nome.clone(), None, Some(j)),
        Ok(None) => {
            let (p, _) = world::Project::open(&args.projeto)
                .map_err(|e| anyhow::anyhow!("abrir o projeto {}: {e}", args.projeto.display()))?;
            (p.manifesto.nome, None, None)
        }
        Err(e) => ("o jogo".to_string(), Some(e), None),
    };
    let titulo = if e_exportado {
        nome.clone()
    } else {
        format!("{nome} — Evengia")
    };
    let titulo = if !e_exportado && args.controlado() {
        format!("{titulo} — controlado por teste")
    } else {
        titulo
    };
    let salvas = opcoes_de_janela(&args, exportado.as_ref(), &nome);
    let das_opcoes = salvas.texto(ui::data::PREF_PLACA);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(titulo)
        .with_min_inner_size([320.0, 200.0]);
    // a preferência vale quando a linha de comando não disse o tamanho e há alguém jogando
    let automatico = args.controle.is_some() || args.entrada.is_some() || args.frames.is_some();
    let janela =
        if args.janela.is_none() && !automatico && salvas.bool(ui::data::PREF_TELA_CHEIA, false) {
            Janela::TelaCheia
        } else {
            janela
        };
    viewport = match janela {
        Janela::Tamanho(w, h) => viewport.with_inner_size([w as f32, h as f32]),
        Janela::TelaCheia => viewport.with_fullscreen(true),
    };
    if e_exportado
        && let Some(i) = std::env::current_exe()
            .ok()
            .and_then(|exe| exportar::icone::do_executavel(&exe))
    {
        viewport = viewport.with_icon(egui::IconData {
            rgba: i.rgba,
            width: i.largura,
            height: i.altura,
        });
    }
    // no jogo exportado, uma placa que não existe não impede de jogar
    let (pedida, das_opcoes) = if e_exportado {
        (None, args.placa.clone().or(das_opcoes))
    } else {
        (
            args.placa.clone().or_else(render::placa::nome_do_ambiente),
            das_opcoes,
        )
    };
    let (mut wgpu_options, placa) = placa::configurar(pedida, das_opcoes);
    let sincronia = !args.sem_vsync && salvas.bool(ui::data::PREF_SINCRONIA, true);
    if !sincronia {
        wgpu_options.surface.present_mode = wgpu::PresentMode::AutoNoVsync;
    }
    let opcoes = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        persist_window: false,
        centered: true,
        wgpu_options,
        // o que a janela guarda fica com os dados do jogador
        persistence_path: exportado
            .as_ref()
            .map(|j| j.dados.clone())
            .or_else(|| args.dados_jogador.clone())
            .or_else(pastas::dados)
            .map(|p| p.join("janela.ron")),
        ..Default::default()
    };
    let falhou = Arc::new(AtomicBool::new(false));
    let inicio = Inicio {
        args,
        exportado,
        nome,
        placa,
        falhou: falhou.clone(),
    };
    let r = eframe::run_native(
        "evengia-runtime",
        opcoes,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let controle = exportado::abrir_controle(
                e_exportado,
                inicio.args.controle.as_deref(),
                chave,
                move || ctx.request_repaint(),
            )?;
            if let Some(c) = &controle {
                exportado::fechar_se_abandonado(c, inicio.args.pid_dono, &cc.egui_ctx);
            }
            let app = match erro {
                Some(e) => Aplicacao::com_erro(inicio, e),
                None => Aplicacao::new(cc, inicio, controle)?,
            };
            Ok(Box::new(app))
        }),
    );
    r.map_err(|e| {
        tracing::error!("janela: {e}");
        anyhow::anyhow!("janela: {e}")
    })?;
    if falhou.load(Ordering::SeqCst) {
        anyhow::bail!("o jogo não abriu (veja o log)");
    }
    Ok(())
}
