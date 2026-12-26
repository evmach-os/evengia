//! Cliente do canal de controle (bloqueante: chame de uma thread própria).

use super::{Anuncio, Pedido, Requisicao, Resposta, Saudacao, VERSAO};
use serde::de::DeserializeOwned;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

/// Falha do canal de controle.
#[derive(Debug, thiserror::Error)]
pub enum ErroControle {
    /// Sem gerador de números aleatórios.
    #[error("não foi possível gerar a chave da sessão: {0}")]
    Chave(String),
    /// Rede ou arquivo.
    #[error("canal de controle do jogo: {0}")]
    Io(#[from] std::io::Error),
    /// Mensagem fora do formato.
    #[error("mensagem inválida no canal de controle: {0}")]
    Formato(String),
    /// O jogo recusou a sessão ou fechou.
    #[error("o jogo fechou o canal de controle")]
    Fechado,
    /// O jogo respondeu com erro.
    #[error("{0}")]
    Jogo(String),
}

impl From<serde_json::Error> for ErroControle {
    fn from(e: serde_json::Error) -> Self {
        Self::Formato(e.to_string())
    }
}

/// Conexão com um jogo aberto.
#[derive(Debug)]
pub struct Cliente {
    leitor: BufReader<TcpStream>,
    escritor: TcpStream,
    proximo: u64,
    /// Uma resposta atrasada (tempo esgotado) deixaria a leitura no meio de uma linha.
    quebrado: bool,
}

impl Cliente {
    /// Lê o anúncio gravado pelo jogo. `None` enquanto ele não existir ou estiver incompleto.
    pub fn ler_anuncio(arquivo: &Path) -> Option<Anuncio> {
        serde_json::from_slice(&std::fs::read(arquivo).ok()?).ok()
    }

    /// Conecta e se identifica.
    pub fn conectar(porta: u16, chave: &str) -> Result<Self, ErroControle> {
        let destino = SocketAddr::from((Ipv4Addr::LOCALHOST, porta));
        let escritor = TcpStream::connect_timeout(&destino, Duration::from_secs(5))?;
        escritor.set_nodelay(true)?;
        let mut c = Self {
            leitor: BufReader::new(escritor.try_clone()?),
            escritor,
            proximo: 1,
            quebrado: false,
        };
        c.escrever(&Saudacao {
            versao: VERSAO,
            chave: chave.to_string(),
        })?;
        // a resposta da saudação tem id 0
        let r = c.ler(Duration::from_secs(5))?;
        match r.erro {
            Some(e) => Err(ErroControle::Jogo(e)),
            None => Ok(c),
        }
    }

    fn escrever(&mut self, v: &impl serde::Serialize) -> Result<(), ErroControle> {
        let mut linha = serde_json::to_vec(v)?;
        linha.push(b'\n');
        self.escritor.write_all(&linha)?;
        Ok(())
    }

    fn ler(&mut self, limite: Duration) -> Result<Resposta, ErroControle> {
        self.leitor
            .get_ref()
            .set_read_timeout(Some(limite.max(Duration::from_millis(1))))?;
        let mut linha = Vec::new();
        let n = (&mut self.leitor)
            .take(super::LINHA_MAX as u64)
            .read_until(b'\n', &mut linha)?;
        if n == 0 {
            return Err(ErroControle::Fechado);
        }
        Ok(serde_json::from_slice(&linha)?)
    }

    /// Faz um pedido e espera a resposta por até `limite`. Depois de um erro de rede ou de
    /// tempo esgotado a conexão não serve mais: conecte de novo.
    pub fn pedir<T: DeserializeOwned>(
        &mut self,
        pedido: Pedido,
        limite: Duration,
    ) -> Result<T, ErroControle> {
        if self.quebrado {
            return Err(ErroControle::Fechado);
        }
        let id = self.proximo;
        self.proximo += 1;
        self.quebrado = true;
        self.escrever(&Requisicao { id, pedido })?;
        let r = self.ler(limite)?;
        if r.id != id {
            return Err(ErroControle::Formato(format!(
                "resposta {} para o pedido {id}",
                r.id
            )));
        }
        self.quebrado = false;
        match r.erro {
            Some(e) => Err(ErroControle::Jogo(e)),
            None => Ok(serde_json::from_value(r.dados)?),
        }
    }
}
