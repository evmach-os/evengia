//! Ambiente Gym em Python (PyO3) sobre a interface de agente: o módulo `evengia_gym`.
//!
//! ```python
//! import evengia_gym
//! env = evengia_gym.Env("pendulo", seed=1)
//! obs, info = env.reset(seed=123)
//! obs, recompensa, terminou, truncado, info = env.step([0.5])
//! lote = evengia_gym.VecEnv("pendulo", n=64, seed=7)
//! ```
//!
//! - [`Env`]: uma instância, API do Gymnasium (`reset(seed=None, options=None)`, `step(ação)`,
//!   `observation_space`/`action_space` como dicionários com `shape`, `low`, `high`, `names`).
//! - [`VecEnv`]: N instâncias avançadas em paralelo (sem o GIL), com reinício automático; as
//!   informações de cada instância trazem `final_observation` e `episodio` quando um episódio acaba.
//! - `ambientes()`: nomes registrados: `pendulo` e `carrinho` (brinquedos), `criatura` (a cena da
//!   Fase 2: criatura de quatro patas em terra que vira lama com a chuva) e `humano` (o humano do
//!   MPFB com músculos do OpenSim). Parâmetros por `kwargs`, ex.:
//!   `Env("criatura", carne=0.08, segundos=4, modo=0)` (ver `agents::envs::CorpoEnvConfig`).
//! - `gymnasium_env(nome, ...)`: um `gymnasium.Env` de verdade (com `spaces.Box` e arrays numpy),
//!   se o `gymnasium` estiver instalado; senão, `ImportError` com a explicação.

#![warn(missing_docs)]

use agents::envs::{self, EnvParams};
use agents::{ActionKind, ActionSpec, AgentEnv, Info, ObservationSpec};
use pyo3::exceptions::{PyImportError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList, PyTuple};
use sim_core_rng::SeedSource;
use std::sync::{Mutex, MutexGuard};

/// Seeds determinísticos quando `reset` vem sem seed.
mod sim_core_rng {
    /// Sequência de seeds (SplitMix64), para não depender de relógio nem do `random` do Python.
    #[derive(Debug, Clone)]
    pub struct SeedSource(u64);

    impl SeedSource {
        /// Nova sequência.
        pub fn new(seed: u64) -> Self {
            Self(seed)
        }

        /// Próximo seed.
        pub fn next_seed(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
    }
}

fn erro(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn travar<T>(m: &Mutex<T>) -> PyResult<MutexGuard<'_, T>> {
    m.lock()
        .map_err(|_| PyRuntimeError::new_err("ambiente inutilizado por um erro anterior"))
}

/// Converte os `kwargs` do Python em parâmetros numéricos do ambiente.
fn params_de(kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<EnvParams> {
    let mut p = EnvParams::new();
    if let Some(k) = kwargs {
        for (chave, valor) in k.iter() {
            let nome: String = chave.extract()?;
            let v: f64 = valor.extract().map_err(|_| {
                PyValueError::new_err(format!("o parâmetro {nome} precisa ser numérico"))
            })?;
            p.insert(nome, v);
        }
    }
    Ok(p)
}

fn espaco_obs<'py>(py: Python<'py>, s: &ObservationSpec) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("shape", PyTuple::new(py, [s.len()])?)?;
    d.set_item("low", s.low.clone())?;
    d.set_item("high", s.high.clone())?;
    d.set_item("names", s.names.clone())?;
    d.set_item("dtype", "float32")?;
    Ok(d)
}

fn espaco_acao<'py>(py: Python<'py>, s: &ActionSpec) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("shape", PyTuple::new(py, [s.len()])?)?;
    d.set_item("low", s.low.clone())?;
    d.set_item("high", s.high.clone())?;
    d.set_item("names", s.names.clone())?;
    d.set_item("dtype", "float32")?;
    d.set_item(
        "kind",
        match s.kind {
            ActionKind::Continuous => "continuous",
            ActionKind::MuscleActivation => "muscle_activation",
        },
    )?;
    Ok(d)
}

fn info_dict<'py>(py: Python<'py>, info: &Info) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    for (k, v) in info {
        d.set_item(k, *v)?;
    }
    Ok(d)
}

