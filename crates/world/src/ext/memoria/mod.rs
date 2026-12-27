//! Memória do mundo: o que aconteceu com cada pedaço de chão, e que se apaga com o tempo.
//!
//! O chão é dividido em blocos de [`BLOCO`] metros com células de [`CELULA`] metros. Um bloco nasce onde algo
//! aconteceu e some quando tudo nele volta ao normal: onde nada aconteceu não há bloco nem custo. O conteúdo é por
//! **camada** com nome ([`CamadaDef`]): o tipo do valor e como ele se apaga. O bloco guarda só as camadas que têm algo.
//!
//! As camadas da engine são [`DEITADO`], [`PRENSADO`] e [`PISOTEIO`], escritas pelos contatos do passo ([`contatos`]).
//! A tabela de camadas vai no save: um nome que esta versão não conhece abre, continua se apagando e é gravado de novo.
//!
//! Só cobre o chão, por (x, z). Tudo anda pelo número do passo, em ordem fixa.

mod contatos;

use crate::ext::hash_bytes;
use crate::scene::SceneGame;
use crate::snapshot::EstadoAdiado;
use crate::world::{World, WorldEvent, WorldExtension};
use glam::Vec2;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Nome da extensão.
pub const NAME: &str = "memoria";
/// Lado do bloco, m.
pub const BLOCO: f32 = 4.0;
/// Células no lado do bloco.
pub const LADO: usize = 32;
/// Células de um bloco, linha a linha em Z.
pub const CELULAS: usize = LADO * LADO;
/// Lado da célula, m.
pub const CELULA: f32 = BLOCO / LADO as f32;
/// Máximo de blocos guardados. Passando disso sai primeiro o que está mais perto de voltar ao normal.
pub const BLOCOS_MAX: usize = 2048;

/// Para onde e quanto a planta rasteira está deitada.
pub const DEITADO: &str = "deitado";
/// Quanto dela não consegue levantar: vem da pressão do contato.
pub const PRENSADO: &str = "prensado";
/// Desgaste de tanto passarem: faz a trilha.
pub const PISOTEIO: &str = "pisoteio";

/// Posição das camadas da engine na tabela: são sempre as primeiras.
const D: usize = 0;
const P: usize = 1;
const T: usize = 2;

/// Passos entre duas voltas do mesmo bloco.
const PERIODO: u64 = 30;
/// Inclinação que já conta como de pé: três degraus, o bastante para nenhum rumo parar no arredondamento.
const SOBRA: f32 = 3.0 / 127.0;
/// Quanto da folha o prensado inteiro segura no chão. Entre zero e ele vai pela raiz: a pisada de gente, que prensa
/// pela metade, ainda se vê bem.
const SEGURA: f32 = 0.9;

/// Canto do bloco, em blocos.
pub type Canto = (i32, i32);

/// O que uma camada guarda em cada célula. Variante nova só no fim: o save guarda a posição.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tipo {
    /// Uma quantidade, 0..1.
    #[default]
    Nivel,
    /// Um rumo no plano do chão, com comprimento de 0 a 1.
    Rumo,
}

impl Tipo {
    fn bytes(self) -> usize {
        match self {
            Self::Nivel => 1,
            Self::Rumo => 2,
        }
    }
}

/// Uma camada.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CamadaDef {
    /// Nome.
    pub nome: String,
    /// Tipo do valor.
    pub tipo: Tipo,
    /// Tempo em que o valor cheio some, s (0 = não se apaga).
    pub some_s: f32,
    /// Blocos em que ela pode estar ao mesmo tempo (0 = o teto da memória).
    pub teto: u32,
}

/// Valor de uma camada num ponto.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Valor {
    /// Quantidade, 0..1.
    Nivel(f32),
    /// Rumo, com comprimento de 0 a 1.
    Rumo(Vec2),
}

