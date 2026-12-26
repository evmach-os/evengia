//! Protocolo com o add-on: um objeto JSON por linha, em 127.0.0.1.
//!
//! A engine escuta numa porta livre e o add-on liga. O primeiro recado do add-on traz o **convite**
//! (vale uma vez e vence); a engine responde com a **chave** da sessão, que acompanha todo recado
//! seguinte, dos dois lados.
//!
//! ```text
//! add-on → {"tipo":"ola","protocolo":1,"convite":"...","versao":"5.3.0"}
//! engine → {"tipo":"aceito","protocolo":1,"chave":"...","raiz":"...","python":false}
//! engine → {"tipo":"pedido","chave":"...","id":1,"op":"malha.criar","args":{...}}
//! add-on → {"tipo":"progresso","chave":"...","id":1,"fracao":0.5,"texto":"..."}
//! add-on → {"tipo":"resposta","chave":"...","id":1,"ok":true,"resultado":{...}}
//! add-on → {"tipo":"resposta","chave":"...","id":1,"ok":false,"erro":{"codigo":"...","mensagem":"..."}}
//! engine → {"tipo":"cancelar","chave":"...","id":1}
//! engine → {"tipo":"permissoes","chave":"...","python":true}
//! engine → {"tipo":"sair","chave":"..."}
//! add-on → {"tipo":"evento","chave":"...","evento":"atualizado","dados":{...}}
//! ```

use crate::ErroBlender;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, Read};

/// Versão do protocolo.
pub const PROTOCOLO: u32 = 1;
/// Maior linha aceita, bytes. Dados grandes passam por arquivo, nunca pela ligação.
pub const LINHA_MAX: usize = 4 * 1024 * 1024;
/// Maior linha do aperto de mão, bytes.
pub(crate) const LINHA_OLA_MAX: usize = 4096;

/// Recado do add-on.
#[derive(Debug, Deserialize)]
#[serde(tag = "tipo", rename_all = "lowercase")]
pub(crate) enum DoAddon {
    Ola {
        protocolo: u32,
        convite: String,
        #[serde(default)]
        versao: String,
    },
    Progresso {
        chave: String,
        id: u64,
        #[serde(default)]
        fracao: f32,
        #[serde(default)]
        texto: String,
    },
    Resposta {
        chave: String,
        id: u64,
        ok: bool,
        #[serde(default)]
        resultado: Value,
        #[serde(default)]
        erro: Option<ErroRemoto>,
    },
    Evento {
        chave: String,
        evento: String,
        #[serde(default)]
        dados: Value,
    },
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ErroRemoto {
    #[serde(default)]
    pub codigo: String,
    #[serde(default)]
    pub mensagem: String,
}

/// Recado da engine.
#[derive(Debug, Serialize)]
#[serde(tag = "tipo", rename_all = "lowercase")]
pub(crate) enum DaEngine<'a> {
    Aceito {
        protocolo: u32,
        chave: &'a str,
        raiz: String,
        python: bool,
    },
    Recusado {
        motivo: &'a str,
    },
    Pedido {
        chave: &'a str,
        id: u64,
        op: &'a str,
        args: &'a Value,
    },
    Cancelar {
        chave: &'a str,
        id: u64,
    },
    Permissoes {
        chave: &'a str,
        python: bool,
    },
    Sair {
        chave: &'a str,
    },
}

impl DaEngine<'_> {
    pub(crate) fn linha(&self) -> Result<Vec<u8>, ErroBlender> {
        let mut v = serde_json::to_vec(self).map_err(|e| ErroBlender::Protocolo(e.to_string()))?;
        if v.len() >= LINHA_MAX {
            return Err(ErroBlender::Protocolo(format!(
                "pedido com {} bytes passa do limite de {LINHA_MAX}",
                v.len()
            )));
        }
        v.push(b'\n');
        Ok(v)
    }
}

/// Lê uma linha com teto de tamanho. `None` = a ligação fechou.
pub(crate) fn ler_linha(
    r: &mut impl BufRead,
    maximo: usize,
) -> Result<Option<Vec<u8>>, ErroBlender> {
    let mut linha = Vec::new();
    r.by_ref()
        .take(maximo as u64 + 1)
        .read_until(b'\n', &mut linha)
        .map_err(|e| ErroBlender::es("leitura da ligação", e))?;
    if linha.is_empty() {
        return Ok(None);
    }
    if linha.last() != Some(&b'\n') {
        return if linha.len() > maximo {
            Err(ErroBlender::Protocolo("linha grande demais".into()))
        } else {
            Ok(None)
        };
    }
    Ok(Some(linha))
}

/// Segredo de 128 bits em hexadecimal.
pub(crate) fn sortear_segredo() -> Result<String, ErroBlender> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).map_err(|e| ErroBlender::es("sorteio da chave", e))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Comparação em tempo constante.
pub(crate) fn segredo_igual(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn linha_com_teto() {
        let mut c = Cursor::new(b"abc\ndefgh\n".to_vec());
        assert_eq!(ler_linha(&mut c, 4).unwrap().unwrap(), b"abc\n");
        assert!(ler_linha(&mut c, 4).is_err());
    }

    #[test]
    fn linha_cortada_e_fim() {
        let mut c = Cursor::new(b"abc".to_vec());
        assert!(ler_linha(&mut c, 10).unwrap().is_none());
    }

    #[test]
    fn segredos() {
        let a = sortear_segredo().unwrap();
        assert_eq!(a.len(), 32);
        assert!(segredo_igual(&a, &a.clone()));
        assert!(!segredo_igual(&a, &sortear_segredo().unwrap()));
        assert!(!segredo_igual(&a, ""));
    }
}
