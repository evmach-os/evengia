//! Saves do jogo: snapshots do mundo inteiro (`*.evsnap`, docs/CONTRACTS.md §7) em
//! `<projeto>/.evengia/saves/` (ou na pasta de `--saves`).
//!
//! Nomes: `auto` (gravado a cada checkpoint do jogo), `rapido` (F5 ou `salvar_jogo` sem slot) e
//! `slot_N` (`salvar_jogo {"slot": N}`). Carregar com slot 0 (ou sem slot) pega o mais recente.
//! Um save guarda a cena junto: carregar um save de outra fase troca de cena antes de
//! restaurar.
//!
//! **Nada do jogador se perde sem cópia.** `auto` e `rapido` são regravados sem perguntar. Na primeira vez que
//! uma partida grava num arquivo que não é dela, ou que é de formato antigo, o que estava lá é copiado para
//! `<nome>.evsnap.anterior-<n>.antigo` ou `.outra-versao-<n>.antigo` (ficam as [`MAX_COPIAS`] mais novas de
//! cada). Arquivo com parte que esta versão não lê nunca é regravado: a gravação vai para `<nome>_2`, `<nome>_3`...

use crate::etapas::Etapas;
use anyhow::Context as _;
use api::Engine;
use game::GameRules;
use parking_lot::{Condvar, Mutex};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use world::Captura;
use world::Snapshot;

/// Extensão dos saves.
pub const EXTENSAO: &str = "evsnap";

/// Um save no disco.
#[derive(Clone, Debug, PartialEq)]
pub struct InfoSave {
    /// Nome (`auto`, `rapido`, `slot_1`...).
    pub nome: String,
    /// Arquivo.
    pub caminho: PathBuf,
    /// Nome da cena.
    pub cena: String,
    /// Passo da simulação.
    pub passo: u64,
    /// Tempo simulado, s.
    pub tempo_s: f64,
    /// Por que esta versão não o abre (`None` = abre).
    pub incompativel: Option<String>,
    /// Última modificação.
    pub modificado: SystemTime,
}

/// Cópias guardadas de cada save substituído, por tipo.
pub const MAX_COPIAS: usize = 5;

/// Pasta dos saves. As cópias desta estrutura dividem a mesma fila e a mesma partida.
#[derive(Clone)]
pub struct Saves {
    pasta: PathBuf,
    fila: Arc<Fila>,
}

/// Saves pedidos e ainda fora do disco.
#[derive(Default)]
struct Fila {
    estado: Mutex<Pendentes>,
    mudou: Condvar,
}

#[derive(Default)]
struct Pendentes {
    /// Pedidos sem terminar, contados desde o pedido (antes até da cópia do estado).
    pedidos: u32,
    /// Estado copiado, à espera do disco. Um por nome: com o disco parado, vale o último e a memória não cresce.
    /// A partida entra na chave: o `auto` do jogo novo não pode tomar o lugar do último `auto` do anterior.
    copias: BTreeMap<(u64, String), Copia>,
    /// Número da partida em andamento. Só muda com a engine na mão ([`Saves::nova_partida`]).
    partida: u64,
    /// Que partida gravou cada arquivo por último, ou veio dele.
    donos: BTreeMap<PathBuf, u64>,
    /// Com parte que não foi lida: não se grava por cima.
    intocaveis: BTreeSet<PathBuf>,
}

struct Copia {
    captura: Captura<GameRules>,
    cena: String,
    blocos: Vec<(&'static str, Vec<u8>)>,
}

/// Blocos do save que são só da tela. Cada um tem dono, versão e leitura próprios; um que não se lê não derruba os
/// outros nem o save.
pub const BLOCOS_DA_TELA: [&str; 2] = [crate::camera_salva::BLOCO, crate::combate::BLOCO_MARCAS];

/// Quanto a tela pode estar à frente do último passo, s.
const FOLGA_DA_TELA: f64 = 0.25;

/// O que a tela mostra e a simulação não conhece, com o mundo e o instante dela.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NaTela {
    /// Partida em que a fase na tela foi aberta ([`Saves::partida`] naquela hora).
    pub partida: u64,
    /// Cena na tela.
    pub cena: String,
    /// Tempo simulado na tela, s.
    pub tempo_s: f64,
    /// Blocos prontos para o arquivo ([`BLOCOS_DA_TELA`]).
    pub blocos: Vec<(&'static str, Vec<u8>)>,
}

/// O que veio de um save além do mundo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aberto {
    /// O que o jogador precisa saber dele.
    pub aviso: Option<String>,
    /// Tempo simulado do save, s.
    pub tempo_s: f64,
    /// Os [`BLOCOS_DA_TELA`] que ele tem, como foram gravados. Nos saves antigos, nenhum.
    pub blocos: BTreeMap<String, Vec<u8>>,
}

/// Um save pedido. Solto sem gravar, deixa de contar como pendente.
pub struct Pedido {
    saves: Saves,
    nome: String,
    /// A partida do estado copiado, que pode já não ser a atual quando o disco responder.
    partida: u64,
    tela: Option<NaTela>,
    etapas: Etapas,
}

