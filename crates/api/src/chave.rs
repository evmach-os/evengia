//! Chave da API gRPC local. Escutar só em loopback não basta: qualquer programa da máquina alcança a
//! porta. Cada [`crate::GrpcServer`] sorteia uma chave e a exige em toda chamada, no metadado
//! [`METADADO`].
//!
//! Quem recebe a chave:
//! - o host de scripts C#, pela entrada padrão ([`crate::scripts::ScriptHostProcess`]): linha de comando
//!   e variáveis de ambiente podem ser lidas por outros processos;
//! - as ferramentas do próprio usuário, no arquivo [`ARQUIVO`] do projeto aberto ([`Acesso`]). O jogo
//!   exportado não grava esse arquivo.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tonic::metadata::{Ascii, MetadataValue};
use tonic::service::Interceptor;
use tonic::{Request, Status};

/// Metadado gRPC com a chave.
pub const METADADO: &str = "evengia-chave";
/// Acesso à API do projeto aberto, relativo à pasta dele.
pub const ARQUIVO: &str = ".evengia/api.json";

/// Chave de uma execução. Como interceptador de cliente, põe o metadado em cada chamada:
/// `EngineClient::with_interceptor(canal, servidor.chave())`.
#[derive(Clone, PartialEq, Eq)]
pub struct ChaveApi(MetadataValue<Ascii>);

impl std::fmt::Debug for ChaveApi {
    /// Sem o valor, para ele não parar num log.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChaveApi(..)")
    }
}

impl ChaveApi {
    /// Sorteia 256 bits do gerador do sistema.
    pub fn sortear() -> Result<Self, String> {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).map_err(|e| format!("sortear a chave da API: {e}"))?;
        let texto: String = b.iter().map(|x| format!("{x:02x}")).collect();
        Self::de_texto(&texto)
    }

    /// De um texto recebido (64 dígitos hexadecimais).
    pub fn de_texto(texto: &str) -> Result<Self, String> {
        let t = texto.trim();
        if t.len() != 64 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("a chave da API tem 64 dígitos hexadecimais".into());
        }
        let mut v: MetadataValue<Ascii> = t.parse().map_err(|_| "chave inválida".to_string())?;
        v.set_sensitive(true);
        Ok(Self(v))
    }

    /// O texto da chave.
    pub fn texto(&self) -> &str {
        self.0.to_str().unwrap_or_default()
    }

    /// Compara sem revelar pelo tempo onde difere.
    fn confere(&self, outra: &[u8]) -> bool {
        let minha = self.0.as_encoded_bytes();
        minha.len() == outra.len()
            && minha.iter().zip(outra).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
    }
}

impl Interceptor for ChaveApi {
    fn call(&mut self, mut r: Request<()>) -> Result<Request<()>, Status> {
        r.metadata_mut().insert(METADADO, self.0.clone());
        Ok(r)
    }
}

/// Lado do servidor: recusa chamada sem a chave certa.
#[derive(Clone, Debug)]
pub(crate) struct Porteiro(pub(crate) ChaveApi);

impl Interceptor for Porteiro {
    fn call(&mut self, r: Request<()>) -> Result<Request<()>, Status> {
        match r.metadata().get(METADADO) {
            Some(c) if self.0.confere(c.as_encoded_bytes()) => Ok(r),
            Some(_) => Err(Status::unauthenticated("chave da API recusada")),
            None => Err(Status::unauthenticated(format!(
                "falta o metadado `{METADADO}`; a chave do projeto aberto está em {ARQUIVO}"
            ))),
        }
    }
}

/// Endereço e chave de uma API aberta.
#[derive(Clone, Debug)]
pub struct Acesso {
    /// `tcp://127.0.0.1:porta`.
    pub endereco: String,
    /// Chave.
    pub chave: ChaveApi,
}

#[derive(Serialize, Deserialize)]
struct Gravado {
    endereco: String,
    chave: String,
    pid: u32,
}

impl Acesso {
    /// Lê o acesso à API do projeto aberto. `None` se não houver um válido.
    pub fn do_projeto(projeto: &Path) -> Option<Self> {
        Self::ler(&projeto.join(ARQUIVO))
    }

