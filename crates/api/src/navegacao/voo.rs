//! Tarefa de navegação com entrega por contagem.
//!
//! A tarefa atualiza o campo e procura os caminhos numa thread de fundo, e conta o que faz: nós visitados e
//! colunas refeitas. Cada resultado entra no passo que a contagem manda ([`POR_SEGUNDO`]), e não quando fica
//! pronto: o jogo é o mesmo em qualquer máquina, e uma busca longa chega mais tarde em vez de segurar o passo.
//! O passo só espera se a thread estiver atrás da contagem, e só até ela alcançar.

use super::{EstadoNav, Trajeto};
use nav::NavWorld;
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, Vec3};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use world::Tarefa;

/// Trabalho contado por segundo de jogo: folgado para um núcleo comum dar conta com a máquina ocupada.
const POR_SEGUNDO: f32 = 60_000.0;
/// Quanto conta uma coluna montada com os colisores (uma refeita só com as partículas conta 1).
pub(super) const COLUNA_NOVA: u64 = 3;

/// O campo que uma tarefa entrega.
pub(super) struct Mapa {
    /// Campo novo (`None` = o atual continua, depois de reabrir um snapshot).
    pub nav: Option<Arc<NavWorld>>,
    pub colunas: usize,
    pub varredura_ms: f64,
    pub plano_ms: f64,
    /// Onde o campo mudou: decide quem replaneja.
    pub areas: Vec<Aabb>,
}

/// O que já saiu de uma tarefa, com o passo em que entra no jogo.
#[derive(Default)]
struct Parcial {
    comecou: bool,
    caminhos: Vec<(u64, u64, Option<Trajeto>)>,
    mapa: Option<(u64, Arc<Mapa>)>,
    /// Passo em que tudo já entrou.
    fim: Option<u64>,
}

/// Uma tarefa por dentro: a thread conta e entrega, o passo confere.
pub(super) struct Andamento {
    inicio: u64,
    /// Passos até o primeiro resultado, pronto cedo ou não.
    atraso: u64,
    por_passo: u64,
    contado: AtomicU64,
    parcial: Mutex<Parcial>,
    andou: Condvar,
}

impl Andamento {
    pub fn novo(inicio: u64, atraso: u64, dt: f32) -> Arc<Self> {
        Arc::new(Self {
            inicio,
            atraso,
            por_passo: ((POR_SEGUNDO * dt) as u64).max(64),
            contado: AtomicU64::new(0),
            parcial: Mutex::default(),
            andou: Condvar::new(),
        })
    }

    /// Passo em que entra o que ficou pronto agora.
    fn passo(&self) -> u64 {
        let n = self.contado.load(Ordering::Acquire);
        self.inicio + self.atraso.max(n.div_ceil(self.por_passo))
    }

    /// Mais trabalho feito.
    pub fn contar(&self, n: u64) {
        self.contado.fetch_add(n, Ordering::Release);
        // a trava garante que quem ia dormir vê a contagem ou o aviso
        drop(self.parcial.lock());
        self.andou.notify_all();
    }

    pub fn comecar(&self) {
        self.parcial.lock().comecou = true;
    }

    pub fn caminho(&self, k: u64, c: Option<Trajeto>) {
        let passo = self.passo();
        self.parcial.lock().caminhos.push((passo, k, c));
    }

    pub fn mapa(&self, m: Mapa) {
        let passo = self.passo();
        self.parcial.lock().mapa = Some((passo, Arc::new(m)));
    }

    fn terminar(&self) {
        let passo = self.passo();
        self.parcial.lock().fim = Some(passo);
        self.andou.notify_all();
    }
}

/// Avisa o fim mesmo que a tarefa falhe no meio: ninguém fica esperando.
pub(super) struct AoSair(pub Arc<Andamento>);

impl Drop for AoSair {
    fn drop(&mut self) {
        self.0.terminar();
    }
}

/// Tarefa em andamento e até onde o jogo já recebeu dela.
#[derive(Clone)]
pub(super) struct Voo {
    pub andamento: Arc<Andamento>,
    /// `None` = reaberta de um snapshot, já calculada.
    pub tarefa: Option<Tarefa<()>>,
    entregues: usize,
    mapa_entregue: bool,
}

