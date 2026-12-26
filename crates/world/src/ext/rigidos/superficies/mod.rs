//! Deformação e sujeira de modelos (docs/CONTRATO-SUPERFICIES.md): o estado de verdade, igual em toda
//! máquina, que vai no snapshot, no replay e nas regras. Uma instância intacta e limpa não guarda nada.
//!
//! **Espaço.** Tudo é do modelo em repouso, em metros do modelo, sem a escala da entidade. A mancha
//! acompanha a pele e as rodas porque a célula é achada pela posição de repouso ([`MapaSuperficie`]).
//!
//! **Unidades.** Um canal cheio (255) vale [`Canal::cheio`] por metro quadrado: é a conta de quem troca
//! massa com o meio. O que não fecha uma unidade fica guardado e entra na próxima troca.

mod batida;
mod contato;
mod esmagar;
mod mapa;
mod mundo;
mod rastro;
#[cfg(test)]
mod testes;

#[cfg(test)]
pub(super) use contato::particula_em;
pub(super) use contato::suja_por_contato;
pub use mapa::{Celula, Grade, Grupo, MapaSuperficie};
pub(super) use mundo::{Nascente, nos_presentes, so_a_parte};
pub(super) use rastro::Rastro;

use crate::scene::ParteSoltaDef;
use glam::{Vec2, Vec3};
pub use materials::CanalSuperficie;
use materials::{CanalSuperficie as Canal, DeformacaoDef, SuperficieDef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// O que está grudado numa célula. 16 bytes, como o render a envia à GPU.
#[repr(C)]
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    bytemuck::Pod,
    bytemuck::Zeroable,
)]
pub struct CelulaSuperficie {
    /// Canais, na ordem de [`Canal`]: lama, poeira, molhado, fuligem, neve, arranhão, extra.
    pub canais: [u8; 7],
    /// Força do vinco: o amassado fino, que a grade de controle não alcança.
    pub vinco: u8,
    /// Cor do canal extra, sRGB.
    pub cor: [u8; 3],
    /// Direção do último impacto ou raspão, em octaedro ([`octaedro`]), no espaço do modelo.
    pub direcao: [i8; 2],
    /// Cor da lama seca, sRGB. Zero só onde nunca houve lama.
    pub cor_lama: [u8; 3],
}

/// Direção em dois números, −127..127 ([`do_octaedro`] desfaz).
pub fn octaedro(d: Vec3) -> [i8; 2] {
    let d = d / (d.x.abs() + d.y.abs() + d.z.abs()).max(1e-9);
    let p = if d.z >= 0.0 {
        Vec2::new(d.x, d.y)
    } else {
        Vec2::new(
            (1.0 - d.y.abs()) * d.x.signum(),
            (1.0 - d.x.abs()) * d.y.signum(),
        )
    };
    [(p.x * 127.0).round() as i8, (p.y * 127.0).round() as i8]
}

/// Direção unitária guardada por [`octaedro`].
pub fn do_octaedro(o: [i8; 2]) -> Vec3 {
    let p = Vec2::new(f32::from(o[0]), f32::from(o[1])) / 127.0;
    let mut d = Vec3::new(p.x, p.y, 1.0 - p.x.abs() - p.y.abs());
    if d.z < 0.0 {
        (d.x, d.y) = (
            (1.0 - d.y.abs()) * d.x.signum(),
            (1.0 - d.x.abs()) * d.y.signum(),
        );
    }
    d.normalize_or(Vec3::Z)
}

/// Estado de uma parte com resistência própria.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EstadoParte {
    /// No lugar.
    #[default]
    Inteira,
    /// Vidro trincado: desenhado com trincas.
    Trincada,
    /// Vidro quebrado: não é mais desenhado.
    Quebrada,
    /// Fora do lugar: não é mais desenhada aqui.
    Solta,
}

impl EstadoParte {
    /// Ainda é desenhada no modelo de origem.
    pub fn presente(self) -> bool {
        matches!(self, Self::Inteira | Self::Trincada)
    }
}

