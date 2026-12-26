//! Desfazer de arquivos, na mesma ordem das operações de cena.
//!
//! Com a engine aberta, a edição entra no histórico dela (`Engine::registrar_arquivos`), o mesmo das
//! operações de cena. Sem engine (projeto que não abre), ou no que ela recusa (a cena aberta
//! gravada como arquivo), a edição fica aqui: o que havia antes vai para
//! `<projeto>/.evengia/desfazer/<processo>/`, e [`Desfazer::ultimo`] e [`Desfazer::proximo`] comparam
//! os horários para dizer qual dos dois lados é a vez.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use walkdir::WalkDir;
use world::edit::EdicaoArquivo;

use crate::engine::FonteEngine;
use crate::sandbox::ProjectSandbox;
use crate::util::unix_ms;

/// Edições guardadas.
const LIMITE: usize = 200;
/// Maior edição que vai para o histórico da engine, bytes.
const ENGINE_MAX: u64 = 256 * 1024 * 1024;
/// Restos de processos antigos são apagados depois disto.
const VALIDADE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Pasta das cópias que ficam em disco depois de fechar o programa, dentro de `.evengia/desfazer`.
const COPIAS: &str = "copias";
/// Destas, as mais novas ficam sempre; as outras, por [`COPIAS_VALIDADE`].
const COPIAS_FICAM: usize = 20;
const COPIAS_VALIDADE: Duration = Duration::from_secs(90 * 24 * 60 * 60);
/// O que é cada cópia e de onde veio.
const COPIAS_INDICE: &str = "indice.txt";

/// Uma edição de arquivos no histórico.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdicaoArquivos {
    /// Número crescente.
    pub indice: u64,
    /// Quem fez.
    pub autor: String,
    /// O que fez.
    pub descricao: String,
    /// Quando, ms desde a época Unix.
    pub horario_ms: i64,
    /// Está desfeita.
    pub desfeita: bool,
    /// Caminhos relativos ao projeto.
    pub caminhos: Vec<String>,
}

/// Arquivo mudado por outro depois da edição.
#[derive(Debug, thiserror::Error)]
pub enum ErroDesfazer {
    /// Nada na pilha.
    #[error("nada para {0}")]
    Vazio(&'static str),
    /// O arquivo mudou depois da edição.
    #[error(
        "`{0}` mudou depois desta edição; desfazer apagaria essa mudança. Desfaça à mão ou repita com `forcar: true`"
    )]
    Mudou(String),
    /// Leitura ou escrita.
    #[error("{caminho}: {origem}")]
    Io {
        /// Caminho.
        caminho: String,
        /// Causa.
        origem: io::Error,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Marca(Option<(u64, Option<SystemTime>)>);

#[derive(Debug)]
struct Alvo {
    real: PathBuf,
    /// Onde está guardado o outro lado (antes, se feita; depois, se desfeita).
    guardado: PathBuf,
    /// Como o arquivo ficou da última vez que mexemos nele.
    marca: Marca,
}

#[derive(Debug)]
struct Registro {
    dados: EdicaoArquivos,
    pasta: PathBuf,
    alvos: Vec<Alvo>,
}

#[derive(Debug, Default)]
struct Estado {
    registros: Vec<Registro>,
    proximo: u64,
}

/// Cópias em disco de quem troca um arquivo de cada vez.
#[derive(Debug, Default)]
struct CopiaDaSessao {
    pasta: Option<PathBuf>,
    /// O que já está em `pasta`.
    dentro: BTreeSet<String>,
    /// Como uma ferramenta deixou cada arquivo.
    marcas: BTreeMap<String, Marca>,
}

/// Histórico de edições de arquivo de um projeto. Barato de clonar.
#[derive(Clone, Debug)]
pub struct Desfazer {
    raiz: Arc<PathBuf>,
    sandbox: Arc<ProjectSandbox>,
    estado: Arc<Mutex<Estado>>,
    engine: Arc<Mutex<Option<Arc<FonteEngine>>>>,
    da_sessao: Arc<Mutex<CopiaDaSessao>>,
}

/// Edição sendo feita: guarde cada caminho **antes** de mudar e chame [`Self::concluir`]. Soltar
/// sem concluir descarta o registro (não restaura os arquivos).
#[derive(Debug)]
pub struct EdicaoAberta {
    dono: Desfazer,
    registro: Option<Registro>,
    /// Onde ficou em disco o que esta edição troca ou apaga.
    copia: Option<PathBuf>,
    /// Quem abriu já guardou a cópia de tudo.
    ja_copiada: bool,
}

fn io_em(caminho: &Path) -> impl FnOnce(io::Error) -> ErroDesfazer + '_ {
    move |origem| ErroDesfazer::Io {
        caminho: crate::sandbox::caminho_exibicao(caminho),
        origem,
    }
}