/// O que entra num passo.
pub(super) struct Entrega {
    pub caminhos: Vec<(u64, Option<Trajeto>)>,
    pub mapa: Option<Arc<Mapa>>,
    /// Não vem mais nada.
    pub fim: bool,
}

impl Voo {
    pub fn novo(andamento: Arc<Andamento>, tarefa: Tarefa<()>) -> Self {
        Self {
            andamento,
            tarefa: Some(tarefa),
            entregues: 0,
            mapa_entregue: false,
        }
    }

    /// Se nenhuma thread pegou a tarefa ainda, calcula aqui mesmo.
    fn garantir_comeco(&self) {
        if let Some(t) = &self.tarefa
            && !self.andamento.parcial.lock().comecou
        {
            t.esperar();
        }
    }

    /// O que entra em `passo`.
    pub fn receber(&mut self, passo: u64) -> Entrega {
        let a = self.andamento.clone();
        if passo < a.inicio + a.atraso {
            return Entrega {
                caminhos: Vec::new(),
                mapa: None,
                fim: false,
            };
        }
        self.garantir_comeco();
        // até passar da conta deste passo ainda pode sair algo que entra nele
        let conta = (passo - a.inicio) * a.por_passo;
        let mut p = a.parcial.lock();
        let t0 = Instant::now();
        while p.fim.is_none() && a.contado.load(Ordering::Acquire) <= conta {
            a.andou.wait(&mut p);
        }
        world::tarefa::contar_espera(t0.elapsed());
        let novos = p.caminhos[self.entregues..]
            .iter()
            .take_while(|c| c.0 <= passo)
            .map(|c| (c.1, c.2.clone()))
            .collect::<Vec<_>>();
        self.entregues += novos.len();
        let mut mapa = None;
        if !self.mapa_entregue
            && let Some((em, m)) = &p.mapa
            && *em <= passo
        {
            self.mapa_entregue = true;
            mapa = Some(m.clone());
        }
        Entrega {
            caminhos: novos,
            mapa,
            fim: p.fim.is_some_and(|f| f <= passo),
        }
    }

    /// O campo que ela ainda vai entregar (espera a tarefa acabar).
    pub fn campo(&self) -> Option<Arc<NavWorld>> {
        if self.mapa_entregue {
            return None;
        }
        self.falta();
        let p = self.andamento.parcial.lock();
        p.mapa.as_ref().and_then(|(_, m)| m.nav.clone())
    }

    /// O que ainda falta entrar, para o snapshot (espera a tarefa acabar).
    pub fn falta(&self) -> Chegando {
        self.garantir_comeco();
        let a = &self.andamento;
        let mut p = a.parcial.lock();
        while p.fim.is_none() {
            a.andou.wait(&mut p);
        }
        Chegando {
            inicio: a.inicio + a.atraso,
            caminhos: p.caminhos[self.entregues..].to_vec(),
            mapa: (p.mapa.as_ref())
                .filter(|_| !self.mapa_entregue)
                .map(|(em, m)| (*em, m.areas.clone())),
            fim: p.fim.unwrap_or_default(),
        }
    }
}

/// O que uma tarefa em andamento vai entregar: quem reabre o save aplica o mesmo, no mesmo passo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Chegando {
    inicio: u64,
    /// Passo, número do pedido e caminho.
    caminhos: Vec<(u64, u64, Option<Trajeto>)>,
    /// Passo do campo novo e onde ele mudou.
    mapa: Option<(u64, Vec<Aabb>)>,
    fim: u64,
}

impl Chegando {
    pub fn voo(self) -> Voo {
        let parcial = Parcial {
            comecou: true,
            caminhos: self.caminhos,
            mapa: self.mapa.map(|(em, areas)| {
                let m = Mapa {
                    nav: None,
                    colunas: 0,
                    varredura_ms: 0.0,
                    plano_ms: 0.0,
                    areas,
                };
                (em, Arc::new(m))
            }),
            fim: Some(self.fim),
        };
        Voo {
            mapa_entregue: parcial.mapa.is_none(),
            andamento: Arc::new(Andamento {
                inicio: self.inicio,
                atraso: 0,
                por_passo: 1,
                contado: AtomicU64::new(0),
                parcial: Mutex::new(parcial),
                andou: Condvar::new(),
            }),
            tarefa: None,
            entregues: 0,
        }
    }
}