impl Pedido {
    /// Leva junto o que só a tela sabe.
    pub fn com_tela(mut self, tela: NaTela) -> Self {
        self.tela = Some(tela);
        self
    }

    /// Os blocos da tela, se ela ainda mostra este mundo. Eles saem da tela e o mundo é copiado depois, noutra
    /// thread: no meio pode ter entrado um jogo novo ou um save que falhou pela metade (partida), outra fase (cena) ou
    /// a mesma do começo (tempo). Na dúvida, o save vai sem eles.
    fn blocos_deste_mundo(
        &mut self,
        engine: &Engine,
        partida: u64,
    ) -> Vec<(&'static str, Vec<u8>)> {
        self.tela
            .take()
            .filter(|t| {
                t.partida == partida
                    && t.cena == engine.scene_path()
                    && t.tempo_s <= engine.world().sim.time + FOLGA_DA_TELA
            })
            .map(|t| t.blocos)
            .unwrap_or_default()
    }

    /// Copia o estado do mundo. É só o que precisa da engine: o resto é [`Pedido::gravar`], fora da trava, para um disco
    /// ocupado não parar o jogo.
    pub fn capturar(&mut self, engine: &Engine) {
        // a partida só muda com a engine na mão, e ela está aqui
        let partida = self.saves.partida();
        let copia = Copia {
            captura: engine.world().capturar(&self.nome),
            cena: engine.scene_path().to_string(),
            blocos: self.blocos_deste_mundo(engine, partida),
        };
        let velha = {
            let mut e = self.saves.fila.estado.lock();
            self.partida = partida;
            e.copias.insert((self.partida, self.nome.clone()), copia)
        };
        // a cópia anterior do mesmo save é solta já fora da trava da fila
        drop(velha);
        self.etapas.fim("esperar e copiar o mundo");
    }

    /// Compacta e grava num arquivo temporário, que toma o lugar do save no fim. Demora o que o disco demorar.
    /// O nome devolvido é o do arquivo usado, que pode ser o seguinte, se o pedido não puder ser tocado.
    /// `Ok(None)` = um pedido mais novo do mesmo save já levou esta cópia.
    pub fn gravar(mut self) -> anyhow::Result<Option<InfoSave>> {
        let chave = (self.partida, self.nome.clone());
        let copia = self.saves.fila.estado.lock().copias.remove(&chave);
        let Some(copia) = copia else {
            return Ok(None);
        };
        self.etapas.fim("esperar a vez");
        let mut snap = copia
            .captura
            .finalizar()
            .map_err(|e| anyhow::anyhow!("snapshot: {e}"))?;
        for (nome, bytes) in copia.blocos {
            snap.dados.extensoes.insert(nome.to_string(), bytes);
        }
        self.etapas.fim("montar");
        let (nome, caminho) = self.saves.preparar_gravacao(&self.nome, self.partida)?;
        self.etapas.fim("conferir o arquivo de antes");
        let erro = |e| anyhow::anyhow!("gravar {}: {e}", caminho.display());
        let bytes = snap.to_bytes().map_err(erro)?;
        self.etapas.fim("compactar");
        Snapshot::gravar_pronto(&caminho, &bytes).map_err(erro)?;
        self.etapas.fim("gravar e renomear");
        self.etapas.avisar(&format!("salvar '{nome}'"));
        let tamanho = bytes.len();
        self.saves
            .fila
            .estado
            .lock()
            .donos
            .insert(caminho.clone(), self.partida);
        tracing::info!(
            "jogo salvo em '{nome}' ({} bytes, passo {}, cena {})",
            tamanho,
            snap.cabecalho.passo,
            copia.cena
        );
        Ok(Some(InfoSave {
            nome,
            caminho,
            cena: snap.cabecalho.cena.clone(),
            passo: snap.cabecalho.passo,
            tempo_s: snap.cabecalho.tempo_s,
            incompativel: None,
            modificado: SystemTime::now(),
        }))
    }
}

impl Drop for Pedido {
    fn drop(&mut self) {
        self.saves.fila.estado.lock().pedidos -= 1;
        self.saves.fila.mudou.notify_all();
    }
}

/// O estado de jogo que está num arquivo de save.
enum NoArquivo {
    /// Não existe, ou não é um snapshot que esta engine abre (o próprio `Snapshot::save` o preserva).
    Nada,
    Atual,
    Antigo,
    Ilegivel,
    /// O disco não deixou ler agora (arquivo preso por outro programa).
    SemAcesso,
}

fn no_arquivo(caminho: &Path) -> NoArquivo {
    if !caminho.is_file() {
        return NoArquivo::Nada;
    }
    let Ok(bytes) = std::fs::read(caminho) else {
        return NoArquivo::SemAcesso;
    };
    let Ok(s) = Snapshot::from_bytes(&bytes) else {
        // de outra versão da simulação, ou estragado
        let de_outra = Snapshot::read_header(&bytes)
            .is_ok_and(|(v, h)| Snapshot::incompatibilidade(v, &h).is_some());
        return if de_outra {
            NoArquivo::Nada
        } else {
            NoArquivo::Ilegivel
        };
    };
    estado_de_jogo(&s)
}

