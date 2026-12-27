//! Superfícies por blocos (líquidos e material solto): só o que mexeu é refeito, fora da thread do
//! quadro.
//!
//! O quadro entrega as posições e segue com a última superfície pronta. A tarefa guarda, por
//! partícula, a posição *desenhada*, que só muda quando a real se afasta mais que [`FOLGA`] ×
//! raio; cada mudança suja os blocos que o núcleo dela alcança. Os blocos usam as mesmas posições
//! e a mesma grade global, então as emendas continuam sem fresta mesmo refazendo um bloco só. O
//! resultado de uma tarefa entra inteiro, de uma vez.

use crate::campo::colunas::{Colunas, GotaDeColuna, Mapa};
use crate::campo::{
    Amostra, ESPALHA, FOLGA_BEIRA, Vistas, campo_do_liquido, campo_do_monte, malha_da_gota,
    onde_mudou,
};
use crate::scene::{Solidos, SurfaceVertex};
use crate::surface::SurfaceParams;
use bytemuck::{Pod, Zeroable};
use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use glam::{IVec3, Vec3};
use rayon::prelude::*;
use sim_core::Aabb;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// Deslocamento (× raio) a partir do qual a partícula refaz os blocos dela.
pub(crate) const FOLGA: f32 = 0.12;

/// Ponto de uma superfície por blocos.
pub(crate) trait Ponto: Copy + Send + Sync + 'static {
    /// Malha de um bloco.
    type Malha: Send + Sync + 'static;
    /// Lado de um bloco, em células da grade.
    const BLOCO: i32;
    /// Quem tem poucas vizinhas sai da superfície e vira grãos na malha.
    const EM_GRAOS: bool = false;
    /// Folga da grade em volta de um bloco, em células.
    const FOLGA_GRADE: usize = FOLGA_BEIRA;

    /// Corre como água: rasa, espalha-se em película.
    fn ralo(&self) -> bool {
        false
    }
    /// Este ponto pode virar grãos (o que gruda, não).
    fn em_graos(&self) -> bool {
        false
    }
    /// 1 = a borda acaba no chão em ângulo; 0 = quase lama, que guarda a beira dela.
    fn firmeza(&self) -> f32 {
        1.0
    }
    /// Identidade estável entre quadros. A lista de entrada vem em ordem crescente dela.
    fn id(&self) -> u32;
    /// Posição, m.
    fn pos(&self) -> Vec3;
    /// Raio, m.
    fn raio(&self) -> f32;
    /// Metade do fio que a gota forma ao correr (zero = redonda).
    fn fio(&self) -> Vec3 {
        Vec3::ZERO
    }
    /// Mudou de aparência ou de tamanho o bastante para refazer os blocos.
    fn mudou(&self, antes: &Self) -> bool;
    /// Bits que entram na chave do conjunto (o que `mudou` olha).
    fn resumo(&self) -> u32;
    /// Como a coluna o vê, se a superfície dele sai por coluna.
    fn de_coluna(&self) -> Option<GotaDeColuna> {
        None
    }
    /// Malha já pronta de um ladrilho de colunas.
    fn malha_plana(_v: Vec<VerticeAgua>, _t: Vec<u32>) -> Option<Arc<Self::Malha>> {
        None
    }
    /// Malha do bloco a partir da superfície e dos pontos que a formam.
    fn malha(
        v: Vec<SurfaceVertex>,
        t: Vec<u32>,
        pontos: &[Self],
        ids: &[u32],
        params: &SurfaceParams,
        graos: &[(u32, u32)],
        beira: &[f32],
        colunas: Option<&Colunas>,
    ) -> Option<Arc<Self::Malha>>;
}

/// Partícula de líquido.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gota {
    /// Identidade estável (índice no `Sim`).
    pub id: u32,
    /// Posição, m.
    pub pos: Vec3,
    /// Raio, m.
    pub raio: f32,
    /// Cor do volume, linear, e absorção (1/m).
    pub tinta: [f32; 4],
    /// 0 = água limpa, 1 = lama (fosca, com a cor do material).
    pub densidade: f32,
    /// Metade do fio que ela forma ao correr.
    pub fio: Vec3,
    /// Água batida, 0..1 (em degraus, para não refazer à toa).
    pub espuma: f32,
}

/// Vértice da superfície.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct VerticeAgua {
    /// Posição, m.
    pub position: [f32; 3],
    /// Normal unitária.
    pub normal: [f32; 3],
    /// Cor do volume e absorção (1/m).
    pub tint: [f32; 4],
    /// 0 = água limpa, 1 = lama.
    pub densidade: f32,
    /// Água batida, 0..1.
    pub espuma: f32,
    /// 1 / espessura da gota ou do fio solto, 1/m (0 = volume, medido pelo fundo). O inverso muda aos poucos
    /// de um vértice solto para um do volume.
    pub finura: f32,
    /// Coluna que ele acompanha (x e z no mundo), a altura dela quando a malha foi feita e quanto a acompanha: a
    /// placa soma o que a coluna subiu desde então.
    pub amarra: [f32; 4],
}

/// Malha de um bloco; a revisão é única no processo.
#[derive(Debug)]
pub(crate) struct MalhaAgua {
    /// Identidade do conteúdo.
    pub revisao: u64,
    /// Vértices.
    pub vertices: Vec<VerticeAgua>,
    /// Índices de triângulos.
    pub indices: Vec<u32>,
    /// Caixa.
    pub limites: Aabb,
}

/// Quanto a altura da placa pode se afastar da malha entre duas montagens, para o descarte por visão, m.
const ONDA: f32 = 0.3;

static PROXIMA: AtomicU64 = AtomicU64::new(1);

impl MalhaAgua {
    /// Malha nova (`None` sem triângulos).
    pub fn nova(vertices: Vec<VerticeAgua>, indices: Vec<u32>) -> Option<Arc<Self>> {
        if indices.is_empty() {
            return None;
        }
        let mut b = Aabb::EMPTY;
        for v in &vertices {
            let p = Vec3::from_array(v.position);
            b.grow(p);
            if v.amarra[3] > 0.0 {
                // sobe e desce com a água até a malha seguinte
                b.grow(p + Vec3::Y * ONDA);
                b.grow(p - Vec3::Y * ONDA);
            }
        }
        Some(Arc::new(Self {
            revisao: PROXIMA.fetch_add(1, Ordering::Relaxed),
            vertices,
            indices,
            limites: b,
        }))
    }
}

/// Medidas da última tarefa terminada.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MedidasAgua {
    /// Blocos refeitos.
    pub refeitos: usize,
    /// Tempo da tarefa (fora da thread do quadro), ms.
    pub ms: f64,
}

/// O que a tarefa leva e devolve.
struct Estado<P: Ponto> {
    params: Option<SurfaceParams>,
    solidos: Solidos,
    /// Os da última montagem, se mudaram.
    solidos_antes: Option<Solidos>,
    /// Pontos na posição desenhada.
    desenhados: Vec<P>,
    /// Vetor reaproveitado na troca dos desenhados.
    folga: Vec<P>,
    blocos: BTreeMap<[i32; 3], Arc<P::Malha>>,
    /// Vetor de entrada, devolvido para reuso.
    entrada: Vec<P>,
    /// Malhas que saíram de cena: a tarefa seguinte as libera, fora da thread do quadro.
    saidas: Vec<Arc<P::Malha>>,
    medidas: MedidasAgua,
    vistas: Vistas,
    colunas: Colunas,
    em_colunas: bool,
    olho: Vec3,
    sessao: u64,
}

impl<P: Ponto> Default for Estado<P> {
    fn default() -> Self {
        Self {
            params: None,
            solidos: Solidos::default(),
            solidos_antes: None,
            desenhados: Vec::new(),
            folga: Vec::new(),
            blocos: BTreeMap::new(),
            entrada: Vec::new(),
            saidas: Vec::new(),
            vistas: Vistas::default(),
            colunas: Colunas::default(),
            em_colunas: false,
            olho: Vec3::ZERO,
            sessao: 0,
            medidas: MedidasAgua::default(),
        }
    }
}

/// Recebe cada malha nova ainda na tarefa (envio à GPU fora da thread do quadro).
pub(crate) type AoMontar<M> = Arc<dyn Fn(&Arc<M>) + Send + Sync>;