/// Estado da versão 2 do formato: rotas sem a sobra lateral e caminhos num passo só.
#[derive(Deserialize)]
pub(super) struct EstadoV2 {
    agentes: BTreeMap<String, AgenteV2>,
    vistos: BTreeSet<String>,
    pedidos: BTreeMap<u64, PedidoV2>,
    respostas: BTreeMap<u64, Option<Vec<Vec3>>>,
    proximo_pedido: u64,
    chegando: Option<(u64, BTreeMap<u64, Option<Vec<Vec3>>>)>,
}

#[derive(Deserialize)]
struct PedidoV2 {
    de: Vec3,
    para: Vec3,
    perfil: String,
}

#[derive(Deserialize)]
struct RotaV2 {
    alvo: super::AlvoRota,
    pontos: Vec<Vec3>,
    k: usize,
    chegada: f32,
    velocidade: f32,
    perfil: String,
    proximo_plano: u64,
    checagem: (u64, Vec3),
    sem_progresso: u32,
    esperando: bool,
    pedido: Option<(u64, Vec3)>,
}

#[derive(Deserialize)]
struct AgenteV2 {
    yaw: f32,
    pitch: f32,
    olhar_alvo: Option<String>,
    rota: Option<RotaV2>,
    mover: Option<super::Movimento>,
    pulo: Option<(f32, f32)>,
    alvo_ataque: Option<String>,
    slot: i32,
    mao_secundaria: Option<i32>,
    velocidade: Vec3,
    posicao: Option<Vec3>,
}

/// A versão 2 não media a sobra: vale a de um vão folgado, até o próximo replanejamento.
fn com_sobra(c: Vec<Vec3>) -> Trajeto {
    let n = c.len();
    (c, vec![0.5; n])
}

