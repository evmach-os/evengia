//! Modelos e materiais visuais de um projeto, com recarga a quente.

use super::{Importado, VisualCarregado, carregar_visual, importar};
use crate::{AssetChanged, ChangeKind, ImportError, database::normalize_rel};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use visual::Modelo;

#[derive(Clone)]
enum Item {
    Modelo(Importado),
    Visual(Arc<VisualCarregado>),
}

impl Item {
    fn dependencias(&self) -> &[String] {
        match self {
            Self::Modelo(i) => &i.dependencias,
            Self::Visual(v) => &v.dependencias,
        }
    }
}

struct Entrada {
    item: Item,
    revisao: u64,
}

/// Modelos e `*.visual.ron` carregados de um projeto. Um arquivo que mudou é relido por
/// [`BancoModelos::recarregar`]; se o novo estiver com defeito, o anterior continua valendo.
pub struct BancoModelos {
    raiz: PathBuf,
    itens: Mutex<BTreeMap<String, Entrada>>,
}

impl std::fmt::Debug for BancoModelos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BancoModelos")
            .field("raiz", &self.raiz)
            .finish_non_exhaustive()
    }
}

impl BancoModelos {
    /// Banco do projeto em `raiz`.
    pub fn novo(raiz: impl Into<PathBuf>) -> Self {
        Self {
            raiz: raiz.into(),
            itens: Mutex::new(BTreeMap::new()),
        }
    }

    /// Pasta do projeto.
    pub fn raiz(&self) -> &Path {
        &self.raiz
    }

    fn itens(&self) -> MutexGuard<'_, BTreeMap<String, Entrada>> {
        self.itens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn guardar(&self, caminho: &str, item: Item) -> u64 {
        let mut itens = self.itens();
        let revisao = itens.get(caminho).map_or(1, |e| e.revisao + 1);
        itens.insert(caminho.to_string(), Entrada { item, revisao });
        revisao
    }

    /// Modelo, lido na primeira vez.
    pub fn modelo(&self, caminho: &str) -> Result<Arc<Modelo>, ImportError> {
        self.importado(caminho).map(|i| i.modelo)
    }

    /// Modelo com avisos e dependências.
    pub fn importado(&self, caminho: &str) -> Result<Importado, ImportError> {
        if let Some(Entrada {
            item: Item::Modelo(i),
            ..
        }) = self.itens().get(caminho)
        {
            return Ok(i.clone());
        }
        let i = importar(&self.raiz, caminho)?;
        self.guardar(caminho, Item::Modelo(i.clone()));
        Ok(i)
    }

    /// Material visual, lido na primeira vez.
    pub fn visual(&self, caminho: &str) -> Result<Arc<VisualCarregado>, ImportError> {
        if let Some(Entrada {
            item: Item::Visual(v),
            ..
        }) = self.itens().get(caminho)
        {
            return Ok(v.clone());
        }
        let v = carregar_visual(&self.raiz, caminho)?;
        self.guardar(caminho, Item::Visual(v.clone()));
        Ok(v)
    }

    /// Sobe a cada recarga; 0 = não carregado. Serve para saber se o que foi enviado à GPU mudou.
    pub fn revisao(&self, caminho: &str) -> u64 {
        self.itens().get(caminho).map_or(0, |e| e.revisao)
    }

    /// Relê o que depende dos arquivos mudados. Devolve, por caminho carregado, a revisão nova ou o
    /// erro (o anterior continua em uso). Arquivo removido também mantém o anterior.
    pub fn recarregar(&self, mudancas: &[AssetChanged]) -> Vec<(String, Result<u64, ImportError>)> {
        let mudados: Vec<String> = mudancas
            .iter()
            .filter(|m| m.kind == ChangeKind::Alterado)
            .map(|m| normalize_rel(&m.path))
            .collect();
        let afetados: Vec<(String, bool)> = self
            .itens()
            .iter()
            .filter(|(_, e)| {
                // no Windows o observador pode devolver outra caixa
                e.item
                    .dependencias()
                    .iter()
                    .any(|d| mudados.iter().any(|m| m.eq_ignore_ascii_case(d)))
            })
            .map(|(c, e)| (c.clone(), matches!(e.item, Item::Modelo(_))))
            .collect();
        afetados
            .into_iter()
            .map(|(c, modelo)| {
                let novo = if modelo {
                    importar(&self.raiz, &c).map(Item::Modelo)
                } else {
                    carregar_visual(&self.raiz, &c).map(Item::Visual)
                };
                let r = novo.map(|i| self.guardar(&c, i));
                (c, r)
            })
            .collect()
    }

    /// Esquece um caminho.
    pub fn esquecer(&self, caminho: &str) {
        self.itens().remove(caminho);
    }
}