/// Superfície mantida entre quadros.
pub(crate) struct Blocos<P: Ponto> {
    ao_montar: Option<AoMontar<P::Malha>>,
    /// `None` com a tarefa em voo.
    estado: Option<Box<Estado<P>>>,
    em_voo: Option<Receiver<Box<Estado<P>>>>,
    /// Última superfície pronta e os pontos dela.
    prontos: Vec<Arc<P::Malha>>,
    presentes: Vec<P>,
    chave: u64,
    medidas: MedidasAgua,
    /// A superfície sai por coluna onde der, para a placa refazer as alturas.
    em_colunas: bool,
    /// De onde se olha: longe daí a placa não refaz.
    olho: Vec3,
    mapa: Option<Arc<Mapa>>,
    /// Estado do mundo de que vêm os pontos, e o de que a superfície pronta foi feita.
    sessao: u64,
    sessao_pronta: u64,
}

impl<P: Ponto> Default for Blocos<P> {
    fn default() -> Self {
        Self {
            ao_montar: None,
            estado: None,
            em_voo: None,
            prontos: Vec::new(),
            presentes: Vec::new(),
            chave: 0,
            medidas: MedidasAgua::default(),
            em_colunas: false,
            olho: Vec3::ZERO,
            mapa: None,
            sessao: 0,
            sessao_pronta: 0,
        }
    }
}

/// Superfície dos líquidos.
pub(crate) type AguaBlocos = Blocos<Gota>;

fn chave_de<P: Ponto>(pontos: &[P], p: &SurfaceParams, solidos: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u32| h = (h ^ u64::from(v)).wrapping_mul(0x0100_0000_01b3);
    mix(solidos as u32);
    mix(pontos.len() as u32);
    mix(p.cell_size.to_bits());
    mix(p.kernel_radius.to_bits());
    for g in pontos {
        let q = g.pos();
        mix(q.x.to_bits());
        mix(q.y.to_bits());
        mix(q.z.to_bits());
        mix(g.resumo());
    }
    h
}

impl<P: Ponto> Blocos<P> {
    pub(crate) fn com_envio(f: AoMontar<P::Malha>) -> Self {
        Self {
            ao_montar: Some(f),
            ..Self::default()
        }
    }

    /// Liga ou desliga as colunas; a superfície seguinte sai toda refeita.
    pub(crate) fn em_colunas(&mut self, sim: bool) {
        if self.em_colunas != sim {
            self.em_colunas = sim;
            self.chave = 0;
        }
    }

    pub(crate) fn olhar_de(&mut self, olho: Vec3) {
        self.olho = olho;
    }

    /// Diz de que estado do mundo são os pontos ([`crate::RenderScene::sessao`]).
    pub(crate) fn na_sessao(&mut self, sessao: u64) {
        self.sessao = sessao;
    }

    /// O que a placa usa para refazer as alturas da superfície pronta. Depois de um salto do mundo não há, até chegar
    /// a superfície feita dos pontos de agora: as gotas novas sobre a máscara velha deixariam buracos.
    pub(crate) fn mapa(&self) -> Option<&Arc<Mapa>> {
        (self.mapa.as_ref()).filter(|_| self.sessao_pronta == self.sessao)
    }

    /// A primeira superfície ainda não chegou.
    pub(crate) fn por_chegar(&self) -> bool {
        self.em_voo.is_some() && self.prontos.is_empty()
    }

    /// Blocos a desenhar.
    pub(crate) fn blocos(&self) -> &[Arc<P::Malha>] {
        &self.prontos
    }

    /// Pontos que a superfície pronta representa.
    pub(crate) fn presentes(&self) -> &[P] {
        &self.presentes
    }

    /// Medidas da última tarefa terminada.
    pub(crate) fn medidas(&self) -> MedidasAgua {
        self.medidas
    }

    fn receber(&mut self, mut e: Box<Estado<P>>) {
        std::mem::swap(&mut self.prontos, &mut e.saidas);
        self.prontos.clear();
        self.prontos.extend(e.blocos.values().cloned());
        self.presentes.clear();
        self.presentes.extend_from_slice(&e.desenhados);
        self.medidas = e.medidas;
        // junto com as malhas: a divisa entre as duas superfícies é a mesma nas duas
        self.mapa = e.colunas.mapa().cloned();
        self.sessao_pronta = e.sessao;
        self.estado = Some(e);
        self.em_voo = None;
    }

