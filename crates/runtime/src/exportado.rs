//! Jogo exportado: com o manifesto `jogo.ron` ao lado do executável (ver o crate `exportar`), o
//! runtime abre aquele jogo sem `--projeto`, sem canal de controle, sem ModBridge e sem opções de
//! desenvolvimento. Saves, opções, controles e logs ficam na pasta do jogador
//! (`ManifestoJogo::pasta_do_jogador`).

use exportar::ManifestoJogo;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Jogo aberto pelo próprio executável.
#[derive(Clone, Debug)]
pub struct JogoExportado {
    /// Manifesto.
    pub manifesto: ManifestoJogo,
    /// Pasta do executável.
    pub instalado_em: PathBuf,
    /// Saves, opções, controles e logs.
    pub dados: PathBuf,
}

impl JogoExportado {
    /// O jogo ao lado deste executável. `Ok(None)` = runtime de desenvolvimento; `Err` = há um
    /// manifesto e ele não serve (nunca cai no modo de desenvolvimento).
    pub fn procurar() -> Result<Option<Self>, String> {
        let Some(r) = ManifestoJogo::ao_lado_do_executavel() else {
            return Ok(None);
        };
        let (manifesto, instalado_em) = r.map_err(|e| e.to_string())?;
        let dados = manifesto
            .pasta_do_jogador()
            .ok_or("não foi possível localizar a pasta do usuário")?;
        Ok(Some(Self {
            manifesto,
            instalado_em,
            dados,
        }))
    }

    /// Pasta dos saves.
    pub fn saves(&self) -> PathBuf {
        self.dados.join("saves")
    }

    /// Pasta dos logs.
    pub fn logs(&self) -> PathBuf {
        self.dados.join("logs")
    }
}

/// Fecha o jogo quando quem o controla some (ver [`runtime::controle::esperar_abandono`]). Corre à parte:
/// vale também com o laço de quadros parado.
pub fn fechar_se_abandonado(
    canal: &runtime::controle::Servidor,
    pid_dono: Option<u32>,
    ctx: &egui::Context,
) {
    use runtime::controle::{TOLERANCIA, esperar_abandono};
    let (presenca, ctx) = (canal.presenca(), ctx.clone());
    let r = std::thread::Builder::new()
        .name("evengia-dono".into())
        .spawn(move || {
            let motivo = esperar_abandono(&presenca, pid_dono, TOLERANCIA);
            tracing::warn!("fechando o jogo: {motivo}");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            // a janela fecha com calma; se ela não responder, o processo sai mesmo assim
            std::thread::sleep(Duration::from_secs(10));
            api::saida::esvaziar(Duration::from_secs(2));
            std::process::exit(1);
        });
    if let Err(e) = r {
        tracing::warn!("vigia de quem controla o jogo: {e}");
    }
}

/// Abre o canal de controle pedido na linha de comando. O jogo exportado nunca abre.
pub fn abrir_controle(
    exportado: bool,
    arquivo: Option<&Path>,
    chave: Option<String>,
    acordar: impl Fn() + Send + Sync + 'static,
) -> anyhow::Result<Option<runtime::controle::Servidor>> {
    use runtime::controle::{ENV_CHAVE, Servidor};
    let Some(arquivo) = arquivo.filter(|_| !exportado) else {
        return Ok(None);
    };
    let chave = chave
        .filter(|c| !c.is_empty())
        .ok_or_else(|| anyhow::anyhow!("--controle precisa da chave da sessão em {ENV_CHAVE}"))?;
    let s = Servidor::abrir(arquivo, &chave, acordar)
        .map_err(|e| anyhow::anyhow!("canal de controle: {e}"))?;
    tracing::info!("canal de controle em 127.0.0.1:{}", s.porta());
    Ok(Some(s))
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::args::Args;

    #[test]
    fn jogo_exportado_recusa_o_canal_de_controle() {
        let arq = std::env::temp_dir().join(format!("evengia-exp-{}.json", std::process::id()));
        let chave = runtime::controle::nova_chave().unwrap();
        let s = abrir_controle(true, Some(&arq), Some(chave.clone()), || {}).unwrap();
        assert!(s.is_none() && !arq.exists());
        // o mesmo pedido, no runtime de desenvolvimento, abre
        let s = abrir_controle(false, Some(&arq), Some(chave), || {}).unwrap();
        assert!(s.is_some() && arq.exists());
    }

    #[test]
    fn controle_sem_chave_e_erro_claro() {
        let arq = std::env::temp_dir().join("evengia-sem-chave.json");
        let e = abrir_controle(false, Some(&arq), None, || {}).unwrap_err();
        assert!(e.to_string().contains(runtime::controle::ENV_CHAVE));
        assert!(abrir_controle(false, None, None, || {}).unwrap().is_none());
    }

    #[test]
    fn linha_de_comando_do_exportado_ignora_o_desenvolvimento() {
        let linha = [
            "--controle",
            "a.json",
            "--qualidade",
            "alta",
            "--projeto",
            "C:/outro",
            "--modbridge",
            "--porta=1",
            "--desempenho",
            "--janela=800x600",
            "--cena",
            "x",
        ];
        let (a, ignoradas) =
            Args::do_jogo_exportado(Path::new("dados"), linha.iter().map(|s| s.to_string()));
        assert_eq!(a.projeto, Path::new("dados"));
        assert_eq!(a.qualidade.as_deref(), Some("alta"));
        assert_eq!(a.janela.as_deref(), Some("800x600"));
        assert!(a.controle.is_none() && a.modbridge.is_none() && a.porta.is_none());
        assert!(a.cena.is_none() && !a.desempenho);
        assert!(ignoradas.contains(&"--controle".to_string()));
    }

    #[test]
    fn painel_de_desempenho_com_e_sem_nivel() {
        let nivel = |l: &[&str]| {
            let (a, _) = Args::do_jogo_exportado(Path::new("d"), l.iter().map(|s| s.to_string()));
            (a.stats_pedido(), a.sem_vsync)
        };
        assert_eq!(nivel(&["--stats"]), (Some(1), false));
        assert_eq!(nivel(&["--stats", "--sem-vsync"]), (Some(1), true));
        assert_eq!(nivel(&["--stats", "3"]), (Some(3), false));
        assert_eq!(nivel(&["--stats=2"]), (Some(2), false));
        assert_eq!(nivel(&["--stats", "9"]), (None, false));
        assert_eq!(nivel(&[]), (None, false));
    }

    #[test]
    fn janela_invalida_do_jogador_cai_no_padrao() {
        let linha = ["--janela".to_string(), "enorme".to_string()];
        let (a, ignoradas) = Args::do_jogo_exportado(Path::new("d"), linha);
        assert!(a.janela().is_ok());
        assert!(!ignoradas.is_empty());
    }
}
