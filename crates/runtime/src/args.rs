//! Linha de comando do `evengia-runtime`.

use clap::Parser;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Runtime do jogo da Evengia: abre o projeto, mostra o menu principal e roda a fase sem editor.
#[derive(Clone, Debug, Parser)]
#[command(
    name = "evengia-runtime",
    version,
    about = "Runtime do jogo da Evengia (sem editor): menus, HUD, controles, áudio, saves e scripts C# ao vivo."
)]
pub struct Args {
    /// Pasta do projeto (a que tem `projeto.evengia.ron`).
    #[arg(long, value_name = "PASTA")]
    pub projeto: PathBuf,

    /// Cena inicial do jogo, relativa ao projeto (substitui a `cena_inicial` do manifesto):
    /// o jogo abre direto nela, sem o menu, e o "Novo jogo" também começa nela. A cena que é só
    /// o fundo do menu abre o menu.
    #[arg(long, value_name = "CENA")]
    pub cena: Option<String>,

    /// Janela: `LARGURAxALTURA` da área de desenho, em pixels da tela, sem contar a escala do
    /// Windows (ex.: `1920x1080`), ou `tela-cheia`. Se a área não couber no monitor com a
    /// moldura, a janela abre sem ela. Padrão: 1280x720 na escala do Windows, ou a tela cheia das
    /// opções do jogador.
    #[arg(long, value_name = "TAMANHO")]
    pub janela: Option<String>,

    /// Qualidade gráfica inicial: `baixa`, `media`, `alta`, `ultra` ou `auto` (substitui a salva
    /// nas opções; troca em tempo de execução no menu de opções ou com F6).
    #[arg(long, value_name = "QUALIDADE")]
    pub qualidade: Option<String>,

    /// Placa de vídeo, pelo nome ou parte dele (ex.: `3080`). Padrão: a das opções do jogador
    /// ou, sem escolha, a mais potente.
    #[arg(long, value_name = "NOME")]
    pub placa: Option<String>,

    /// Abre o canal de controle local e grava a porta neste arquivo. A chave da sessão vem na
    /// variável `EVENGIA_CONTROLE_CHAVE` (nunca na linha de comando).
    #[arg(long, value_name = "ARQUIVO")]
    pub controle: Option<PathBuf>,

    /// Processo que abriu o jogo: com `--controle`, o jogo fecha uns 30 s depois de ele terminar (e também
    /// quando ninguém está ligado ao canal).
    #[arg(long, value_name = "PID", requires = "controle")]
    pub pid_dono: Option<u32>,

    /// Com `--controle`, sem o aviso de jogo controlado: quem joga é uma pessoa (o editor usa).
    #[arg(long, requires = "controle")]
    pub controle_discreto: bool,

    /// Fecha sozinho depois de N quadros (validação automática).
    #[arg(long, value_name = "N")]
    pub frames: Option<u64>,

    /// Roteiro de entradas por quadro (RON): teclas, botões e eixos do controle, mouse, prints.
    #[arg(long, value_name = "ROTEIRO")]
    pub entrada: Option<PathBuf>,

    /// Grava um PNG da janela a cada N quadros na pasta dada: `--print-a-cada N PASTA`.
    #[arg(long, num_args = 2, value_names = ["N", "PASTA"])]
    pub print_a_cada: Option<Vec<String>>,

    /// Grava a mixagem num WAV (renderização offline) em vez de tocar no dispositivo.
    #[arg(long, value_name = "ARQUIVO")]
    pub audio_offline: Option<PathBuf>,

    /// Porta da API gRPC (padrão: `EVENGIA_API` ou 47960; ocupada = uma porta livre).
    #[arg(long, value_name = "PORTA")]
    pub porta: Option<u16>,

    /// Não sobe o host de scripts C#.
    #[arg(long)]
    pub sem_scripts: bool,

    /// Sobe o adaptador do ModBridge (Control API) neste endereço (só loopback; sem endereço:
    /// `EVENGIA_MODBRIDGE` ou 127.0.0.1:47910). Também liga com `EVENGIA_MODBRIDGE` definida ou
    /// com `configuracoes: {"modbridge": true}` no projeto.
    #[arg(long, value_name = "ENDEREÇO", num_args = 0..=1, default_missing_value = "")]
    pub modbridge: Option<String>,

