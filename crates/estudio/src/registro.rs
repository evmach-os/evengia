//! Registro de cada sessão em `<projeto>/.evengia/estudio/<id>/`:
//!
//! - `estado.json`: título, missão, plano, turnos e mensagens ainda não enviadas;
//! - `historico.jsonl`: a conversa que vai ao modelo, uma mensagem por linha;
//! - `registro.jsonl`: tudo o que aconteceu, só acréscimos (nunca é compactado);
//! - `imagens/`: anexos e prints, pelo conteúdo.

use crate::desfazer::Marca;
use crate::plano::Plano;
use crate::visao::Item;
use motor::{Imagem, Mensagem};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn agora_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Pasta das sessões, relativa ao projeto.
const PASTA: &str = ".evengia/estudio";

/// O usuário pediu um jogo inteiro.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missao {
    /// Modelo de jogo, se escolhido (ver [`crate::generos`]).
    pub genero: Option<String>,
    /// A verificação já passou.
    #[serde(default)]
    pub aprovada: bool,
}

/// Um pedido do usuário e onde ele começou no histórico de edição.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turno {
    /// Número, a partir de 1.
    pub numero: u32,
    /// Ponto para desfazer.
    pub marca: Marca,
    /// Processo em que aconteceu: o desfazer da engine não atravessa o fechamento do editor.
    pub processo: u32,
    /// Já desfeito.
    pub desfeito: bool,
}

/// Estado salvo de uma sessão.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EstadoSessao {
    /// Id (o nome da pasta).
    pub id: String,
    /// Título: o começo do primeiro pedido.
    pub titulo: String,
    /// Criação, ms Unix.
    pub criada_ms: u64,
    /// Última mudança, ms Unix.
    pub mudada_ms: u64,
    /// Missão de criar um jogo.
    pub missao: Option<Missao>,
    /// Plano.
    pub plano: Plano,
    /// Turnos.
    pub turnos: Vec<Turno>,
    /// Mensagens prontas que ainda não foram ao modelo.
    pub pendente: Vec<Mensagem>,
    /// Um turno estava em andamento.
    pub em_andamento: bool,
    /// Tarefas longas em andamento (títulos).
    pub tarefas: Vec<String>,
}

/// Linha da lista de sessões.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResumoSessao {
    /// Id.
    pub id: String,
    /// Título.
    pub titulo: String,
    /// Última mudança, ms Unix.
    pub mudada_ms: u64,
    /// Parou no meio.
    pub em_andamento: bool,
}

/// Os arquivos de uma sessão.
#[derive(Clone, Debug)]
pub struct Registro {
    pasta: PathBuf,
}

impl Registro {
    /// Sessão nova.
    pub fn criar(projeto: &Path) -> io::Result<(Self, EstadoSessao)> {
        let agora = agora_ms();
        let base = projeto.join(PASTA);
        let (id, pasta) = (0..)
            .map(|i| {
                let id = if i == 0 {
                    agora.to_string()
                } else {
                    format!("{agora}-{i}")
                };
                let p = base.join(&id);
                (id, p)
            })
            .find(|(_, p)| !p.exists())
            .ok_or_else(|| io::Error::other("sem nome livre para a sessão"))?;
        fs::create_dir_all(pasta.join("imagens"))?;
        let e = EstadoSessao {
            id,
            criada_ms: agora,
            mudada_ms: agora,
            ..Default::default()
        };
        let r = Self { pasta };
        r.salvar(&e)?;
        Ok((r, e))
    }