/// Lê uma ação: lista/tupla de números, ou um número quando a ação tem um componente.
fn acao_de(obj: &Bound<'_, PyAny>, dim: usize) -> PyResult<Vec<f32>> {
    let v: Vec<f32> = match obj.extract::<Vec<f32>>() {
        Ok(v) => v,
        Err(_) => match obj.extract::<f32>() {
            Ok(x) => vec![x],
            Err(_) => {
                // Qualquer iterável de números (ex.: array numpy).
                let mut v = Vec::with_capacity(dim);
                for item in obj.try_iter()? {
                    v.push(item?.extract::<f32>()?);
                }
                v
            }
        },
    };
    if v.len() != dim {
        return Err(PyValueError::new_err(format!(
            "ação com {} valores, o ambiente espera {dim}",
            v.len()
        )));
    }
    Ok(v)
}

/// Estado de uma instância.
struct EnvInner {
    env: Box<dyn AgentEnv>,
    seeds: SeedSource,
    obs: Vec<f32>,
}

/// Um ambiente (uma instância), com a API do Gymnasium.
#[pyclass(name = "Env", module = "evengia_gym")]
pub struct Env {
    nome: String,
    inner: Mutex<EnvInner>,
}

#[pymethods]
impl Env {
    /// `Env(nome="pendulo", seed=0, **params)`.
    #[new]
    #[pyo3(signature = (nome = "pendulo", seed = 0, **params))]
    fn new(nome: &str, seed: u64, params: Option<&Bound<'_, PyDict>>) -> PyResult<Self> {
        let env = envs::make(nome, &params_de(params)?).map_err(erro)?;
        let n = env.observation_spec().len();
        Ok(Self {
            nome: nome.to_string(),
            inner: Mutex::new(EnvInner {
                env,
                seeds: SeedSource::new(seed),
                obs: vec![0.0; n],
            }),
        })
    }

    /// Nome do ambiente.
    #[getter]
    fn nome(&self) -> &str {
        &self.nome
    }

    /// Espaço de observações (`shape`, `low`, `high`, `names`, `dtype`).
    #[getter]
    fn observation_space<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let g = travar(&self.inner)?;
        espaco_obs(py, g.env.observation_spec())
    }

    /// Espaço de ações (`shape`, `low`, `high`, `names`, `dtype`, `kind`).
    #[getter]
    fn action_space<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let g = travar(&self.inner)?;
        espaco_acao(py, g.env.action_spec())
    }

    /// Começa um episódio: `(obs, info)`. Sem seed, usa o próximo da sequência do ambiente.
    #[pyo3(signature = (seed = None, options = None))]
    fn reset<'py>(
        &self,
        py: Python<'py>,
        seed: Option<u64>,
        options: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<(Vec<f32>, Bound<'py, PyDict>)> {
        let _ = options;
        let mut g = travar(&self.inner)?;
        let s = match seed {
            Some(s) => {
                g.seeds = SeedSource::new(s);
                s
            }
            None => g.seeds.next_seed(),
        };
        let EnvInner { env, obs, .. } = &mut *g;
        env.reset_into(s, obs);
        let mut info = env.info();
        info.insert("seed".into(), s as f64);
        Ok((obs.clone(), info_dict(py, &info)?))
    }

    /// Um passo: `(obs, recompensa, terminou, truncado, info)`.
    fn step<'py>(
        &self,
        py: Python<'py>,
        action: &Bound<'py, PyAny>,
    ) -> PyResult<(Vec<f32>, f32, bool, bool, Bound<'py, PyDict>)> {
        let mut g = travar(&self.inner)?;
        let dim = g.env.action_spec().len();
        let a = acao_de(action, dim)?;
        let EnvInner { env, obs, .. } = &mut *g;
        let r = env.step_into(&a, obs);
        let info = info_dict(py, &env.info())?;
        Ok((obs.clone(), r.reward, r.terminated, r.truncated, info))
    }

    /// Grava o estado completo (bytes) para repetir o episódio a partir daqui.
    fn save_state<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let g = travar(&self.inner)?;
        let b = g.env.save_state().map_err(erro)?;
        Ok(PyBytes::new(py, &b))
    }

    /// Restaura um estado gravado por `save_state`.
    fn load_state(&self, data: &[u8]) -> PyResult<()> {
        let mut g = travar(&self.inner)?;
        g.env.load_state(data).map_err(erro)
    }

    /// Nada a liberar (compatibilidade com o Gymnasium).
    fn close(&self) {}

    fn __repr__(&self) -> String {
        format!("evengia_gym.Env(\"{}\")", self.nome)
    }
}

/// Lote de N instâncias, avançadas em paralelo.
#[pyclass(name = "VecEnv", module = "evengia_gym")]
pub struct VecEnv {
    nome: String,
    inner: Mutex<agents::VecEnv>,
}