impl Valor {
    /// Quantidade, ou o comprimento do rumo.
    pub fn quanto(self) -> f32 {
        match self {
            Self::Nivel(x) => x,
            Self::Rumo(v) => v.length(),
        }
    }

    /// Rumo (zero numa quantidade).
    pub fn rumo(self) -> Vec2 {
        match self {
            Self::Nivel(_) => Vec2::ZERO,
            Self::Rumo(v) => v,
        }
    }
}

/// Os bytes de uma célula numa camada; a de um byte só usa o primeiro.
type Cru = [u8; 2];

fn rumo(c: Cru) -> Vec2 {
    Vec2::new(f32::from(c[0] as i8), f32::from(c[1] as i8)) / 127.0
}

fn de_rumo(v: Vec2) -> Cru {
    let v = v.clamp_length_max(1.0) * 127.0;
    [v.x.round() as i8 as u8, v.y.round() as i8 as u8]
}

/// Um bloco de células.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bloco {
    /// Cresce a cada mudança, sem repetir entre blocos do mesmo mundo.
    pub revisao: u64,
    /// Camadas com algo neste bloco, pela posição na tabela, e os bytes de todas as células.
    camadas: BTreeMap<u16, Vec<u8>>,
}

impl Bloco {
    fn cru(&self, camada: usize, celula: usize) -> Cru {
        match self.camadas.get(&(camada as u16)) {
            Some(v) if v.len() == 2 * CELULAS => [v[2 * celula], v[2 * celula + 1]],
            Some(v) => [v[celula], 0],
            None => [0; 2],
        }
    }

    /// Bytes de uma camada, linha a linha em Z: um por célula, ou dois (X e Z com sinal) num rumo. `None` = tudo zero.
    pub fn bytes(&self, camada: usize) -> Option<&[u8]> {
        self.camadas.get(&(camada as u16)).map(Vec::as_slice)
    }
}

/// Tudo o que o chão da cena lembra.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Memoria {
    /// Formato do que segue.
    formato: u32,
    /// Última revisão dada a um bloco.
    revisao: u64,
    camadas: Vec<CamadaDef>,
    blocos: BTreeMap<Canto, Arc<Bloco>>,
}

const FORMATO: u32 = 1;

fn da_engine() -> [CamadaDef; 3] {
    let camada = |nome: &str, tipo, some_s| CamadaDef {
        nome: nome.into(),
        tipo,
        some_s,
        teto: 0,
    };
    [
        // a parte solta levanta neste tempo; a prensada segue `prensado`
        camada(DEITADO, Tipo::Rumo, 2.5),
        camada(PRENSADO, Tipo::Nivel, 260.0),
        camada(PISOTEIO, Tipo::Nivel, 2400.0),
    ]
}

impl Default for Memoria {
    fn default() -> Self {
        Self {
            formato: FORMATO,
            revisao: 0,
            camadas: da_engine().to_vec(),
            blocos: BTreeMap::new(),
        }
    }
}

fn canto_de(p: Vec2) -> Canto {
    let c = (p / BLOCO).floor();
    (c.x as i32, c.y as i32)
}

/// Unidades inteiras de um desconto contínuo de `por_volta` na volta `n`: a soma sai exata ao longo das voltas.
fn desconto(por_volta: f32, n: u64) -> u8 {
    let p = f64::from(por_volta);
    (((n + 1) as f64 * p).floor() - (n as f64 * p).floor()) as u8
}

impl Memoria {
    /// Nada fora do normal.
    pub fn vazia(&self) -> bool {
        self.blocos.is_empty()
    }

    /// Blocos com algo, por canto.
    pub fn blocos(&self) -> &BTreeMap<Canto, Arc<Bloco>> {
        &self.blocos
    }

    /// Camadas conhecidas; a posição de cada uma é a de [`Bloco::bytes`].
    pub fn camadas(&self) -> &[CamadaDef] {
        &self.camadas
    }

