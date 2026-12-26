//! `evengia-editor`: o editor da Evengia, onde tudo se junta (assets, geradores, materiais,
//! clima, câmeras e regras de jogo) sobre o mesmo núcleo de simulação da engine, com play,
//! pausa, avanço quadro a quadro e volta no tempo.
//!
//! Uso: `evengia-editor [--projeto P] [--cena C] [--roteiro R.ron] [--saida PASTA] [--frames N]
//! [--modbridge [ENDEREÇO]]`.
//!
//! - Janela e app pelo `eframe` (backend wgpu); o viewport divide o dispositivo de GPU com o
//!   `render::Renderer`. O modelo de interface (seleção, gizmos, painéis) é um mundo
//!   `bevy_ecs` ([`ecs`]).
//! - Tudo que muda o mundo passa pela `api` (autor `user`); o Claude entra pelo servidor MCP
//!   HTTP embutido (127.0.0.1:47961) e as alterações dele entram no mesmo desfazer.
//! - `--roteiro` executa uma sequência de comandos sem humano (ver [`roteiro`]) e `--frames`
//!   fecha sozinho depois de N quadros.

mod abrir_blender;
mod app;
mod arrastar;
mod camera_editor;
mod captura;
mod claude;
mod comandos;
mod dados;
mod desempenho;
mod desfazer;
mod ecs;
mod exportar_jogo;
mod ferramentas;
mod gizmo;
mod janela_jogo;
mod jogar;
mod leitura;
mod materiais;
mod navegador;
mod paineis;
mod replay_passo;
mod roteiro;
mod selecao;
mod sessao;
mod valor;
mod versoes;
mod viewport;

use clap::Parser;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

/// Argumentos da linha de comando.
#[derive(Parser, Debug, Clone)]
#[command(
    name = "evengia-editor",
    about = "Editor da Evengia: compositor de cena, inspetores, câmeras, linha do tempo e MCP"
)]
pub struct Args {
    /// Pasta do projeto a abrir.
    #[arg(long)]
    pub projeto: Option<PathBuf>,
    /// Cena (relativa ao projeto; padrão: a cena inicial do manifesto).
    #[arg(long)]
    pub cena: Option<String>,
    /// Roteiro de automação (RON) a executar.
    #[arg(long)]
    pub roteiro: Option<PathBuf>,
    /// Pasta de saída dos prints do roteiro.
    #[arg(long)]
    pub saida: Option<PathBuf>,
    /// Fecha sozinho depois de N quadros.
    #[arg(long)]
    pub frames: Option<u64>,
    /// Não sobe a API gRPC (nem o host de scripts).
    #[arg(long)]
    pub sem_grpc: bool,
    /// Não sobe o host de scripts C#.
    #[arg(long)]
    pub sem_scripts: bool,
    /// Não sobe o servidor MCP HTTP.
    #[arg(long)]
    pub sem_mcp: bool,
    /// Porta do MCP HTTP.
    #[arg(long, default_value_t = claude::PORTA_MCP)]
    pub porta_mcp: u16,
    /// Sobe o adaptador do ModBridge (Control API) neste endereço (só loopback; sem endereço:
    /// `EVENGIA_MODBRIDGE` ou 127.0.0.1:47910). Também liga com `EVENGIA_MODBRIDGE` definida ou
    /// com `configuracoes: {"modbridge": true}` no projeto.
    #[arg(long, value_name = "ENDEREÇO", num_args = 0..=1, default_missing_value = "")]
    pub modbridge: Option<String>,
    /// Não abre o assistente de ferramentas externas sozinho.
    #[arg(long)]
    pub sem_assistente: bool,
    /// Tamanho inicial da janela (largura x altura).
    #[arg(long, default_value = "1600x960")]
    pub janela: String,
}

fn main() -> anyhow::Result<()> {
    let _log = api::saida::EsvaziarNoFim;
    api::init_tracing();
    ::scripts::registrar();
    let args = Args::parse();
    tracing::info!("dados do usuário em {}", pastas::pastas());
    let (w, h) = args
        .janela
        .split_once('x')
        .and_then(|(a, b)| Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?)))
        .unwrap_or((1600.0, 960.0));
    let codigo = Arc::new(AtomicI32::new(0));
    let codigo_app = codigo.clone();
    // a placa mais potente (ou a de `EVENGIA_PLACA`) e um dispositivo que serve ao render e ao
    // solver
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    if let egui_wgpu::WgpuSetup::CreateNew(c) = &mut wgpu_options.wgpu_setup {
        c.native_adapter_selector = Some(Arc::new(|adaptadores, superficie| {
            render::escolher_adaptador(adaptadores, None, superficie)
        }));
        c.device_descriptor = Arc::new(render::placa::descricao_do_dispositivo);
    }
    let opcoes = eframe::NativeOptions {
        wgpu_options,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([w, h])
            .with_min_inner_size([900.0, 600.0])
            .with_title("Evengia — editor"),
        renderer: eframe::Renderer::Wgpu,
        persist_window: false,
        // sem isto, o eframe guardaria a dele numa pasta própria em %APPDATA%
        persistence_path: pastas::dados().map(|p| p.join("janela-editor.ron")),
        ..Default::default()
    };
    eframe::run_native(
        "evengia-editor",
        opcoes,
        Box::new(move |cc| {
            let app = app::EditorApp::new(cc, args, codigo_app)
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("a janela do editor falhou: {e}"))?;
    let c = codigo.load(Ordering::SeqCst);
    if c != 0 {
        api::saida::esvaziar(std::time::Duration::from_secs(2));
        std::process::exit(c);
    }
    Ok(())
}