fn existe(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}

/// Copia arquivo ou pasta, sem seguir links (um link não é copiado).
fn copiar(de: &Path, para: &Path) -> Result<(), ErroDesfazer> {
    for e in WalkDir::new(de).follow_links(false) {
        let e = e.map_err(|e| io_em(de)(e.into()))?;
        let rel = e.path().strip_prefix(de).unwrap_or(Path::new(""));
        let alvo = if rel.as_os_str().is_empty() {
            para.to_path_buf()
        } else {
            para.join(rel)
        };
        if e.file_type().is_dir() {
            fs::create_dir_all(&alvo).map_err(io_em(&alvo))?;
        } else if e.file_type().is_file() {
            fs::copy(e.path(), &alvo).map_err(io_em(e.path()))?;
        }
    }
    Ok(())
}

fn apagar(p: &Path) -> io::Result<()> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p).or_else(|_| fs::remove_dir(p)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Tamanho somado e data mais nova.
fn marcar(p: &Path) -> Marca {
    if !existe(p) {
        return Marca(None);
    }
    let (mut bytes, mut data) = (0, None);
    for m in WalkDir::new(p)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
    {
        bytes += m.len();
        data = data.max(m.modified().ok());
    }
    Marca(Some((bytes, data)))
}

impl Desfazer {
    /// Histórico vazio para o projeto da sandbox.
    pub fn new(sandbox: Arc<ProjectSandbox>) -> Self {
        let base = sandbox.raiz().join(".evengia").join("desfazer");
        limpar_antigos(&base);
        Self {
            raiz: Arc::new(base.join(crate::util::novo_id_sessao())),
            sandbox,
            estado: Arc::default(),
            engine: Arc::default(),
            da_sessao: Arc::default(),
        }
    }

    /// Pasta do projeto.
    pub fn projeto(&self) -> &Path {
        self.sandbox.raiz()
    }

    /// Passa a guardar as edições no histórico desta engine, quando ela estiver aberta.
    pub(crate) fn ligar_engine(&self, fonte: Arc<FonteEngine>) {
        *self.engine.lock() = Some(fonte);
    }

    /// A engine ligada, se já abriu.
    pub(crate) fn engine_aberta(&self) -> Option<api::EngineHandle> {
        self.engine.lock().as_ref().and_then(|f| f.se_aberta())
    }

    /// Entrega a edição à engine. `false` = fica no histórico daqui.
    fn entregar(&self, r: &Registro) -> bool {
        let Some(h) = self.engine.lock().as_ref().and_then(|f| f.se_aberta()) else {
            return false;
        };
        let Some(anteriores) = anteriores(&self.sandbox, &r.alvos) else {
            return false;
        };
        let autor = r.dados.autor.parse().unwrap_or(world::Author::Claude);
        match h.with_mut(|e| e.registrar_arquivos(anteriores, autor, &r.dados.descricao)) {
            Ok(_) => true,
            Err(e) => {
                tracing::debug!("edição fora do histórico da engine: {e}");
                false
            }
        }
    }

    /// Copia `reais` para uma pasta nova em `.evengia/desfazer/copias`, que continua lá depois de fechar o
    /// programa, com um índice do que é cada cópia. É para antes de trocar o que a pessoa fez: com qualquer
    /// falha, não sobra cópia pela metade, e quem chamou não deve trocar nada.
    pub fn guardar_copia(&self, motivo: &str, reais: &[PathBuf]) -> Result<PathBuf, ErroDesfazer> {
        let pasta = self.nova_copia(motivo)?;
        for real in reais {
            if let Err(e) = self.por_na_copia(&pasta, real) {
                let _ = fs::remove_dir_all(&pasta);
                return Err(e);
            }
        }
        Ok(pasta)
    }

    /// Como [`Self::guardar_copia`], para quem troca um arquivo de cada vez: guarda `real` se o que está no disco
    /// não é o que uma ferramenta desta sessão deixou ali. `None` = não havia nada da pessoa a guardar.
    fn guardar_uma_vez(&self, real: &Path) -> Result<Option<PathBuf>, ErroDesfazer> {
        let mut s = self.da_sessao.lock();
        let chave = self.chave(real);
        let agora = marcar(real);
        if s.marcas.get(&chave) == Some(&agora) {
            return Ok(None);
        }
        let pasta = match &s.pasta {
            Some(p) if !s.dentro.contains(&chave) => p.clone(),
            // a pessoa mexeu depois da primeira cópia: a versão nova vai para outra pasta
            _ => {
                let p = self.nova_copia("trocar arquivos um a um nesta sessão")?;
                s.pasta = Some(p.clone());
                s.dentro.clear();
                p
            }
        };
        self.por_na_copia(&pasta, real)?;
        s.dentro.insert(chave.clone());
        // guardado como está: repetir a chamada sem mudança não copia de novo
        s.marcas.insert(chave, agora);
        Ok(Some(pasta))
    }

    /// O Windows não distingue maiúsculas no nome.
    fn chave(&self, real: &Path) -> String {
        self.sandbox.relativo(real).to_lowercase()
    }

    /// Anota como uma ferramenta deixou `real` (arquivo ou pasta, ou nada, se o apagou). Enquanto ficar assim, não
    /// há trabalho da pessoa ali. Quem não anota só gera cópia a mais.
    pub fn depois_de_gravar(&self, real: &Path) {
        let Ok(real) = self.por_dentro(real) else {
            return;
        };
        let mut s = self.da_sessao.lock();
        let chave = self.chave(&real);
        let abaixo = format!("{chave}/");
        s.marcas
            .retain(|k, _| *k != chave && !k.starts_with(&abaixo));
        for e in WalkDir::new(&real)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
        {
            s.marcas.insert(self.chave(e.path()), marcar(e.path()));
        }
    }

    /// `real` na forma que a sandbox usa: a engine devolve o caminho sem o prefixo dela.
    fn por_dentro(&self, real: &Path) -> Result<PathBuf, ErroDesfazer> {
        if real.starts_with(self.sandbox.raiz()) {
            Ok(real.to_path_buf())
        } else {
            fs::canonicalize(real).map_err(io_em(real))
        }
    }

    /// O ponto por onde passa toda troca e remoção de arquivo pelo MCP, direto ou por [`EdicaoAberta::antes`]:
    /// guarda em disco cada arquivo de `real` (um arquivo ou uma pasta) que não está como uma ferramenta desta
    /// sessão o deixou. Chame antes de mudar, não mude se falhar, e chame [`Self::depois_de_gravar`] no fim. Devolve a pasta das cópias, se guardou algo.
    pub fn antes_de_gravar(&self, real: &Path) -> Result<Option<PathBuf>, ErroDesfazer> {
        let estado = self.sandbox.raiz().join(".evengia");
        let mut onde = None;
        if !existe(real) {
            return Ok(onde);
        }
        let real = &self.por_dentro(real)?;
        for e in WalkDir::new(real).follow_links(false) {
            let e = e.map_err(|e| io_em(real)(e.into()))?;
            // o que a engine gera não é da pessoa, e um link sai sem o destino
            if e.file_type().is_file() && !e.path().starts_with(&estado) {
                onde = self.guardar_uma_vez(e.path())?.or(onde);
            }
        }
        Ok(onde)
    }

    /// Pasta de cópia vazia, com o começo do índice.
    fn nova_copia(&self, motivo: &str) -> Result<PathBuf, ErroDesfazer> {
        let base = self.raiz.parent().unwrap_or(&self.raiz).join(COPIAS);
        fs::create_dir_all(&base).map_err(io_em(&base))?;
        let quando = crate::util::iso_utc(unix_ms(SystemTime::now()));
        let pasta = base.join(format!(
            "{}-{}",
            quando[..19].replace(':', "-"),
            crate::util::novo_id_sessao()
        ));
        fs::create_dir(&pasta).map_err(io_em(&pasta))?;
        let p = pasta.join(COPIAS_INDICE);
        let indice = format!(
            "Cópia feita antes de {motivo}, em {quando}.\nPara voltar um arquivo, copie-o para o caminho de origem, a partir da pasta do projeto.\n\ncópia -> origem\n"
        );
        if let Err(e) = fs::write(&p, indice) {
            let _ = fs::remove_dir_all(&pasta);
            return Err(io_em(&p)(e));
        }
        limpar_copias(&base, COPIAS_FICAM, COPIAS_VALIDADE);
        Ok(pasta)
    }

    /// Copia `real`, confere e anota no índice. Com falha, a cópia dele não fica.
    fn por_na_copia(&self, pasta: &Path, real: &Path) -> Result<(), ErroDesfazer> {
        // com um caminho de fora, o destino seria o próprio arquivo, e a limpeza de um erro o apagaria
        if real == self.sandbox.raiz() || !real.starts_with(self.sandbox.raiz()) {
            return Err(ErroDesfazer::Io {
                caminho: crate::sandbox::caminho_exibicao(real),
                origem: io::Error::other("o arquivo não fica dentro do projeto"),
            });
        }
        let rel = self.sandbox.relativo(real);
        let copia = pasta.join("arquivos").join(&rel);
        let r = (|| {
            if let Some(p) = copia.parent() {
                fs::create_dir_all(p).map_err(io_em(p))?;
            }
            copiar(real, &copia)?;
            if real.is_file()
                && fs::read(real).map_err(io_em(real))?
                    != fs::read(&copia).map_err(io_em(&copia))?
            {
                return Err(ErroDesfazer::Io {
                    caminho: rel.clone(),
                    origem: io::Error::other("a cópia não saiu igual"),
                });
            }
            let p = pasta.join(COPIAS_INDICE);
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&p)
                .and_then(|mut f| writeln!(f, "arquivos/{rel} -> {rel}"))
                .map_err(io_em(&p))
        })();
        if r.is_err() {
            let _ = apagar(&copia);
        }
        r
    }

    /// Começa uma edição.
    pub fn abrir(&self, autor: &str, descricao: impl Into<String>) -> EdicaoAberta {
        let mut e = self.estado.lock();
        e.proximo += 1;
        let indice = e.proximo;
        EdicaoAberta {
            copia: None,
            ja_copiada: false,
            dono: self.clone(),
            registro: Some(Registro {
                pasta: self.raiz.join(indice.to_string()),
                alvos: Vec::new(),
                dados: EdicaoArquivos {
                    indice,
                    autor: autor.to_string(),
                    descricao: descricao.into(),
                    horario_ms: 0,
                    desfeita: false,
                    caminhos: Vec::new(),
                },
            }),
        }
    }

    /// Edições, da mais antiga para a mais nova.
    pub fn listar(&self) -> Vec<EdicaoArquivos> {
        self.estado
            .lock()
            .registros
            .iter()
            .map(|r| r.dados.clone())
            .collect()
    }

    /// Edição que o próximo desfazer pega, se for mais nova que a última da cena.
    pub fn ultimo(&self, cena: &world::edit::History) -> Option<EdicaoArquivos> {
        let da_cena = cena
            .entradas
            .iter()
            .filter(|e| !e.desfeita)
            .map(|e| e.horario_ms)
            .max();
        self.listar()
            .into_iter()
            .rfind(|e| !e.desfeita)
            .filter(|e| da_cena.is_none_or(|t| e.horario_ms >= t))
    }

    /// Edição que o próximo refazer pega, se vier antes da próxima da cena.
    pub fn proximo(&self, cena: &world::edit::History) -> Option<EdicaoArquivos> {
        let edicao = self.listar().into_iter().find(|e| e.desfeita)?;
        let feita = cena
            .entradas
            .iter()
            .filter(|e| !e.desfeita)
            .map(|e| e.horario_ms)
            .max()
            .unwrap_or(i64::MIN);
        // uma operação de cena nova depois do desfazer encerra o refazer, como no histórico dela
        if feita > edicao.horario_ms {
            return None;
        }
        // desfeitas mais velhas que uma operação feita já não podem ser refeitas: não contam
        cena.entradas
            .iter()
            .filter(|e| e.desfeita && e.horario_ms > feita)
            .all(|e| e.horario_ms >= edicao.horario_ms)
            .then_some(edicao)
    }

    /// Desfaz a última edição de arquivos.
    pub fn desfazer(&self, forcar: bool) -> Result<EdicaoArquivos, ErroDesfazer> {
        let mut e = self.estado.lock();
        let r = e
            .registros
            .iter_mut()
            .rfind(|r| !r.dados.desfeita)
            .ok_or(ErroDesfazer::Vazio("desfazer"))?;
        self.trocar(r, forcar)?;
        Ok(r.dados.clone())
    }

    /// Refaz a última edição desfeita.
    pub fn refazer(&self, forcar: bool) -> Result<EdicaoArquivos, ErroDesfazer> {
        let mut e = self.estado.lock();
        let r = e
            .registros
            .iter_mut()
            .find(|r| r.dados.desfeita)
            .ok_or(ErroDesfazer::Vazio("refazer"))?;
        self.trocar(r, forcar)?;
        Ok(r.dados.clone())
    }

    /// Troca o que está no projeto pelo que está guardado, nos dois sentidos.
    fn trocar(&self, r: &mut Registro, forcar: bool) -> Result<(), ErroDesfazer> {
        for a in &r.alvos {
            // o caminho pode ter virado um link para fora depois da edição
            let rel = self.sandbox.relativo(&a.real);
            let agora = self
                .sandbox
                .resolver_sem_seguir_folha(&rel)
                .and_then(|p| self.sandbox.verificar_escrita(&p).map(|()| p));
            if agora.is_err() {
                return Err(ErroDesfazer::Io {
                    caminho: rel,
                    origem: io::Error::other("o caminho não fica mais dentro do projeto"),
                });
            }
            if !forcar && marcar(&a.real) != a.marca {
                return Err(ErroDesfazer::Mudou(rel));
            }
        }
        // à força, o que mudou depois da edição sairia sem volta
        let perdidos: Vec<PathBuf> = r
            .alvos
            .iter()
            .filter(|a| existe(&a.real) && marcar(&a.real) != a.marca)
            .map(|a| a.real.clone())
            .collect();
        if !perdidos.is_empty() {
            self.guardar_copia("desfazer ou refazer à força", &perdidos)?;
        }
        for a in r.alvos.iter_mut().rev() {
            let outro = a.guardado.with_extension("troca");
            apagar(&outro).map_err(io_em(&outro))?;
            if existe(&a.real) {
                copiar(&a.real, &outro)?;
                apagar(&a.real).map_err(io_em(&a.real))?;
            }
            if existe(&a.guardado) {
                if let Some(p) = a.real.parent() {
                    fs::create_dir_all(p).map_err(io_em(p))?;
                }
                copiar(&a.guardado, &a.real)?;
                apagar(&a.guardado).map_err(io_em(&a.guardado))?;
            }
            if existe(&outro) {
                fs::rename(&outro, &a.guardado).map_err(io_em(&outro))?;
            }
            a.marca = marcar(&a.real);
            self.depois_de_gravar(&a.real);
        }
        r.dados.desfeita = !r.dados.desfeita;
        Ok(())
    }
}