    /// Posição da camada na tabela.
    pub fn camada(&self, nome: &str) -> Option<usize> {
        self.camadas.iter().position(|c| c.nome == nome)
    }

    /// Valor da camada no ponto (x, z) do chão. `None` = não há camada com este nome.
    pub fn em(&self, p: Vec2, camada: &str) -> Option<Valor> {
        let k = self.camada(camada)?;
        let c = canto_de(p);
        let cru = self.blocos.get(&c).map_or([0; 2], |b| {
            let l = ((p - Vec2::new(c.0 as f32, c.1 as f32) * BLOCO) / CELULA).floor();
            let i = |x: f32| (x.max(0.0) as usize).min(LADO - 1);
            b.cru(k, i(l.y) * LADO + i(l.x))
        });
        Some(match self.camadas[k].tipo {
            Tipo::Nivel => Valor::Nivel(f32::from(cru[0]) / 255.0),
            Tipo::Rumo => Valor::Rumo(rumo(cru)),
        })
    }

    /// Muda as `camadas` nas células entre `min` e `max`: `f` recebe o centro de cada uma e os valores de agora.
    fn mudar<const N: usize>(
        &mut self,
        min: Vec2,
        max: Vec2,
        camadas: [usize; N],
        f: impl Fn(Vec2, [Cru; N]) -> [Cru; N],
    ) {
        let (c0, c1) = (canto_de(min), canto_de(max));
        for cz in c0.1..=c1.1 {
            for cx in c0.0..=c1.0 {
                let canto = Vec2::new(cx as f32, cz as f32) * BLOCO;
                let faixa = |a: f32, b: f32| {
                    let i = |x: f32| (x / CELULA).floor().clamp(0.0, LADO as f32 - 1.0) as usize;
                    i(a)..i(b) + 1
                };
                let (xs, zs) = (
                    faixa(min.x - canto.x, max.x - canto.x),
                    faixa(min.y - canto.y, max.y - canto.y),
                );
                let velho = self.blocos.get(&(cx, cz));
                let mut novas: Vec<(usize, usize, Cru)> = Vec::new();
                for z in zs {
                    for x in xs.clone() {
                        let k = z * LADO + x;
                        let antes = camadas.map(|c| velho.map_or([0; 2], |b| b.cru(c, k)));
                        let meio = canto + (Vec2::new(x as f32, z as f32) + 0.5) * CELULA;
                        for ((a, d), c) in antes.iter().zip(f(meio, antes)).zip(camadas) {
                            if *a != d {
                                novas.push((c, k, d));
                            }
                        }
                    }
                }
                if novas.is_empty() {
                    continue;
                }
                self.revisao += 1;
                let b = Arc::make_mut(self.blocos.entry((cx, cz)).or_insert_with(|| {
                    Arc::new(Bloco {
                        revisao: 0,
                        camadas: BTreeMap::new(),
                    })
                }));
                b.revisao = self.revisao;
                for (c, k, d) in novas {
                    let n = self.camadas[c].tipo.bytes();
                    let v = (b.camadas.entry(c as u16)).or_insert_with(|| vec![0; n * CELULAS]);
                    v[n * k..n * (k + 1)].copy_from_slice(&d[..n]);
                }
            }
        }
    }