    /// Entrega os pontos do quadro. Com `esperar` (prints), a superfície sai pronta desta chamada;
    /// sem, a tarefa roda à parte e a superfície anterior continua valendo até ela terminar.
    /// Devolve `true` se a superfície mudou.
    pub(crate) fn atualizar(
        &mut self,
        pontos: &[P],
        params: &SurfaceParams,
        solidos: &Solidos,
        esperar: bool,
    ) -> bool {
        let mut mudou = false;
        if let Some(rx) = &self.em_voo {
            let r = if esperar {
                rx.recv().map_err(|_| TryRecvError::Disconnected)
            } else {
                rx.try_recv()
            };
            match r {
                Ok(e) => {
                    self.receber(e);
                    mudou = true;
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => {
                    // a tarefa morreu: recomeça do zero
                    tracing::error!("a reconstrução da superfície falhou; refazendo tudo");
                    self.em_voo = None;
                    self.estado = None;
                    self.chave = 0;
                }
            }
        }
        let chave = chave_de(pontos, params, solidos.revisao);
        // no mesmo lugar depois de um salto: a tarefa roda só para dizer que a superfície vale
        let saltou = self
            .estado
            .as_ref()
            .is_some_and(|e| e.sessao != self.sessao);
        if self.chave == chave && !saltou {
            return mudou;
        }
        self.chave = chave;
        let mut e = self.estado.take().unwrap_or_default();
        e.entrada.clear();
        e.entrada.extend_from_slice(pontos);
        e.olho = self.olho;
        e.sessao = self.sessao;
        if e.em_colunas != self.em_colunas {
            e.em_colunas = self.em_colunas;
            e.params = None;
        }
        let params = *params;
        if e.solidos.revisao != solidos.revisao {
            // o chão ou uma parede mudou: o que encosta no que mudou é refeito
            let velhos = std::mem::replace(&mut e.solidos, solidos.clone());
            e.solidos_antes.get_or_insert(velhos);
        }
        let ao_montar = self.ao_montar.clone();
        if esperar {
            refazer(&mut e, &params, ao_montar.as_ref());
            self.receber(e);
            return true;
        }
        let (tx, rx) = unbounded();
        self.em_voo = Some(rx);
        crate::tarefas::montar(move || {
            refazer(&mut e, &params, ao_montar.as_ref());
            // quem pediu pode ter sido descartado
            let _ = tx.send(e);
        });
        mudou
    }
}

/// Blocos que o núcleo de um ponto alcança.
fn alcance<P: Ponto>(g: &P, h: f32, cell: f32) -> impl Iterator<Item = [i32; 3]> {
    let lado = cell * P::BLOCO as f32;
    let p = g.pos();
    let folga = Vec3::splat(h + cell * (P::FOLGA_GRADE as f32 + 1.0)) + g.fio().abs();
    let a: IVec3 = ((p - folga) / lado).floor().as_ivec3();
    let b: IVec3 = ((p + folga) / lado).floor().as_ivec3();
    (a.z..=b.z)
        .flat_map(move |z| (a.y..=b.y).flat_map(move |y| (a.x..=b.x).map(move |x| [x, y, z])))
}

fn refazer<P: Ponto>(
    e: &mut Estado<P>,
    params: &SurfaceParams,
    ao_montar: Option<&AoMontar<P::Malha>>,
) {
    let t0 = Instant::now();
    e.saidas.clear();
    let (h, cell) = (params.kernel_radius.max(1e-4), params.cell_size.max(1e-4));
    let mudou = e
        .solidos_antes
        .take()
        .map_or(Some(Vec::new()), |a| onde_mudou(&a.lista, &e.solidos.lista));
    if e.params != Some(*params) || mudou.is_none() {
        e.params = Some(*params);
        e.desenhados.clear();
        e.blocos.clear();
        e.vistas.esquecer();
        e.colunas.esquecer();
    }
    e.vistas.de_sempre = !e.em_colunas;
    e.vistas.virar();
    let mut sujos: BTreeSet<[i32; 3]> = BTreeSet::new();
    // por onde andaram gotas, quando a superfície sai por coluna
    let mut mexeu: Vec<Vec3> = Vec::new();
    let em_colunas = e.em_colunas;
    let mut sujar = |g: &P| {
        if em_colunas {
            mexeu.push(g.pos());
        } else {
            sujos.extend(alcance::<P>(g, h, cell));
        }
    };
    // as duas listas estão em ordem de identidade: anda nas duas juntas. Quem morre ou nasce suja
    // só os blocos dele, sem deslocar os outros
    let velhos = std::mem::take(&mut e.desenhados);
    let mut v = velhos.iter().peekable();
    let mut novos = std::mem::take(&mut e.folga);
    novos.clear();
    for g in &e.entrada {
        while let Some(d) = v.next_if(|d| d.id() < g.id()) {
            sujar(d);
        }
        match v.next_if(|d| d.id() == g.id()) {
            Some(d) => {
                let lim = FOLGA * g.raio();
                if d.pos().distance_squared(g.pos()) > lim * lim || g.mudou(d) {
                    sujar(d);
                    sujar(g);
                    novos.push(*g);
                } else {
                    novos.push(*d);
                }
            }
            None => {
                sujar(g);
                novos.push(*g);
            }
        }
    }
    for d in v {
        sujar(d);
    }
    e.desenhados = novos;
    e.folga = velhos;
    if let Some(caixas) = mudou.filter(|c| !c.is_empty()) {
        e.vistas.esquecer_em(&caixas, cell);
        let lado = cell * P::BLOCO as f32;
        let maior = e.desenhados.iter().map(P::raio).fold(0.0, f32::max);
        let folga = Vec3::splat(h + cell * (P::FOLGA_GRADE as f32 + 1.0) + ESPALHA * maior);
        e.colunas
            .esquecer_em(&caixas, cell, ESPALHA * maior + 2.0 * cell);
        let toca = |b: &[i32; 3]| {
            let a = IVec3::from_array(*b).as_vec3() * lado - folga;
            let z = a + Vec3::splat(lado) + 2.0 * folga;
            caixas
                .iter()
                .any(|c| a.cmple(c.max).all() && z.cmpge(c.min).all())
        };
        sujos.extend(e.blocos.keys().filter(|b| toca(b)));
        for d in &e.desenhados {
            sujos.extend(alcance::<P>(d, h, cell).filter(toca));
        }
    }
    let por_coluna = e.em_colunas;
    let mut planas = Vec::new();
    if por_coluna && !(sujos.is_empty() && mexeu.is_empty()) {
        let gotas: Vec<GotaDeColuna> = e.desenhados.iter().filter_map(P::de_coluna).collect();
        let antes: BTreeMap<(i32, i32), u64> = e.colunas.com_campo().collect();
        planas = e.colunas.montar(&gotas, params, &e.solidos.lista, e.olho);
        let colunas = &e.colunas;
        // refaz o ladrilho com outra máscara, e aquele em que alguma gota andou ao alcance da parte 3D
        let mut refaz: BTreeSet<(i32, i32)> = (sujos.iter().map(|b| (b[0], b[2])))
            .chain(
                (colunas.com_campo())
                    .filter(|(b, m)| antes.get(b) != Some(m))
                    .map(|(b, _)| b),
            )
            .filter(|(x, z)| colunas.tem_campo(*x, *z))
            .collect();
        let maior = e.desenhados.iter().map(P::raio).fold(0.0, f32::max);
        let perto = h.max(ESPALHA * maior) / cell + 4.0;
        refaz.extend(colunas.ao_alcance(&mexeu, perto, cell));
        sujos.clear();
        sujos.extend((e.blocos.keys()).filter(|b| b[1] > PINGOS && refaz.contains(&(b[0], b[2]))));
        for d in &e.desenhados {
            sujos.extend(alcance::<P>(d, h, cell).filter(|b| refaz.contains(&(b[0], b[2]))));
        }
        e.blocos.retain(|b, _| match b[1] {
            PINGOS => false,
            PLANA => colunas.tem_ladrilho(b[0], b[2]),
            _ => colunas.tem_campo(b[0], b[2]),
        });
    }
    let mut listas: BTreeMap<[i32; 3], Vec<u32>> = sujos.iter().map(|b| (*b, Vec::new())).collect();
    if !listas.is_empty() {
        let pingos: &[u32] = if por_coluna { e.colunas.pingos() } else { &[] };
        for (k, d) in e.desenhados.iter().enumerate() {
            if pingos.binary_search(&(k as u32)).is_ok() {
                continue;
            }
            for b in alcance::<P>(d, h, cell) {
                if let Some(l) = listas.get_mut(&b) {
                    l.push(k as u32);
                }
            }
        }
    }
    let (desenhados, solidos, vistas) = (&e.desenhados, &e.solidos, &e.vistas);
    let colunas = por_coluna.then_some(&e.colunas);
    let planas: Vec<([i32; 3], Option<Arc<P::Malha>>)> = planas
        .into_par_iter()
        .map(|((x, z), v, t)| ([x, PLANA, z], P::malha_plana(v, t)))
        .collect();
    let pingos = if por_coluna {
        malhas_dos_pingos(desenhados, e.colunas.pingos(), params)
    } else {
        Vec::new()
    };
    let feitos: Vec<([i32; 3], Option<Arc<P::Malha>>)> =
        agrupar::<P>(&listas, desenhados, h, cell, por_coluna)
            .into_par_iter()
            .flat_map(|blocos| {
                malhas_do_grupo(
                    &blocos, &listas, desenhados, params, solidos, vistas, colunas,
                )
            })
            .chain(planas)
            .chain(pingos)
            .collect();
    if let Some(f) = ao_montar {
        feitos
            .par_iter()
            .filter_map(|(_, m)| m.as_ref())
            .for_each(|m| f(m));
    }
    e.medidas.refeitos = feitos.len();
    for (b, m) in feitos {
        match m {
            Some(m) => {
                e.blocos.insert(b, m);
            }
            None => {
                e.blocos.remove(&b);
            }
        }
    }
    e.medidas.ms = t0.elapsed().as_secs_f64() * 1000.0;
}

/// Blocos sujos de um mesmo campo, em índices.
type Grupo = Vec<[i32; 3]>;

/// Altura de bloco reservada às malhas por coluna.
const PLANA: i32 = i32::MIN;

/// E às gotas que caem longe das outras.
const PINGOS: i32 = PLANA + 1;

/// As gotas isoladas no ar, juntas por ladrilho.
fn malhas_dos_pingos<P: Ponto>(
    pontos: &[P],
    ids: &[u32],
    params: &SurfaceParams,
) -> Vec<([i32; 3], Option<Arc<P::Malha>>)> {
    let lado = params.cell_size.max(1e-4) * P::BLOCO as f32;
    let mut por_ladrilho: BTreeMap<[i32; 3], Vec<u32>> = BTreeMap::new();
    for i in ids {
        let p = pontos[*i as usize].pos() / lado;
        let k = [p.x.floor() as i32, PINGOS, p.z.floor() as i32];
        por_ladrilho.entry(k).or_default().push(*i);
    }
    por_ladrilho
        .into_par_iter()
        .map(|(k, ids)| {
            let (mut v, mut t) = (Vec::new(), Vec::new());
            for i in &ids {
                let g = &pontos[*i as usize];
                let a = Amostra {
                    p: g.pos(),
                    r: g.raio(),
                    fio: g.fio(),
                    seca: false,
                    rala: g.ralo(),
                };
                let (w, u) = malha_da_gota(&a, params);
                let n = v.len() as u32;
                v.extend(w);
                t.extend(u.into_iter().map(|i| i + n));
            }
            (k, P::malha(v, t, pontos, &ids, params, &[], &[], None))
        })
        .collect()
}

/// Maior campo montado de uma vez, em pontos.
const CAMPO_UNIDO: f32 = 300_000.0;

/// Junta blocos vizinhos num campo só: a folga em volta de cada um é maior que ele, e uma poça que cruza a
/// divisa de oito blocos seria calculada oito vezes. Se tudo não cabe, vai em cubos de dois blocos.
fn agrupar<P: Ponto>(
    listas: &BTreeMap<[i32; 3], Vec<u32>>,
    pontos: &[P],
    h: f32,
    cell: f32,
    por_coluna: bool,
) -> Vec<Grupo> {
    let cheios = || listas.iter().filter(|(_, ids)| !ids.is_empty());
    let (mut a, mut b) = (IVec3::MAX, IVec3::MIN);
    let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    for (k, ids) in cheios() {
        let k = IVec3::from_array(*k);
        (a, b) = (a.min(k), b.max(k + 1));
        for i in ids {
            let g = &pontos[*i as usize];
            min = min.min(g.pos() - g.fio().abs());
            max = max.max(g.pos() + g.fio().abs());
        }
    }
    let folga = P::FOLGA_GRADE as f32;
    let sobra = Vec3::splat(h + folga * cell);
    let lado = cell * P::BLOCO as f32;
    let tudo = ((max + sobra).min(b.as_vec3() * lado) - (min - sobra).max(a.as_vec3() * lado))
        / cell
        + 2.0 * folga;
    // bloco vazio também sai da lista, sem malha
    let vazios = || {
        listas
            .iter()
            .filter(|(_, ids)| ids.is_empty())
            .map(|(k, _)| vec![*k])
    };
    if !por_coluna && tudo.max(Vec3::ZERO).element_product() <= CAMPO_UNIDO {
        return vazios()
            .chain([cheios().map(|(k, _)| *k).collect()])
            .collect();
    }
    let mut grupos: BTreeMap<[i32; 3], Grupo> = BTreeMap::new();
    for (k, _) in cheios() {
        let par = if P::BLOCO > 32 { 1 } else { 2 };
        let mut g = k.map(|x| x.div_euclid(par));
        if por_coluna {
            // a parte 3D é rasa: um andar só, sem repetir a folga em cada um
            g[1] = 0;
        }
        grupos.entry(g).or_default().push(*k);
    }
    vazios().chain(grupos.into_values()).collect()
}

fn malhas_do_grupo<P: Ponto>(
    blocos: &[[i32; 3]],
    listas: &BTreeMap<[i32; 3], Vec<u32>>,
    pontos: &[P],
    params: &SurfaceParams,
    solidos: &Solidos,
    vistas: &Vistas,
    colunas: Option<&Colunas>,
) -> Vec<([i32; 3], Option<Arc<P::Malha>>)> {
    let mut ids: Vec<u32> = blocos
        .iter()
        .flat_map(|b| listas[b].iter().copied())
        .collect();
    if blocos.len() > 1 {
        ids.sort_unstable();
        ids.dedup();
    }
    if ids.is_empty() {
        return blocos.iter().map(|b| (*b, None)).collect();
    }
    // (ponto, grãos dele): as isoladas viram só grãos; as da beira soltam alguns em volta
    let vizinhas = if P::EM_GRAOS {
        contar_vizinhas(&ids, pontos)
    } else {
        Vec::new()
    };
    let na_superficie = |k: usize| {
        vizinhas.get(k).is_none_or(|n| *n >= ISOLADA) || !pontos[ids[k] as usize].em_graos()
    };
    let amostras: Vec<Amostra> = ids
        .iter()
        .enumerate()
        .filter(|(k, _)| na_superficie(*k))
        .map(|(_, i)| i)
        .map(|&i| {
            let g = &pontos[i as usize];
            Amostra {
                p: g.pos(),
                r: g.raio(),
                fio: g.fio(),
                seca: g.em_graos(),
                rala: g.ralo(),
            }
        })
        .collect();
    // limites no meio da célula: blocos vizinhos arredondam para o mesmo índice
    let canto = |b: IVec3| {
        (b * P::BLOCO).as_vec3() * params.cell_size + Vec3::splat(params.cell_size * 0.5)
    };
    let (de, ate) = blocos
        .iter()
        .map(|b| IVec3::from_array(*b))
        .fold((IVec3::MAX, IVec3::MIN), |(a, z), b| {
            (a.min(b), z.max(b + 1))
        });
    let campo = {
        let (mut de, mut ate) = (canto(de), canto(ate));
        let mut amostras = amostras;
        if let Some(c) = colunas {
            // só a parte do bloco que o campo cobre
            let b = blocos.iter().filter_map(|b| c.caixa(b[0], b[2])).fold(
                [i32::MAX, i32::MAX, i32::MIN, i32::MIN],
                |a, b| {
                    [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ]
                },
            );
            let p = |x: i32| (x as f32 + 0.5) * params.cell_size;
            (de.x, de.z) = (de.x.max(p(b[0])), de.z.max(p(b[1])));
            (ate.x, ate.z) = (ate.x.min(p(b[2])), ate.z.min(p(b[3])));
            let maior = amostras.iter().map(|a| a.r).fold(0.0, f32::max);
            let l = (params.kernel_radius + (P::FOLGA_GRADE as f32 + 1.0) * params.cell_size)
                .max(ESPALHA * maior);
            amostras.retain(|a| {
                a.p.x > de.x - l && a.p.x < ate.x + l && a.p.z > de.z - l && a.p.z < ate.z + l
            });
        }
        if P::EM_GRAOS {
            let firmeza: Vec<f32> = (ids.iter().enumerate())
                .filter(|(k, _)| na_superficie(*k))
                .map(|(_, i)| pontos[*i as usize].firmeza())
                .collect();
            campo_do_monte(&amostras, &firmeza, params, de, ate, &solidos.lista)
        } else {
            campo_do_liquido(&amostras, params, de, ate, &solidos.lista, vistas, colunas)
        }
    };
    blocos
        .par_iter()
        .map(|b| {
            let k = IVec3::from_array(*b);
            let (v, t) = campo.as_ref().map_or_else(Default::default, |c| {
                c.malha(
                    (k * P::BLOCO).to_array(),
                    ((k + 1) * P::BLOCO).to_array(),
                    params,
                )
            });
            let (min, max) = (canto(k), canto(k + 1));
            let graos: Vec<(u32, u32)> = vizinhas
                .iter()
                .zip(&ids)
                .filter(|(n, i)| {
                    let g = &pontos[**i as usize];
                    let p = g.pos();
                    g.em_graos() && **n < BEIRA && p.cmpge(min).all() && p.cmplt(max).all()
                })
                .map(|(n, i)| (*i, if *n < ISOLADA { 14 } else { 5 }))
                .collect();
            let nada = t.is_empty() && graos.is_empty();
            // só o que tem grão troca de cor na borda
            let beira: Vec<f32> =
                (campo.as_ref().filter(|_| P::EM_GRAOS)).map_or_else(Vec::new, |c| {
                    v.iter()
                        .map(|x| c.beira_em(Vec3::from_array(x.position)))
                        .collect()
                });
            let m = (!nada)
                .then(|| P::malha(v, t, pontos, &listas[b], params, &graos, &beira, colunas));
            (*b, m.flatten())
        })
        .collect()
}

/// Com menos vizinhas que isto, a partícula de areia não faz monte.
const ISOLADA: u32 = 5;

/// Com menos que isto, está na beira do monte.
const BEIRA: u32 = 9;

/// Vizinhas de cada ponto a até 2,8 raios.
fn contar_vizinhas<P: Ponto>(ids: &[u32], pontos: &[P]) -> Vec<u32> {
    let lado = ids
        .iter()
        .map(|i| pontos[*i as usize].raio())
        .fold(1e-4, f32::max)
        * 2.8;
    let celula = |p: Vec3| (p / lado).floor().as_ivec3();
    let mut grade: HashMap<IVec3, Vec<Vec3>> = HashMap::new();
    for i in ids {
        let p = pontos[*i as usize].pos();
        grade.entry(celula(p)).or_default().push(p);
    }
    ids.iter()
        .map(|i| {
            let p = pontos[*i as usize].pos();
            let c = celula(p);
            let mut n = 0;
            for k in 0..27 {
                let d = IVec3::new(k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1);
                n += grade.get(&(c + d)).map_or(0, |l| {
                    l.iter()
                        .filter(|q| q.distance_squared(p) < lado * lado)
                        .count()
                });
            }
            // ela mesma não conta
            n as u32 - 1
        })
        .collect()
}

impl Ponto for Gota {
    type Malha = MalhaAgua;
    const BLOCO: i32 = 24;