/// Uma parte solta ou de vidro que já levou alguma pancada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParteViva {
    /// Energia recebida, J.
    pub energia: f32,
    /// Estado.
    pub estado: EstadoParte,
}

/// Cor da lama de quem não diz a sua, sRGB.
pub const LAMA: [u8; 3] = [139, 115, 89];

/// Metros por unidade de [`Superficie::controle`].
pub const PASSO_CONTROLE: f32 = 1.0 / 16384.0;

/// Estado de uma instância.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Superficie {
    /// Células, na ordem de [`MapaSuperficie::celulas`]. Vazio = limpa e sem vincos.
    #[serde(with = "arco")]
    pub celulas: Arc<Vec<CelulaSuperficie>>,
    /// Deslocamento de cada nó de controle, em [`PASSO_CONTROLE`] (até 2 m). Vazio = intacta.
    #[serde(with = "arco")]
    pub controle: Arc<Vec<[i16; 3]>>,
    /// Partes atingidas, por nome do nó.
    pub partes: BTreeMap<String, ParteViva>,
    /// Energia que amassou a carroceria, J.
    pub energia: f32,
    /// A parte dela que mexe na direção e no motor, J ([`crate::scene::DanoVeiculoDef::a_partir`]).
    pub energia_mecanica: f32,
    /// Maior deslocamento já levado ao colisor, m.
    pub(in super::super) no_colisor: f32,
    /// O que ainda não fechou uma unidade, por canal, em unidades × m².
    restos: [f32; 7],
    /// Sobras de secar, soltar a lama seca, derreter e lavar na chuva, em unidades.
    relogio: [f32; 4],
    /// Muda com as células.
    pub revisao_celulas: u32,
    /// Muda com os nós de controle e as partes.
    pub revisao_forma: u32,
    /// Média de cada canal, 0..1, pesada pela área.
    pub medias: [f32; 7],
    /// Dano da carroceria, 0..1.
    pub dano: f32,
    /// Dano que se sente ao dirigir, 0..1.
    pub dano_mecanico: f32,
    /// Dano das partes atingidas, 0..1.
    pub danos: BTreeMap<String, f32>,
}

/// `Arc<Vec<T>>` no snapshot como o próprio vetor.
mod arco {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::sync::Arc;

    pub(super) fn serialize<T: Serialize, S: Serializer>(
        v: &Arc<Vec<T>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        v.as_ref().serialize(s)
    }

    pub(super) fn deserialize<'d, T: Deserialize<'d>, D: Deserializer<'d>>(
        d: D,
    ) -> Result<Arc<Vec<T>>, D::Error> {
        Vec::deserialize(d).map(Arc::new)
    }
}

/// O que o render precisa de uma instância marcada.
#[derive(Clone, Debug)]
pub struct SuperficieQuadro {
    /// Células e grade de controle do modelo.
    pub mapa: Arc<MapaSuperficie>,
    /// Estado, com as revisões para só reenviar o que mudou.
    pub celulas: Arc<Vec<CelulaSuperficie>>,
    /// Deslocamento dos nós de controle, em [`PASSO_CONTROLE`].
    pub controle: Arc<Vec<[i16; 3]>>,
    /// Muda com `celulas`.
    pub revisao_celulas: u32,
    /// Muda com `controle` e `partes`.
    pub revisao_forma: u32,
    /// Partes que não estão inteiras: nó do modelo e estado. Os filhos do nó seguem o pai.
    pub partes: Vec<(u32, EstadoParte)>,
    /// Média de cada canal, 0..1.
    pub medias: [f32; 7],
    /// Dano da carroceria, 0..1.
    pub dano: f32,
    /// Dano das partes atingidas, 0..1.
    pub danos: BTreeMap<String, f32>,
}