    /// O acesso à API aberta em `endereco` (`tcp://127.0.0.1:porta`) neste projeto. Com o editor e o
    /// jogo abertos juntos, há um arquivo para cada.
    pub fn no_endereco(projeto: &Path, endereco: &str) -> Option<Self> {
        let pasta = projeto.join(ARQUIVO);
        std::fs::read_dir(pasta.parent()?)
            .ok()?
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("api") && n.ends_with(".json")
            })
            .filter_map(|e| Self::ler(&e.path()))
            .find(|a| a.endereco == endereco)
    }

    fn ler(arquivo: &Path) -> Option<Self> {
        let g: Gravado = serde_json::from_slice(&std::fs::read(arquivo).ok()?).ok()?;
        Some(Self {
            endereco: g.endereco,
            chave: ChaveApi::de_texto(&g.chave).ok()?,
        })
    }

    /// Alguém ainda atende neste endereço.
    fn atende(&self) -> bool {
        self.endereco
            .strip_prefix("tcp://")
            .and_then(|e| e.parse::<std::net::SocketAddr>().ok())
            .is_some_and(|e| {
                e.ip().is_loopback()
                    && std::net::TcpStream::connect_timeout(
                        &e,
                        std::time::Duration::from_millis(300),
                    )
                    .is_ok()
            })
    }

    pub(crate) fn publicar(&self, projeto: &Path) -> std::io::Result<Publicado> {
        let mut arquivo = projeto.join(ARQUIVO);
        // o editor e o jogo dele podem estar abertos juntos: quem chegou primeiro fica com o nome
        if Self::ler(&arquivo).is_some_and(|a| a.endereco != self.endereco && a.atende()) {
            arquivo.set_file_name(format!("api-{}.json", std::process::id()));
        }
        if let Some(p) = arquivo.parent() {
            std::fs::create_dir_all(p)?;
        }
        let g = Gravado {
            endereco: self.endereco.clone(),
            chave: self.chave.texto().to_string(),
            pid: std::process::id(),
        };
        let tmp = arquivo.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec(&g)?)?;
        std::fs::rename(&tmp, &arquivo)?;
        Ok(Publicado {
            arquivo,
            chave: self.chave.clone(),
        })
    }
}

/// Arquivo publicado. Soltar apaga, se ainda for o deste servidor.
#[derive(Debug)]
pub(crate) struct Publicado {
    arquivo: PathBuf,
    chave: ChaveApi,
}

impl Drop for Publicado {
    fn drop(&mut self) {
        let meu = std::fs::read(&self.arquivo)
            .ok()
            .and_then(|b| serde_json::from_slice::<Gravado>(&b).ok())
            .is_some_and(|g| g.chave == self.chave.texto());
        if meu {
            let _ = std::fs::remove_file(&self.arquivo);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn so_a_chave_certa_passa() {
        let chave = ChaveApi::sortear().unwrap();
        assert_ne!(chave, ChaveApi::sortear().unwrap());
        assert!(!format!("{chave:?}").contains(chave.texto()));
        let mut porteiro = Porteiro(chave.clone());
        let codigo = |r: Result<Request<()>, Status>| r.unwrap_err().code();
        let sem = porteiro.call(Request::new(()));
        assert_eq!(codigo(sem), tonic::Code::Unauthenticated);
        let errada = ChaveApi::sortear().unwrap().call(Request::new(())).unwrap();
        assert_eq!(codigo(porteiro.call(errada)), tonic::Code::Unauthenticated);
        let certa = chave.clone().call(Request::new(())).unwrap();
        assert!(porteiro.call(certa).is_ok());
        for ruim in ["", "abc", &"g".repeat(64)] {
            assert!(ChaveApi::de_texto(ruim).is_err());
        }
    }

    #[test]
    fn arquivo_do_projeto_some_com_o_servidor_e_nao_apaga_o_de_outro() {
        let p = std::env::temp_dir().join(format!("evengia-chave-{}", std::process::id()));
        let novo = || Acesso {
            endereco: "tcp://127.0.0.1:1".into(),
            chave: ChaveApi::sortear().unwrap(),
        };
        let (a, b) = (novo(), novo());
        let pa = a.publicar(&p).unwrap();
        assert_eq!(Acesso::do_projeto(&p).unwrap().chave, a.chave);
        let pb = b.publicar(&p).unwrap();
        drop(pa);
        assert_eq!(Acesso::do_projeto(&p).unwrap().chave, b.chave);
        drop(pb);
        assert!(Acesso::do_projeto(&p).is_none());
    }
}