impl EdicaoAberta {
    /// Para quem já guardou com [`Desfazer::guardar_copia`] tudo o que vai trocar.
    pub(crate) fn com_copia(mut self) -> Self {
        self.ja_copiada = true;
        self
    }

    /// Onde ficou em disco o que havia, para dizer na resposta; `None` se não havia ou já estava guardado.
    pub(crate) fn copia(&self) -> Option<PathBuf> {
        self.copia.clone()
    }

    /// Guarda como `real` está agora, para o desfazer e em disco. Chame antes de criar, mudar ou apagar.
    pub fn antes(&mut self, real: &Path) -> Result<(), ErroDesfazer> {
        let Some(r) = &mut self.registro else {
            return Ok(());
        };
        if r.alvos.iter().any(|a| a.real == real) {
            return Ok(());
        }
        fs::create_dir_all(&r.pasta).map_err(io_em(&r.pasta))?;
        let guardado = r.pasta.join(format!("a{}", r.alvos.len()));
        if existe(real) {
            copiar(real, &guardado)?;
            if !self.ja_copiada
                && let Some(p) = self.dono.antes_de_gravar(real)?
            {
                self.copia = Some(p);
            }
        }
        r.dados.caminhos.push(self.dono.sandbox.relativo(real));
        r.alvos.push(Alvo {
            real: real.to_path_buf(),
            guardado,
            marca: Marca(None),
        });
        Ok(())
    }

