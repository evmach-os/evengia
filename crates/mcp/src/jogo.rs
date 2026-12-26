//! O jogo de verdade (`evengia-runtime`) aberto e comandado pelo canal de controle
//! ([`runtime::controle`]). O servidor guarda um jogo por projeto; as ferramentas `jogo_*` e o
//! editor usam o mesmo.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use runtime::controle::{Cliente, ENV_CHAVE, ErroControle, Pedido, nova_chave};
use serde::de::DeserializeOwned;

use crate::tool::ToolError;

/// Variável com o caminho do `evengia-runtime` (desenvolvimento).
pub const ENV_RUNTIME: &str = "EVENGIA_RUNTIME";
/// Tempo para o jogo abrir o canal (ele abre antes de carregar a cena).
const ESPERA_ABRIR: Duration = Duration::from_secs(90);

/// Como abrir o jogo.
#[derive(Clone, Debug, Default)]
pub struct OpcoesJogo {
    /// Cena inicial, relativa ao projeto.
    pub cena: Option<String>,
    /// `1280x720` ou `tela-cheia`.
    pub janela: Option<String>,
    /// Qualidade gráfica.
    pub qualidade: Option<String>,
    /// Um passo da simulação por quadro (roteiros iguais em qualquer máquina).
    pub passo_fixo: bool,
    /// Sem sincronia vertical, para medir o custo real do quadro.
    pub sem_vsync: bool,
    /// Quem joga é uma pessoa: sem o aviso de jogo controlado.
    pub discreto: bool,
}

/// Um jogo aberto. Soltar fecha.
#[derive(Debug)]
pub struct JogoAberto {
    filho: Mutex<Child>,
    cliente: Mutex<Option<Cliente>>,
    porta: u16,
    chave: String,
}

/// Acha o `evengia-runtime`: [`ENV_RUNTIME`], ao lado deste executável ou na pasta acima.
pub fn achar_runtime() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(ENV_RUNTIME).map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    let nome = format!("evengia-runtime{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()?
        .ancestors()
        .skip(1)
        .take(2)
        .map(|p| p.join(&nome))
        .find(|p| p.is_file())
}

impl JogoAberto {
    /// Abre o jogo e espera o canal. Bloqueia: chame de uma thread própria. `cancelar` interrompe.
    pub fn abrir(projeto: &Path, op: &OpcoesJogo, cancelar: &AtomicBool) -> Result<Self, String> {
        let exe = achar_runtime().ok_or_else(|| {
            format!(
                "`evengia-runtime` não encontrado ao lado deste programa (ou defina {ENV_RUNTIME})"
            )
        })?;
        let pasta = projeto.join(".evengia").join("controle");
        std::fs::create_dir_all(&pasta).map_err(|e| format!("{}: {e}", pasta.display()))?;
        let anuncio = pasta.join(format!("{}.json", crate::util::novo_id_sessao()));
        let chave = nova_chave().map_err(|e| e.to_string())?;
        let mut cmd = Command::new(&exe);
        cmd.arg("--projeto")
            .arg(projeto)
            .arg("--controle")
            .arg(&anuncio)
            // se este processo morrer, o jogo não sobra na tela
            .arg("--pid-dono")
            .arg(std::process::id().to_string())
            .env(ENV_CHAVE, &chave)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(c) = &op.cena {
            cmd.arg("--cena").arg(c);
        }
        if let Some(j) = &op.janela {
            cmd.arg("--janela").arg(j);
        }
        if let Some(q) = &op.qualidade {
            cmd.arg("--qualidade").arg(q);
        }
        if op.discreto {
            cmd.arg("--controle-discreto");
        }
        if op.sem_vsync {
            cmd.arg("--sem-vsync");
        }
        if op.passo_fixo {
            cmd.arg("--passo-fixo");
        }
        let mut filho = cmd
            .spawn()
            .map_err(|e| format!("não foi possível abrir {}: {e}", exe.display()))?;
        match esperar_canal(&mut filho, &anuncio, &chave, cancelar) {
            Ok((porta, cliente)) => Ok(Self {
                filho: Mutex::new(filho),
                cliente: Mutex::new(Some(cliente)),
                porta,
                chave,
            }),
            Err(e) => {
                let _ = filho.kill();
                let _ = filho.wait();
                let _ = std::fs::remove_file(&anuncio);
                Err(e)
            }
        }
    }