    /// Uma volta de esquecimento nos blocos da vez.
    fn apagar(&mut self, passo: u64, dt: f32) {
        let vez =
            |c: &Canto| (c.0.wrapping_mul(7).wrapping_add(c.1)).rem_euclid(PERIODO as i32) as u64;
        let agora = passo % PERIODO;
        let da_vez: Vec<Canto> = (self.blocos.keys())
            .filter(|c| vez(c) == agora)
            .copied()
            .collect();
        let (volta, tempo) = (passo / PERIODO, PERIODO as f32 * dt);
        for c in da_vez {
            let Some(b) = self.blocos.get_mut(&c) else {
                continue;
            };
            let mut novas = b.camadas.clone();
            for (k, v) in &mut novas {
                let def = &self.camadas[usize::from(*k)];
                if def.some_s <= 0.0 {
                    continue;
                }
                match def.tipo {
                    Tipo::Nivel => {
                        let menos = desconto(255.0 * tempo / def.some_s, volta);
                        v.iter_mut().for_each(|x| *x = x.saturating_sub(menos));
                    }
                    Tipo::Rumo => {
                        // o que está prensado segura a camada `deitado`; um rumo qualquer só se apaga
                        let presa = (usize::from(*k) == D)
                            .then(|| b.camadas.get(&(P as u16)))
                            .flatten();
                        let fica = (-tempo / def.some_s).exp();
                        for (i, x) in v.chunks_exact_mut(2).enumerate() {
                            let r = rumo([x[0], x[1]]);
                            let l = r.length();
                            let piso =
                                presa.map_or(0.0, |p| (f32::from(p[i]) / 255.0).sqrt() * SEGURA);
                            if l > piso {
                                let novo = piso + (l - piso) * fica;
                                // a sobra menor que um degrau some, senão o arredondamento a segura para sempre
                                let novo = if novo - piso < SOBRA { piso } else { novo };
                                x.copy_from_slice(&de_rumo(r / l * novo));
                            }
                        }
                    }
                }
            }
            novas.retain(|_, v| v.iter().any(|x| *x != 0));
            if novas.is_empty() {
                self.blocos.remove(&c);
            } else if novas != b.camadas {
                self.revisao += 1;
                *b = Arc::new(Bloco {
                    revisao: self.revisao,
                    camadas: novas,
                });
            }
        }
    }

    /// Tira os blocos que passam de `maximo`, do mais perto de voltar ao normal para o mais mexido.
    fn caber(&mut self, maximo: usize) {
        if self.blocos.len() <= maximo {
            return;
        }
        let falta = |b: &Bloco| -> u64 {
            (b.camadas.iter())
                .map(|(k, v)| match self.camadas[usize::from(*k)].tipo {
                    Tipo::Nivel => v.iter().map(|x| u64::from(*x)).sum::<u64>(),
                    Tipo::Rumo => v
                        .iter()
                        .map(|x| u64::from((*x as i8).unsigned_abs()) / 2)
                        .sum(),
                })
                .sum()
        };
        let mut v: Vec<(u64, Canto)> = self.blocos.iter().map(|(c, b)| (falta(b), *c)).collect();
        v.sort_unstable();
        // de folga, para não ordenar tudo a cada passo
        for (_, c) in &v[..self.blocos.len() - maximo + maximo / 16] {
            self.blocos.remove(c);
        }
    }

    /// Lê o que foi gravado. As camadas da engine valem como são hoje; as outras, como estavam.
    fn abrir(bytes: &[u8]) -> Result<Self, String> {
        let mut m: Self = postcard::from_bytes(bytes).map_err(|e| e.to_string())?;
        if m.formato != FORMATO {
            return Err(format!(
                "memória do mundo no formato {}, e não {FORMATO}",
                m.formato
            ));
        }
        for (k, def) in da_engine().into_iter().enumerate() {
            match m.camadas.get_mut(k) {
                Some(c) if c.nome == def.nome && c.tipo == def.tipo => *c = def,
                _ => return Err(format!("memória do mundo sem a camada '{}'", def.nome)),
            }
        }
        let certo = |b: &Bloco| {
            b.camadas.iter().all(|(k, v)| {
                (m.camadas.get(usize::from(*k)))
                    .is_some_and(|c| v.len() == c.tipo.bytes() * CELULAS)
            })
        };
        if !m.blocos.values().all(|b| certo(b)) {
            return Err("memória do mundo com um bloco inválido".into());
        }
        Ok(m)
    }
}

/// Extensão da memória do mundo.
#[derive(Debug, Default)]
pub struct MemoriaExtension {
    memoria: Arc<Memoria>,
}