impl VecEnv {
    fn infos<'py>(py: Python<'py>, v: &agents::VecEnv) -> PyResult<Bound<'py, PyList>> {
        let lista = PyList::empty(py);
        let od = v.obs_dim();
        let fins: Vec<_> = v.finished_episodes().collect();
        for i in 0..v.len() {
            let d = PyDict::new(py);
            if let Some((_, ep)) = fins.iter().find(|(k, _)| *k == i) {
                d.set_item(
                    "final_observation",
                    v.final_observations()[i * od..(i + 1) * od].to_vec(),
                )?;
                let e = PyDict::new(py);
                e.set_item("r", ep.total_reward)?;
                e.set_item("l", ep.steps)?;
                e.set_item("terminou", ep.terminated)?;
                d.set_item("episodio", e)?;
            }
            lista.append(d)?;
        }
        Ok(lista)
    }
}

#[pymethods]
impl VecEnv {
    /// `VecEnv(nome="pendulo", n=8, seed=0, **params)`.
    #[new]
    #[pyo3(signature = (nome = "pendulo", n = 8, seed = 0, **params))]
    fn new(nome: &str, n: usize, seed: u64, params: Option<&Bound<'_, PyDict>>) -> PyResult<Self> {
        if n == 0 {
            return Err(PyValueError::new_err("n precisa ser ao menos 1"));
        }
        let v = agents::VecEnv::make(nome, n, &params_de(params)?, seed).map_err(erro)?;
        Ok(Self {
            nome: nome.to_string(),
            inner: Mutex::new(v),
        })
    }

    /// Quantidade de instâncias.
    #[getter]
    fn num_envs(&self) -> PyResult<usize> {
        Ok(travar(&self.inner)?.len())
    }

    /// Espaço de observações de uma instância.
    #[getter]
    fn observation_space<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        espaco_obs(py, travar(&self.inner)?.observation_spec())
    }

    /// Espaço de ações de uma instância.
    #[getter]
    fn action_space<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        espaco_acao(py, travar(&self.inner)?.action_spec())
    }

    /// Reinicia todas as instâncias: `(obs[N][obs_dim], infos[N])`. Com seed, recomeça a
    /// sequência de seeds a partir dele.
    #[pyo3(signature = (seed = None, options = None))]
    fn reset<'py>(
        &self,
        py: Python<'py>,
        seed: Option<u64>,
        options: Option<&Bound<'py, PyAny>>,
    ) -> PyResult<(Vec<Vec<f32>>, Bound<'py, PyList>)> {
        let _ = options;
        let mut g = travar(&self.inner)?;
        let v: &mut agents::VecEnv = &mut g;
        py.detach(|| match seed {
            Some(s) => {
                v.reseed(s);
            }
            None => {
                v.reset();
            }
        });
        let od = v.obs_dim();
        let obs = v.observations().chunks(od).map(<[f32]>::to_vec).collect();
        let infos = PyList::new(py, (0..v.len()).map(|_| PyDict::new(py)))?;
        Ok((obs, infos))
    }

    /// Um passo de todas as instâncias (em paralelo, sem o GIL):
    /// `(obs, recompensas, terminou, truncado, infos)`.
    #[allow(clippy::type_complexity)]
    fn step<'py>(
        &self,
        py: Python<'py>,
        actions: Vec<Vec<f32>>,
    ) -> PyResult<(
        Vec<Vec<f32>>,
        Vec<f32>,
        Vec<bool>,
        Vec<bool>,
        Bound<'py, PyList>,
    )> {
        let mut g = travar(&self.inner)?;
        let v: &mut agents::VecEnv = &mut g;
        if actions.len() != v.len() {
            return Err(PyValueError::new_err(format!(
                "{} ações para {} instâncias",
                actions.len(),
                v.len()
            )));
        }
        let ad = v.act_dim();
        for (i, a) in actions.iter().enumerate() {
            if a.len() != ad {
                return Err(PyValueError::new_err(format!(
                    "ação {i} com {} valores, esperado {ad}",
                    a.len()
                )));
            }
        }
        for (dst, a) in v.actions_mut().chunks_mut(ad).zip(&actions) {
            dst.copy_from_slice(a);
        }
        py.detach(|| v.step());
        let od = v.obs_dim();
        Ok((
            v.observations().chunks(od).map(<[f32]>::to_vec).collect(),
            v.rewards().to_vec(),
            v.terminated().iter().map(|&t| t != 0).collect(),
            v.truncated().iter().map(|&t| t != 0).collect(),
            Self::infos(py, v)?,
        ))
    }

    /// Passo com vetores planos (mais rápido): ações `N × act_dim` em uma lista; devolve
    /// `(obs planas, recompensas, terminou, truncado)`.
    fn step_flat(
        &self,
        py: Python<'_>,
        actions: Vec<f32>,
    ) -> PyResult<(Vec<f32>, Vec<f32>, Vec<bool>, Vec<bool>)> {
        let mut g = travar(&self.inner)?;
        let v: &mut agents::VecEnv = &mut g;
        let r = py.detach(|| v.step_with(&actions));
        r.map_err(erro)?;
        Ok((
            v.observations().to_vec(),
            v.rewards().to_vec(),
            v.terminated().iter().map(|&t| t != 0).collect(),
            v.truncated().iter().map(|&t| t != 0).collect(),
        ))
    }

    /// Nada a liberar (compatibilidade).
    fn close(&self) {}

    fn __len__(&self) -> PyResult<usize> {
        Ok(travar(&self.inner)?.len())
    }

    fn __repr__(&self) -> PyResult<String> {
        Ok(format!(
            "evengia_gym.VecEnv(\"{}\", n={})",
            self.nome,
            travar(&self.inner)?.len()
        ))
    }
}

