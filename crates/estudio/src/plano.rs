//! Plano de trabalho mostrado ao usuário e mantido pelo agente.

use serde::{Deserialize, Serialize};

/// Situação de uma etapa.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EstadoEtapa {
    /// Ainda não começou.
    #[default]
    Pendente,
    /// Em andamento.
    Fazendo,
    /// Pronta.
    Feita,
    /// Não vai ser feita; a nota diz por quê.
    Descartada,
}

/// Uma etapa.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Etapa {
    /// Id curto.
    pub id: String,
    /// O que fazer.
    pub titulo: String,
    /// Situação.
    pub estado: EstadoEtapa,
    /// Observação.
    pub nota: String,
}

/// O plano.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plano {
    /// Etapas, em ordem.
    pub etapas: Vec<Etapa>,
}

impl Plano {
    /// Troca o plano. Etapa que já existia (mesmo id) mantém a situação.
    pub fn definir(&mut self, novas: Vec<Etapa>) -> Result<(), String> {
        if novas.is_empty() || novas.len() > 40 {
            return Err("o plano tem de 1 a 40 etapas".into());
        }
        for (i, e) in novas.iter().enumerate() {
            if e.id.trim().is_empty() || e.titulo.trim().is_empty() {
                return Err(format!("a etapa {} está sem id ou sem título", i + 1));
            }
            if novas[..i].iter().any(|x| x.id == e.id) {
                return Err(format!("id repetido: `{}`", e.id));
            }
        }
        let antigas = std::mem::take(&mut self.etapas);
        self.etapas = novas
            .into_iter()
            .map(|n| match antigas.iter().find(|a| a.id == n.id) {
                Some(a) if n.estado == EstadoEtapa::Pendente => Etapa {
                    estado: a.estado,
                    nota: a.nota.clone(),
                    ..n
                },
                _ => n,
            })
            .collect();
        Ok(())
    }

    /// Muda uma etapa. Devolve se algo mudou.
    pub fn marcar(&mut self, id: &str, estado: EstadoEtapa, nota: &str) -> Result<bool, String> {
        let e = self
            .etapas
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("não há etapa `{id}` no plano"))?;
        if estado == EstadoEtapa::Descartada && nota.trim().is_empty() {
            return Err("diga na nota por que a etapa foi descartada".into());
        }
        let mudou = e.estado != estado;
        e.estado = estado;
        if !nota.trim().is_empty() {
            e.nota = nota.trim().into();
        }
        Ok(mudou)
    }

    /// Texto para o modelo.
    pub fn texto(&self) -> String {
        self.etapas
            .iter()
            .map(|e| {
                let marca = match e.estado {
                    EstadoEtapa::Pendente => " ",
                    EstadoEtapa::Fazendo => ">",
                    EstadoEtapa::Feita => "x",
                    EstadoEtapa::Descartada => "-",
                };
                let nota = if e.nota.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", e.nota)
                };
                format!("[{marca}] {}: {}{nota}", e.id, e.titulo)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn etapa(id: &str) -> Etapa {
        Etapa {
            id: id.into(),
            titulo: id.into(),
            ..Default::default()
        }
    }

    #[test]
    fn redefinir_mantem_o_que_ja_foi_feito() {
        let mut p = Plano::default();
        p.definir(vec![etapa("a"), etapa("b")]).unwrap();
        assert_eq!(p.marcar("a", EstadoEtapa::Feita, ""), Ok(true));
        assert_eq!(p.marcar("a", EstadoEtapa::Feita, ""), Ok(false));
        p.definir(vec![etapa("a"), etapa("c")]).unwrap();
        assert_eq!(p.etapas[0].estado, EstadoEtapa::Feita);
        assert!(p.marcar("b", EstadoEtapa::Feita, "").is_err());
        assert!(p.marcar("c", EstadoEtapa::Descartada, " ").is_err());
        assert!(p.definir(vec![etapa("a"), etapa("a")]).is_err());
    }
}