impl MemoriaExtension {
    /// Extensão nova, sem nada lembrado.
    pub fn new() -> Self {
        Self::default()
    }

    /// O que o chão lembra.
    pub fn memoria(&self) -> &Arc<Memoria> {
        &self.memoria
    }
}

impl<G: SceneGame> World<G> {
    /// O que o chão lembra em (x, z), numa camada: [`DEITADO`], [`PISOTEIO`]... `None` = sem a extensão ou a camada.
    pub fn memoria_em(&self, ponto: Vec2, camada: &str) -> Option<Valor> {
        self.extension::<MemoriaExtension>()?
            .memoria
            .em(ponto, camada)
    }
}

impl<G: SceneGame> WorldExtension<G> for MemoriaExtension {
    fn name(&self) -> &str {
        NAME
    }

    /// Depois das outras extensões, que põem as explosões do passo, e antes de o solver as consumir.
    fn antes_da_fisica(&mut self, w: &mut World<G>) {
        if !w.sim.force_fields.is_empty() {
            contatos::do_ar(&mut self.memoria, w);
        }
    }

    fn on_step(&mut self, w: &mut World<G>) {
        let v = contatos::do_passo(w);
        if v.is_empty() && self.memoria.vazia() {
            return;
        }
        let m = Arc::make_mut(&mut self.memoria);
        v.iter().for_each(|c| m.tocar(c));
        m.apagar(w.sim.step_index, w.sim.config.dt);
        m.caber(BLOCOS_MAX);
    }

    fn on_events(&mut self, w: &mut World<G>, eventos: &[WorldEvent]) {
        for c in contatos::das_pisadas(w, eventos) {
            Arc::make_mut(&mut self.memoria).tocar(&c);
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&*self.memoria).map_err(|e| e.to_string())
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.memoria = Arc::new(Memoria::abrir(bytes)?);
        Ok(())
    }

    fn capturar(&self) -> EstadoAdiado {
        let m = self.memoria.clone();
        EstadoAdiado::depois(move || {
            let b = postcard::to_allocvec(&*m).map_err(|e| e.to_string());
            let h = (b.as_ref().ok())
                .filter(|_| !m.vazia())
                .map(|b| hash_bytes(b));
            (b, h)
        })
    }

    /// Sem nada lembrado não há o que somar: o mundo sem contato tem o mesmo hash de antes.
    fn state_hash(&self) -> Option<u64> {
        (!self.memoria.vazia())
            .then(|| hash_bytes(&postcard::to_allocvec(&*self.memoria).unwrap_or_default()))
    }
}

#[cfg(test)]
mod testes {
    use super::contatos::{Contato, PISADA};
    use super::*;

    fn pisada(p: Vec2, prensa: f32) -> Contato {
        Contato {
            a: p,
            b: p,
            raio: 0.15,
            rumo: Vec2::X,
            deita: 1.0,
            prensa,
            pisoteio: PISADA,
        }
    }

    fn passar(m: &mut Memoria, segundos: u64, de: u64) -> u64 {
        let ate = de + segundos * 60;
        (de..ate).for_each(|k| m.apagar(k, 1.0 / 60.0));
        ate
    }

    fn deitado(m: &Memoria, p: Vec2) -> f32 {
        m.em(p, DEITADO).expect("camada").quanto()
    }

    fn pisoteio(m: &Memoria, p: Vec2) -> f32 {
        m.em(p, PISOTEIO).expect("camada").quanto()
    }

    #[test]
    fn a_leve_levanta_em_segundos_e_a_pesada_em_minutos() {
        let (leve, pesada) = (Vec2::new(1.0, 1.0), Vec2::new(9.0, 9.0));
        let mut m = Memoria::default();
        m.tocar(&pisada(leve, 0.05));
        m.tocar(&pisada(pesada, 0.7));
        assert!(m.em(leve, DEITADO).expect("camada").rumo().x > 0.9);
        let t = passar(&mut m, 15, 0);
        assert!(deitado(&m, leve) < 0.1);
        assert!(deitado(&m, pesada) > 0.5);
        passar(&mut m, 300, t);
        assert!(deitado(&m, pesada) < 0.02);
        assert_eq!(pisoteio(&m, pesada), 0.0, "uma passada só não faz trilha");
    }