    /// Pasta dos dados do jogador (controles remapeados e opções). Padrão:
    /// `%APPDATA%/Evengia/<projeto>`.
    #[arg(long, value_name = "PASTA")]
    pub dados_jogador: Option<PathBuf>,

    /// Pasta dos saves. Padrão: `<projeto>/.evengia/saves`.
    #[arg(long, value_name = "PASTA")]
    pub saves: Option<PathBuf>,

    /// O mesmo que `--stats 3`.
    #[arg(long)]
    pub desempenho: bool,

    /// Abre com o painel de desempenho: 1 = quadros por segundo (o padrão, sem número), 2 = com
    /// processador, placa e memória, 3 = completo. F3 liga e desliga; Ctrl+Shift+Alt+S troca o nível.
    #[arg(long, value_name = "NÍVEL", num_args = 0..=1, default_missing_value = "1",
          value_parser = clap::value_parser!(u8).range(1..=3))]
    pub stats: Option<u8>,

    /// Passo fixo por quadro: cada quadro avança exatamente um passo da simulação (e o áudio, a
    /// câmera e a interface avançam o mesmo tempo), em vez de seguir o relógio. Deixa as
    /// execuções automáticas iguais em qualquer máquina (o jogo fica em câmera lenta se a
    /// janela não alcançar a taxa da simulação).
    #[arg(long)]
    pub passo_fixo: bool,

    /// Desliga a sincronia vertical (mede o custo real do quadro).
    #[arg(long)]
    pub sem_vsync: bool,

    /// Ritmo da simulação: `adaptativo` (padrão: o governador escolhe o passo de 100 a 2 ms
    /// pelo custo medido), `fixo:<ms>` (ex.: `fixo:100`; o quadro interpola entre os passos) ou
    /// `cena` (o passo da cena).
    #[arg(long, value_name = "RITMO")]
    pub ritmo: Option<String>,

    /// Filtro de log (sintaxe do `RUST_LOG`; padrão `info` com wgpu/naga em `warn`).
    #[arg(long, value_name = "FILTRO")]
    pub log: Option<String>,
}

/// Modo da janela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Janela {
    /// Janela com o tamanho dado (pixels da área de desenho).
    Tamanho(u32, u32),
    /// Tela cheia sem borda.
    TelaCheia,
}

/// O valor de uma opção da linha de comando.
#[derive(Clone, Copy, PartialEq)]
enum Valor {
    Nenhum,
    Obrigatorio,
    Opcional,
}

/// Opções da linha de comando que o jogo exportado aceita, e se levam valor. O resto (projeto,
/// cena, canal de controle, ModBridge, porta, roteiros, prints, logs...) é de desenvolvimento.
const DO_JOGADOR: [(&str, Valor); 5] = [
    ("--janela", Valor::Obrigatorio),
    ("--qualidade", Valor::Obrigatorio),
    ("--placa", Valor::Obrigatorio),
    ("--sem-vsync", Valor::Nenhum),
    ("--stats", Valor::Opcional),
];

impl Args {
    /// Quem joga é um programa, e a janela precisa dizer isso.
    pub fn controlado(&self) -> bool {
        self.controle.is_some() && !self.controle_discreto
    }

    /// Nível do painel de desempenho pedido na linha de comando.
    pub fn stats_pedido(&self) -> Option<u8> {
        self.stats.or(self.desempenho.then_some(3))
    }

    /// Linha de comando de um jogo exportado sobre a pasta `projeto`: só valem as opções do
    /// jogador; as outras são ignoradas e voltam na lista.
    pub fn do_jogo_exportado(
        projeto: &Path,
        linha: impl IntoIterator<Item = String>,
    ) -> (Self, Vec<String>) {
        let mut aceitas: Vec<String> = Vec::new();
        let mut ignoradas = Vec::new();
        let mut it = linha.into_iter().peekable();
        while let Some(a) = it.next() {
            let nome = a.split('=').next().unwrap_or_default().to_string();
            match DO_JOGADOR.iter().find(|(n, _)| *n == nome) {
                Some((_, v)) if *v != Valor::Nenhum && !a.contains('=') => {
                    match it.next_if(|v| !v.starts_with("--")) {
                        Some(v) => aceitas.push(format!("{nome}={v}")),
                        None if *v == Valor::Opcional => aceitas.push(a),
                        None => ignoradas.push(a),
                    }
                }
                Some(_) => aceitas.push(a),
                None => ignoradas.push(a),
            }
        }
        let montar = |extras: &[String]| {
            let mut v = vec![OsString::from("jogo"), OsString::from("--projeto")];
            v.push(projeto.as_os_str().to_os_string());
            v.extend(extras.iter().map(OsString::from));
            Self::try_parse_from(v)
        };
        match montar(&aceitas) {
            Ok(a) if a.janela().is_ok() => (a, ignoradas),
            _ => {
                ignoradas.append(&mut aceitas);
                (Self::so_projeto(projeto), ignoradas)
            }
        }
    }