/// Uma pancada, no espaço do modelo em repouso.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pancada {
    /// Ponto.
    pub ponto: Vec3,
    /// Para onde o material é empurrado.
    pub direcao: Vec3,
    /// Energia entregue a este corpo, J.
    pub energia: f32,
}

/// O que uma pancada fez.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Estrago {
    /// Maior deslocamento novo de um nó de controle, m.
    pub fundo: f32,
    /// Raio atingido, m.
    pub raio: f32,
    /// Partes que mudaram de estado.
    pub partes: Vec<(String, EstadoParte)>,
}

/// Energia que a chapa devolve sem marca, em J por N/m de resistência (`limite × espessura`).
const ELASTICA: f32 = 1e-3;
/// Fração da energia de escoar a chapa toda que já conta como perda total.
const PERDA_TOTAL: f32 = 0.1;
/// Fração da resistência em que o vidro trinca.
const TRINCA: f32 = 0.4;

fn soma_u8(a: u8, d: f32) -> u8 {
    (f32::from(a) + d).round().clamp(0.0, 255.0) as u8
}

impl Superficie {
    /// Uma que começa agora. As revisões partem do passo: quem limpou e sujou de novo não repete as antigas,
    /// que o desenho já viu.
    pub(super) fn nova(passo: u64) -> Self {
        let r = (passo as u32).wrapping_mul(1 << 12);
        Self {
            revisao_celulas: r,
            revisao_forma: r,
            ..Self::default()
        }
    }

    /// Nada a guardar nem a desenhar.
    pub fn intacta(&self) -> bool {
        self.celulas.is_empty() && self.controle.is_empty() && self.partes.is_empty()
    }

    fn celulas_mut(&mut self, mapa: &MapaSuperficie) -> &mut Vec<CelulaSuperficie> {
        self.revisao_celulas = self.revisao_celulas.wrapping_add(1);
        let v = Arc::make_mut(&mut self.celulas);
        v.resize(mapa.celulas.len(), CelulaSuperficie::default());
        v
    }

    /// Entrega a pancada às partes com resistência própria perto do ponto e devolve as que mudaram de estado.
    fn atingir_partes(
        &mut self,
        mapa: &MapaSuperficie,
        partes: &[ParteSoltaDef],
        no_da_parte: impl Fn(&str) -> Option<Grupo>,
        ponto: Vec3,
        raio: f32,
        energia: f32,
    ) -> Vec<(String, EstadoParte)> {
        let mut mudaram = Vec::new();
        for d in partes {
            let Some(grupo) = no_da_parte(&d.no) else {
                continue;
            };
            let perto = mapa
                .celulas
                .iter()
                .filter(|c| c.grupo == grupo)
                .map(|c| c.centro.distance(ponto))
                .fold(f32::INFINITY, f32::min);
            // a chapa passa a até meia célula do centro dela: bater nela é bater em cheio
            let lado = mapa.grade.passo.max_element();
            let peso = nucleo((perto - 0.5 * lado).max(0.0) / (raio + lado));
            if peso <= 0.0 {
                continue;
            }
            let viva = self.partes.entry(d.no.clone()).or_default();
            if !viva.estado.presente() {
                continue;
            }
            viva.energia += energia * peso;
            let dano = viva.energia / d.resistencia.max(1e-3);
            let novo = match (d.vidro, dano) {
                (true, x) if x >= 1.0 => EstadoParte::Quebrada,
                (true, x) if x >= TRINCA => EstadoParte::Trincada,
                (false, x) if x >= 1.0 => EstadoParte::Solta,
                _ => viva.estado,
            };
            if novo != viva.estado {
                viva.estado = novo;
                mudaram.push((d.no.clone(), novo));
            }
            self.revisao_forma = self.revisao_forma.wrapping_add(1);
        }
        mudaram
    }