    /// O processo ainda roda.
    pub fn vivo(&self) -> bool {
        matches!(self.filho.lock().try_wait(), Ok(None))
    }

    /// Faz um pedido (um por vez) e espera a resposta. Reconecta se a conversa anterior quebrou.
    /// Bloqueia.
    pub fn pedir<T: DeserializeOwned>(
        &self,
        pedido: Pedido,
        limite: Duration,
    ) -> Result<T, ErroControle> {
        let mut vaga = self.cliente.lock();
        if !self.vivo() {
            return Err(ErroControle::Fechado);
        }
        let mut c = match vaga.take() {
            Some(c) => c,
            None => Cliente::conectar(self.porta, &self.chave)?,
        };
        let r = c.pedir(pedido, limite);
        // erro respondido pelo jogo não estraga a conexão; os demais sim
        if matches!(r, Ok(_) | Err(ErroControle::Jogo(_))) {
            *vaga = Some(c);
        }
        r
    }

    /// Fecha com calma; se o jogo não sair em alguns segundos, encerra o processo.
    pub fn fechar(&self) {
        let _ = self.pedir::<serde_json::Value>(Pedido::Fechar, Duration::from_secs(3));
        let fim = Instant::now() + Duration::from_secs(5);
        while self.vivo() && Instant::now() < fim {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.matar();
    }

    fn matar(&self) {
        let mut f = self.filho.lock();
        if matches!(f.try_wait(), Ok(None)) {
            let _ = f.kill();
        }
        let _ = f.wait();
    }
}

impl Drop for JogoAberto {
    fn drop(&mut self) {
        self.matar();
    }
}

fn esperar_canal(
    filho: &mut Child,
    anuncio: &Path,
    chave: &str,
    cancelar: &AtomicBool,
) -> Result<(u16, Cliente), String> {
    let fim = Instant::now() + ESPERA_ABRIR;
    loop {
        if cancelar.load(Ordering::SeqCst) {
            return Err("abertura cancelada".into());
        }
        if let Some(s) = filho.try_wait().map_err(|e| e.to_string())? {
            return Err(format!(
                "o jogo fechou ao abrir ({s}); confira o projeto com `projeto_validar` e a placa de vídeo"
            ));
        }
        if let Some(a) = Cliente::ler_anuncio(anuncio)
            && a.pid == filho.id()
        {
            let c = Cliente::conectar(a.porta, chave).map_err(|e| e.to_string())?;
            return Ok((a.porta, c));
        }
        if Instant::now() >= fim {
            return Err(format!(
                "o jogo não respondeu em {} s",
                ESPERA_ABRIR.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// O jogo aberto do projeto (no máximo um). Barato de clonar.
#[derive(Clone, Debug, Default)]
pub struct JogoDoProjeto(Arc<Mutex<Option<Arc<JogoAberto>>>>);

impl JogoDoProjeto {
    /// O jogo aberto, se ainda roda.
    pub fn atual(&self) -> Option<Arc<JogoAberto>> {
        let mut g = self.0.lock();
        if g.as_ref().is_some_and(|j| !j.vivo()) {
            *g = None;
        }
        g.clone()
    }

    /// Passa a ser o jogo do projeto; devolve o anterior.
    pub fn trocar(&self, novo: Option<Arc<JogoAberto>>) -> Option<Arc<JogoAberto>> {
        std::mem::replace(&mut *self.0.lock(), novo)
    }

    /// Faz um pedido ao jogo aberto, fora do executor assíncrono.
    pub async fn pedir<T: DeserializeOwned + Send + 'static>(
        &self,
        pedido: Pedido,
        limite: Duration,
    ) -> Result<T, ToolError> {
        let j = self
            .atual()
            .ok_or_else(|| ToolError::new("o jogo não está aberto; use `jogo_abrir`"))?;
        tokio::task::spawn_blocking(move || j.pedir(pedido, limite))
            .await
            .map_err(|e| ToolError::new(format!("pedido interrompido: {e}")))?
            .map_err(|e| ToolError::new(e.to_string()))
    }
}