    /// Registra um arquivo que a edição criou e que não existia antes, quando o nome só se conhece
    /// depois: desfazer o apaga.
    pub fn criado(&mut self, real: &Path) {
        let Some(r) = &mut self.registro else {
            return;
        };
        if r.alvos.iter().any(|a| a.real == real) {
            return;
        }
        let guardado = r.pasta.join(format!("a{}", r.alvos.len()));
        r.dados.caminhos.push(self.dono.sandbox.relativo(real));
        r.alvos.push(Alvo {
            real: real.to_path_buf(),
            guardado,
            marca: Marca(None),
        });
    }

    /// A edição foi feita: entra no histórico e descarta o que havia para refazer.
    pub fn concluir(mut self) {
        let Some(mut r) = self.registro.take() else {
            return;
        };
        for a in &r.alvos {
            self.dono.depois_de_gravar(&a.real);
        }
        if self.dono.entregar(&r) {
            let _ = fs::remove_dir_all(&r.pasta);
            return;
        }
        for a in &mut r.alvos {
            a.marca = marcar(&a.real);
        }
        r.dados.horario_ms = unix_ms(SystemTime::now()) as i64;
        let mut e = self.dono.estado.lock();
        let (ficam, saem): (Vec<_>, Vec<_>) = std::mem::take(&mut e.registros)
            .into_iter()
            .partition(|x| !x.dados.desfeita);
        e.registros = ficam;
        for x in saem {
            let _ = fs::remove_dir_all(&x.pasta);
        }
        e.registros.push(r);
        while e.registros.len() > LIMITE {
            let x = e.registros.remove(0);
            let _ = fs::remove_dir_all(&x.pasta);
        }
    }
}