    /// Amassa: a energia acima do limite elástico empurra os nós de controle perto do ponto. A pressão de
    /// esmagamento de uma chapa é `limite × espessura / raio`, e a cova tem metade do raio de fundo: a energia
    /// diz sozinha o tamanho das duas.
    pub fn amassar(
        &mut self,
        mapa: &MapaSuperficie,
        def: &DeformacaoDef,
        partes: &[ParteSoltaDef],
        no_da_parte: impl Fn(&str) -> Option<Grupo>,
        p: &Pancada,
    ) -> Estrago {
        let mut saida = Estrago::default();
        let resistencia = def.limite * def.espessura;
        if p.energia.is_nan() || p.energia <= 0.0 || mapa.celulas.is_empty() {
            return saida;
        }
        let direcao = p.direcao.normalize_or(Vec3::NEG_Z);
        // o material que nunca marca ainda pode ter partes que se soltam: a pancada vale só onde pegou
        let raio = if resistencia > 0.0 {
            (6.0 * p.energia / (std::f32::consts::PI * resistencia)).sqrt()
        } else {
            0.0
        };
        saida.raio = raio;

        saida.partes = self.atingir_partes(mapa, partes, no_da_parte, p.ponto, raio, p.energia);

        let plastica = (p.energia - ELASTICA * resistencia) * def.ductilidade.clamp(0.0, 1.0);
        if plastica <= 0.0 || resistencia <= 0.0 {
            return saida;
        }
        self.energia += plastica;
        self.energia_mecanica += plastica;
        let raio = (6.0 * plastica / (std::f32::consts::PI * resistencia)).sqrt();
        // uma cova menor que o intervalo da grade fica mais larga e mais rasa, com o mesmo volume
        let largo = raio.max(mapa.controle.passo.max_element() * 1.2);
        let fundo = 0.5 * raio * (raio / largo).powi(2);
        let tamanho = mapa.controle.passo
            * Vec3::from_array(mapa.controle.n.map(f32::from))
            * def.esmagamento_max.clamp(0.0, 0.9);
        let n = mapa.nos_de_controle();
        let nos = Arc::make_mut(&mut self.controle);
        nos.resize(n, [0; 3]);
        for (k, no) in nos.iter_mut().enumerate() {
            let peso = nucleo(mapa.no_de_controle(k).distance(p.ponto) / largo);
            if peso <= 0.0 {
                continue;
            }
            let antes = Vec3::from_array(no.map(f32::from)) * PASSO_CONTROLE;
            let depois = (antes + direcao * fundo * peso).clamp(-tamanho, tamanho);
            saida.fundo = saida.fundo.max((depois - antes).length());
            *no = (depois / PASSO_CONTROLE).round().to_array().map(|x| {
                // o `as` satura em ±2 m
                x as i16
            });
        }
        self.revisao_forma = self.revisao_forma.wrapping_add(1);
        let oct = octaedro(direcao);
        let marca = raio.max(mapa.grade.passo.max_element());
        for (c, m) in self.celulas_mut(mapa).iter_mut().zip(&mapa.celulas) {
            let peso = nucleo(m.centro.distance(p.ponto) / marca);
            if mapa.na_chapa(m.grupo) && peso > 0.0 {
                c.vinco = soma_u8(c.vinco, 255.0 * peso * (raio / 0.3).min(1.0));
                c.direcao = oct;
            }
        }
        saida
    }

    /// Desfaz os amassados: tudo, ou só uma parte (que volta inteira ao lugar).
    pub fn reparar(&mut self, parte: Option<&str>) -> bool {
        self.revisao_forma = self.revisao_forma.wrapping_add(1);
        if let Some(p) = parte {
            return self.partes.remove(p).is_some();
        }
        let havia = !self.controle.is_empty() || !self.partes.is_empty();
        self.controle = Arc::default();
        self.partes.clear();
        self.energia = 0.0;
        self.energia_mecanica = 0.0;
        if !self.celulas.is_empty() {
            self.revisao_celulas = self.revisao_celulas.wrapping_add(1);
            for c in Arc::make_mut(&mut self.celulas) {
                c.vinco = 0;
                c.canais[Canal::Arranhao as usize] = 0;
            }
        }
        self.enxugar();
        havia
    }