fn estado_de_jogo(s: &Snapshot) -> NoArquivo {
    match s
        .dados
        .extensoes
        .get(game::runtime::NOME_EXTENSAO)
        .map(|b| game::runtime::conferir_estado_salvo(b))
    {
        None | Some(Ok(None)) => NoArquivo::Atual,
        Some(Ok(Some(_))) => NoArquivo::Antigo,
        Some(Err(_)) => NoArquivo::Ilegivel,
    }
}

/// Nome do save de um slot (0 = rápido).
pub fn nome_do_slot(slot: i64) -> String {
    if slot <= 0 {
        "rapido".into()
    } else {
        format!("slot_{slot}")
    }
}

fn nome_valido(nome: &str) -> bool {
    !nome.is_empty()
        && nome.len() <= 64
        && nome
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// Save a carregar: o `nome` dado ou, vazio, o mais recente que esta versão abre. `Err` = a
/// mensagem para a tela.
pub fn escolher(salvos: &[InfoSave], nome: &str) -> Result<String, String> {
    let recusa = |s: &InfoSave| {
        let motivo = s.incompativel.as_deref()?;
        Some(crate::versoes::explicar_save(&s.caminho, motivo))
    };
    if nome.is_empty() {
        return match salvos.iter().find(|s| s.incompativel.is_none()) {
            Some(s) => Ok(s.nome.clone()),
            None => Err(salvos
                .first()
                .and_then(recusa)
                .unwrap_or_else(|| "Não há jogo salvo.".into())),
        };
    }
    // o slot pode ter sido gravado noutro arquivo, por o dele não poder ser tocado: vale o mais recente
    let e_dele = |s: &&InfoSave| {
        let desvio = s.nome.strip_prefix(nome).and_then(|r| r.strip_prefix('_'));
        s.nome == nome || desvio.is_some_and(|k| k.parse::<u32>().is_ok_and(|k| k >= 2))
    };
    if let Some(s) = salvos
        .iter()
        .filter(e_dele)
        .find(|s| s.incompativel.is_none())
    {
        return Ok(s.nome.clone());
    }
    match salvos.iter().find(|s| s.nome == nome).and_then(recusa) {
        Some(m) => Err(m),
        None => Ok(nome.to_string()),
    }
}

impl Saves {
    /// Saves em `pasta`.
    pub fn new(pasta: PathBuf) -> Self {
        world::format::remove_stale_temporaries(&pasta);
        Self {
            pasta,
            fila: Arc::default(),
        }
    }

    /// Pasta padrão do projeto.
    pub fn pasta_padrao(raiz: &Path) -> PathBuf {
        raiz.join(".evengia").join("saves")
    }

    /// Pasta.
    pub fn pasta(&self) -> &Path {
        &self.pasta
    }

    fn caminho(&self, nome: &str) -> anyhow::Result<PathBuf> {
        if !nome_valido(nome) {
            anyhow::bail!("nome de save inválido '{nome}' (letras, dígitos, '_' ou '-')");
        }
        Ok(self.pasta.join(format!("{nome}.{EXTENSAO}")))
    }

    /// Começou outro jogo: nenhum save que está na pasta é dele. Chame com a engine na mão, logo depois de trocar
    /// o mundo: antes disso, um checkpoint do jogo que acaba ainda grava, e ficaria como se fosse do novo.
    pub fn nova_partida(&self) {
        self.fila.estado.lock().partida += 1;
    }

    /// Onde a `partida` grava `nome` sem perder o que já está lá, com a cópia feita se for preciso.
    fn preparar_gravacao(&self, nome: &str, partida: u64) -> anyhow::Result<(String, PathBuf)> {
        let nomes = std::iter::once(nome.to_string()).chain((2..).map(|k| format!("{nome}_{k}")));
        for n in nomes {
            let caminho = self.caminho(&n)?;
            let (meu, intocavel) = {
                let e = self.fila.estado.lock();
                (
                    e.donos.get(&caminho) == Some(&partida),
                    e.intocaveis.contains(&caminho),
                )
            };
            if intocavel {
                continue;
            }
            if meu {
                return Ok((n, caminho));
            }
            match no_arquivo(&caminho) {
                NoArquivo::Ilegivel => {
                    tracing::warn!(
                        "'{}' tem parte que esta versão não lê: não gravo por cima",
                        caminho.display()
                    );
                    self.fila.estado.lock().intocaveis.insert(caminho);
                }
                NoArquivo::SemAcesso => {
                    tracing::warn!(
                        "'{}' não pôde ser lido agora: gravo noutro arquivo",
                        caminho.display()
                    );
                }
                NoArquivo::Nada => return Ok((n, caminho)),
                // de outra partida
                NoArquivo::Atual => {
                    guardar_copia(&caminho, "anterior")?;
                    return Ok((n, caminho));
                }
                NoArquivo::Antigo => {
                    guardar_copia(&caminho, "outra-versao")?;
                    return Ok((n, caminho));
                }
            }
        }
        anyhow::bail!("não há nome livre para o save '{nome}'")
    }

    /// Número da partida em andamento. Muda com jogo novo e ao abrir um save, mesmo que ele falhe no meio.
    pub fn partida(&self) -> u64 {
        self.fila.estado.lock().partida
    }

    /// Pede o save `nome`. A partir daqui ele conta como pendente.
    pub fn pedir(&self, nome: &str) -> anyhow::Result<Pedido> {
        self.caminho(nome)?;
        let partida = {
            let mut e = self.fila.estado.lock();
            e.pedidos += 1;
            e.partida
        };
        Ok(Pedido {
            saves: self.clone(),
            partida,
            nome: nome.to_string(),
            tela: None,
            etapas: Etapas::agora(),
        })
    }

    /// Há save pedido que ainda não chegou ao disco.
    pub fn gravando(&self) -> bool {
        self.fila.estado.lock().pedidos > 0
    }

    /// Espera os saves pedidos chegarem ao disco. Nunca com a engine na mão: a cópia de um pedido pode precisar dela.
    pub fn esperar_gravacoes(&self) {
        let mut e = self.fila.estado.lock();
        while e.pedidos > 0 {
            self.fila.mudou.wait(&mut e);
        }
    }

    /// Saves existentes, do mais recente ao mais antigo.
    pub fn listar(&self) -> Vec<InfoSave> {
        let Ok(dir) = std::fs::read_dir(&self.pasta) else {
            return Vec::new();
        };
        let mut v: Vec<InfoSave> = dir
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == EXTENSAO))
            .filter_map(|p| {
                let nome = p.file_stem()?.to_string_lossy().to_string();
                let modificado = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
                let (versao, h) = Snapshot::load_header(&p).ok()?;
                let incompativel = Snapshot::incompatibilidade(versao, &h);
                Some(InfoSave {
                    nome,
                    caminho: p,
                    cena: h.cena,
                    passo: h.passo,
                    tempo_s: h.tempo_s,
                    incompativel,
                    modificado,
                })
            })
            .collect();
        v.sort_by(|a, b| b.modificado.cmp(&a.modificado).then(a.nome.cmp(&b.nome)));
        v
    }

    /// Carrega o save `nome` no mundo vivo (troca de cena antes, se o save for de outra).
    /// Devolve os blocos da tela e um aviso, se parte do progresso não pôde ser lida.
    ///
    /// Um save de formato antigo abre convertido; a primeira gravação por cima dele guarda uma cópia. Um com
    /// parte ilegível fica como está: esta partida grava em outro arquivo.
    pub fn carregar(&self, engine: &mut Engine, nome: &str) -> anyhow::Result<Aberto> {
        let mut etapas = Etapas::agora();
        let caminho = self.caminho(nome)?;
        if !caminho.is_file() {
            anyhow::bail!("o save '{nome}' não existe");
        }
        if let Ok((versao, h)) = Snapshot::load_header(&caminho)
            && let Some(m) = Snapshot::incompatibilidade(versao, &h)
        {
            anyhow::bail!("{}", crate::versoes::explicar_save(&caminho, &m));
        }
        let snap = Snapshot::load(&caminho)
            .map_err(|e| anyhow::anyhow!("{}", crate::versoes::explicar(&caminho, &e)))?;
        etapas.fim("ler");
        // o mundo vai mudar: se algo falhar no meio, o que sobrar também não é dono dos saves da partida de antes
        self.nova_partida();
        if let Some(cena) = snap.dados.cena_caminho.clone()
            && cena.replace('\\', "/") != engine.scene_path()
        {
            crate::versoes::conferir_cena(engine.project(), &cena).map_err(anyhow::Error::msg)?;
            engine
                .load_scene(&cena)
                .map_err(|e| anyhow::anyhow!("abrir a cena '{cena}' do save: {e}"))?;
            etapas.fim("abrir a cena");
        }
        let avisos = engine
            .restore_snapshot_com_avisos(&snap)
            .map_err(|e| anyhow::anyhow!("restaurar o save '{nome}': {e}"))
            .context("carregar save")?;
        etapas.fim("restaurar o mundo");
        etapas.avisar(&format!("carregar '{nome}'"));
        tracing::info!(
            "save '{nome}' carregado (passo {}, cena {})",
            snap.cabecalho.passo,
            engine.scene_path()
        );
        let mut aberto = Aberto {
            aviso: None,
            tempo_s: snap.cabecalho.tempo_s,
            blocos: BLOCOS_DA_TELA
                .iter()
                .filter_map(|n| Some((n.to_string(), snap.dados.extensoes.get(*n)?.clone())))
                .collect(),
        };
        // "sem estado da extensão" é normal num save anterior a ela; ilegível, não
        let ilegiveis: Vec<&str> = avisos
            .iter()
            .filter(|a| a.starts_with("extensão "))
            .map(String::as_str)
            .collect();
        let atual = matches!(estado_de_jogo(&snap), NoArquivo::Atual);
        let mut e = self.fila.estado.lock();
        if ilegiveis.is_empty() {
            if atual {
                let partida = e.partida;
                e.donos.insert(caminho, partida);
            }
            return Ok(aberto);
        }
        e.intocaveis.insert(caminho.clone());
        // o motivo técnico já está no log, com o save e a extensão
        let do_jogo = format!("extensão '{}'", game::runtime::NOME_EXTENSAO);
        let perdido = if ilegiveis.iter().any(|a| a.starts_with(&do_jogo)) {
            " Voltaram ao começo: mochila, objetivos, lutas, corridas, lojas e o andamento da história."
        } else {
            " Essa parte voltou ao começo."
        };
        aberto.aviso = Some(format!(
            "Parte do jogo salvo '{nome}' não pôde ser lida por esta versão.{perdido}\n\
             O arquivo não será alterado: esta partida grava em outro.\n{}",
            caminho.display()
        ));
        Ok(aberto)
    }
}