    fn de_coluna(&self) -> Option<GotaDeColuna> {
        Some(GotaDeColuna {
            p: self.pos,
            r: self.raio,
            rala: self.ralo(),
            tinta: self.tinta,
            densidade: self.densidade,
            espuma: self.espuma,
        })
    }

    fn malha_plana(v: Vec<VerticeAgua>, t: Vec<u32>) -> Option<Arc<MalhaAgua>> {
        MalhaAgua::nova(v, t)
    }

    fn ralo(&self) -> bool {
        self.densidade < 0.5
    }

    fn id(&self) -> u32 {
        self.id
    }

    fn pos(&self) -> Vec3 {
        self.pos
    }

    fn raio(&self) -> f32 {
        self.raio
    }

    fn fio(&self) -> Vec3 {
        self.fio
    }

    fn mudou(&self, d: &Self) -> bool {
        d.raio != self.raio
            || d.fio.distance_squared(self.fio) > (0.3 * self.raio).powi(2)
            || (d.densidade - self.densidade).abs() > 0.05
            || d.espuma != self.espuma
            || (d.tinta[3] - self.tinta[3]).abs() > 0.05 * d.tinta[3].abs().max(0.1)
            || (0..3).any(|i| (d.tinta[i] - self.tinta[i]).abs() > 0.02)
    }

