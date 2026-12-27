//! Custos de passagem por material: tabela configurável por nome e por classe (sólido,
//! granular, líquido, gás), resolvida para ids do registro de materiais.

use crate::error::NavError;
use materials::MaterialRegistry;
use serde::{Deserialize, Serialize};
use sim_core::{MaterialId, Phase};
use std::collections::BTreeMap;

/// Versão do formato da tabela de custos (`*.nav.ron`).
pub const CUSTOS_FORMAT_VERSION: u32 = 1;

/// Custo de passagem de um material.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CustoMaterial {
    /// Multiplicador do custo por metro (1 = terreno normal; 3 = três vezes mais lento).
    /// Valores abaixo de 1 são elevados a 1 para a heurística da busca continuar admissível.
    pub multiplicador: f32,
    /// Ninguém anda sobre este material.
    pub bloqueia: bool,
    /// Líquido em que se nada (água). Líquidos não nadáveis (lama, sangue) bloqueiam acima da
    /// profundidade de vau do agente.
    pub nadavel: bool,
    /// Mata ou fere gravemente (lava): sempre bloqueia.
    pub letal: bool,
    /// Conta como fogo mesmo sem a marca `BURNING` (brasa).
    pub fogo: bool,
}

impl Default for CustoMaterial {
    fn default() -> Self {
        Self {
            multiplicador: 1.0,
            bloqueia: false,
            nadavel: false,
            letal: false,
            fogo: false,
        }
    }
}

impl CustoMaterial {
    /// Custo só com multiplicador.
    pub fn mult(multiplicador: f32) -> Self {
        Self {
            multiplicador,
            ..Self::default()
        }
    }

    /// Multiplicador efetivo (nunca abaixo de 1).
    pub fn multiplicador_efetivo(&self) -> f32 {
        if self.multiplicador.is_finite() {
            self.multiplicador.max(1.0)
        } else {
            1.0
        }
    }
}

/// Tabela de custos: entradas por nome de material e, para os que não estão nela, por classe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabelaCustos {
    /// Versão do formato.
    pub version: u32,
    /// Custos por nome de material (sem `mb:`).
    pub materiais: BTreeMap<String, CustoMaterial>,
    /// Sólido comum sem entrada própria.
    pub solido: CustoMaterial,
    /// Granular sem entrada própria (solo solto).
    pub granular: CustoMaterial,
    /// Líquido sem entrada própria.
    pub liquido: CustoMaterial,
    /// Gás sem entrada própria (não sustenta piso).
    pub gas: CustoMaterial,
}

impl Default for TabelaCustos {
    fn default() -> Self {
        let mut m = BTreeMap::new();
        let mut put = |nome: &str, c: CustoMaterial| {
            m.insert(nome.to_string(), c);
        };
        put(
            "agua",
            CustoMaterial {
                multiplicador: 1.5,
                nadavel: true,
                ..CustoMaterial::default()
            },
        );
        put("lama", CustoMaterial::mult(3.0));
        put("neve", CustoMaterial::mult(2.0));
        put("areia", CustoMaterial::mult(1.5));
        put("argila", CustoMaterial::mult(1.6));
        put("gelo", CustoMaterial::mult(1.4));
        put("cinza", CustoMaterial::mult(1.2));
        put("sangue", CustoMaterial::mult(1.3));
        put("folha", CustoMaterial::mult(1.1));
        put("folha_seca", CustoMaterial::mult(1.1));
        put("grama", CustoMaterial::mult(1.0));
        put("terra", CustoMaterial::mult(1.0));
        put("pedra", CustoMaterial::mult(1.0));
        put("granito", CustoMaterial::mult(1.0));
        put(
            "brasa",
            CustoMaterial {
                multiplicador: 1.5,
                fogo: true,
                ..CustoMaterial::default()
            },
        );
        put(
            "lava",
            CustoMaterial {
                multiplicador: 10.0,
                letal: true,
                fogo: true,
                ..CustoMaterial::default()
            },
        );
        Self {
            version: CUSTOS_FORMAT_VERSION,
            materiais: m,
            solido: CustoMaterial::mult(1.0),
            granular: CustoMaterial::mult(1.3),
            liquido: CustoMaterial::mult(1.5),
            gas: CustoMaterial::mult(1.0),
        }
    }
}