impl Drop for EdicaoAberta {
    fn drop(&mut self) {
        if let Some(r) = &self.registro {
            let _ = fs::remove_dir_all(&r.pasta);
        }
    }
}

/// Conteúdo anterior de cada arquivo tocado (`None` = não existia). Devolve `None` se for grande
/// demais para a memória ou não der para ler.
fn anteriores(sandbox: &ProjectSandbox, alvos: &[Alvo]) -> Option<Vec<EdicaoArquivo>> {
    let arquivos = |raiz: &Path| -> Vec<PathBuf> {
        WalkDir::new(raiz)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter_map(|e| e.path().strip_prefix(raiz).ok().map(Path::to_path_buf))
            .collect()
    };
    let juntar = |base: &Path, rel: &Path| {
        if rel.as_os_str().is_empty() {
            base.to_path_buf()
        } else {
            base.join(rel)
        }
    };
    let mut v = Vec::new();
    let mut total = 0;
    for a in alvos {
        let antes = arquivos(&a.guardado);
        for rel in &antes {
            let p = juntar(&a.guardado, rel);
            total += fs::metadata(&p).ok()?.len();
            if total > ENGINE_MAX {
                return None;
            }
            v.push(EdicaoArquivo {
                caminho: sandbox.relativo(&juntar(&a.real, rel)),
                conteudo: Some(fs::read(&p).ok()?),
            });
        }
        for rel in arquivos(&a.real) {
            if !antes.contains(&rel) {
                v.push(EdicaoArquivo::apagar(
                    &sandbox.relativo(&juntar(&a.real, &rel)),
                ));
            }
        }
    }
    Some(v)
}

