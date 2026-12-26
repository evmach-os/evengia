//! Pools paralelos para treino headless (sem render), mais rápidos que o tempo real.
//!
//! - [`WorldPool`]: N mundos do `world` montados a partir de um mundo base. O primeiro é o
//!   próprio mundo base; os outros são reabertos do mesmo snapshot (`World::from_snapshot`). Cada
//!   tarefa começa restaurando o snapshot base (`World::restore`, ~1 ms), então o resultado não
//!   depende de qual mundo a executou nem do que ele fez antes. Tarefas em paralelo com rayon,
//!   resultados na ordem das tarefas.
//! - [`EnvPool`]: o mesmo para ambientes ([`AgentEnv`]): N instâncias atrás de `Mutex`; uma
//!   função de aptidão `Fn(&Mlp, seed) -> f32 + Sync` pega uma instância livre a cada chamada,
//!   então serve direto para [`crate::Population::evolve`] e [`crate::EvolutionStrategy::step`].
//!   Como cada episódio começa de `reset(seed)` (que restaura o snapshot base nos ambientes de
//!   mundo), o resultado é o mesmo com qualquer distribuição entre as instâncias.
//!
//! Paralelismo: o solver do `sim-core` também usa rayon por dentro, mas com poucas milhares de
//! partículas ele quase não escala (medido na cena da criatura: 284 ms/passo com 1 fio, 197 ms com
//! 28). Por isso o pool roda muitos mundos ao mesmo tempo, cada um no seu próprio pool rayon de um
//! fio ([`EnvPool`]): a vazão total (passos por segundo) cresce com o número de mundos até encher
//! os núcleos, sem o paralelismo interno de um mundo disputar o pool global com os outros.
//!
//! O crate `api` terá o `HeadlessPool` oficial; este pool é o do `agents` até lá.

use crate::env::{AgentEnv, EpisodeBuffers, run_episode};
use crate::policy::Mlp;
use rayon::prelude::*;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use world::{Snapshot, World, WorldOptions, WorldResult};

/// N mundos que começam toda tarefa do mesmo snapshot base.
pub struct WorldPool {
    mundos: Vec<Mutex<World>>,
    base: Arc<Snapshot>,
}

impl std::fmt::Debug for WorldPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldPool")
            .field("mundos", &self.mundos.len())
            .field("passo_base", &self.base.cabecalho.passo)
            .finish()
    }
}

fn travar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl WorldPool {
    /// Pool de `n` mundos a partir do estado atual de `base` (o snapshot base é tirado agora).
    /// `opts` dá a pasta do projeto e as extensões dos mundos reabertos (as extensões do usuário
    /// precisam ser passadas de novo: só as padrão o mundo reinstala sozinho).
    pub fn new(base: World, n: usize, opts: impl Fn() -> WorldOptions + Sync) -> WorldResult<Self> {
        let snap = Arc::new(base.snapshot("pool:base")?);
        let outros: Vec<WorldResult<World>> = (1..n.max(1))
            .into_par_iter()
            .map(|_| World::from_snapshot(&snap, opts()))
            .collect();
        let mut mundos = vec![Mutex::new(base)];
        for w in outros {
            mundos.push(Mutex::new(w?));
        }
        Ok(Self { mundos, base: snap })
    }

    /// Mundos no pool.
    pub fn len(&self) -> usize {
        self.mundos.len()
    }

    /// Sem mundos (nunca, depois de criado).
    pub fn is_empty(&self) -> bool {
        self.mundos.is_empty()
    }

    /// O snapshot base.
    pub fn base(&self) -> &Snapshot {
        &self.base
    }

    /// Troca o snapshot base (ex.: depois de aquecer a cena).
    pub fn set_base(&mut self, snap: Snapshot) {
        self.base = Arc::new(snap);
    }

    /// Roda `tarefas` tarefas em paralelo; cada uma recebe um mundo já restaurado no snapshot
    /// base e o índice da tarefa. Resultados na ordem das tarefas.
    pub fn run<T: Send>(
        &self,
        tarefas: usize,
        f: impl Fn(&mut World, usize) -> T + Sync,
    ) -> WorldResult<Vec<T>> {
        let n = self.mundos.len();
        let base = &self.base;
        (0..tarefas)
            .into_par_iter()
            .map(|t| {
                let mut w = self.pegar(t % n);
                w.restore(base)?;
                Ok(f(&mut w, t))
            })
            .collect()
    }

    fn pegar(&self, preferido: usize) -> MutexGuard<'_, World> {
        let n = self.mundos.len();
        for k in 0..n {
            if let Ok(g) = self.mundos[(preferido + k) % n].try_lock() {
                return g;
            }
        }
        travar(&self.mundos[preferido % n])
    }

    /// Mede a vazão: cada mundo dá `passos` passos a partir da base, todos em paralelo.
    /// Devolve (passos por segundo somados, ms por passo de um mundo).
    pub fn throughput(&self, passos: u32) -> WorldResult<(f64, f64)> {
        let t = Instant::now();
        let tempos = self.run(self.mundos.len(), |w, _| {
            let t = Instant::now();
            w.step_n(passos);
            t.elapsed().as_secs_f64()
        })?;
        let parede = t.elapsed().as_secs_f64();
        let total = (passos as usize * self.mundos.len()) as f64;
        let medio = tempos.iter().sum::<f64>() / tempos.len().max(1) as f64;
        Ok((total / parede, medio * 1000.0 / passos.max(1) as f64))
    }
}

