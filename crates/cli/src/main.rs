//! `evengia`: ferramenta de linha de comando da engine.
//!
//! ```text
//! evengia novo <pasta> [--nome N] [--mcp-absoluto]
//! evengia abrir [pasta] [--cena C] [--migrar]
//! evengia validar [caminhos...] [--scripts] [--json]        (apelido: validate)
//! evengia rodar --headless --cena C --segundos N [--acao s:entidade:acao]
//! evengia empacotar [pasta] [--saida x.evpack] | desempacotar <x.evpack> <pasta>
//! evengia exportar [pasta] [--destino D] [--nome N] [--versao 1.0.0] [--icone i.png] [--substituir]
//! evengia playtest [pasta] [--cena C | --todas] [--partidas N] [--min-vitorias PCT] [--json]
//! evengia teto [--projeto P] [--usd N] [--tokens N] [--remover] [--zerar-gasto] [--pendentes]
//! evengia bench [--saida docs/benchmarks]
//! evengia eras --anos N [--snapshot nome]
//! evengia mundo [--saida cenas/mundo.scene.ron] [--seed S] [--tamanho M]
//! evengia servidor [--modo headless|editor|runtime] [--mcp]
//! evengia mcp [--projeto P] [--http [endereço]] [--anunciar] [--headless]
//! evengia mcp registrar|remover <claude|codex|grok>    evengia mcp estado [--testar]
//! evengia dist [--compilar] [--portatil] [--zip] [--saida dist]
//! ```

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use cli::comandos::{
    bench, dist, eras, exportar, materiais, mundo, playtest, projeto, registro, rodar, servidor,
    teto, validar,
};
use cli::servidor_mcp::ArgsMcp;

/// Evengia: engine de simulação de materiais, corpos e clima com o jogo por cima.
#[derive(Debug, Parser)]
#[command(name = "evengia", version = world::ENGINE_VERSION)]
struct Argumentos {
    #[command(subcommand)]
    comando: Comando,
}

#[derive(Debug, Subcommand)]
enum Comando {
    /// Cria um projeto novo a partir do modelo (com .mcp.json e CLAUDE.md).
    Novo(projeto::ArgsNovo),
    /// Abre um projeto: manifesto, versões, validação e a cena montada (migra com --migrar).
    Abrir(projeto::ArgsAbrir),
    /// Valida o esquema dos arquivos (projetos, pastas ou arquivos); sai com 1 se houver erro.
    #[command(alias = "validate")]
    Validar(validar::ArgsValidar),
    /// Roda uma cena sem janela e imprime métricas, eventos e o resultado.
    #[command(alias = "run")]
    Rodar(rodar::ArgsRodar),
    /// Gera o pacote .evpack do projeto.
    #[command(alias = "pack")]
    Empacotar(projeto::ArgsEmpacotar),
    /// Abre um .evpack numa pasta.
    #[command(alias = "unpack")]
    Desempacotar(projeto::ArgsDesempacotar),
    /// Exporta o jogo para Windows: executável com nome e ícone, dados e licenças.
    #[command(alias = "export")]
    Exportar(exportar::ArgsExportar),
    /// Materiais do projeto que são cópias antigas da biblioteca da engine.
    Materiais(materiais::ArgsMateriais),
    /// Agentes jogam as fases sem janela; sai com 1 se o critério não for cumprido.
    Playtest(playtest::ArgsPlaytest),
    /// Mostra ou muda o limite de gasto com IA do projeto (mudar pede confirmação num terminal).
    Teto(teto::ArgsTeto),
    /// Mede o solver (CPU/GPU), a latência da API e o print; grava JSON em docs/benchmarks/.
    Bench(bench::ArgsBench),
    /// Avança o mundo agregado (eras).
    Eras(eras::ArgsEras),
    /// Gera um mundo e grava como cena do projeto.
    Mundo(mundo::ArgsMundo),
    /// Engine + API gRPC local (e, com --mcp, o MCP HTTP anunciado ao evengia-mcp).
    Servidor(servidor::ArgsServidor),
    /// Servidor MCP (o mesmo que evengia-mcp) e o registro dele no Claude Code, no Codex e no Grok.
    Mcp(ArgsMcpCli),
    /// Monta a instalação em dist/evengia-<versão>/ e mede o tamanho.
    Dist(dist::ArgsDist),
}

/// `evengia mcp`: sem ação, é o próprio servidor.
#[derive(Debug, clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
struct ArgsMcpCli {
    #[command(subcommand)]
    acao: Option<registro::AcaoMcp>,
    #[command(flatten)]
    servidor: ArgsMcp,
}

fn main() -> ExitCode {
    let _log = api::saida::EsvaziarNoFim;
    let argumentos = Argumentos::parse();
    let nivel = match argumentos.comando {
        Comando::Mcp(_) | Comando::Servidor(_) => "info",
        _ => "warn",
    };
    cli::logs::iniciar_logs(nivel);
    tracing::info!("dados do usuário em {}", pastas::pastas());
    scripts::registrar();
    let r = match argumentos.comando {
        Comando::Novo(a) => projeto::novo(a),
        Comando::Abrir(a) => projeto::abrir(a),
        Comando::Validar(a) => validar::executar(a),
        Comando::Rodar(a) => rodar::executar(a),
        Comando::Empacotar(a) => projeto::empacotar(a),
        Comando::Desempacotar(a) => projeto::desempacotar(a),
        Comando::Exportar(a) => exportar::executar(a),
        Comando::Materiais(a) => materiais::executar(a),
        Comando::Playtest(a) => playtest::executar(a),
        Comando::Teto(a) => teto::executar(a),
        Comando::Bench(a) => bench::executar(a),
        Comando::Eras(a) => eras::executar(a),
        Comando::Mundo(a) => mundo::executar(a),
        Comando::Servidor(a) => servidor::executar(a),
        Comando::Mcp(ArgsMcpCli { acao: Some(a), .. }) => registro::executar(a),
        Comando::Mcp(a) => return cli::servidor_mcp::executar(a.servidor),
        Comando::Dist(a) => dist::executar(a),
    };
    match r {
        Ok(c) => c,
        Err(e) => {
            eprintln!("evengia: {e:#}");
            ExitCode::FAILURE
        }
    }
}