    /// Volta a não guardar nada quando não sobra marca nenhuma.
    pub fn enxugar(&mut self) {
        if self
            .celulas
            .iter()
            .all(|c| c.vinco == 0 && c.canais == [0; 7])
        {
            self.celulas = Arc::default();
        }
    }

    /// Refaz as médias e os danos depois de mexer.
    pub fn fechar(&mut self, mapa: &MapaSuperficie, def: &DeformacaoDef, partes: &[ParteSoltaDef]) {
        for c in Canal::TODOS {
            self.medias[c as usize] = self.media(mapa, c);
        }
        let area: f32 = mapa.celulas.iter().map(|c| c.area).sum();
        let total = def.limite * def.espessura * area * PERDA_TOTAL;
        let fracao = |e: f32| {
            if total > 0.0 {
                (e / total).min(1.0)
            } else {
                0.0
            }
        };
        self.dano = fracao(self.energia);
        self.dano_mecanico = fracao(self.energia_mecanica);
        self.danos = partes
            .iter()
            .filter_map(|d| {
                let v = self.partes.get(&d.no)?;
                let x = if v.estado.presente() {
                    (v.energia / d.resistencia.max(1e-3)).min(1.0)
                } else {
                    1.0
                };
                Some((d.no.clone(), x))
            })
            .collect();
    }

    /// Soma `fracao` (−1..1) do canal cheio às células, mais no meio que na borda, sem conta de massa.
    pub fn pintar(
        &mut self,
        mapa: &MapaSuperficie,
        canal: Canal,
        fracao: f32,
        onde: Option<(Vec3, f32)>,
        cor: Option<[u8; 3]>,
    ) {
        if !fracao.is_finite() || fracao == 0.0 || (fracao < 0.0 && self.celulas.is_empty()) {
            return;
        }
        let folga = mapa.grade.passo.length() * 0.5;
        for (c, m) in self.celulas_mut(mapa).iter_mut().zip(&mapa.celulas) {
            let peso = onde.map_or(1.0, |(p, r)| {
                let x = m.centro.distance(p) / (r.max(0.0) + folga);
                // cheio até a metade do raio
                (2.0 - 2.0 * x).clamp(0.0, 1.0)
            });
            if peso > 0.0 {
                let v = &mut c.canais[canal as usize];
                *v = soma_u8(*v, fracao * 255.0 * peso);
                if canal == Canal::Lama && fracao > 0.0 {
                    if let Some(x) = cor {
                        c.cor_lama = x;
                    } else if c.cor_lama == [0; 3] {
                        c.cor_lama = LAMA;
                    }
                }
                if canal == Canal::Extra
                    && fracao > 0.0
                    && let Some(x) = cor
                {
                    c.cor = x;
                }
            }
        }
    }

