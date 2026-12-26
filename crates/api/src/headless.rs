//! Modo headless para treino: [`HeadlessPool`] com N mundos da mesma cena (clonados de um
//! snapshot base) avançando em paralelo — sem rede, sem threads por mundo —, com ações em lote,
//! observações por função do chamador e reinício rápido por snapshot (o snapshot base fica
//! decodificado na memória; restaurar é copiar o estado).
//!
//! Paralelismo em "raias": um pool `rayon` de 1 thread por núcleo, cada um com uma fatia fixa
//! dos mundos. Dentro de uma raia o `Sim` roda sem dividir os laços (o `rayon` não reparte
//! trabalho num pool de 1 thread), o que evita o paralelismo aninhado (mundos em paralelo e
//! partículas em paralelo dentro de cada mundo), que com mundos pequenos gasta mais em
//! sincronização do que em simulação. O resultado de cada mundo é o mesmo nos dois jeitos.

use crate::config::ExtensionFactory;
use crate::engine::build_world;
use crate::error::{ApiError, ApiResult};
use crate::ext::ApiExtension;
use crate::navegacao::{NavExtension, NavSettings};
use game::{GameRules, GameRuntime};
use rayon::prelude::*;
use std::path::PathBuf;
use world::{DefaultExtensions, InputEvent, Project, Scene, Snapshot, World, WorldOptions};

/// Configuração do [`HeadlessPool`].
#[derive(Clone)]
pub struct HeadlessConfig {
    /// Pasta do projeto.
    pub projeto: PathBuf,
    /// Cena, relativa ao projeto (`None` = a inicial do manifesto).
    pub cena: Option<String>,
    /// Quantidade de mundos.
    pub instancias: usize,
    /// Semente que substitui a da cena.
    pub seed: Option<u64>,
    /// Extensões padrão do `world`.
    pub padrao: DefaultExtensions,
    /// Extensões extras de cada mundo.
    pub fabrica_extensoes: Option<ExtensionFactory>,
    /// Passos dados no primeiro mundo antes de tirar o snapshot base (assentar a cena).
    pub passos_aquecimento: u32,
    /// Raias de execução (pools de 1 thread); 0 = uma por núcleo (no máximo uma por mundo).
    pub raias: usize,
    /// Navegação e locomoção em cada mundo (`None` = desligada, o padrão do treino).
    pub navegacao: Option<NavSettings>,
}

impl HeadlessConfig {
    /// Configuração padrão: `instancias` mundos da cena dada.
    pub fn new(projeto: impl Into<PathBuf>, cena: Option<&str>, instancias: usize) -> Self {
        Self {
            projeto: projeto.into(),
            cena: cena.map(str::to_string),
            instancias,
            seed: None,
            padrao: DefaultExtensions::all(),
            fabrica_extensoes: None,
            passos_aquecimento: 0,
            raias: 0,
            navegacao: None,
        }
    }
}

impl std::fmt::Debug for HeadlessConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeadlessConfig")
            .field("projeto", &self.projeto)
            .field("cena", &self.cena)
            .field("instancias", &self.instancias)
            .field("seed", &self.seed)
            .finish()
    }
}

/// Conjunto de mundos headless para treino (ver o módulo).
pub struct HeadlessPool {
    mundos: Vec<World<GameRules>>,
    base: Snapshot,
    base_hash: u64,
    raias: Vec<rayon::ThreadPool>,
}

impl std::fmt::Debug for HeadlessPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeadlessPool")
            .field("mundos", &self.mundos.len())
            .field("base_passo", &self.base.cabecalho.passo)
            .finish()
    }
}

/// Roda `f(i, mundo)` em todos os mundos, cada raia (pool de 1 thread) com uma fatia contígua,
/// e devolve os resultados na ordem dos mundos.
fn em_raias<T, F>(mundos: &mut [World<GameRules>], raias: &[rayon::ThreadPool], f: F) -> Vec<T>
where
    T: Send,
    F: Fn(usize, &mut World<GameRules>) -> T + Sync,
{
    let por = mundos.len().div_ceil(raias.len().max(1)).max(1);
    let f = &f;
    let blocos: Vec<Vec<T>> = mundos
        .par_chunks_mut(por)
        .enumerate()
        .map(|(c, bloco)| {
            raias[c % raias.len()].install(|| {
                bloco
                    .iter_mut()
                    .enumerate()
                    .map(|(k, m)| f(c * por + k, m))
                    .collect()
            })
        })
        .collect();
    blocos.into_iter().flatten().collect()
}