/// Cópias de um save, da mais antiga para a mais nova.
fn copias(caminho: &Path, tipo: &str) -> Vec<(u32, PathBuf)> {
    let (Some(pasta), Some(nome)) = (caminho.parent(), caminho.file_name()) else {
        return Vec::new();
    };
    let prefixo = format!("{}.{tipo}-", nome.to_string_lossy());
    let mut v: Vec<(u32, PathBuf)> = std::fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let p = e.ok()?.path();
            let n = p.file_name()?.to_string_lossy().to_string();
            let k = n.strip_prefix(&prefixo)?.strip_suffix(".antigo")?;
            Some((k.parse().ok()?, p))
        })
        .collect();
    v.sort();
    v
}

/// Grava a cópia inteira ou nada: com o disco cheio, uma cortada contaria em [`MAX_COPIAS`] e expulsaria as boas.
fn gravar_copia(copia: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    world::format::write_bytes(copia, bytes).with_context(|| {
        format!(
            "não consegui guardar o save anterior em {}; nada foi gravado por cima dele",
            copia.display()
        )
    })
}

/// Copia um save para `<nome>.evsnap.<tipo>-<n>.antigo`, ao lado, e tira as mais velhas do mesmo tipo que passarem
/// de [`MAX_COPIAS`]. A nova é gravada antes de qualquer outra sair. Os tipos não disputam lugar: recarregar e
/// passar por checkpoints gera cópias `anterior` à vontade, e elas não podem expulsar o save de `outra-versao`, que é
/// o único que o programa antigo abre.
fn guardar_copia(caminho: &Path, tipo: &str) -> anyhow::Result<PathBuf> {
    let bytes = std::fs::read(caminho).with_context(|| format!("ler {}", caminho.display()))?;
    let antes = copias(caminho, tipo);
    if let Some((_, igual)) = antes
        .iter()
        .find(|(_, c)| std::fs::read(c).is_ok_and(|b| b == bytes))
    {
        return Ok(igual.clone());
    }
    let n = antes.last().map_or(1, |(k, _)| k + 1);
    let nome = caminho
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let copia = caminho.with_file_name(format!("{nome}.{tipo}-{n}.antigo"));
    gravar_copia(&copia, &bytes)?;
    tracing::info!(
        "o save anterior de '{}' foi guardado em '{}'",
        caminho.display(),
        copia.display()
    );
    for (_, velha) in antes
        .iter()
        .take((antes.len() + 1).saturating_sub(MAX_COPIAS))
    {
        if let Err(e) = std::fs::remove_file(velha) {
            tracing::warn!("cópia antiga '{}': {e}", velha.display());
        }
    }
    Ok(copia)
}