fn limpar_antigos(base: &Path) {
    let Ok(itens) = fs::read_dir(base) else {
        return;
    };
    limpar_copias(&base.join(COPIAS), COPIAS_FICAM, COPIAS_VALIDADE);
    for i in itens.flatten().filter(|i| i.file_name() != COPIAS) {
        let velho = i
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|d| d > VALIDADE);
        if velho {
            let _ = fs::remove_dir_all(i.path());
        }
    }
}

/// Apaga as cópias além das `ficam` mais novas que já passaram de `validade`.
fn limpar_copias(base: &Path, ficam: usize, validade: Duration) {
    let Ok(itens) = fs::read_dir(base) else {
        return;
    };
    // o nome começa pela data
    let mut pastas: Vec<PathBuf> = itens.flatten().map(|i| i.path()).collect();
    pastas.sort();
    pastas.reverse();
    for p in pastas.iter().skip(ficam) {
        let velha = fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|d| d >= validade);
        if velha {
            let _ = fs::remove_dir_all(p);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use world::Author;
    use world::edit::{History, HistoryEntry};

    fn novo(nome: &str) -> (PathBuf, Desfazer) {
        let p =
            std::env::temp_dir().join(format!("evengia-desfazer-{nome}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        let s = Arc::new(ProjectSandbox::new(&p).unwrap());
        (s.raiz().to_path_buf(), Desfazer::new(s))
    }

    fn escrever(d: &Desfazer, p: &Path, texto: &str) {
        let mut e = d.abrir("claude", "escrever");
        e.antes(p).unwrap();
        fs::write(p, texto).unwrap();
        e.concluir();
    }

    fn da_cena(horario_ms: i64, desfeita: bool) -> History {
        History {
            entradas: vec![HistoryEntry {
                indice: 1,
                autor: Author::User,
                descricao: "mover".into(),
                horario_ms,
                desfeita,
            }],
        }
    }

    #[test]
    fn desfaz_e_refaz_criacao_edicao_e_pasta_apagada() {
        let (raiz, d) = novo("ciclo");
        let p = raiz.join("a.cs");
        escrever(&d, &p, "um");
        escrever(&d, &p, "dois!");
        assert!(!d.desfazer(false).unwrap().caminhos.is_empty());
        assert_eq!(fs::read_to_string(&p).unwrap(), "um");
        d.desfazer(false).unwrap();
        assert!(!p.exists());
        assert!(d.desfazer(false).is_err());
        d.refazer(false).unwrap();
        d.refazer(false).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "dois!");

        let pasta = raiz.join("cenas/x");
        fs::create_dir_all(&pasta).unwrap();
        fs::write(pasta.join("y.ron"), "z").unwrap();
        let mut e = d.abrir("claude", "remover");
        e.antes(&raiz.join("cenas")).unwrap();
        fs::remove_dir_all(raiz.join("cenas")).unwrap();
        e.concluir();
        d.desfazer(false).unwrap();
        assert_eq!(fs::read_to_string(pasta.join("y.ron")).unwrap(), "z");
    }

    #[test]
    fn nao_apaga_mudanca_do_usuario() {
        let (raiz, d) = novo("mudou");
        let p = raiz.join("a.txt");
        escrever(&d, &p, "da ia");
        fs::write(&p, "editado pelo usuário").unwrap();
        assert!(matches!(d.desfazer(false), Err(ErroDesfazer::Mudou(_))));
        assert_eq!(fs::read_to_string(&p).unwrap(), "editado pelo usuário");
        d.desfazer(true).unwrap();
        assert!(!p.exists());
    }

    #[test]
    fn edicao_nova_descarta_o_refazer_e_edicao_solta_nao_entra() {
        let (raiz, d) = novo("descarta");
        escrever(&d, &raiz.join("a"), "1");
        d.desfazer(false).unwrap();
        escrever(&d, &raiz.join("b"), "2");
        assert!(d.refazer(false).is_err());
        drop(d.abrir("claude", "falhou"));
        assert_eq!(d.listar().len(), 1);
    }

    #[test]
    fn copia_em_disco_fica_ao_reabrir_e_falha_sem_deixar_resto() {
        let (raiz, d) = novo("copia");
        fs::create_dir_all(raiz.join("cenas")).unwrap();
        let cena = raiz.join("cenas/a.scene.ron");
        fs::write(&cena, "da pessoa").unwrap();
        let copia = d
            .guardar_copia("teste", std::slice::from_ref(&cena))
            .unwrap();
        fs::write(&cena, "do modelo").unwrap();
        let _outro = Desfazer::new(Arc::new(ProjectSandbox::new(&raiz).unwrap()));
        assert_eq!(
            fs::read_to_string(copia.join("arquivos/cenas/a.scene.ron")).unwrap(),
            "da pessoa"
        );
        let indice = fs::read_to_string(copia.join(COPIAS_INDICE)).unwrap();
        assert!(
            indice.contains("arquivos/cenas/a.scene.ron -> cenas/a.scene.ron"),
            "{indice}"
        );

        let base = copia.parent().unwrap();
        assert!(
            d.guardar_copia("teste", &[cena.clone(), raiz.join("nao_existe")])
                .is_err()
        );
        assert_eq!(fs::read_dir(base).unwrap().count(), 1);

        let nova = d.guardar_copia("teste", &[cena]).unwrap();
        limpar_copias(base, 2, Duration::ZERO);
        assert!(copia.is_dir() && nova.is_dir());
        limpar_copias(base, 0, COPIAS_VALIDADE);
        assert!(copia.is_dir() && nova.is_dir());
        limpar_copias(base, 0, Duration::ZERO);
        assert!(!copia.exists() && !nova.exists());
    }

    #[test]
    fn troca_um_a_um_guarda_a_primeira_versao_numa_pasta_so() {
        let (raiz, d) = novo("uma-vez");
        let (a, b) = (raiz.join("a.cs"), raiz.join("b.cs"));
        fs::write(&a, "da pessoa").unwrap();
        fs::write(&b, "também").unwrap();
        let pasta = d.guardar_uma_vez(&a).unwrap().unwrap();
        fs::write(&a, "da ia").unwrap();
        d.depois_de_gravar(&a);
        assert!(d.guardar_uma_vez(&a).unwrap().is_none());
        assert_eq!(d.guardar_uma_vez(&b).unwrap().unwrap(), pasta);
        assert_eq!(
            fs::read_to_string(pasta.join("arquivos/a.cs")).unwrap(),
            "da pessoa"
        );
        let indice = fs::read_to_string(pasta.join(COPIAS_INDICE)).unwrap();
        assert_eq!(indice.matches(" -> ").count(), 3, "{indice}");
        assert!(d.guardar_uma_vez(&raiz.join("nao_existe")).is_err());
        // outra sessão, outra pasta
        let outra = Desfazer::new(Arc::new(ProjectSandbox::new(&raiz).unwrap()));
        assert_ne!(outra.guardar_uma_vez(&a).unwrap().unwrap(), pasta);
        assert!(pasta.join("arquivos/b.cs").is_file());
    }

    #[test]
    fn apagar_pasta_nao_troca_a_primeira_versao_e_desfazer_a_forca_guarda() {
        let (raiz, d) = novo("pasta-copia");
        fs::create_dir_all(raiz.join("cenas")).unwrap();
        let (a, b) = (raiz.join("cenas/a"), raiz.join("cenas/b"));
        fs::write(&a, "da pessoa").unwrap();
        fs::write(&b, "outra").unwrap();
        escrever(&d, &a, "da ia");
        let mut e = d.abrir("claude", "remover");
        e.antes(&raiz.join("cenas")).unwrap();
        let onde = e.copia().unwrap().join("arquivos/cenas");
        fs::remove_dir_all(raiz.join("cenas")).unwrap();
        e.concluir();
        assert_eq!(fs::read_to_string(onde.join("a")).unwrap(), "da pessoa");
        assert_eq!(fs::read_to_string(onde.join("b")).unwrap(), "outra");

        // a pasta volta, a pessoa muda um arquivo e alguém desfaz à força
        d.desfazer(false).unwrap();
        fs::write(&a, "mudei depois").unwrap();
        assert!(d.desfazer(false).is_err());
        d.desfazer(true).unwrap();
        let copias = raiz.join(".evengia/desfazer").join(COPIAS);
        assert!(fs::read_dir(copias).unwrap().flatten().any(|p| {
            fs::read_to_string(p.path().join("arquivos/cenas/a")).is_ok_and(|t| t == "mudei depois")
        }));
        assert!(d.antes_de_gravar(&raiz.join(".evengia")).unwrap().is_none());

        // de fora do projeto: recusa, e o arquivo continua lá
        let fora = std::env::temp_dir().join(format!("evengia-fora-{}", std::process::id()));
        fs::write(&fora, "x").unwrap();
        assert!(d.antes_de_gravar(&fora).is_err());
        assert!(
            d.guardar_copia("teste", std::slice::from_ref(&fora))
                .is_err()
        );
        assert_eq!(fs::read_to_string(&fora).unwrap(), "x");
        fs::remove_file(&fora).unwrap();
        // o mesmo arquivo pelo caminho comum
        let c = raiz.join("comum.txt");
        fs::write(&c, "x").unwrap();
        let comum = PathBuf::from(crate::sandbox::caminho_exibicao(&c));
        assert!(d.antes_de_gravar(&comum).unwrap().is_some());
    }

    #[test]
    fn trabalho_da_pessoa_no_meio_da_sessao_tambem_e_guardado() {
        let (raiz, d) = novo("no-meio");
        let a = raiz.join("a.cs");
        fs::write(&a, "pessoa 1").unwrap();
        escrever(&d, &a, "ia 1");
        escrever(&d, &a, "ia 2");
        let copias = raiz.join(".evengia/desfazer").join(COPIAS);
        let guardadas = || -> BTreeSet<String> {
            fs::read_dir(&copias)
                .unwrap()
                .flatten()
                .filter_map(|p| fs::read_to_string(p.path().join("arquivos/a.cs")).ok())
                .collect()
        };
        assert_eq!(guardadas(), BTreeSet::from(["pessoa 1".to_string()]));
        fs::write(&a, "pessoa, versão 2").unwrap();
        escrever(&d, &a, "ia 3");
        escrever(&d, &a, "ia 4");
        assert_eq!(
            guardadas(),
            BTreeSet::from(["pessoa 1".to_string(), "pessoa, versão 2".to_string()])
        );
        // apagado pela ferramenta e refeito pela pessoa
        let mut e = d.abrir("claude", "remover");
        e.antes(&a).unwrap();
        fs::remove_file(&a).unwrap();
        e.concluir();
        fs::write(&a, "pessoa, outra vez").unwrap();
        escrever(&d, &a, "ia 5");
        assert_eq!(guardadas().len(), 3);
        // o que a ferramenta criou não é da pessoa
        let b = raiz.join("b.cs");
        escrever(&d, &b, "ia");
        escrever(&d, &b, "ia de novo");
        assert_eq!(fs::read_dir(&copias).unwrap().count(), 3);
    }

    #[test]
    fn conteudo_anterior_vai_por_arquivo() {
        let (raiz, d) = novo("anteriores");
        fs::create_dir_all(raiz.join("p")).unwrap();
        fs::write(raiz.join("p/velho"), "v").unwrap();
        let mut e = d.abrir("claude", "x");
        e.antes(&raiz.join("p")).unwrap();
        e.antes(&raiz.join("solto")).unwrap();
        fs::write(raiz.join("p/novo"), "n").unwrap();
        fs::write(raiz.join("solto"), "s").unwrap();
        let v = anteriores(&d.sandbox, &e.registro.as_ref().unwrap().alvos).unwrap();
        assert_eq!(
            v,
            vec![
                EdicaoArquivo::escrever("p/velho", "v"),
                EdicaoArquivo::apagar("p/novo"),
                EdicaoArquivo::apagar("solto"),
            ]
        );
    }

    #[test]
    fn respeita_a_ordem_com_a_cena() {
        let (raiz, d) = novo("ordem");
        escrever(&d, &raiz.join("a"), "1");
        let t = d.listar()[0].horario_ms;
        assert!(d.ultimo(&da_cena(t - 10, false)).is_some());
        assert!(d.ultimo(&da_cena(t + 10, false)).is_none());
        d.desfazer(false).unwrap();
        assert!(d.proximo(&da_cena(t + 10, true)).is_some());
        assert!(d.proximo(&da_cena(t - 10, true)).is_none());
        assert!(d.proximo(&da_cena(t + 10, false)).is_none());
    }
}