    /// Reabre uma sessão.
    pub fn abrir(projeto: &Path, id: &str) -> io::Result<(Self, EstadoSessao)> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit() || c == '-') {
            return Err(io::Error::other(format!("sessão inválida: `{id}`")));
        }
        let pasta = projeto.join(PASTA).join(id);
        let texto = fs::read_to_string(pasta.join("estado.json"))?;
        let estado = serde_json::from_str(&texto).map_err(io::Error::other)?;
        Ok((Self { pasta }, estado))
    }

    /// Sessões do projeto, da mais nova para a mais antiga.
    pub fn listar(projeto: &Path) -> Vec<ResumoSessao> {
        let Ok(itens) = fs::read_dir(projeto.join(PASTA)) else {
            return Vec::new();
        };
        let mut v: Vec<ResumoSessao> = itens
            .flatten()
            .filter_map(|i| {
                let t = fs::read_to_string(i.path().join("estado.json")).ok()?;
                let e: EstadoSessao = serde_json::from_str(&t).ok()?;
                Some(ResumoSessao {
                    id: e.id,
                    titulo: e.titulo,
                    mudada_ms: e.mudada_ms,
                    em_andamento: e.em_andamento,
                })
            })
            .collect();
        v.sort_by_key(|s| std::cmp::Reverse(s.mudada_ms));
        v
    }

    /// Grava o estado, de uma vez.
    pub fn salvar(&self, e: &EstadoSessao) -> io::Result<()> {
        let e = EstadoSessao {
            mudada_ms: agora_ms(),
            ..e.clone()
        };
        self.trocar_arquivo("estado.json", &serde_json::to_vec(&e)?)
    }

    fn trocar_arquivo(&self, nome: &str, dados: &[u8]) -> io::Result<()> {
        let final_ = self.pasta.join(nome);
        let provisorio = self.pasta.join(format!("{nome}.tmp"));
        fs::write(&provisorio, dados)?;
        fs::rename(provisorio, final_)
    }

    fn acrescentar<T: Serialize>(&self, nome: &str, linhas: &[T]) -> io::Result<()> {
        let mut texto = Vec::new();
        for l in linhas {
            serde_json::to_writer(&mut texto, l)?;
            texto.push(b'\n');
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.pasta.join(nome))?
            .write_all(&texto)
    }

    /// Linhas válidas de um arquivo; a última pode ter sido cortada por uma queda.
    fn linhas<T: DeserializeOwned>(&self, nome: &str) -> Vec<T> {
        let Ok(t) = fs::read(self.pasta.join(nome)) else {
            return Vec::new();
        };
        String::from_utf8_lossy(&t)
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// Acrescenta mensagens ao histórico do modelo.
    pub fn historico_acrescentar(&self, novas: &[Mensagem]) -> io::Result<()> {
        self.acrescentar("historico.jsonl", novas)
    }

    /// Troca o histórico do modelo (compactação).
    pub fn historico_trocar(&self, h: &[Mensagem]) -> io::Result<()> {
        let mut t = Vec::new();
        for m in h {
            serde_json::to_writer(&mut t, m)?;
            t.push(b'\n');
        }
        self.trocar_arquivo("historico.jsonl", &t)
    }

    /// O histórico do modelo.
    pub fn historico(&self) -> Vec<Mensagem> {
        self.linhas("historico.jsonl")
    }

    /// Registra um acontecimento. Falha de disco vai para o log e não para o trabalho.
    pub fn evento(&self, tipo: &str, dados: Value) {
        let linha = json!({ "ms": agora_ms(), "tipo": tipo, "dados": dados });
        if let Err(e) = self.acrescentar("registro.jsonl", &[linha]) {
            tracing::warn!("registro do estúdio: {e}");
        }
    }

    /// Os itens da tela, do jeito que terminaram.
    pub(crate) fn itens(&self) -> Vec<Item> {
        let mut v: Vec<Item> = Vec::new();
        for l in self.linhas::<Value>("registro.jsonl") {
            if l["tipo"] == "item"
                && let Ok(i) = serde_json::from_value::<Item>(l["dados"].clone())
            {
                match v.iter_mut().find(|x| x.id == i.id) {
                    Some(x) => *x = i,
                    None => v.push(i),
                }
            }
        }
        v
    }

    /// Guarda uma imagem e devolve o caminho.
    pub fn imagem(&self, i: &Imagem) -> io::Result<PathBuf> {
        let ext = i.mime.strip_prefix("image/").unwrap_or("png");
        let nome = format!("{}.{ext}", &blake3::hash(&i.dados).to_hex()[..24]);
        let c = self.pasta.join("imagens").join(nome);
        if !c.exists() {
            fs::write(&c, i.dados.as_slice())?;
        }
        Ok(c)
    }
}