    fn resumo(&self) -> u32 {
        let t = self.tinta;
        t[3].to_bits()
            ^ self.densidade.to_bits().rotate_left(7)
            ^ self.espuma.to_bits().rotate_left(11)
            ^ self.fio.y.to_bits().rotate_left(3)
            ^ self.fio.x.to_bits().rotate_left(23)
            ^ self.fio.z.to_bits().rotate_left(27)
            ^ t[0].to_bits().rotate_left(13)
            ^ t[1].to_bits().rotate_left(19)
    }

    fn malha(
        v: Vec<SurfaceVertex>,
        t: Vec<u32>,
        gotas: &[Self],
        ids: &[u32],
        params: &SurfaceParams,
        _graos: &[(u32, u32)],
        _beira: &[f32],
        colunas: Option<&Colunas>,
    ) -> Option<Arc<MalhaAgua>> {
        let primeira = gotas[ids[0] as usize];
        let iguais = primeira.espuma == 0.0
            && primeira.fio == Vec3::ZERO
            && ids.iter().all(|&i| {
                let g = &gotas[i as usize];
                g.tinta == primeira.tinta
                    && g.densidade == primeira.densidade
                    && g.espuma == primeira.espuma
                    && g.fio == Vec3::ZERO
            });
        let mut vertices: Vec<VerticeAgua> = if iguais {
            v.iter()
                .map(|v| vertice(v, primeira.tinta, primeira.densidade, primeira.espuma, 0.0))
                .collect()
        } else {
            tingir(&v, ids, gotas, params.kernel_radius)
        };
        if let Some(c) = colunas {
            c.amarrar(&mut vertices, params.cell_size.max(1e-4));
        }
        MalhaAgua::nova(vertices, t)
    }
}

fn vertice(
    v: &SurfaceVertex,
    tint: [f32; 4],
    densidade: f32,
    espuma: f32,
    finura: f32,
) -> VerticeAgua {
    VerticeAgua {
        position: v.position,
        normal: v.normal,
        tint,
        densidade,
        espuma,
        finura,
        amarra: [0.0; 4],
    }
}

/// Até onde outra gota conta como junta de um ponto da superfície, em raios dela.
const VIZINHA: f32 = 4.2;

/// Cor e densidade de cada vértice pela média das gotas em volta: água e lama se misturam aos
/// poucos na mesma superfície.
fn tingir(v: &[SurfaceVertex], ids: &[u32], gotas: &[Gota], h: f32) -> Vec<VerticeAgua> {
    let maior = ids
        .iter()
        .map(|i| gotas[*i as usize].raio)
        .fold(0.0, f32::max);
    let lado = h.max(VIZINHA * maior).max(ESPALHA * maior);
    let chave = |p: Vec3| (p / lado).floor().as_ivec3();
    if v.is_empty() {
        return Vec::new();
    }
    // grade direta: são 27 consultas por vértice
    let (mut a, mut b) = (IVec3::MAX, IVec3::MIN);
    for v in v {
        let k = chave(Vec3::from_array(v.position));
        (a, b) = (a.min(k - 1), b.max(k + 2));
    }
    let n = (b - a).max(IVec3::ZERO);
    let em = |k: IVec3| {
        let k = k - a;
        (k.cmpge(IVec3::ZERO).all() && k.cmplt(n).all())
            .then(|| ((k.z * n.y + k.y) * n.x + k.x) as usize)
    };
    let mut grade: Vec<Vec<u32>> = vec![Vec::new(); n.element_product().max(0) as usize];
    for &i in ids {
        if let Some(k) = em(chave(gotas[i as usize].pos)) {
            grade[k].push(i);
        }
    }
    v.iter()
        .map(|v| {
            let p = Vec3::from_array(v.position);
            let c = chave(p);
            let mut soma = glam::Vec4::ZERO;
            let (mut dens, mut esp, mut peso, mut raio) = (0.0, 0.0, 0.0, 0.0);
            let mut juntas = 0f32;
            // a película passa do alcance do núcleo: lá vale a gota mais perto
            let mut perto = (f32::MAX, ids[0]);
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let Some(l) = em(c + IVec3::new(dx, dy, dz)).map(|k| &grade[k]) else {
                            continue;
                        };
                        for &i in l {
                            let g = &gotas[i as usize];
                            let d2 = g.pos.distance_squared(p);
                            if d2 < perto.0 {
                                perto = (d2, i);
                            }
                            juntas +=
                                ((VIZINHA * g.raio - d2.sqrt()) / (0.5 * g.raio)).clamp(0.0, 1.0);
                            let s = 1.0 - d2 / (h * h);
                            if s > 0.0 {
                                let w = s * s * s;
                                soma += glam::Vec4::from_array(g.tinta) * w;
                                dens += g.densidade * w;
                                esp += g.espuma * w;
                                raio += g.raio * w;
                                peso += w;
                            }
                        }
                    }
                }
            }
            // gota que cai sozinha é transparente; branca é a água batida, com muitas juntas
            let junto = ((peso - 1.0) * 0.5).clamp(0.0, 1.0);
            // uma gota sozinha ou um fio tem poucas em volta; um volume, mesmo raso, tem mais de 9, em
            // qualquer qualidade. Sem isso a gota contra o céu teria a cor de metros de água
            let solta = ((9.0 - juntas) / 3.0).clamp(0.0, 1.0);
            if peso > 0.0 {
                let finura = solta * peso / (2.0 * raio).max(1e-6);
                vertice(
                    v,
                    (soma / peso).to_array(),
                    dens / peso,
                    esp / peso * junto,
                    finura,
                )
            } else {
                let g = &gotas[perto.1 as usize];
                vertice(v, g.tinta, g.densidade, 0.0, 0.5 / g.raio)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: f32 = 0.05;

    fn params() -> SurfaceParams {
        SurfaceParams {
            cell_size: R * 0.9,
            kernel_radius: R * 3.6,
            iso: 0.5,
            max_grid_points: 24_000_000,
        }
    }

    fn poca() -> Vec<Gota> {
        let mut v = Vec::new();
        for z in 0..60 {
            for y in 0..4 {
                for x in 0..60 {
                    v.push(Gota {
                        id: v.len() as u32,
                        pos: Vec3::new(x as f32, y as f32, z as f32) * (2.0 * R),
                        raio: R,
                        tinta: [0.02, 0.11, 0.13, 1.6],
                        densidade: 0.0,
                        fio: Vec3::ZERO,
                        espuma: 0.0,
                    });
                }
            }
        }
        v
    }

    /// Fração das arestas sem par. As posições das emendas podem diferir no último bit entre
    /// blocos, então a comparação é por décimo de milímetro.
    fn arestas_abertas(a: &AguaBlocos) -> f32 {
        let mut n: HashMap<([i32; 3], [i32; 3]), i32> = HashMap::new();
        for b in a.blocos() {
            let p = |i: u32| {
                b.vertices[i as usize]
                    .position
                    .map(|x| (x * 1e4).round() as i32)
            };
            for t in b.indices.as_chunks::<3>().0 {
                for k in 0..3 {
                    let (x, y) = (p(t[k]), p(t[(k + 1) % 3]));
                    if x != y {
                        *n.entry((x, y)).or_default() += 1;
                        *n.entry((y, x)).or_default() -= 1;
                    }
                }
            }
        }
        n.values().filter(|&&c| c != 0).count() as f32 / n.len().max(1) as f32
    }

    /// Chão plano em y = 0.
    fn piso_plano() -> Solidos {
        use sim_core::{Collider, Heightfield, MaterialId, StaticCollider};
        Solidos {
            lista: Arc::new(vec![StaticCollider {
                shape: Collider::Heightfield(Heightfield {
                    origin: Vec3::new(-20.0, 0.0, -20.0),
                    cell: 1.0,
                    nx: 41,
                    nz: 41,
                    heights: vec![0.0; 41 * 41],
                }),
                material: MaterialId::default(),
            }]),
            revisao: 1,
        }
    }

    /// `x` × `y` × `z` gotas encostadas, a partir da origem, em cima do chão.
    fn tanque(x: i32, y: i32, z: i32) -> Vec<Gota> {
        (0..x * y * z)
            .map(|i| {
                let p = Vec3::new((i % x) as f32, (i / x % y) as f32, (i / x / y) as f32);
                gota(i as u32, p * 2.0 * R + Vec3::splat(R))
            })
            .collect()
    }

    /// Lago com gotas caindo no meio: toda borda da superfície por colunas tem par na malha 3D, e os dois lados
    /// seguem a mesma coluna por inteiro. Assim a emenda não abre com a placa andando.
    #[test]
    fn emenda_das_colunas_fecha_e_anda_junto() {
        let mut g = tanque(60, 8, 60);
        for k in 0..12 {
            let p = Vec3::new(3.0 + 0.13 * k as f32, 1.2 + 0.07 * k as f32, 3.0);
            g.push(gota(g.len() as u32, p));
        }
        let mut a = AguaBlocos::default();
        a.em_colunas(true);
        a.atualizar(&g, &params(), &piso_plano(), true);
        assert!(a.mapa().is_some());
        let blocos = &a.estado.as_ref().expect("parada").blocos;
        let chave = |v: &VerticeAgua| v.position.map(|x| (x * 1e4).round() as i32);
        type Aresta = ([i32; 3], [i32; 3]);
        let mut soltas: HashMap<Aresta, i32> = HashMap::new();
        let mut do_campo: BTreeSet<Aresta> = BTreeSet::new();
        let mut amarras: HashMap<[i32; 3], [f32; 4]> = HashMap::new();
        for (b, m) in blocos {
            for t in m.indices.as_chunks::<3>().0 {
                for k in 0..3 {
                    let v = [t[k], t[(k + 1) % 3]].map(|i| &m.vertices[i as usize]);
                    let (x, y) = (chave(v[0]), chave(v[1]));
                    if b[1] == PLANA {
                        *soltas.entry((x, y)).or_default() += 1;
                        *soltas.entry((y, x)).or_default() -= 1;
                        amarras.insert(x, v[0].amarra);
                    } else {
                        do_campo.insert((x, y));
                    }
                }
            }
        }
        // as duas pontas de cada aresta estão na malha 3D. Ela pode ter mais um vértice no meio, onde a superfície
        // cruza um nível da grade: aí ele tem de cair na reta entre as duas (a altura guardada na amarra)
        let no_campo: BTreeSet<[i32; 3]> = do_campo.iter().map(|(x, _)| *x).collect();
        // em volta do lago a película acaba no chão: ali não há outro lado
        let dentro = |p: &[i32; 3]| [p[0], p[2]].iter().all(|x| (5_000..55_000).contains(x));
        let borda: Vec<_> = (soltas.iter())
            .filter(|((x, y), n)| **n > 0 && dentro(x) && dentro(y))
            .map(|(e, _)| *e)
            .collect();
        let abertas = (borda.iter())
            .filter(|(x, y)| !no_campo.contains(x) || !no_campo.contains(y))
            .count();
        let fora_da_reta = (blocos.iter())
            .filter(|(b, _)| b[1] != PLANA)
            .flat_map(|(_, m)| &m.vertices)
            .filter(|v| v.amarra[3] == 1.0)
            .map(|v| (v.position[1] - v.amarra[2]).abs())
            .fold(0.0, f32::max);
        println!(
            "{} arestas na emenda, {abertas} sem ponta na malha 3D, meio a {:.4} mm da reta",
            borda.len(),
            fora_da_reta * 1000.0
        );
        assert!(borda.len() > 100);
        assert_eq!(abertas, 0);
        assert!(fora_da_reta < 1e-4, "{fora_da_reta} m");
        let mut iguais = 0;
        for (_, m) in blocos.iter().filter(|(b, _)| b[1] != PLANA) {
            for v in &m.vertices {
                if let Some(p) = amarras.get(&chave(v)) {
                    assert_eq!(v.amarra[3], 1.0, "a borda não segue a coluna: {v:?}");
                    let d = Vec3::from_slice(&v.amarra).distance(Vec3::from_slice(p));
                    assert!(d < 1e-3, "{v:?} segue outra coluna: {p:?}");
                    iguais += 1;
                }
            }
        }
        assert!(iguais > 100, "{iguais}");
    }

    /// Um pingo longe de tudo tem a mesma forma de quando ia no campo, e a água embaixo dele continua por colunas.
    #[test]
    fn pingo_isolado_nao_leva_o_lago_para_o_campo() {
        let lago = tanque(60, 8, 60);
        let mut com = lago.clone();
        let mut pingo = gota(lago.len() as u32, Vec3::new(3.02, 1.7, 3.01));
        pingo.fio = Vec3::Y * 0.6 * R;
        com.push(pingo);
        let monta = |g: &[Gota], colunas: bool| {
            let mut a = AguaBlocos::default();
            a.em_colunas(colunas);
            a.atualizar(g, &params(), &piso_plano(), true);
            a
        };
        let no_campo = |a: &AguaBlocos| -> Vec<[i32; 3]> {
            let e = a.estado.as_ref().expect("parada");
            e.blocos.keys().filter(|b| b[1] > PINGOS).copied().collect()
        };
        let no_ar = |a: &AguaBlocos| -> Vec<Vec3> {
            (a.blocos().iter().flat_map(|b| &b.vertices))
                .map(|v| Vec3::from_array(v.position))
                .filter(|p| p.y > 1.2)
                .collect()
        };
        let (sem, colunas, campo) = (monta(&lago, true), monta(&com, true), monta(&com, false));
        assert_eq!(no_campo(&colunas), no_campo(&sem));
        let (x, y) = (no_ar(&colunas), no_ar(&campo));
        assert!(
            x.len() > 20 && x.len() == y.len(),
            "{} e {}",
            x.len(),
            y.len()
        );
        let longe = (x.iter())
            .map(|p| y.iter().map(|q| p.distance(*q)).fold(f32::MAX, f32::min))
            .fold(0.0, f32::max);
        println!(
            "{} vértices, diferença máxima {:.4} mm",
            x.len(),
            longe * 1000.0
        );
        assert!(longe < 1e-4, "{longe} m");
    }

    /// Poça de até 40 m² fica inteira na malha de sempre; a que já é poça só deixa de ser bem acima disso.
    #[test]
    fn poca_nao_troca_de_malha_na_divisa() {
        let chao = piso_plano();
        let nova = |lado: i32| {
            let mut a = AguaBlocos::default();
            a.em_colunas(true);
            a.atualizar(&tanque(lado, 1, lado), &params(), &chao, true);
            a.mapa().is_some()
        };
        // o filme passa uns 0,3 m de cada lado: 52 dá uns 33 m², 62, uns 46, e 80, uns 73
        assert!(!nova(52));
        assert!(nova(62));
        let mut a = AguaBlocos::default();
        a.em_colunas(true);
        for (lado, colunas) in [
            (52, false),
            (62, false),
            (52, false),
            (80, true),
            (62, true),
        ] {
            a.atualizar(&tanque(lado, 1, lado), &params(), &chao, true);
            assert_eq!(a.mapa().is_some(), colunas, "lado {lado}");
        }
    }

    /// Pegadas e um sulco na ponta de uma margem comprida: só ali se refaz, e fica igual a uma malha do zero.
    #[test]
    fn pegada_refaz_so_a_margem_dela() {
        use sim_core::{Collider, Heightfield, MaterialId, StaticCollider};
        let terreno = |fundas: &[(usize, usize)]| {
            let mut heights: Vec<f32> = (0..121 * 13)
                .map(|i| 0.45 * ((i / 121) as f32 * 0.1 - 0.6).abs())
                .collect();
            for (x, z) in fundas {
                heights[z * 121 + x] -= 0.03;
            }
            StaticCollider {
                shape: Collider::Heightfield(Heightfield {
                    origin: Vec3::new(0.0, 0.0, -0.6),
                    cell: 0.1,
                    nx: 121,
                    nz: 13,
                    heights,
                }),
                material: MaterialId::default(),
            }
        };
        let gotas: Vec<Gota> = (0..115 * 8)
            .map(|i| {
                let (x, z) = ((i % 115) as f32 * 0.1 + 0.3, (i / 115) as f32 * 0.1 - 0.35);
                Gota {
                    id: i as u32,
                    pos: Vec3::new(x, 0.45 * z.abs() + R, z),
                    raio: R,
                    tinta: [0.02, 0.11, 0.13, 1.6],
                    densidade: 0.0,
                    fio: Vec3::ZERO,
                    espuma: 0.0,
                }
            })
            .collect();
        let passos: [&[(usize, usize)]; 4] = [
            &[],
            &[(10, 8)],
            &[(10, 8), (13, 4)],
            &[(10, 8), (13, 4), (16, 8), (17, 8), (18, 8), (19, 8)],
        ];
        let mut a = AguaBlocos::default();
        let mut total = 0;
        for (k, fundas) in passos.into_iter().enumerate() {
            let s = Solidos {
                lista: Arc::new(vec![terreno(fundas)]),
                revisao: k as u64 + 1,
            };
            a.atualizar(&gotas, &params(), &s, true);
            let refeitos = a.medidas().refeitos;
            let guardadas = a.estado.as_mut().map_or(0, |e| e.vistas.guardadas());
            println!("passo {k}: {refeitos} blocos refeitos, {guardadas} colunas guardadas");
            if k == 0 {
                total = refeitos;
            } else {
                assert!(
                    refeitos > 0 && refeitos * 2 < total,
                    "{refeitos} de {total}"
                );
            }
            let mut novo = AguaBlocos::default();
            novo.atualizar(&gotas, &params(), &s, true);
            let v = |a: &AguaBlocos| -> Vec<[u32; 3]> {
                (a.blocos().iter())
                    .flat_map(|b| b.vertices.iter().map(|v| v.position.map(f32::to_bits)))
                    .collect()
            };
            assert_eq!(v(&a), v(&novo), "passo {k}");
        }
    }

    /// O chão muda debaixo da água: a superfície é a mesma de quem começa agora, sem resposta velha.
    #[test]
    fn chao_que_muda_nao_deixa_vista_velha() {
        use sim_core::{Collider, Heightfield, MaterialId, StaticCollider};
        let terreno = |cava: f32, monte: f32, sulco: f32| StaticCollider {
            shape: Collider::Heightfield(Heightfield {
                origin: Vec3::splat(-1.6).with_y(0.0),
                cell: 0.2,
                nx: 17,
                nz: 17,
                heights: (0..17 * 17)
                    .map(|i| {
                        let (x, z) = ((i % 17) as f32 * 0.2 - 1.6, (i / 17) as f32 * 0.2 - 1.6);
                        let no = |cx: f32, cz: f32, l: f32| {
                            (1.0 - Vec3::new(x - cx, 0.0, z - cz).length() / l).max(0.0)
                        };
                        0.45 * x.abs() - cava * no(0.4, 0.0, 0.5) + monte * no(-0.4, 0.4, 0.5)
                            - sulco * no(0.4, -0.4, 0.25)
                    })
                    .collect(),
            }),
            material: MaterialId::default(),
        };
        let parede = |x: f32| StaticCollider {
            shape: Collider::Box {
                center: Vec3::new(x, 0.4, 0.0),
                half: Vec3::new(0.02, 0.6, 0.5),
                rotation: glam::Quat::IDENTITY,
            },
            material: MaterialId::default(),
        };
        let gotas: Vec<Gota> = (0..13 * 18)
            .map(|i| {
                let (x, z) = ((i % 13) as f32 * 0.1 - 0.6, (i / 13) as f32 * 0.1 - 0.85);
                Gota {
                    id: i as u32,
                    pos: Vec3::new(x, 0.45 * x.abs() + R, z),
                    raio: R,
                    tinta: [0.02, 0.11, 0.13, 1.6],
                    densidade: 0.0,
                    fio: Vec3::ZERO,
                    espuma: 0.0,
                }
            })
            .collect();
        let liso = terreno(0.0, 0.0, 0.0);
        let passos = [
            ("começo", vec![liso.clone()]),
            ("cavar", vec![terreno(0.12, 0.0, 0.0)]),
            ("aterrar", vec![terreno(0.0, 0.12, 0.0)]),
            ("pegada", vec![terreno(0.0, 0.0, 0.04)]),
            ("caixa posta", vec![liso.clone(), parede(0.3)]),
            ("caixa que anda", vec![liso.clone(), parede(-0.25)]),
            ("caixa quebrada", vec![liso.clone()]),
            ("outra fase", vec![terreno(-0.1, -0.1, 0.0), parede(0.1)]),
            ("volta ao save", vec![liso]),
        ];
        let vertices = |a: &AguaBlocos| -> Vec<[u32; 3]> {
            a.blocos()
                .iter()
                .flat_map(|b| {
                    b.vertices
                        .iter()
                        .map(|v| v.position.map(f32::to_bits))
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let mut a = AguaBlocos::default();
        let mut antes = Vec::new();
        for (k, (nome, lista)) in passos.into_iter().enumerate() {
            let s = Solidos {
                lista: Arc::new(lista),
                revisao: k as u64 + 1,
            };
            a.atualizar(&gotas, &params(), &s, true);
            // outra vez, com tudo já guardado
            let mut g = gotas.clone();
            g.iter_mut().for_each(|g| g.pos.y += 0.3 * R);
            a.atualizar(&g, &params(), &s, true);
            a.atualizar(&gotas, &params(), &s, true);
            let mut novo = AguaBlocos::default();
            novo.atualizar(&gotas, &params(), &s, true);
            let (x, y) = (vertices(&a), vertices(&novo));
            assert!(!x.is_empty(), "{nome}: sem água");
            assert_eq!(x, y, "{nome}: sobrou resposta velha");
            assert_ne!(x, antes, "{nome}: o chão mudou e a água não");
            antes = x;
        }
    }

    #[test]
    fn parada_nao_refaz_nada() {
        let mut a = AguaBlocos::default();
        let g = poca();
        assert!(a.atualizar(&g, &params(), &Solidos::default(), true));
        assert!(a.medidas().refeitos > 4);
        let antes: Vec<u64> = a.blocos().iter().map(|b| b.revisao).collect();
        assert!(!a.atualizar(&g, &params(), &Solidos::default(), true));
        // tremor abaixo da folga: a tarefa roda, mas nenhum bloco muda
        let mut t = g.clone();
        t.iter_mut().for_each(|g| g.pos.x += R * FOLGA * 0.5);
        a.atualizar(&t, &params(), &Solidos::default(), true);
        assert_eq!(a.medidas().refeitos, 0);
        assert_eq!(
            antes,
            a.blocos().iter().map(|b| b.revisao).collect::<Vec<_>>()
        );
    }

    #[test]
    fn mexer_num_canto_refaz_so_perto_e_sem_fresta() {
        let mut a = AguaBlocos::default();
        let mut g = poca();
        a.atualizar(&g, &params(), &Solidos::default(), true);
        let total = a.medidas().refeitos;
        assert!(arestas_abertas(&a) < 0.01);
        g[0].pos.y += R;
        a.atualizar(&g, &params(), &Solidos::default(), true);
        assert!(a.medidas().refeitos < total);
        assert!(arestas_abertas(&a) < 0.01);
        // uma gota some do começo da lista: as outras não contam como movidas
        g.remove(0);
        a.atualizar(&g, &params(), &Solidos::default(), true);
        assert!(a.medidas().refeitos < total);
        a.atualizar(&[], &params(), &Solidos::default(), true);
        assert!(a.blocos().is_empty());
    }

    #[test]
    fn lama_e_agua_se_misturam() {
        let mut a = AguaBlocos::default();
        let mut g = poca();
        for x in &mut g {
            if x.pos.x > 3.0 {
                x.tinta = [0.3, 0.2, 0.1, 60.0];
                x.densidade = 1.0;
            }
        }
        a.atualizar(&g, &params(), &Solidos::default(), true);
        let d: Vec<f32> = a
            .blocos()
            .iter()
            .flat_map(|b| b.vertices.iter().map(|v| v.densidade))
            .collect();
        assert!(d.contains(&0.0));
        assert!(d.iter().any(|x| (0.2..0.8).contains(x)));
        assert!(d.iter().any(|x| *x > 0.99));
    }

    #[test]
    fn fora_da_thread_entrega_depois() {
        let mut a = AguaBlocos::default();
        let g = poca();
        assert!(!a.atualizar(&g, &params(), &Solidos::default(), false));
        assert!(a.em_voo.is_some());
        while !a.atualizar(&g, &params(), &Solidos::default(), false) {
            std::thread::yield_now();
        }
        assert!(!a.blocos().is_empty() && !a.em_voo.is_some());
    }

    fn gota(id: u32, pos: Vec3) -> Gota {
        Gota {
            id,
            pos,
            ..poca()[0]
        }
    }

    #[test]
    fn agua_parada_nao_vira_gota_em_nenhuma_qualidade() {
        let mut g = Vec::new();
        for z in 0..20 {
            for y in 0..5 {
                for x in 0..20 {
                    g.push(gota(
                        g.len() as u32,
                        Vec3::new(x as f32, y as f32, z as f32) * 2.0 * R + Vec3::splat(R),
                    ));
                }
            }
        }
        // um valor diferente obriga a média por vértice
        g[0].tinta[3] += 1.0;
        for (cell, nucleo) in [(1.3, 3.0), (0.9, 3.6), (0.75, 3.8), (0.6, 4.0)] {
            let p = SurfaceParams {
                cell_size: R * cell,
                kernel_radius: R * nucleo,
                ..params()
            };
            let mut a = AguaBlocos::default();
            a.atualizar(&g, &p, &Solidos::default(), true);
            let topo: Vec<f32> = a
                .blocos()
                .iter()
                .flat_map(|b| b.vertices.iter())
                .filter(|v| {
                    v.normal[1] > 0.8
                        && v.position[1] > 0.3
                        && [v.position[0], v.position[2]]
                            .iter()
                            .all(|x| (0.4..1.6).contains(x))
                })
                .map(|v| v.finura)
                .collect();
            assert!(topo.len() > 100);
            assert!(topo.iter().all(|x| *x == 0.0), "núcleo {nucleo}");
            let mut a = AguaBlocos::default();
            let mut so = [gota(0, Vec3::ZERO)];
            so[0].fio = Vec3::Y * R;
            a.atualizar(&so, &p, &Solidos::default(), true);
            let b = a.blocos();
            assert!(b.iter().any(|b| b.vertices.iter().all(|v| v.finura > 0.0)));
        }
    }

    /// Um campo para vários blocos dá a mesma malha que um campo por bloco, e a costura entre eles fecha.
    #[test]
    fn campo_unido_da_a_mesma_malha_que_bloco_a_bloco() {
        use sim_core::{Collider, MaterialId, StaticCollider};
        let caixa = |c: [f32; 3], m: [f32; 3]| StaticCollider {
            shape: Collider::Box {
                center: Vec3::from(c),
                half: Vec3::from(m),
                rotation: glam::Quat::IDENTITY,
            },
            material: MaterialId::default(),
        };
        // `n` partículas por eixo a partir de `canto`, com tremor fixo
        let monte = |canto: Vec3, n: [usize; 3], densa: bool| -> Vec<Gota> {
            let mut v = Vec::new();
            for z in 0..n[2] {
                for y in 0..n[1] {
                    for x in 0..n[0] {
                        let k = v.len() as f32;
                        let t = |m: f32| ((k * m).sin() * 43758.547).fract() * 0.3 * R;
                        let mut g = gota(
                            v.len() as u32,
                            canto
                                + Vec3::new(x as f32, y as f32, z as f32) * 2.0 * R
                                + Vec3::splat(R)
                                + Vec3::new(t(12.9898), t(78.233).abs(), t(37.719)),
                        );
                        if densa {
                            g.densidade = 1.0;
                        }
                        v.push(g);
                    }
                }
            }
            v
        };
        let chao = caixa([0.0, -0.5, 0.0], [20.0, 0.5, 20.0]);
        let borda = |e: f32| {
            vec![
                chao.clone(),
                caixa([0.0, 0.3, -0.5 - e], [0.5 + 2.0 * e, 0.3, e]),
                caixa([0.0, 0.3, 0.5 + e], [0.5 + 2.0 * e, 0.3, e]),
                caixa([-0.5 - e, 0.3, 0.0], [e, 0.3, 0.5]),
                caixa([0.5 + e, 0.3, 0.0], [e, 0.3, 0.5]),
            ]
        };
        // o bloco tem 24 células de 4,5 cm: tudo em volta da origem cruza as divisas
        let meia = Vec3::new(-0.5, 0.0, -0.5);
        let cenas = [
            ("fonte", monte(meia, [10, 2, 10], false), borda(0.1)),
            (
                "poça",
                monte(meia * 1.6, [16, 1, 16], false),
                vec![chao.clone()],
            ),
            (
                "lama",
                monte(meia * 1.6, [16, 4, 16], true),
                vec![chao.clone()],
            ),
            ("parede fina", monte(meia, [10, 5, 10], false), borda(0.005)),
            (
                "divisa",
                monte(Vec3::splat(-1.3), [26, 26, 26], false),
                Vec::new(),
            ),
        ];
        for (p, nome) in [
            (params(), "alta"),
            (
                SurfaceParams {
                    cell_size: R * 1.3,
                    kernel_radius: R * 3.0,
                    ..params()
                },
                "média",
            ),
        ] {
            for (cena, gotas, lista) in &cenas {
                let solidos = Solidos {
                    lista: lista.clone().into(),
                    revisao: 1,
                };
                let (h, cell) = (p.kernel_radius, p.cell_size);
                let mut listas: BTreeMap<[i32; 3], Vec<u32>> = BTreeMap::new();
                for (k, g) in gotas.iter().enumerate() {
                    for b in alcance::<Gota>(g, h, cell) {
                        listas.entry(b).or_default().push(k as u32);
                    }
                }
                let separados: Vec<_> = listas
                    .keys()
                    .flat_map(|b| {
                        malhas_do_grupo(
                            &[*b],
                            &listas,
                            gotas,
                            &p,
                            &solidos,
                            &Vistas::default(),
                            None,
                        )
                    })
                    .collect();
                let grupos = agrupar::<Gota>(&listas, gotas, h, cell, false);
                assert!(grupos.len() < listas.len());
                let juntos: BTreeMap<_, _> = grupos
                    .iter()
                    .flat_map(|g| {
                        malhas_do_grupo(g, &listas, gotas, &p, &solidos, &Vistas::default(), None)
                    })
                    .collect();
                let mut maior = 0f32;
                for (b, m) in &separados {
                    let (Some(m), Some(n)) = (m, &juntos[b]) else {
                        assert!(
                            m.is_none() && juntos[b].is_none(),
                            "{cena}: bloco {b:?} só num dos dois"
                        );
                        continue;
                    };
                    assert_eq!(m.indices, n.indices, "{cena}, {nome}: outra malha em {b:?}");
                    for (x, y) in m.vertices.iter().zip(&n.vertices) {
                        maior = maior.max(Vec3::from(x.position).distance(Vec3::from(y.position)));
                    }
                }
                let mut unida = AguaBlocos::default();
                unida.atualizar(gotas, &p, &solidos, true);
                let abertas = arestas_abertas(&unida);
                println!(
                    "{cena}, {nome}: diferença máxima {:.4} mm, arestas abertas {:.4}%",
                    maior * 1000.0,
                    abertas * 100.0
                );
                assert!(maior < 0.001, "{cena}, {nome}: {} mm", maior * 1000.0);
                assert!(abertas < 0.01, "{cena}, {nome}: costura aberta");
            }
        }
    }
}