/// N instâncias de um ambiente para avaliar políticas em paralelo. Cada instância roda no seu
/// próprio pool rayon de um fio: o paralelismo interno do solver fica dentro dela, e as N
/// instâncias não disputam o pool global (com 28 mundos no pool global a vazão total caía pela
/// metade na cena da criatura).
pub struct EnvPool<E: AgentEnv> {
    envs: Vec<Mutex<E>>,
    fios: Vec<Option<rayon::ThreadPool>>,
}

impl<E: AgentEnv> std::fmt::Debug for EnvPool<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvPool")
            .field("instancias", &self.envs.len())
            .finish()
    }
}

impl<E: AgentEnv> EnvPool<E> {
    /// Pool com as instâncias dadas, cada uma no seu fio (ver o tipo).
    pub fn new(envs: Vec<E>) -> Self {
        let fios = (0..envs.len())
            .map(|i| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(1)
                    .thread_name(move |_| format!("agents-env-{i}"))
                    .build()
                    .ok()
            })
            .collect();
        Self {
            envs: envs.into_iter().map(Mutex::new).collect(),
            fios,
        }
    }

    /// Pool sem fios próprios: o solver de cada instância usa o pool global.
    pub fn shared_threads(envs: Vec<E>) -> Self {
        Self {
            fios: (0..envs.len()).map(|_| None).collect(),
            envs: envs.into_iter().map(Mutex::new).collect(),
        }
    }

    /// Instâncias.
    pub fn len(&self) -> usize {
        self.envs.len()
    }

    /// Sem instâncias.
    pub fn is_empty(&self) -> bool {
        self.envs.is_empty()
    }

    /// Usa uma instância livre (ou espera a `preferida`), no fio dela.
    pub fn with_env<R: Send>(&self, preferida: usize, f: impl FnOnce(&mut E) -> R + Send) -> R {
        let n = self.envs.len().max(1);
        let rodar = |i: usize, g: &mut E| match &self.fios[i] {
            Some(p) => p.install(|| f(g)),
            None => f(g),
        };
        for k in 0..n {
            let i = (preferida + k) % n;
            if let Ok(mut g) = self.envs[i].try_lock() {
                return rodar(i, &mut g);
            }
        }
        let i = preferida % n;
        let mut g = travar(&self.envs[i]);
        rodar(i, &mut g)
    }

    /// Retorno de um episódio (política com ações em `[-1, 1]`, ver [`run_episode`]).
    pub fn episode_return(&self, policy: &Mlp, seed: u64) -> f32 {
        let pref = (seed % self.envs.len().max(1) as u64) as usize;
        self.with_env(pref, |env| {
            let mut b = EpisodeBuffers::default();
            run_episode(env, policy, seed, None, &mut b).total_reward
        })
    }

    /// Avalia várias políticas em paralelo (um episódio cada, mesmo `seed`); resultados na
    /// ordem das políticas. Roda em lotes do tamanho do pool: com mais tarefas que instâncias,
    /// o rayon aninha um episódio dentro da espera de outro (o fio que espera o `install` rouba
    /// tarefas) e o aninhado trava esperando a instância que o próprio fio segura.
    pub fn evaluate(&self, policies: &[Mlp], seed: u64) -> Vec<f32> {
        let n = self.envs.len().max(1);
        let mut out = Vec::with_capacity(policies.len());
        for lote in policies.chunks(n) {
            let r: Vec<f32> = lote
                .par_iter()
                .map(|p| self.episode_return(p, seed))
                .collect();
            out.extend(r);
        }
        out
    }

    /// Aplica `f` a todas as instâncias (ex.: mudar a ajuda externa de um currículo).
    pub fn for_each(&self, mut f: impl FnMut(&mut E)) {
        for e in &self.envs {
            f(&mut travar(e));
        }
    }

    /// Consome o pool e devolve as instâncias.
    pub fn into_envs(self) -> Vec<E> {
        self.envs
            .into_iter()
            .map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()))
            .collect()
    }
}
