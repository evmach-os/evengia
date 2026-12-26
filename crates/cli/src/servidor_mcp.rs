//! O servidor MCP como executável (`evengia-mcp` e `evengia mcp`): mesma linha de comando nos
//! dois; a lógica (ponte com o editor aberto ou engine headless no próprio processo) está em
//! `mcp::launcher`. Aqui entram o capturador de tela por render headless e as políticas ONNX dos
//! corpos de IA (extensão do `agents`, que a `api` e o `mcp` não conhecem).

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use api::FrameCapture;
use clap::Args;
use mcp::{EngineHeadless, LaunchOptions};

use crate::captura::CapturaRender;

/// Argumentos do servidor MCP.
#[derive(Debug, Clone, Args)]
pub struct ArgsMcp {
    /// Pasta do projeto (padrão: procura `projeto.evengia.ron` a partir da pasta atual).
    #[arg(long, value_name = "PASTA")]
    pub projeto: Option<PathBuf>,

    /// Sobe o servidor Streamable HTTP neste endereço (só 127.0.0.1) em vez do stdio.
    #[arg(
        long,
        value_name = "ENDEREÇO",
        num_args = 0..=1,
        default_missing_value = mcp::http::ENDERECO_PADRAO
    )]
    pub http: Option<SocketAddr>,

    /// Com `--http`, publica `<projeto>/.evengia/editor.json` para o `evengia-mcp` em stdio fazer
    /// a ponte com este processo.
    #[arg(long, requires = "http")]
    pub anunciar: bool,

    /// Atende pelo editor aberto, seja qual for o projeto, e o acompanha quando ele troca. Pode ser
    /// registrado uma vez só no programa de IA.
    #[arg(long, conflicts_with_all = ["projeto", "http", "headless", "cena"])]
    pub editor: bool,

    /// Ferramentas na lista do cliente: essencial, cena, jogo, assets ou tudo; aceita mais de um,
    /// separados por vírgula. As outras continuam ao alcance por `ferramenta_usar`.
    #[arg(long, value_name = "PERFIS")]
    pub perfil: Option<mcp::Perfis>,

    /// Ignora o editor aberto e atende no próprio processo.
    #[arg(long)]
    pub headless: bool,

    /// Cena aberta pela engine headless (padrão: a cena inicial do manifesto).
    #[arg(long, value_name = "CENA")]
    pub cena: Option<String>,

    /// Sem render: as ferramentas de print respondem que não há capturador.
    #[arg(long)]
    pub sem_render: bool,
}

/// Cliente do motor-llm de um projeto, com os modelos que o usuário escolheu nele e o fiscal sem
/// interface: o gasto sai do teto do projeto, e o que precisa do aceite de uma pessoa é recusado. Só conecta quando
/// uma ferramenta de IA é usada.
pub fn motor_do_projeto(projeto: &Path) -> motor::Motor {
    let m = motor::Motor::novo();
    match motor::Escolhas::carregar(projeto) {
        Ok(e) => m.definir_escolhas(e),
        Err(e) => tracing::warn!("escolhas de modelo de IA ilegíveis, valem os padrões: {e}"),
    }
    m.definir_fiscal(Some(estudio::fiscal_do_projeto(
        mcp::Consentimento::do_projeto(projeto),
    )));
    m
}

/// Fábrica da engine headless com o capturador de tela, as políticas ONNX dos corpos de IA e o
/// cliente do motor-llm de cada projeto.
pub fn fabrica_headless(cena: Option<String>, com_render: bool) -> EngineHeadless {
    let mut f = EngineHeadless::new()
        .com_extensoes(agents::politicas::fabrica())
        .com_motor(Arc::new(motor_do_projeto))
        .com_extras(Arc::new(estudio::provedores));
    if com_render {
        f = f.com_captura(Arc::new(|| {
            Box::new(CapturaRender::new()) as Box<dyn FrameCapture>
        }));
    }
    if let Some(c) = cena {
        f = f.com_cena(c);
    }
    f
}

/// Roda o servidor MCP até o cliente fechar o stdin (ou Ctrl+C com `--http`).
pub fn executar(args: ArgsMcp) -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("evengia-mcp: não foi possível iniciar o runtime assíncrono: {e}");
            return ExitCode::FAILURE;
        }
    };
    let opcoes = LaunchOptions {
        projeto: args.projeto.clone(),
        http: args.http,
        anunciar: args.anunciar,
        forcar_headless: args.headless,
        editor: args.editor,
        perfis: args.perfil.clone(),
    };
    let fabrica = fabrica_headless(args.cena.clone(), !args.sem_render);
    let resultado = runtime.block_on(mcp::launcher::executar(opcoes, Arc::new(fabrica)));
    // A leitura do stdin fica presa numa thread bloqueante: não espera por ela ao sair.
    runtime.shutdown_background();
    match resultado {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("evengia-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