impl From<EstadoV2> for EstadoNav {
    fn from(e: EstadoV2) -> Self {
        let rota = |r: RotaV2| {
            let (pontos, sobras) = com_sobra(r.pontos);
            super::Rota {
                alvo: r.alvo,
                pontos,
                sobras,
                espera: 0,
                recuo: None,
                sem_caminho: 0,
                k: r.k,
                chegada: r.chegada,
                velocidade: r.velocidade,
                perfil: r.perfil,
                proximo_plano: r.proximo_plano,
                checagem: r.checagem,
                sem_progresso: r.sem_progresso,
                esperando: r.esperando,
                pedido: r.pedido,
            }
        };
        let agente = |a: AgenteV2| super::Agente {
            yaw: a.yaw,
            pitch: a.pitch,
            olhar_alvo: a.olhar_alvo,
            rota: a.rota.map(rota),
            mover: a.mover,
            pulo: a.pulo,
            alvo_ataque: a.alvo_ataque,
            slot: a.slot,
            mao_secundaria: a.mao_secundaria,
            velocidade: a.velocidade,
            posicao: a.posicao,
        };
        let pedido = |p: PedidoV2| super::Pedido {
            de: p.de,
            para: p.para,
            perfil: p.perfil,
            em: 0,
            corpo: None,
        };
        EstadoNav {
            agentes: (e.agentes.into_iter())
                .map(|(k, a)| (k, agente(a)))
                .collect(),
            vistos: e.vistos,
            pedidos: (e.pedidos.into_iter())
                .map(|(k, p)| (k, pedido(p)))
                .collect(),
            respostas: (e.respostas.into_iter())
                .map(|(k, c)| (k, c.map(com_sobra)))
                .collect(),
            proximo_pedido: e.proximo_pedido,
            chegando: e.chegando.map(|(em, c)| Chegando {
                inicio: em,
                caminhos: (c.into_iter())
                    .map(|(k, c)| (em, k, c.map(com_sobra)))
                    .collect(),
                mapa: None,
                fim: em,
            }),
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::time::Duration;

    /// `EVENGIA_SAVES=<pasta>`: o estado de navegação de todo save real abre, inteiro.
    #[test]
    #[ignore = "precisa de saves reais"]
    fn saves_reais_abrem() {
        let pasta = std::env::var("EVENGIA_SAVES").expect("EVENGIA_SAVES");
        let (mut abertos, mut agentes, mut rotas) = (0, 0, 0);
        for a in std::fs::read_dir(pasta).expect("pasta").flatten() {
            let onde = a.path();
            let s = match world::Snapshot::load(&onde) {
                Ok(s) => s,
                Err(e) => {
                    println!("não é desta versão: {}: {e}", onde.display());
                    continue;
                }
            };
            let ext = super::super::NavExtension::boxed(Default::default());
            let Some(b) = s.dados.extensoes.get(ext.name()) else {
                continue;
            };
            let (v, resto): (u32, &[u8]) = postcard::take_from_bytes(b).expect("versão");
            assert_eq!(v, 2, "{}", onde.display());
            let (e, sobra) = postcard::take_from_bytes::<EstadoV2>(resto)
                .unwrap_or_else(|x| panic!("{}: {x}", onde.display()));
            assert!(
                sobra.is_empty(),
                "{}: sobrou {}",
                onde.display(),
                sobra.len()
            );
            let nomes: Vec<String> = e.agentes.keys().cloned().collect();
            let com_rota = e.agentes.values().filter(|a| a.rota.is_some()).count();
            let n = EstadoNav::from(e);
            assert!(n.agentes.keys().eq(nomes.iter()));
            assert_eq!(
                n.agentes.values().filter(|a| a.rota.is_some()).count(),
                com_rota
            );
            abertos += 1;
            agentes += nomes.len();
            rotas += com_rota;
        }
        println!("{abertos} abertos, {agentes} personagens, {rotas} andando");
        assert!(abertos > 0);
    }

    /// Uma busca curta, uma de 5.000 nós e o campo novo, numa thread que demora `pausa` a cada mil nós.
    fn voo(pausa: Duration) -> Voo {
        let a = Andamento::novo(100, 3, 1.0 / 60.0);
        let b = a.clone();
        let t = Tarefa::nova(move || {
            b.comecar();
            let _fim = AoSair(b.clone());
            b.contar(500);
            b.caminho(7, Some((vec![Vec3::X], vec![0.1])));
            for _ in 0..5 {
                std::thread::sleep(pausa);
                b.contar(1000);
            }
            b.caminho(8, None);
            b.mapa(Mapa {
                nav: None,
                colunas: 1,
                varredura_ms: 0.0,
                plano_ms: 0.0,
                areas: vec![Aabb::new(Vec3::ZERO, Vec3::ONE)],
            });
        });
        Voo::novo(a, t)
    }

    /// (passo, pedidos, veio o campo) até o fim.
    fn entregas(v: &mut Voo, de: u64) -> Vec<(u64, Vec<u64>, bool)> {
        let mut out = Vec::new();
        for passo in de..200 {
            let e = v.receber(passo);
            if !e.caminhos.is_empty() || e.mapa.is_some() {
                let ks = e.caminhos.iter().map(|c| c.0).collect();
                out.push((passo, ks, e.mapa.is_some()));
            }
            if e.fim {
                return out;
            }
        }
        panic!("não terminou: {out:?}");
    }

    #[test]
    fn entra_no_passo_da_contagem_em_qualquer_maquina() {
        // 1.000 por passo: a curta no terceiro passo, a de 5.500 no sexto
        let certo = vec![(103, vec![7], false), (106, vec![8], true)];
        for pausa in [0, 5, 30] {
            let mut v = voo(Duration::from_millis(pausa));
            assert_eq!(entregas(&mut v, 100), certo, "pausa de {pausa} ms");
        }
    }

    #[test]
    fn save_no_meio_entrega_o_resto_no_mesmo_passo() {
        for corte in 100..107 {
            let mut v = voo(Duration::from_millis(1));
            for passo in 100..corte {
                v.receber(passo);
            }
            // a cópia tirada agora não vê o que o jogo recebe depois
            let copia = v.clone();
            let resto = entregas(&mut v, corte);
            let b = postcard::to_allocvec(&copia.falta()).expect("gravar");
            let c: Chegando = postcard::from_bytes(&b).expect("ler");
            assert_eq!(
                entregas(&mut c.voo(), corte),
                resto,
                "save no passo {corte}"
            );
        }
    }
}