impl HeadlessPool {
    /// Monta o primeiro mundo da cena, tira o snapshot base e clona os demais dele (em
    /// paralelo).
    pub fn new(cfg: HeadlessConfig) -> ApiResult<Self> {
        if cfg.instancias == 0 {
            return Err(ApiError::invalid(
                "o pool precisa de pelo menos 1 instância",
            ));
        }
        let (projeto, _) = Project::open(&cfg.projeto)?;
        let rel = cfg
            .cena
            .clone()
            .unwrap_or_else(|| projeto.manifesto.cena_inicial.clone())
            .replace('\\', "/");
        let arquivo = projeto
            .resolve(&rel)
            .map_err(|e| ApiError::denied(e.to_string()))?;
        let cena: Scene<GameRules> = Scene::load(&arquivo)?;
        let extras = || {
            cfg.fabrica_extensoes
                .as_ref()
                .map(|f| f())
                .unwrap_or_default()
        };
        let mut primeiro = build_world(
            &projeto.raiz,
            cena,
            &rel,
            cfg.seed,
            cfg.padrao,
            false,
            cfg.navegacao.as_ref(),
            extras(),
        )?;
        primeiro.step_n(cfg.passos_aquecimento);
        let base = primeiro.snapshot("headless:base")?;
        primeiro.restore(&base)?;
        let raiz = projeto.raiz.clone();
        let padrao = cfg.padrao;
        let outros: Vec<ApiResult<World<GameRules>>> = (1..cfg.instancias)
            .into_par_iter()
            .map(|_| {
                let mut opts = WorldOptions::<GameRules>::for_project(&raiz);
                opts.padrao = padrao;
                opts.extensoes = vec![GameRuntime::boxed(), ApiExtension::boxed()];
                if let Some(n) = &cfg.navegacao {
                    opts.extensoes.push(NavExtension::boxed(n.clone()));
                }
                opts.extensoes.extend(extras());
                Ok(World::from_snapshot(&base, opts)?)
            })
            .collect();
        let mut mundos = Vec::with_capacity(cfg.instancias);
        mundos.push(primeiro);
        for m in outros {
            mundos.push(m?);
        }
        let base_hash = base.cabecalho.hash_estado;
        let n_raias = if cfg.raias == 0 {
            std::thread::available_parallelism().map_or(1, |n| n.get())
        } else {
            cfg.raias
        }
        .clamp(1, mundos.len());
        let raias = (0..n_raias)
            .map(|i| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .thread_name(move |_| format!("evengia-headless-{i}"))
                    .build()
                    .map_err(|e| ApiError::internal(format!("raia {i} do pool headless: {e}")))
            })
            .collect::<ApiResult<Vec<_>>>()?;
        tracing::info!(
            "pool headless: {} mundos de '{rel}' ({} partículas cada) em {} raias",
            mundos.len(),
            base.cabecalho.particulas,
            raias.len()
        );
        Ok(Self {
            mundos,
            base,
            base_hash,
            raias,
        })
    }

    /// Roda `f(i, mundo)` em todos os mundos, cada raia com a sua fatia, e devolve os
    /// resultados na ordem dos mundos.
    fn em_raias<T, F>(&mut self, f: F) -> Vec<T>
    where
        T: Send,
        F: Fn(usize, &mut World<GameRules>) -> T + Sync,
    {
        em_raias(&mut self.mundos, &self.raias, f)
    }

    /// Quantidade de raias de execução.
    pub fn lanes(&self) -> usize {
        self.raias.len()
    }

    /// Quantidade de mundos.
    pub fn len(&self) -> usize {
        self.mundos.len()
    }

    /// Sem mundos (nunca, depois de criado).
    pub fn is_empty(&self) -> bool {
        self.mundos.is_empty()
    }

    /// Mundo `i` (leitura).
    pub fn world(&self, i: usize) -> Option<&World<GameRules>> {
        self.mundos.get(i)
    }

    /// Mundo `i` (escrita direta: no treino não há replay; prefira [`HeadlessPool::apply`]).
    pub fn world_mut(&mut self, i: usize) -> Option<&mut World<GameRules>> {
        self.mundos.get_mut(i)
    }

    /// Snapshot base.
    pub fn base(&self) -> &Snapshot {
        &self.base
    }

    /// Hash do estado base.
    pub fn base_hash(&self) -> u64 {
        self.base_hash
    }

    /// Troca o snapshot base pelo estado atual do mundo `i`.
    pub fn set_base_from(&mut self, i: usize) -> ApiResult<()> {
        let m = self
            .mundos
            .get(i)
            .ok_or_else(|| ApiError::not_found(format!("mundo {i} não existe")))?;
        self.base = m.snapshot("headless:base")?;
        self.base_hash = self.base.cabecalho.hash_estado;
        Ok(())
    }

    /// Troca o snapshot base.
    pub fn set_base(&mut self, snap: Snapshot) {
        self.base_hash = snap.cabecalho.hash_estado;
        self.base = snap;
    }

    /// Aplica uma entrada (ação, músculos, variável, evento, operação de cena) no mundo `i`.
    pub fn apply(&mut self, i: usize, entrada: &InputEvent) -> ApiResult<()> {
        let m = self
            .mundos
            .get_mut(i)
            .ok_or_else(|| ApiError::not_found(format!("mundo {i} não existe")))?;
        Ok(m.apply_input(entrada)?)
    }

    /// Avança `n` passos em todos os mundos, em paralelo.
    pub fn step_all(&mut self, n: u32) {
        self.em_raias(|_, m| m.step_n(n));
    }

    /// Aplica as entradas de cada mundo (`acoes[i]` no mundo `i`; faltando = nenhuma) e avança
    /// `n` passos em todos, em paralelo. Devolve o primeiro erro de entrada de cada mundo.
    pub fn step_with(&mut self, acoes: &[Vec<InputEvent>], n: u32) -> Vec<ApiResult<()>> {
        self.em_raias(|i, m| {
            let mut r = Ok(());
            if let Some(es) = acoes.get(i) {
                for e in es {
                    if let Err(x) = m.apply_input(e)
                        && r.is_ok()
                    {
                        r = Err(ApiError::from(x));
                    }
                }
            }
            m.step_n(n);
            r
        })
    }

    /// Política em lote: para cada mundo, `politica(i, mundo)` devolve as entradas, que são
    /// aplicadas, e o mundo avança `n` passos — tudo em paralelo.
    pub fn step_policy<F>(&mut self, politica: F, n: u32) -> Vec<ApiResult<()>>
    where
        F: Fn(usize, &World<GameRules>) -> Vec<InputEvent> + Sync,
    {
        self.em_raias(|i, m| {
            let es = politica(i, m);
            let mut r = Ok(());
            for e in &es {
                if let Err(x) = m.apply_input(e)
                    && r.is_ok()
                {
                    r = Err(ApiError::from(x));
                }
            }
            m.step_n(n);
            r
        })
    }

    /// Observações: `f(i, mundo)` em cada mundo, em paralelo, na ordem dos mundos.
    pub fn observe<T, F>(&mut self, f: F) -> Vec<T>
    where
        T: Send,
        F: Fn(usize, &World<GameRules>) -> T + Sync,
    {
        self.em_raias(|i, m| f(i, m))
    }

    /// Hash do estado de cada mundo.
    pub fn hashes(&mut self) -> Vec<u64> {
        self.observe(|_, m| m.state_hash())
    }

    /// Volta o mundo `i` ao snapshot base.
    pub fn reset(&mut self, i: usize) -> ApiResult<()> {
        let base = &self.base;
        let m = self
            .mundos
            .get_mut(i)
            .ok_or_else(|| ApiError::not_found(format!("mundo {i} não existe")))?;
        m.restore(base)?;
        Ok(())
    }

    /// Volta os mundos marcados (`quais[i]`) ao snapshot base, em paralelo.
    pub fn reset_where(&mut self, quais: &[bool]) -> ApiResult<()> {
        let base = &self.base;
        em_raias(&mut self.mundos, &self.raias, |i, m| {
            if quais.get(i).copied().unwrap_or(false) {
                m.restore(base).map(|_| ())
            } else {
                Ok(())
            }
        })
        .into_iter()
        .collect::<Result<(), _>>()?;
        Ok(())
    }

    /// Volta todos os mundos ao snapshot base, em paralelo.
    pub fn reset_all(&mut self) -> ApiResult<()> {
        let base = &self.base;
        em_raias(&mut self.mundos, &self.raias, |_, m| {
            m.restore(base).map(|_| ())
        })
        .into_iter()
        .collect::<Result<(), _>>()?;
        Ok(())
    }
}
