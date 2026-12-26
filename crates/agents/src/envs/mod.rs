//! Ambientes nativos e o registro de ambientes por nome.
//!
//! - Brinquedos que validam a interface sem o mundo: [`Pendulo`] (pêndulo invertido sobre o
//!   `sim-core`) e [`Carrinho`] (o CartPole clássico).
//! - Corpos com músculos num `World` completo ([`CorpoEnv`]): [`Criatura`] (`criatura`, a cena
//!   da Fase 2 com chuva e lama) e [`Humano`] (`humano`, o humano do MPFB com músculos do
//!   OpenSim, em 2D).
//!
//! Outros ambientes entram no registro com [`register`].

mod carrinho;
mod corpo_env;
mod pendulo;

pub use carrinho::{Carrinho, CarrinhoConfig};
pub use corpo_env::{
    CENA_CRIATURA, CENA_HUMANO, CorpoEnv, CorpoEnvConfig, Criatura, Humano, assentar_no_solo,
    preparar_projeto, projeto_padrao,
};
pub use pendulo::{Pendulo, PenduloConfig};

use crate::env::{AgentEnv, EnvError};
use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

/// Parâmetros de criação de um ambiente (nome → valor numérico), como os `kwargs` do Python.
pub type EnvParams = BTreeMap<String, f64>;

/// Função que cria uma instância de um ambiente.
pub type EnvFactory = fn(&EnvParams) -> Result<Box<dyn AgentEnv>, EnvError>;

fn registry() -> &'static RwLock<BTreeMap<String, EnvFactory>> {
    static REG: OnceLock<RwLock<BTreeMap<String, EnvFactory>>> = OnceLock::new();
    REG.get_or_init(|| {
        let mut m: BTreeMap<String, EnvFactory> = BTreeMap::new();
        m.insert("pendulo".into(), |p| {
            Ok(Box::new(Pendulo::new(PenduloConfig::from_params(p)?)))
        });
        m.insert("carrinho".into(), |p| {
            Ok(Box::new(Carrinho::new(CarrinhoConfig::from_params(p)?)))
        });
        m.insert("criatura".into(), |p| {
            let c = CorpoEnvConfig::from_params(CorpoEnvConfig::criatura(), p)?;
            Ok(Box::new(CorpoEnv::new(c)?))
        });
        m.insert("humano".into(), |p| {
            let c = CorpoEnvConfig::from_params(CorpoEnvConfig::humano(), p)?;
            Ok(Box::new(CorpoEnv::new(c)?))
        });
        RwLock::new(m)
    })
}

/// Registra (ou substitui) um ambiente pelo nome.
pub fn register(name: &str, factory: EnvFactory) {
    let mut reg = registry().write().unwrap_or_else(|e| e.into_inner());
    reg.insert(name.to_string(), factory);
}

/// Nomes registrados, em ordem alfabética.
pub fn registered() -> Vec<String> {
    let reg = registry().read().unwrap_or_else(|e| e.into_inner());
    reg.keys().cloned().collect()
}

/// Cria uma instância de um ambiente registrado.
pub fn make(name: &str, params: &EnvParams) -> Result<Box<dyn AgentEnv>, EnvError> {
    let factory = {
        let reg = registry().read().unwrap_or_else(|e| e.into_inner());
        reg.get(name).copied()
    };
    match factory {
        Some(f) => f(params),
        None => Err(EnvError::UnknownEnv(
            name.to_string(),
            registered().join(", "),
        )),
    }
}

/// Lê parâmetros conhecidos, recusando nomes desconhecidos e valores não finitos.
pub(crate) struct ParamReader<'a> {
    params: &'a EnvParams,
    known: Vec<&'static str>,
}

impl<'a> ParamReader<'a> {
    pub(crate) fn new(params: &'a EnvParams) -> Self {
        Self {
            params,
            known: Vec::new(),
        }
    }

    /// Valor `f32` positivo, se presente.
    pub(crate) fn positive(
        &mut self,
        name: &'static str,
        target: &mut f32,
    ) -> Result<(), EnvError> {
        self.known.push(name);
        if let Some(&v) = self.params.get(name) {
            if !v.is_finite() || v <= 0.0 {
                return Err(EnvError::InvalidParam(format!(
                    "{name} deve ser finito e positivo (veio {v})"
                )));
            }
            *target = v as f32;
        }
        Ok(())
    }

    /// Valor `f32` não negativo, se presente.
    pub(crate) fn non_negative(
        &mut self,
        name: &'static str,
        target: &mut f32,
    ) -> Result<(), EnvError> {
        self.known.push(name);
        if let Some(&v) = self.params.get(name) {
            if !v.is_finite() || v < 0.0 {
                return Err(EnvError::InvalidParam(format!(
                    "{name} deve ser finito e não negativo (veio {v})"
                )));
            }
            *target = v as f32;
        }
        Ok(())
    }

    /// Inteiro positivo, se presente.
    pub(crate) fn count(&mut self, name: &'static str, target: &mut u32) -> Result<(), EnvError> {
        self.known.push(name);
        if let Some(&v) = self.params.get(name) {
            if !v.is_finite() || v < 1.0 || v.fract() != 0.0 || v > u32::MAX as f64 {
                return Err(EnvError::InvalidParam(format!(
                    "{name} deve ser um inteiro positivo (veio {v})"
                )));
            }
            *target = v as u32;
        }
        Ok(())
    }

    /// Confere que não sobrou parâmetro desconhecido.
    pub(crate) fn finish(self) -> Result<(), EnvError> {
        if let Some(k) = self
            .params
            .keys()
            .find(|k| !self.known.contains(&k.as_str()))
        {
            return Err(EnvError::InvalidParam(format!(
                "parâmetro desconhecido \"{k}\" (aceitos: {})",
                self.known.join(", ")
            )));
        }
        Ok(())
    }
}