    #[test]
    fn o_bloco_so_guarda_o_que_tem_e_some_quando_tudo_volta() {
        let mut m = Memoria::default();
        m.tocar(&pisada(Vec2::new(-0.1, 0.1), 0.4));
        assert!(
            m.blocos.len() >= 2,
            "a pisada na divisa marca os dois lados"
        );
        let mut leve = Memoria::default();
        leve.tocar(&Contato {
            pisoteio: 0.0,
            ..pisada(Vec2::new(2.0, 2.0), 0.0)
        });
        let b = &leve.blocos[&(0, 0)];
        assert!(b.bytes(D).is_some() && b.bytes(P).is_none() && b.bytes(T).is_none());
        passar(&mut m, 2600, 0);
        assert!(m.vazia());
    }

    #[test]
    fn passar_muito_faz_trilha() {
        let mut m = Memoria::default();
        let p = Vec2::new(2.0, 2.0);
        m.tocar(&pisada(p, 0.4));
        let uma = pisoteio(&m, p);
        (0..9).for_each(|_| m.tocar(&pisada(p, 0.4)));
        assert!(pisoteio(&m, p) > 5.0 * uma);
        passar(&mut m, 600, 0);
        assert!(pisoteio(&m, p) > 2.0 * uma && deitado(&m, p) < 0.02);
    }

    #[test]
    fn no_teto_sai_o_mais_perto_do_normal() {
        let mut m = Memoria::default();
        for k in 0..40 {
            let prensa = if k == 7 { 0.02 } else { 0.8 };
            m.tocar(&pisada(Vec2::new(k as f32 * BLOCO + 2.0, 2.0), prensa));
        }
        m.caber(39);
        assert!(m.blocos.len() <= 39);
        assert!(!m.blocos.contains_key(&(7, 0)));
        assert!(m.blocos.contains_key(&(39, 0)));
    }

    #[test]
    fn camada_desconhecida_no_save_abre_e_continua_se_apagando() {
        let mut m = Memoria::default();
        m.camadas.push(CamadaDef {
            nome: "cheiro".into(),
            tipo: Tipo::Nivel,
            some_s: 10.0,
            teto: 64,
        });
        let p = Vec2::new(1.0, 1.0);
        m.mudar(p, p, [3], |_, _| [[255, 0]]);
        let bytes = postcard::to_allocvec(&m).expect("gravar");
        let mut lida = Memoria::abrir(&bytes).expect("abrir");
        assert_eq!(lida, m);
        assert_eq!(lida.em(p, "cheiro"), Some(Valor::Nivel(1.0)));
        assert_eq!(lida.em(p, "barulho"), None);
        passar(&mut lida, 5, 0);
        let meio = lida.em(p, "cheiro").expect("camada").quanto();
        assert!((meio - 0.5).abs() < 0.06, "{meio}");
        passar(&mut lida, 6, 300);
        assert!(lida.vazia());
        // bloco com tamanho errado não vira pânico depois
        let b = Arc::make_mut(m.blocos.get_mut(&(0, 0)).expect("bloco"));
        b.camadas.insert(3, vec![1; 7]);
        assert!(Memoria::abrir(&postcard::to_allocvec(&m).expect("gravar")).is_err());
    }

    #[test]
    fn o_desconto_soma_certo() {
        let total: u32 = (0..1000).map(|n| u32::from(desconto(0.053, n))).sum();
        assert!((52..=53).contains(&total), "{total}");
        assert!((0..5000).all(|n| desconto(0.98, n) <= 1));
    }
}