impl TabelaCustos {
    /// Lê de texto RON (formato `*.nav.ron`).
    pub fn from_ron(texto: &str) -> Result<Self, NavError> {
        let t: TabelaCustos = ron::from_str(texto).map_err(|e| NavError::Ron(e.to_string()))?;
        if t.version > CUSTOS_FORMAT_VERSION {
            return Err(NavError::Ron(format!(
                "versão {} mais nova que a suportada ({CUSTOS_FORMAT_VERSION})",
                t.version
            )));
        }
        Ok(t)
    }

    /// Texto RON legível.
    pub fn to_ron(&self) -> String {
        let cfg = ron::ser::PrettyConfig::new().new_line("\n".to_string());
        ron::ser::to_string_pretty(self, cfg).unwrap_or_default()
    }

    /// Custo de um material pelo nome, caindo na classe (fase e granular) quando não há entrada.
    pub fn custo(&self, nome: &str, fase: Phase, granular: bool) -> CustoMaterial {
        if let Some(c) = self.materiais.get(materials::strip_mb_prefix(nome)) {
            return *c;
        }
        match fase {
            Phase::Liquid => self.liquido,
            Phase::Gas => self.gas,
            Phase::Solid if granular => self.granular,
            Phase::Solid => self.solido,
        }
    }

    /// Resolve para os ids do registro.
    pub fn resolver(&self, registry: &MaterialRegistry) -> CustosResolvidos {
        let mut por_id = Vec::with_capacity(registry.len());
        let mut densidade = Vec::with_capacity(registry.len());
        let mut por_nome = BTreeMap::new();
        for (i, d) in registry.defs().iter().enumerate() {
            let c = self.custo(&d.name, d.physics.default_phase, d.physics.granular);
            por_id.push(c);
            densidade.push(d.physics.density.max(1e-3));
            por_nome.insert(d.name.clone(), MaterialId(i as u16));
        }
        CustosResolvidos {
            tabela: self.clone(),
            por_id,
            densidade,
            por_nome,
        }
    }
}

/// Tabela de custos resolvida para os ids de um registro.
#[derive(Clone, Debug)]
pub struct CustosResolvidos {
    tabela: TabelaCustos,
    por_id: Vec<CustoMaterial>,
    densidade: Vec<f32>,
    por_nome: BTreeMap<String, MaterialId>,
}

impl CustosResolvidos {
    /// Custo pelo id (ids fora do registro usam a classe sólida).
    pub fn get(&self, id: MaterialId) -> CustoMaterial {
        self.por_id
            .get(id.index())
            .copied()
            .unwrap_or(self.tabela.solido)
    }

    /// Custo pelo nome, com a classe como reserva quando o nome não está no registro.
    pub fn por_nome(&self, nome: &str, fase: Phase, granular: bool) -> CustoMaterial {
        match self.por_nome.get(materials::strip_mb_prefix(nome)) {
            Some(id) => self.get(*id),
            None => self.tabela.custo(nome, fase, granular),
        }
    }

    /// Densidade do material pelo nome, kg/m³ (1000 se desconhecido).
    pub fn densidade_por_nome(&self, nome: &str) -> f32 {
        self.por_nome
            .get(materials::strip_mb_prefix(nome))
            .and_then(|id| self.densidade.get(id.index()).copied())
            .unwrap_or(1000.0)
    }

    /// Tabela de origem.
    pub fn tabela(&self) -> &TabelaCustos {
        &self.tabela
    }
}