#[cfg(test)]
mod testes {
    use super::*;

    fn save(nome: &str, incompativel: Option<&str>) -> InfoSave {
        InfoSave {
            nome: nome.into(),
            caminho: format!("{nome}.evsnap").into(),
            cena: "vale".into(),
            passo: 1,
            tempo_s: 1.0,
            incompativel: incompativel.map(String::from),
            modificado: SystemTime::now(),
        }
    }

    #[test]
    fn continuar_pula_os_de_outra_versao() {
        let v = [
            save("auto", Some("salvo pela engine 0.1")),
            save("slot_1", None),
        ];
        assert_eq!(escolher(&v, "").as_deref(), Ok("slot_1"));
        assert_eq!(escolher(&v, "slot_1").as_deref(), Ok("slot_1"));
        assert!(escolher(&v, "auto").unwrap_err().contains("engine 0.1"));
        assert!(escolher(&v[..1], "").unwrap_err().contains("auto.evsnap"));
        assert_eq!(escolher(&[], ""), Err("Não há jogo salvo.".into()));
    }

    fn engine(nome: &str) -> (Engine, Saves, PathBuf) {
        let raiz =
            std::env::temp_dir().join(format!("evengia-saves-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        world::Project::create(&raiz, "teste").expect("projeto");
        let cfg = api::EngineConfig::new(&raiz, api::EngineMode::Headless);
        let saves = Saves::new(raiz.join("saves"));
        (Engine::open(cfg).expect("engine"), saves, raiz)
    }

    #[test]
    fn com_o_disco_preso_o_jogo_anda_e_continuar_pega_o_save_novo() {
        let (mut e, saves, raiz) = engine("preso");
        e.step(3);
        let mut velho = saves.pedir("slot_1").expect("pedir");
        velho.capturar(&e);
        velho.gravar().expect("gravar").expect("gravado");
        e.step(4);
        // pedido e copiado, mas o disco ainda não respondeu
        let mut preso = saves.pedir("auto").expect("pedir");
        preso.capturar(&e);
        assert!(saves.gravando());
        let (s2, (tx, rx)) = (saves.clone(), std::sync::mpsc::channel());
        let carregar = std::thread::spawn(move || {
            s2.esperar_gravacoes();
            let nome = escolher(&s2.listar(), "").expect("há save");
            tx.send(nome).expect("avisar");
        });
        e.step(5);
        assert_eq!(e.state().passo, 12, "a engine não espera o disco");
        assert!(rx.try_recv().is_err(), "carregar espera o save pendente");
        assert_eq!(preso.gravar().expect("gravar").map(|i| i.passo), Some(7));
        assert_eq!(rx.recv().expect("nome"), "auto");
        carregar.join().expect("thread");
        saves.carregar(&mut e, "auto").expect("carregar");
        assert_eq!(e.state().passo, 7);
        let _ = std::fs::remove_dir_all(raiz);
    }

    #[test]
    fn gravacao_que_falha_solta_a_espera_e_deixa_o_save_anterior_inteiro() {
        let (mut e, saves, raiz) = engine("disco-falha");
        e.step(3);
        let mut bom = saves.pedir("auto").expect("pedir");
        bom.capturar(&e);
        bom.gravar().expect("gravar").expect("gravado");
        e.step(4);
        // só leitura: a troca pelo novo é negada, como num disco sem permissão
        let arquivo = saves.pasta().join("auto.evsnap");
        let livre = std::fs::metadata(&arquivo).expect("save").permissions();
        let mut presa = livre.clone();
        presa.set_readonly(true);
        std::fs::set_permissions(&arquivo, presa).expect("obstáculo");
        let mut ruim = saves.pedir("auto").expect("pedir");
        ruim.capturar(&e);
        let s2 = saves.clone();
        let carregar = std::thread::spawn(move || {
            s2.esperar_gravacoes();
            escolher(&s2.listar(), "")
        });
        let erro = ruim.gravar().expect_err("tinha de falhar");
        assert!(erro.to_string().contains("gravar"), "{erro}");
        assert_eq!(carregar.join().expect("thread").as_deref(), Ok("auto"));
        saves.carregar(&mut e, "auto").expect("o anterior abre");
        assert_eq!(e.state().passo, 3);
        let restos = std::fs::read_dir(saves.pasta())
            .expect("pasta")
            .flatten()
            .filter(|x| x.file_name().to_string_lossy().contains("tmp-evengia"))
            .count();
        assert_eq!(restos, 0, "sobrou arquivo pela metade");
        std::fs::set_permissions(&arquivo, livre).expect("solta");
        let _ = std::fs::remove_dir_all(raiz);
    }

    #[test]
    fn camera_vai_e_volta_pelo_arquivo_e_save_sem_ela_abre_igual() {
        use crate::camera_salva::{BLOCO, gravar, ler, testes::exemplo};
        let (mut e, saves, raiz) = engine("camera");
        e.step(3);
        let tela = |bytes: Vec<u8>, e: &Engine| NaTela {
            partida: saves.partida(),
            cena: e.scene_path().to_string(),
            tempo_s: e.world().sim.time,
            blocos: vec![(BLOCO, bytes)],
        };
        let ida_e_volta = |p: Pedido, e: &mut Engine| {
            let mut p = p;
            p.capturar(e);
            p.gravar().expect("gravar").expect("gravado");
            saves.carregar(e, "x").expect("abre")
        };
        let com = saves.pedir("x").expect("pedir");
        let com = com.com_tela(tela(gravar(&exemplo()), &e));
        let a = ida_e_volta(com, &mut e);
        assert_eq!(ler(&a.blocos[BLOCO]), Ok(exemplo()));
        assert_eq!((a.aviso, a.tempo_s), (None, e.world().sim.time));
        // ilegível: não é progresso perdido, e o arquivo continua podendo ser regravado
        let ruim = saves.pedir("x").expect("pedir");
        let ruim = ruim.com_tela(tela(b"lixo".to_vec(), &e));
        let r = ida_e_volta(ruim, &mut e);
        assert_eq!(r.aviso, None);
        assert!(ler(&r.blocos[BLOCO]).is_err());
        let sem = ida_e_volta(saves.pedir("x").expect("pedir"), &mut e);
        assert_eq!((sem.aviso, sem.blocos.len()), (None, 0));
        assert_eq!(saves.listar().len(), 1, "sempre no mesmo arquivo");
        drop(e);
        let _ = std::fs::remove_dir_all(raiz);
    }

    /// Entre ler a tela e copiar o mundo, outra thread pode trocar o mundo.
    #[test]
    fn tela_de_outro_mundo_nao_vai_no_save() {
        let (mut e, saves, raiz) = engine("tela-trocada");
        e.step(3);
        let agora = e.world().sim.time;
        let com = |cena: &str, tempo_s: f64| {
            let t = NaTela {
                partida: saves.partida(),
                cena: cena.into(),
                tempo_s,
                blocos: vec![(crate::camera_salva::BLOCO, vec![1, 2, 3])],
            };
            saves.pedir("x").expect("pedir").com_tela(t)
        };
        let cena = e.scene_path().to_string();
        let levou = |mut p: Pedido, e: &mut Engine| {
            p.capturar(e);
            p.gravar().expect("gravar").expect("gravado");
            !saves.carregar(e, "x").expect("abre").blocos.is_empty()
        };
        assert!(levou(com(&cena, agora), &mut e), "o mundo é o mesmo");
        // jogo novo no meio do caminho
        let p = com(&cena, agora);
        saves.nova_partida();
        assert!(!levou(p, &mut e));
        // outra fase, e a mesma fase recomeçada
        assert!(!levou(com("cenas/outra.scene.ron", agora), &mut e));
        assert!(!levou(com(&cena, agora + 60.0), &mut e));
        drop(e);
        let _ = std::fs::remove_dir_all(raiz);
    }

    #[test]
    fn pedidos_seguidos_do_mesmo_save_gravam_so_o_ultimo() {
        let (mut e, saves, raiz) = engine("seguidos");
        let mut a = saves.pedir("auto").expect("pedir");
        a.capturar(&e);
        e.step(9);
        let mut b = saves.pedir("auto").expect("pedir");
        b.capturar(&e);
        assert_eq!(a.gravar().expect("a").map(|i| i.passo), Some(9));
        assert!(b.gravar().expect("b").is_none());
        assert!(!saves.gravando());
        let _ = std::fs::remove_dir_all(raiz);
    }

    #[test]
    fn fechar_espera_o_disco_e_outros_comandos_nao() {
        use crate::leitura::{Comandos, Retorno};
        let (e, saves, raiz) = engine("fechar");
        let h = api::EngineHandle::spawn(e);
        let mut comandos = Comandos::new(h.clone(), false);
        let (soltar, preso) = std::sync::mpsc::channel::<()>();
        let mut pedido = saves.pedir("auto").expect("pedir");
        comandos.pedir(move |e| {
            pedido.capturar(e);
            Retorno::depois(move || {
                preso.recv().expect("disco");
                pedido.gravar().expect("gravar");
                Retorno::default()
            })
        });
        let (feito, visto) = std::sync::mpsc::channel();
        comandos.pedir(move |e| {
            e.step(1);
            feito.send(()).expect("avisar");
            Retorno::default()
        });
        let prazo = std::time::Duration::from_secs(20);
        visto
            .recv_timeout(prazo)
            .expect("o segundo comando não espera o disco do primeiro");
        assert!(saves.gravando());
        soltar.send(()).expect("soltar");
        comandos.encerrar();
        assert!(!saves.gravando());
        let s = Snapshot::load(&saves.pasta().join("auto.evsnap")).expect("arquivo inteiro");
        assert_eq!(s.cabecalho.passo, 0);
        h.shutdown();
        let _ = std::fs::remove_dir_all(raiz);
    }

    #[test]
    fn slot_desviado_e_achado_pelo_slot() {
        // do mais recente ao mais antigo, como em `listar`
        let v = [
            save("slot_1_2", None),
            save("slot_10", None),
            save("slot_1", None),
        ];
        assert_eq!(escolher(&v, "slot_1").as_deref(), Ok("slot_1_2"));
        assert_eq!(escolher(&v[1..], "slot_1").as_deref(), Ok("slot_1"));
        assert_eq!(escolher(&v, "slot_10").as_deref(), Ok("slot_10"));
    }

    struct Pasta(PathBuf);

    impl Pasta {
        fn nova(nome: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("evengia-saves-{nome}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).expect("pasta");
            Self(p)
        }
    }

    impl Drop for Pasta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn copia_uma_vez_e_guarda_so_as_mais_novas() {
        let p = Pasta::nova("copias");
        let save = p.0.join("auto.evsnap");
        std::fs::write(&save, b"0").expect("save");
        let a = guardar_copia(&save, "outra-versao").expect("cópia");
        assert_eq!(guardar_copia(&save, "outra-versao").expect("a mesma"), a);
        for k in 1..8 {
            std::fs::write(&save, k.to_string()).expect("save");
            guardar_copia(&save, "anterior").expect("cópia");
        }
        assert!(
            a.is_file(),
            "a de outra versão não sai por causa das outras"
        );
        let v = copias(&save, "anterior");
        assert_eq!(v.len(), MAX_COPIAS);
        let textos: Vec<String> = v
            .iter()
            .map(|(_, c)| std::fs::read_to_string(c).expect("cópia"))
            .collect();
        assert_eq!(textos, ["3", "4", "5", "6", "7"]);
        // as cópias não aparecem na lista de jogos salvos
        assert!(Saves::new(p.0.clone()).listar().is_empty());
    }

    #[test]
    fn copia_que_falha_nao_deixa_resto_nem_expulsa_as_boas() {
        let p = Pasta::nova("falha");
        let save = p.0.join("auto.evsnap");
        for k in 1..=MAX_COPIAS {
            std::fs::write(&save, k.to_string()).expect("save");
            guardar_copia(&save, "anterior").expect("cópia");
        }
        let antes = copias(&save, "anterior");
        std::fs::write(&save, b"novo").expect("save");
        // o nome da próxima cópia já é uma pasta: a gravação não tem como terminar
        let n = MAX_COPIAS + 1;
        let tomado = p.0.join(format!("auto.evsnap.anterior-{n}.antigo"));
        std::fs::create_dir(&tomado).expect("pasta no lugar");
        std::fs::write(tomado.join("x"), b"x").expect("pasta cheia");
        assert!(gravar_copia(&tomado, b"novo").is_err());
        std::fs::remove_dir_all(&tomado).expect("tirar");
        assert_eq!(copias(&save, "anterior"), antes);
        let restos: Vec<String> = std::fs::read_dir(&p.0)
            .expect("pasta")
            .filter_map(|e| Some(e.ok()?.file_name().to_string_lossy().to_string()))
            .filter(|n| n != "auto.evsnap" && !n.ends_with(".antigo"))
            .collect();
        assert!(restos.is_empty(), "{restos:?}");
    }

    #[test]
    fn arquivo_que_nao_se_le_nao_e_regravado() {
        let p = Pasta::nova("ilegivel");
        let auto = p.0.join("auto.evsnap");
        std::fs::write(&auto, b"isto nao e um save").expect("save");
        let s = Saves::new(p.0.clone());
        let (nome, onde) = s.preparar_gravacao("auto", 0).expect("preparar");
        assert_eq!((nome.as_str(), onde), ("auto_2", p.0.join("auto_2.evsnap")));
        assert_eq!(std::fs::read(&auto).expect("auto"), b"isto nao e um save");
        // o que esta partida gravou é dela; depois de começar outra, não
        let rapido = p.0.join("rapido.evsnap");
        s.fila.estado.lock().donos.insert(rapido.clone(), 0);
        std::fs::write(&rapido, b"x").expect("save");
        assert_eq!(s.preparar_gravacao("rapido", 0).expect("meu").0, "rapido");
        s.nova_partida();
        let nova = s.fila.estado.lock().partida;
        assert_eq!(
            s.preparar_gravacao("rapido", nova).expect("outro").0,
            "rapido_2"
        );
    }

    #[test]
    fn save_pendente_do_jogo_anterior_sobrevive_ao_jogo_novo() {
        let (mut e, saves, raiz) = engine("duas-partidas");
        e.step(3);
        let mut velho = saves.pedir("auto").expect("pedir");
        velho.capturar(&e);
        // o disco não respondeu e o jogador já começou outro jogo, que chega ao primeiro checkpoint
        saves.nova_partida();
        e.step(4);
        let mut novo = saves.pedir("auto").expect("pedir");
        novo.capturar(&e);
        assert_eq!(velho.gravar().expect("velho").map(|i| i.passo), Some(3));
        assert_eq!(novo.gravar().expect("novo").map(|i| i.passo), Some(7));
        let auto = saves.pasta().join("auto.evsnap");
        assert_eq!(Snapshot::load(&auto).expect("auto").cabecalho.passo, 7);
        let guardados = copias(&auto, "anterior");
        assert_eq!(guardados.len(), 1);
        let anterior = Snapshot::load(&guardados[0].1).expect("cópia");
        assert_eq!(
            anterior.cabecalho.passo, 3,
            "o do jogo anterior ficou guardado"
        );
        // regravar o próprio save não faz outra cópia
        e.step(1);
        let mut outro = saves.pedir("auto").expect("pedir");
        outro.capturar(&e);
        outro.gravar().expect("gravar").expect("gravado");
        assert_eq!(copias(&auto, "anterior").len(), 1);
        let _ = std::fs::remove_dir_all(raiz);
    }

    #[test]
    fn slot_ilegivel_fica_como_esta_e_o_slot_volta_com_o_que_foi_salvo() {
        let (mut e, saves, raiz) = engine("slot-ilegivel");
        std::fs::create_dir_all(saves.pasta()).expect("pasta");
        let ruim = saves.pasta().join("slot_1.evsnap");
        std::fs::write(&ruim, b"isto nao e um save").expect("save");
        e.step(5);
        let mut p = saves.pedir("slot_1").expect("pedir");
        p.capturar(&e);
        let info = p.gravar().expect("gravar").expect("gravado");
        assert_eq!(info.nome, "slot_1_2", "é este nome que vai para a tela");
        e.step(6);
        let nome = escolher(&saves.listar(), "slot_1").expect("achar o slot");
        saves.carregar(&mut e, &nome).expect("carregar");
        assert_eq!(e.state().passo, 5);
        assert_eq!(std::fs::read(&ruim).expect("slot_1"), b"isto nao e um save");
        let _ = std::fs::remove_dir_all(raiz);
    }
}