    /// Soma `massa` (kg; negativa tira) de um canal às células dentro da esfera, conforme o quanto cada uma
    /// ainda aceita, e devolve quanto passou de fato. `cor` só vale para [`Canal::Extra`].
    pub fn trocar(
        &mut self,
        mapa: &MapaSuperficie,
        canal: Canal,
        massa: f32,
        onde: Option<(Vec3, f32)>,
        cor: Option<[u8; 3]>,
    ) -> f32 {
        let k = canal as usize;
        if !massa.is_finite() || massa == 0.0 || (massa < 0.0 && self.celulas.is_empty()) {
            return 0.0;
        }
        let pega = |c: &Celula| onde.is_none_or(|(p, r)| c.centro.distance(p) <= r);
        let mut alvos: Vec<usize> = (0..mapa.celulas.len())
            .filter(|i| pega(&mapa.celulas[*i]))
            .collect();
        if alvos.is_empty()
            && let Some((p, _)) = onde
        {
            // esfera menor que a célula: a mais perto
            alvos.extend((0..mapa.celulas.len()).min_by(|a, b| {
                let d = |i: &usize| mapa.celulas[*i].centro.distance_squared(p);
                d(a).total_cmp(&d(b))
            }));
        }
        let resto = std::mem::take(&mut self.restos[k]);
        let soma = massa.signum();
        let mut falta = massa / canal.cheio() * 255.0 + resto;
        if falta * soma <= 0.0 {
            // ainda devendo do outro sentido
            self.restos[k] = falta;
            return massa;
        }
        let antes = falta;
        let celulas = self.celulas_mut(mapa);
        // divide por igual entre as que aceitam; o que não coube volta na passada seguinte
        for _ in 0..4 {
            let cabe = |c: &CelulaSuperficie| {
                let v = f32::from(c.canais[k]);
                if soma > 0.0 { 255.0 - v } else { v }
            };
            let area: f32 = alvos
                .iter()
                .filter(|i| cabe(&celulas[**i]) > 0.0)
                .map(|i| mapa.celulas[*i].area)
                .sum();
            if area <= 0.0 || falta * soma <= 0.0 {
                break;
            }
            let cota = falta * soma / area;
            let mut andou = false;
            for i in &alvos {
                let c = &mut celulas[*i];
                let q = cota.min(cabe(c)).floor();
                if q >= 1.0 {
                    c.canais[k] = soma_u8(c.canais[k], q * soma);
                    if canal == Canal::Lama && soma > 0.0 {
                        c.cor_lama = cor.unwrap_or(LAMA);
                    }
                    if let Some(x) = cor.filter(|_| canal == Canal::Extra && soma > 0.0) {
                        c.cor = x;
                    }
                    falta -= q * soma * mapa.celulas[*i].area;
                    andou = true;
                }
            }
            if !andou {
                break;
            }
        }
        // menos de uma unidade por célula fica para a próxima; mais que isso não coube e não passou
        // e só guarda quem ainda tem onde pôr (ou de onde tirar): senão a troca seguinte pagaria uma dívida falsa
        let area: f32 = alvos
            .iter()
            .filter(|i| {
                let v = celulas[**i].canais[k];
                if soma > 0.0 { v < 255 } else { v > 0 }
            })
            .map(|i| mapa.celulas[*i].area)
            .sum();
        let guarda = falta.clamp(-area, area);
        self.restos[k] = guarda;
        let passou = (antes - resto) - (falta - guarda);
        passou / 255.0 * canal.cheio()
    }

    /// Média de um canal, 0 a 1, pesada pela área.
    pub fn media(&self, mapa: &MapaSuperficie, canal: Canal) -> f32 {
        if self.celulas.is_empty() {
            return 0.0;
        }
        let (s, a) = self
            .celulas
            .iter()
            .zip(&mapa.celulas)
            .fold((0.0, 0.0), |(s, a), (c, m)| {
                (s + f32::from(c.canais[canal as usize]) * m.area, a + m.area)
            });
        if a > 0.0 { s / a / 255.0 } else { 0.0 }
    }

    /// Massa de um canal, kg (com o que ainda não fechou uma unidade).
    pub fn massa(&self, mapa: &MapaSuperficie, canal: Canal) -> f32 {
        let area: f32 = mapa.celulas.iter().map(|c| c.area).sum();
        (self.media(mapa, canal) * area + self.restos[canal as usize] / 255.0) * canal.cheio()
    }
}

/// Peso de uma pancada a `x` raios do centro: 1 no meio, 0 na borda, sem quina.
fn nucleo(x: f32) -> f32 {
    let y = (1.0 - x * x).max(0.0);
    y * y
}

/// Quanto o material segura de cada canal, 0..1: o que não adere ao vidro adere ao tecido.
pub fn adere(quem: &SuperficieDef, canal: Canal) -> f32 {
    match canal {
        Canal::Arranhao => 1.0,
        _ => quem.segura.clamp(0.0, 1.0),
    }
}