/// Nomes dos ambientes registrados.
#[pyfunction]
fn ambientes() -> Vec<String> {
    envs::registered()
}

const WRAPPER_GYMNASIUM: &std::ffi::CStr = cr#"
import gymnasium
import numpy as np
from gymnasium import spaces


class EvengiaGymnasiumEnv(gymnasium.Env):
    """Um ambiente da Evengia como gymnasium.Env (observações e ações em arrays float32)."""

    metadata = {"render_modes": []}

    def __init__(self, env_class, nome="pendulo", seed=0, **params):
        super().__init__()
        self._env = env_class(nome, seed=seed, **params)
        o = self._env.observation_space
        a = self._env.action_space
        self.observation_space = spaces.Box(
            low=np.asarray(o["low"], dtype=np.float32),
            high=np.asarray(o["high"], dtype=np.float32),
            dtype=np.float32,
        )
        self.action_space = spaces.Box(
            low=np.asarray(a["low"], dtype=np.float32),
            high=np.asarray(a["high"], dtype=np.float32),
            dtype=np.float32,
        )

    def reset(self, *, seed=None, options=None):
        super().reset(seed=seed)
        obs, info = self._env.reset(seed=seed)
        return np.asarray(obs, dtype=np.float32), info

    def step(self, action):
        acao = [float(x) for x in np.asarray(action, dtype=np.float32).ravel()]
        obs, r, terminou, truncado, info = self._env.step(acao)
        return np.asarray(obs, dtype=np.float32), float(r), bool(terminou), bool(truncado), info

    def close(self):
        self._env.close()
"#;

/// `gymnasium_env(nome="pendulo", seed=0, **params)`: o ambiente como `gymnasium.Env`.
/// Precisa do `gymnasium` (e do `numpy`) instalados; senão, `ImportError`.
#[pyfunction]
#[pyo3(signature = (nome = "pendulo", seed = 0, **params))]
fn gymnasium_env<'py>(
    py: Python<'py>,
    nome: &str,
    seed: u64,
    params: Option<&Bound<'py, PyDict>>,
) -> PyResult<Bound<'py, PyAny>> {
    if PyModule::import(py, "gymnasium").is_err() || PyModule::import(py, "numpy").is_err() {
        return Err(PyImportError::new_err(
            "gymnasium_env precisa dos pacotes gymnasium e numpy (pip install gymnasium); \
             sem eles, use evengia_gym.Env, que já segue a API do Gymnasium",
        ));
    }
    let m = PyModule::from_code(
        py,
        WRAPPER_GYMNASIUM,
        c"evengia_gym_gymnasium.py",
        c"evengia_gym_gymnasium",
    )?;
    let classe = m.getattr("EvengiaGymnasiumEnv")?;
    let env_class = py.get_type::<Env>();
    let kwargs = PyDict::new(py);
    kwargs.set_item("seed", seed)?;
    if let Some(p) = params {
        for (k, v) in p.iter() {
            kwargs.set_item(k, v)?;
        }
    }
    classe.call((env_class, nome), Some(&kwargs))
}

/// O módulo `evengia_gym`.
#[pymodule]
fn evengia_gym(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_class::<Env>()?;
    m.add_class::<VecEnv>()?;
    m.add_function(wrap_pyfunction!(ambientes, m)?)?;
    m.add_function(wrap_pyfunction!(gymnasium_env, m)?)?;
    Ok(())
}