    /// Tudo no padrão, só com a pasta do projeto.
    pub fn so_projeto(projeto: &Path) -> Self {
        Self {
            projeto: projeto.to_path_buf(),
            cena: None,
            janela: None,
            qualidade: None,
            placa: None,
            controle: None,
            pid_dono: None,
            controle_discreto: false,
            frames: None,
            entrada: None,
            print_a_cada: None,
            audio_offline: None,
            porta: None,
            sem_scripts: false,
            modbridge: None,
            dados_jogador: None,
            saves: None,
            desempenho: false,
            stats: None,
            passo_fixo: false,
            sem_vsync: false,
            ritmo: None,
            log: None,
        }
    }

    /// Área exata pedida em `--janela`, px (`None` = sem o argumento, ou tela cheia).
    pub fn area_pedida(&self) -> Option<(u32, u32)> {
        self.janela.as_ref()?;
        match self.janela() {
            Ok(Janela::Tamanho(w, h)) => Some((w, h)),
            _ => None,
        }
    }

    /// Lê o `--janela`.
    pub fn janela(&self) -> anyhow::Result<Janela> {
        let Some(t) = &self.janela else {
            return Ok(Janela::Tamanho(1280, 720));
        };
        let t = t.trim().to_lowercase();
        if matches!(
            t.as_str(),
            "tela-cheia" | "telacheia" | "tela_cheia" | "fullscreen"
        ) {
            return Ok(Janela::TelaCheia);
        }
        let (a, b) = t
            .split_once(['x', '×', '*'])
            .ok_or_else(|| anyhow::anyhow!("--janela '{t}': use LARGURAxALTURA ou tela-cheia"))?;
        let w: u32 = a
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("--janela '{t}': largura inválida"))?;
        let h: u32 = b
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("--janela '{t}': altura inválida"))?;
        if !(320..=16384).contains(&w) || !(200..=16384).contains(&h) {
            anyhow::bail!("--janela '{t}': tamanho fora de 320×200 .. 16384×16384");
        }
        Ok(Janela::Tamanho(w, h))
    }

    /// Lê o `--ritmo`.
    pub fn ritmo(&self) -> anyhow::Result<Option<api::engine::Ritmo>> {
        use api::engine::Ritmo;
        let Some(r) = &self.ritmo else {
            return Ok(None);
        };
        let t = r.trim().to_lowercase();
        let ritmo = match t.as_str() {
            "adaptativo" | "auto" => Ritmo::Adaptativo,
            "cena" | "fixo" => Ritmo::Fixo(0.0),
            _ => {
                let ms: f32 = t
                    .strip_prefix("fixo:")
                    .map(|x| x.trim().trim_end_matches("ms").trim().replace(',', "."))
                    .and_then(|x| x.parse().ok())
                    .filter(|x: &f32| x.is_finite() && *x > 0.0)
                    .ok_or_else(|| {
                        anyhow::anyhow!("--ritmo '{r}': use adaptativo, fixo:<ms> ou cena")
                    })?;
                Ritmo::Fixo(ms.clamp(world::ritmo::DT_MIN_MS, world::ritmo::DT_MAX_MS) / 1000.0)
            }
        };
        Ok(Some(ritmo))
    }

    /// Lê o `--print-a-cada N PASTA`.
    pub fn prints(&self) -> anyhow::Result<Option<(u64, PathBuf)>> {
        let Some(v) = &self.print_a_cada else {
            return Ok(None);
        };
        let (Some(n), Some(pasta)) = (v.first(), v.get(1)) else {
            anyhow::bail!("--print-a-cada precisa de N e PASTA");
        };
        let n: u64 = n
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("--print-a-cada: '{n}' não é um número de quadros"))?;
        if n == 0 {
            anyhow::bail!("--print-a-cada: N precisa ser maior que zero");
        }
        Ok(Some((n, PathBuf::from(pasta))))
    }
}
