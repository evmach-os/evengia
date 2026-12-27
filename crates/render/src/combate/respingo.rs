//! O que salta do chão e das coisas quando algo pisa ou bate: gotas, lama, areia, poeira, lascas, faíscas.
//!
//! Sai dos mesmos acontecimentos do som e da pegada. É só desenho: onde o chão é de partículas, elas já
//! respingam na simulação, e daqui vem o detalhe fino.

use super::efeitos::{ha_teto, sorteio};
use super::{Acontecimento, Momento};
use crate::extract::{ExtractCache, capim_em, margens_das_aguas};
use crate::hibridos::{EmissorCena, EstiloGota, FormaGota, Seguidas};
use crate::scene::RenderScene;
use glam::{Quat, Vec3, Vec4};
use materials::{MaterialDef, TipoRespingo as T};
use std::collections::VecDeque;
use std::sync::Arc;
use world::Value;
use world::ext::rio::Tracado;
use world::quadro::QuadroMundo;
use world::scene::EmissorDef;

/// Rajadas vivas ao mesmo tempo (as mais novas ganham).
const RAJADAS: usize = 96;
/// Além desta distância da câmera não se vê, m; a partir de `RALO` sai metade.
const LONGE: f32 = 45.0;
const RALO: f32 = 16.0;
/// Jatos de roda de um carro e da cena (os mais perto da câmera), e o intervalo entre avisos da roda, s.
const JATOS_DO_CARRO: usize = 24;
const JATOS: usize = 48;
const AVISO: f64 = 0.1;
/// O jato segue o mesmo enquanto a força não muda mais que esta razão nem o rumo passa deste cosseno.
const MESMA_FORCA: f32 = 1.25;
const MESMO_RUMO: f32 = 0.93;
/// Golpes mais perto que isto no lugar e no tempo contam como um só, m e s.
const JUNTO: (f32, f64) = (0.35, 0.09);
/// Quanto a pisada espera, no máximo, o pé desenhado chegar ao chão, s: correndo, o corpo na tela pisa um pouco
/// depois dos pés da simulação.
const ESPERA: f64 = 0.16;
/// Do tornozelo ao meio da sola, m, e a altura dele com o pé no chão, com folga, m.
const SOLA: f32 = 0.07;
const PE_BAIXO: f32 = 0.17;
/// Força abaixo da qual nada se levanta.
const FRACO: f32 = 0.04;
/// Pé mais fundo que isto na água já não bate na superfície, m.
const FUNDO: f32 = 0.9;
/// Chão molhado de chuva a partir daqui não solta poeira; e daqui para cima respinga água, 0..1.
const UMIDO: f32 = 0.35;
const ENCHARCADO: f32 = 0.6;

/// Quem bateu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum De {
    Pe,
    Roda,
    Batida,
    Raspao,
    Tiro,
}

/// Um golpe numa superfície.
#[derive(Clone, Copy, Debug)]
struct Golpe {
    de: De,
    ponto: Vec3,
    normal: Vec3,
    /// Para onde o que bateu ia, com o tamanho da inclinação do respingo (0 = reto).
    rumo: Vec3,
    /// 0 = nada, 1 = correndo ou caindo de um metro e tanto.
    forca: f32,
    /// Metade da largura do que bateu, m.
    raio: f32,
    /// O chão é de partículas, que respingam sozinhas.
    solto: bool,
    /// Bateu de face: o que salta sai em volta dela, e não de um ponto.
    em_volta: bool,
    /// Roda que gira: as rajadas dela saem juntas num [`Jato`].
    roda: Option<Roda>,
}

#[derive(Clone, Copy, Debug)]
struct Roda {
    carro: u64,
    qual: i64,
}

/// Uma rajada a desenhar.
struct Receita {
    def: EmissorDef,
    estilo: EstiloGota,
}

struct Rajada {
    def: Arc<EmissorDef>,
    estilo: EstiloGota,
    lugar: Vec3,
    gira: Quat,
    nasceu: f64,
    chave: u64,
}

/// O que uma roda solta enquanto anda no mesmo chão: um emissor que vai com ela.
struct Jato {
    def: Arc<EmissorDef>,
    estilo: EstiloGota,
    carro: u64,
    qual: i64,
    tipo: T,
    camada: usize,
    ralo: bool,
    forca: f32,
    dir: Vec3,
    gira: Quat,
    /// Instante e lugar de cada rajada, da mais nova para a mais velha, e o número da mais nova.
    rajadas: VecDeque<(f64, Vec3)>,
    numero: u32,
    /// A roda saiu do chão, ou foi para outro.
    parou: bool,
    chave: u64,
}

impl Jato {
    fn ultima(&self) -> (f64, Vec3) {
        self.rajadas.front().copied().unwrap_or_default()
    }
}

/// Águas que são só desenho: a do cenário e a dos rios com corrente.
#[derive(Default)]
struct Aguas {
    chave: Option<(u64, u64)>,
    margens: Vec<(String, Vec<Vec3>)>,
    rios: Vec<Tracado>,
}

impl Aguas {
    /// Nível e material da água por cima do chão em `p`.
    fn em(&mut self, q: &QuadroMundo, p: Vec3) -> Option<(f32, &str)> {
        let chave = Some((q.sessao, q.entidades.revisao));
        if self.chave != chave {
            self.chave = chave;
            self.margens = margens_das_aguas(q);
            self.rios = (q.entidades.lista.iter())
                .filter_map(|e| Tracado::com_corrente(e.def.as_deref()?))
                .collect();
        }
        if let Some(n) = self.rios.iter().find_map(|r| r.nivel_em(p)) {
            return Some((n, "agua"));
        }
        self.margens
            .iter()
            .find(|(_, m)| m.first().is_some_and(|a| a.y > p.y) && dentro(m, p))
            .map(|(material, m)| (m[0].y, material.as_str()))
    }
}

/// `p` está dentro do contorno, visto de cima.
fn dentro(m: &[Vec3], p: Vec3) -> bool {
    let mut sim = false;
    for (k, a) in m.iter().enumerate() {
        let b = m[(k + 1) % m.len()];
        if (a.z > p.z) != (b.z > p.z) && p.x < a.x + (p.z - a.z) / (b.z - a.z) * (b.x - a.x) {
            sim = !sim;
        }
    }
    sim
}

#[derive(Default)]
pub(super) struct Respingos {
    aguas: Aguas,
    /// Pisadas à espera do pé desenhado, e onde ele estava no quadro anterior.
    pisadas: Vec<(Acontecimento, Option<Vec3>)>,
    rajadas: VecDeque<Rajada>,
    jatos: Vec<Jato>,
    /// Lugar, instante e jeito dos últimos golpes.
    recentes: VecDeque<(Vec3, f64, T)>,
    conta: u64,
}

impl std::fmt::Debug for Respingos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Respingos")
            .field("rajadas", &self.rajadas.len())
            .field("jatos", &self.jatos.len())
            .finish_non_exhaustive()
    }
}

fn linear(c: [f32; 3]) -> Vec3 {
    Vec3::from_array(c.map(crate::debug::srgb_to_linear))
}

fn numero_do_nome(nome: &str) -> u64 {
    (nome.bytes()).fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Um golpe de `v` m/s de um pé ou de quem cai em pé.
fn forca_do_pe(v: f32) -> f32 {
    ((v - 0.6) / 5.0).clamp(0.0, 1.3)
}

/// Um golpe com esta energia, J: 10 J quase nada, 1 kJ forte, um carro no muro passa de 1.
fn forca_da_energia(j: f32) -> f32 {
    ((j.max(1.0).log10() - 0.6) / 3.2).clamp(0.0, 1.4)
}

/// O que cada lado de uma batida solta, sabendo no que bateu: metal só faísca em coisa dura, e madeira só
/// lasca em coisa firme.
fn contra(este: T, outro: T) -> T {
    let duro = matches!(outro, T::Faiscas | T::Po);
    let solta = |t: T| {
        matches!(
            t,
            T::Gotas | T::Lama | T::Graos | T::Poeira | T::Neve | T::Folhas
        )
    };
    match este {
        T::Faiscas if !duro => T::Nenhum,
        T::Lascas | T::Cacos | T::Po if solta(outro) => T::Nenhum,
        t => t,
    }
}

/// O que um golpe levanta deste material.
fn receitas(g: &Golpe, tipo: T, d: &MaterialDef, molhado: bool) -> Vec<Receita> {
    let r = &d.respingo;
    let f = g.forca;
    // as partículas da simulação já dão o grosso
    let meio = if g.solto { 0.6 } else { 1.0 };
    let n = |base: f32, mais: f32| {
        ((base + mais * f) * r.quantidade.clamp(0.0, 10.0) * meio * (f / 0.12).min(1.0)).round()
            as u32
    };
    // a altura vai com o quadrado da velocidade
    let v = |a: f32, b: f32| {
        let k = r.altura.clamp(0.0, 10.0).sqrt() * (0.35 + 0.65 * f);
        (a * k, b * k)
    };
    let cor = r.cor.map_or_else(
        || {
            linear(if molhado {
                d.visual.wet_color
            } else {
                d.visual.color
            })
        },
        linear,
    );
    let tinta = |c: Vec3, a: f32| Vec4::from((c, a)).to_array();
    let emissor = |rajada, vida, velocidade, cone, tamanho, c: Vec3, a: (f32, f32)| EmissorDef {
        rajada,
        vida,
        velocidade,
        cone,
        raio: g.raio,
        tamanho,
        cor_inicio: tinta(c, a.0),
        cor_fim: tinta(c, a.1),
        gravidade: 1.0,
        arrasto: 0.5,
        ..EmissorDef::default()
    };
    let nevoa = |rajada, vida, vel, tam: (f32, f32), c, a: f32| Receita {
        def: EmissorDef {
            gravidade: 0.02,
            arrasto: 3.2,
            ..emissor(rajada, vida, vel, 62.0, tam, c, (a, 0.0))
        },
        estilo: EstiloGota {
            uma_cor: true,
            ..EstiloGota::default()
        },
    };
    let com = |forma, alonga, def| Receita {
        def,
        estilo: EstiloGota {
            forma,
            alonga,
            ..EstiloGota::default()
        },
    };
    let mut out = Vec::new();
    match tipo {
        T::Nenhum => {}
        T::Gotas => {
            // a gota é quase só reflexo do céu
            let c = Vec3::new(0.70, 0.76, 0.80).lerp(cor, 0.08);
            // a coroa abre em anel em volta de quem bateu
            let mut coroa = com(
                FormaGota::Gota,
                0.022,
                emissor(
                    n(4.0, 38.0),
                    (0.22, 0.50),
                    v(1.5, 2.3),
                    38.0,
                    (0.017, 0.008),
                    c,
                    (0.85, 0.55),
                ),
            );
            coroa.def.raio = g.raio + 0.03;
            coroa.estilo.coroa = true;
            coroa.estilo.piso = true;
            out.push(coroa);
            // e umas poucas sobem mais
            let mut altas = com(
                FormaGota::Gota,
                0.018,
                emissor(
                    n(0.0, 12.0),
                    (0.30, 0.75),
                    v(1.4, 3.6),
                    24.0,
                    (0.021, 0.010),
                    c,
                    (0.9, 0.6),
                ),
            );
            altas.estilo.piso = true;
            out.push(altas);
            if f > 0.3 {
                let tam = (0.05, 0.16 + 0.14 * f);
                out.push(nevoa(n(1.0, 5.0), (0.16, 0.38), v(0.7, 1.7), tam, c, 0.16));
            }
        }
        T::Lama => {
            let grossa = emissor(
                n(2.0, 14.0),
                (0.30, 0.70),
                v(0.9, 2.8),
                50.0,
                (0.042, 0.030),
                cor,
                (1.0, 1.0),
            );
            out.push(com(FormaGota::Torrao, 0.012, grossa));
            let fina = emissor(
                n(2.0, 28.0),
                (0.25, 0.70),
                v(1.0, 3.7),
                44.0,
                (0.019, 0.012),
                cor,
                (1.0, 0.9),
            );
            out.push(com(FormaGota::Torrao, 0.016, fina));
        }
        T::Graos => {
            let graos = EmissorDef {
                arrasto: 0.9,
                ..emissor(
                    n(5.0, 95.0),
                    (0.25, 0.75),
                    v(1.1, 4.7),
                    38.0,
                    (0.018, 0.014),
                    // na sombra uns dos outros, os grãos no ar são mais escuros que a areia
                    cor * 0.8,
                    (1.0, 0.9),
                )
            };
            out.push(com(FormaGota::Torrao, 0.005, graos));
            if !molhado {
                let tam = (0.09, 0.34 + 0.36 * f);
                let clara = cor.lerp(Vec3::splat(0.85), 0.35);
                let sobe = v(0.5, 1.6);
                out.push(nevoa(n(1.5, 6.0), (0.35, 0.9), sobe, tam, clara, 0.34));
            }
        }
        T::Poeira => {
            let tam = (0.10, 0.42 + 0.50 * f);
            // poeira é mais clara que o torrão
            let clara = cor.lerp(Vec3::new(0.66, 0.56, 0.45), 0.50);
            let sobe = v(0.5, 1.9);
            out.push(nevoa(n(2.0, 9.0), (0.6, 1.6), sobe, tam, clara, 0.28));
            let torroes = emissor(
                n(0.0, 28.0),
                (0.25, 0.70),
                v(1.0, 3.4),
                46.0,
                (0.023, 0.018),
                cor,
                (1.0, 1.0),
            );
            out.push(com(FormaGota::Torrao, 0.0, torroes));
        }
        T::Neve => {
            let tam = (0.08, 0.34 + 0.36 * f);
            let sobe = v(0.6, 1.9);
            out.push(nevoa(n(1.5, 9.0), (0.4, 1.1), sobe, tam, cor, 0.30));
            let flocos = EmissorDef {
                arrasto: 2.0,
                gravidade: 0.7,
                ..emissor(
                    n(2.0, 36.0),
                    (0.35, 0.95),
                    v(1.0, 3.2),
                    48.0,
                    (0.020, 0.013),
                    cor,
                    (0.95, 0.7),
                )
            };
            out.push(com(FormaGota::Torrao, 0.0, flocos));
        }
        T::Folhas => {
            let folhas = EmissorDef {
                gravidade: 0.45,
                arrasto: 3.0,
                ..emissor(
                    n(0.0, 20.0),
                    (0.5, 1.3),
                    v(1.4, 4.2),
                    50.0,
                    (0.046, 0.040),
                    cor * 0.7,
                    (1.0, 0.9),
                )
            };
            out.push(com(FormaGota::Lamina, 0.0, folhas));
        }
        T::Lascas => {
            let lascas = emissor(
                n(0.0, 36.0),
                (0.35, 0.8),
                v(1.3, 4.2),
                44.0,
                (0.075, 0.068),
                cor,
                (1.0, 1.0),
            );
            out.push(com(FormaGota::Lamina, 0.0, lascas));
            let tam = (0.06, 0.24 + 0.2 * f);
            out.push(nevoa(n(0.0, 6.0), (0.25, 0.7), v(0.4, 1.3), tam, cor, 0.12));
        }
        T::Faiscas => {
            let faiscas = EmissorDef {
                aditivo: true,
                arrasto: 1.6,
                cor_inicio: [14.0, 8.6, 3.4, 1.0],
                cor_fim: [7.0, 2.0, 0.3, 0.0],
                ..emissor(
                    n(3.0, 48.0),
                    (0.14, 0.55),
                    v(2.0, 7.0),
                    52.0,
                    (0.011, 0.007),
                    cor,
                    (1.0, 0.0),
                )
            };
            out.push(com(FormaGota::Gota, 0.026, faiscas));
        }
        T::Po => {
            let tam = (0.08, 0.34 + 0.50 * f);
            let sobe = v(0.6, 2.0);
            let clara = cor.lerp(Vec3::splat(0.7), 0.25);
            out.push(nevoa(n(0.0, 14.0), (0.5, 1.3), sobe, tam, clara, 0.22));
            let pedrisco = emissor(
                n(0.0, 32.0),
                (0.25, 0.7),
                v(1.2, 4.0),
                50.0,
                (0.028, 0.024),
                clara,
                (1.0, 1.0),
            );
            out.push(com(FormaGota::Torrao, 0.0, pedrisco));
        }
        T::Cacos => {
            let cacos = emissor(
                n(0.0, 22.0),
                (0.3, 0.7),
                v(1.0, 3.4),
                50.0,
                (0.026, 0.022),
                cor,
                (0.8, 0.8),
            );
            out.push(com(FormaGota::Lamina, 0.0, cacos));
        }
    }
    if g.em_volta {
        for r in &mut out {
            r.estilo.coroa = true;
            r.def.cone = r.def.cone.max(58.0);
        }
    }
    if g.de == De::Roda {
        // o pneu pega mais chão do que a sola, e o joga com a velocidade do carro
        for r in &mut out {
            let k = if r.estilo.forma == FormaGota::Nevoa {
                // de um aviso para o outro o carro anda dois metros: as nuvens se emendam
                r.def.raio = 0.4;
                2.2
            } else {
                1.3
            };
            r.def.tamanho = (r.def.tamanho.0 * k, r.def.tamanho.1 * k);
            r.def.velocidade = (r.def.velocidade.0 * 1.4, r.def.velocidade.1 * 1.4);
            r.def.rajada = r.def.rajada * 3 / 2;
        }
    }
    out.retain(|r| r.def.rajada > 0);
    out
}

/// Meio da sola do pé que pisou, como está desenhado; `None` sem esqueleto com nome de pé, ou se tem patas.
fn pe_desenhado(q: &QuadroMundo, a: &Acontecimento) -> Option<Vec3> {
    let i = q.entidades.indice(&a.origem)?;
    let m = q.modelos.iter().find(|m| m.entidade == i)?;
    let esquerdo = match a.dados.get("pe")? {
        Value::Int(0) => true,
        Value::Int(1) => false,
        _ => return None,
    };
    if m.def
        .personagem
        .as_ref()?
        .pes
        .as_ref()
        .is_some_and(|p| p.patas > 0.0)
    {
        return None;
    }
    let no = world::ext::rigidos::pe_do_modelo(m.modelo.as_ref()?, esquerdo)?;
    let g = m.nos.de(&q.matrizes).get(no)?;
    let tornozelo = m.pose.matrix().transform_point3(g.w_axis.truncate());
    Some(tornozelo + a.vetor("rumo").unwrap_or(Vec3::ZERO) * SOLA)
}

/// O pé desenhado alcançou o lugar da pisada, ou já parou no chão.
fn chegou(pe: Vec3, antes: Option<Vec3>, pos: Vec3, a: &Acontecimento) -> bool {
    let rumo = a.vetor("rumo").unwrap_or(Vec3::ZERO);
    let falta = (pos - pe).dot(rumo);
    let baixo = pe.y - pos.y < PE_BAIXO;
    baixo && (falta < 0.05 || antes.is_some_and(|x| (pe - x).dot(rumo) < 0.012))
}

/// Onde e em que raio sai o que salta da batida de `id`: em volta da face, se ele caiu de chapa, ou do canto que
/// tocou.
fn face(q: &QuadroMundo, id: &str, ponto: Vec3, normal: Vec3) -> Option<(Vec3, f32, bool)> {
    let i = q.entidades.indice(id)?;
    let m = q.modelos.iter().find(|m| m.entidade == i)?;
    let gira = m.pose.rotation;
    let l = &m.modelo.as_ref()?.limites;
    let meia = l.size() * 0.5 * m.pose.scale.abs();
    let centro = m.pose.matrix().transform_point3(l.center());
    let eixos = [Vec3::X, Vec3::Y, Vec3::Z].map(|e| (gira * e).dot(normal).abs());
    let k = (0..3).max_by(|a, b| eixos[*a].total_cmp(&eixos[*b]))?;
    let raio = (meia[(k + 1) % 3].min(meia[(k + 2) % 3])).clamp(0.03, 1.2);
    if eixos[k] > 0.985 {
        // a quina passa do meio da face
        let raio = raio * 1.25;
        Some((centro - normal * (centro - ponto).dot(normal), raio, true))
    } else {
        Some((ponto, raio * 0.35, false))
    }
}

impl Respingos {
    pub(super) fn limpar(&mut self) {
        self.rajadas.clear();
        self.jatos.clear();
        self.pisadas.clear();
        self.recentes.clear();
    }

    /// O acontecimento interessa aos respingos.
    pub(super) fn interessa(tipo: &str) -> bool {
        matches!(
            tipo,
            "personagem.pisou"
                | "body.step"
                | "veiculo.rodou"
                | "contato.inicio"
                | "contato.mantido"
                | "physics.splash"
        )
    }

    pub(super) fn quadro(&mut self, m: &Momento<'_>, prontos: &[Acontecimento], c: &ExtractCache) {
        let agora = m.agora;
        self.rajadas
            .retain(|r| agora - r.nasceu < f64::from(r.def.vida.1));
        for j in &mut self.jatos {
            j.parou |= agora - j.ultima().0 > 1.6 * AVISO;
            let vida = f64::from(j.def.vida.1);
            j.rajadas
                .retain(|(t, _)| (0.0..vida).contains(&(agora - t)));
        }
        self.jatos.retain(|j| !j.rajadas.is_empty());
        self.recentes
            .retain(|(_, t, _)| (0.0..JUNTO.1).contains(&(agora - t)));
        let q = &*m.par.atual;
        let novas = prontos.iter().filter(|a| a.tipo == "personagem.pisou");
        self.pisadas.extend(novas.map(|a| (a.clone(), None)));
        for (mut a, antes) in std::mem::take(&mut self.pisadas) {
            let pe = (agora - a.tempo_s < ESPERA)
                .then(|| pe_desenhado(q, &a))
                .flatten();
            match (pe, a.vetor("pos")) {
                (Some(pe), Some(pos)) if !chegou(pe, antes, pos, &a) => {
                    self.pisadas.push((a, Some(pe)));
                }
                (Some(pe), Some(pos)) => {
                    // sai debaixo do pé que se vê
                    let lugar = pe.with_y(pos.y);
                    if lugar.distance(pos) < 0.35 {
                        a.dados.insert("pos".into(), Value::Vec3(lugar));
                    }
                    self.pisada(m, q, &a, c);
                }
                _ => self.pisada(m, q, &a, c),
            }
        }
        for a in prontos {
            match a.tipo.as_str() {
                "body.step" => self.pisada(m, q, a, c),
                "veiculo.rodou" => self.roda(m, q, a, c),
                "contato.inicio" | "contato.mantido" => self.batida(m, q, a),
                "physics.splash" => self.mergulho(m, q, a),
                _ => {}
            }
        }
    }

    fn material<'a>(q: &'a QuadroMundo, nome: &str) -> Option<&'a MaterialDef> {
        let id = q.materiais.try_id(nome)?;
        Some(q.materiais.get(id))
    }

    fn pisada(&mut self, m: &Momento<'_>, q: &QuadroMundo, a: &Acontecimento, c: &ExtractCache) {
        let Some(pos) = a.vetor("pos") else {
            return;
        };
        let e = q.entidade(&a.origem);
        let v = match a.numero("velocidade") {
            Some(v) => v,
            // o corpo articulado só diz onde pisou; o híbrido já disse tudo em `personagem.pisou`
            None if e.is_some_and(|e| e.0.articulado.is_some()) => {
                e.map_or(0.0, |e| e.1.velocidade.length())
            }
            None => return,
        };
        let rumo = a.vetor("rumo").unwrap_or(Vec3::ZERO);
        let g = Golpe {
            de: De::Pe,
            ponto: pos,
            normal: Vec3::Y,
            rumo: rumo * (v * 0.06).min(0.35),
            forca: forca_do_pe(v),
            raio: 0.045,
            solto: a.sim("solto"),
            em_volta: false,
            roda: None,
        };
        self.no_chao(m, q, a, g, c);
    }

    fn roda(&mut self, m: &Momento<'_>, q: &QuadroMundo, a: &Acontecimento, c: &ExtractCache) {
        let (Some(pos), Some(v)) = (a.vetor("pos"), a.numero("velocidade")) else {
            return;
        };
        let patina = if a.sim("derrapando") { 0.35 } else { 0.0 };
        let g = Golpe {
            de: De::Roda,
            ponto: pos,
            normal: a.vetor("normal").unwrap_or(Vec3::Y).normalize_or(Vec3::Y),
            // o pneu joga para trás
            rumo: a.vetor("rumo").unwrap_or(Vec3::ZERO) * -0.7,
            forca: (v / 22.0 + patina).min(1.2),
            raio: a.numero("largura").unwrap_or(0.1).clamp(0.02, 0.4),
            solto: a.sim("solto"),
            em_volta: false,
            roda: Some(Roda {
                carro: numero_do_nome(&a.origem),
                qual: a.numero("roda").unwrap_or(0.0) as i64,
            }),
        };
        self.no_chao(m, q, a, g, c);
    }

    /// Pé ou roda: a água por cima do chão e a chuva mudam o que salta.
    fn no_chao(
        &mut self,
        m: &Momento<'_>,
        q: &QuadroMundo,
        a: &Acontecimento,
        mut g: Golpe,
        c: &ExtractCache,
    ) {
        if g.forca < FRACO || g.ponto.distance(m.pose.position) > LONGE {
            return;
        }
        if let Some((nivel, material)) = self.aguas.em(q, g.ponto) {
            if nivel - g.ponto.y < FUNDO
                && let Some(d) = Self::material(q, material)
            {
                g.ponto.y = nivel;
                g.solto = false;
                self.soltar(m, g, d.tipo_do_respingo(), d, false);
            }
            return;
        }
        let Some(d) = Self::material(q, a.texto("material")) else {
            return;
        };
        if let Some(topo) = a.numero("topo") {
            if topo - g.ponto.y > FUNDO {
                return;
            }
            g.ponto.y = topo.max(g.ponto.y);
        }
        let mut tipo = d.tipo_do_respingo();
        let mut molhado = a.numero("umidade").is_some_and(|u| u > UMIDO);
        if !g.solto {
            let chuva = c.molhado_em(g.ponto);
            if chuva > UMIDO && !ha_teto(q, g.ponto) {
                molhado = true;
                if chuva > ENCHARCADO && !matches!(tipo, T::Gotas | T::Lama | T::Neve | T::Folhas) {
                    // a película de água no piso, e a terra que já é barro
                    let agua = Self::material(q, "agua");
                    match (tipo, agua) {
                        (T::Poeira | T::Graos, _) => tipo = T::Lama,
                        (_, Some(agua)) => {
                            g.forca *= 0.5;
                            self.soltar(m, g, T::Gotas, agua, true);
                            return;
                        }
                        _ => {}
                    }
                }
            }
        }
        if tipo == T::Poeira
            && !g.solto
            && capim_em(q, g.ponto)
            && let Some(capim) = Self::material(q, "grama")
        {
            // o capim cobre a terra: solta folhas, e poeira só quando algo o arranca
            self.soltar(m, g, T::Folhas, capim, molhado);
            g.forca = (g.forca - 0.7).max(0.0);
        }
        if molhado && tipo == T::Poeira {
            (tipo, g.forca) = (T::Lama, g.forca * 0.6);
        }
        // sola e borracha não tiram lasca nem faísca, e a pedra limpa só solta pó numa queda ou derrapada
        match tipo {
            T::Lascas | T::Faiscas | T::Cacos => return,
            T::Po => g.forca = (g.forca - 0.75).max(0.0),
            _ => {}
        }
        self.soltar(m, g, tipo, d, molhado);
    }

    fn batida(&mut self, m: &Momento<'_>, q: &QuadroMundo, a: &Acontecimento) {
        let (Some(ponto), Some(v), Some(j)) =
            (a.vetor("pos"), a.numero("velocidade"), a.numero("impulso"))
        else {
            return;
        };
        let raspa = a.tipo == "contato.mantido";
        if v.abs() < if raspa { 2.0 } else { 0.8 } || ponto.distance(m.pose.position) > LONGE {
            return;
        }
        // os pés de quem anda têm o aviso deles
        let anda = |id: &str| {
            q.entidade(id)
                .and_then(|(e, _)| e.modelo.as_ref())
                .is_some_and(|m| m.personagem.is_some())
        };
        if anda(&a.origem) && !raspa && v < 2.5 {
            return;
        }
        let (Some(x), Some(y)) = (
            Self::material(q, a.texto("material")),
            Self::material(q, a.texto("material_alvo")),
        ) else {
            return;
        };
        let energia = 0.5 * v.abs() * j.abs();
        let forca = if raspa {
            (v.abs() / 14.0).min(0.7) * (a.numero("forca").unwrap_or(0.0) / 400.0).min(1.0)
        } else {
            forca_da_energia(energia)
        };
        let normal = a.vetor("normal").unwrap_or(Vec3::Y).normalize_or(Vec3::Y);
        // o contato entre dois corpos pode vir com a normal de qualquer lado: vale a que sobe
        let normal = if normal.y < -0.2 { -normal } else { normal };
        let (lugar, raio, em_volta) = [&a.origem, &a.alvo]
            .into_iter()
            .filter_map(|id| face(q, id, ponto, normal))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|_| !raspa)
            .unwrap_or((ponto, 0.03 + 0.05 * forca, false));
        let g = Golpe {
            de: if raspa { De::Raspao } else { De::Batida },
            ponto: lugar,
            normal,
            rumo: a.vetor("deslize").unwrap_or(Vec3::ZERO).normalize_or_zero() * 0.8,
            forca,
            raio,
            solto: false,
            em_volta,
            roda: None,
        };
        let (tx, ty) = (x.tipo_do_respingo(), y.tipo_do_respingo());
        self.soltar(m, g, contra(ty, tx), y, false);
        if tx != ty {
            self.soltar(m, g, contra(tx, ty), x, false);
        }
    }

    /// Líquido da simulação que bateu forte. Só conta perto de quem se move: cachoeira e onda já têm o delas.
    fn mergulho(&mut self, m: &Momento<'_>, q: &QuadroMundo, a: &Acontecimento) {
        let (Some(ponto), Some(v)) = (a.vetor("pos"), a.numero("velocidade")) else {
            return;
        };
        if v < 1.8 || ponto.distance(m.pose.position) > LONGE {
            return;
        }
        let perto = q.entidades.lista.iter().zip(&q.estados).any(|(e, s)| {
            s.velocidade.length_squared() > 1.5
                && s.posicao.distance_squared(ponto) < 4.0
                && e.modelo
                    .as_ref()
                    .is_none_or(|m| m.personagem.is_none() || s.velocidade.y < -2.5)
        });
        let Some(d) = Self::material(q, a.texto("material")).filter(|_| perto) else {
            return;
        };
        let g = Golpe {
            de: De::Batida,
            ponto,
            normal: Vec3::Y,
            rumo: Vec3::ZERO,
            forca: (v / 7.0).min(1.2),
            raio: 0.10,
            solto: true,
            em_volta: false,
            roda: None,
        };
        self.soltar(m, g, d.tipo_do_respingo(), d, false);
    }

    /// Tiro ou lâmina. `false` = este material segue com o efeito de sempre.
    pub(super) fn tiro(
        &mut self,
        m: &Momento<'_>,
        a: &Acontecimento,
        ponto: Vec3,
        sai: Vec3,
    ) -> bool {
        let q = &*m.par.atual;
        let Some(d) = Self::material(q, a.texto("material")) else {
            return false;
        };
        let t = d.tipo_do_respingo();
        if !matches!(
            t,
            T::Gotas | T::Lama | T::Graos | T::Neve | T::Folhas | T::Lascas
        ) {
            return false;
        }
        let g = Golpe {
            de: De::Tiro,
            ponto,
            normal: sai,
            rumo: Vec3::ZERO,
            forca: 0.75,
            raio: 0.012,
            solto: false,
            em_volta: false,
            roda: None,
        };
        self.soltar(m, g, t, d, false);
        true
    }

    /// Lâmina, machado ou punho que encontrou o cenário.
    pub(super) fn golpe(&mut self, m: &Momento<'_>, a: &Acontecimento) {
        let q = &*m.par.atual;
        let (Some(ponto), Some(normal), Some(d)) = (
            a.vetor("ponto"),
            a.vetor("normal"),
            Self::material(q, a.texto("material")),
        ) else {
            return;
        };
        let g = Golpe {
            de: De::Tiro,
            ponto,
            normal: normal.normalize_or(Vec3::Y),
            rumo: Vec3::ZERO,
            forca: 0.6,
            raio: 0.03,
            solto: false,
            em_volta: false,
            roda: None,
        };
        let t = d.tipo_do_respingo();
        self.soltar(m, g, t, d, false);
        // o fio em coisa dura também faísca
        if t == T::Po
            && a.texto("tipo") == "corte"
            && let Some(ferro) = Self::material(q, "ferro")
        {
            self.soltar(m, g, T::Faiscas, ferro, false);
        }
    }

    fn soltar(&mut self, m: &Momento<'_>, g: Golpe, tipo: T, d: &MaterialDef, molhado: bool) {
        let longe = g.ponto.distance(m.pose.position);
        if tipo == T::Nenhum || g.forca < FRACO || longe > LONGE {
            return;
        }
        if let Some(roda) = g.roda {
            self.jorrar(m.agora, roda, &g, tipo, d, molhado, longe > RALO);
            return;
        }
        // dois pés que caem juntos são dois; dez contatos da mesma peça, um
        if g.de != De::Pe
            && self
                .recentes
                .iter()
                .any(|(p, _, t)| *t == tipo && p.distance(g.ponto) < JUNTO.0)
        {
            return;
        }
        self.recentes.push_back((g.ponto, m.agora, tipo));
        let dir = (g.normal + g.rumo).normalize_or(Vec3::Y);
        for mut r in receitas(&g, tipo, d, molhado) {
            if longe > RALO {
                r.def.rajada = r.def.rajada.div_ceil(2);
            }
            self.conta += 1;
            if self.rajadas.len() >= RAJADAS {
                self.rajadas.pop_front();
            }
            // pequenas diferenças de uma pisada para outra
            let torto = sorteio(self.conta) - 0.5;
            let gira = Quat::from_rotation_arc(Vec3::Y, dir) * Quat::from_rotation_y(torto * 6.0);
            self.rajadas.push_back(Rajada {
                def: Arc::new(r.def),
                estilo: r.estilo,
                lugar: g.ponto + g.normal * 0.01,
                gira,
                nasceu: m.agora,
                chave: 0x7e59_1460_0000_0000 + self.conta,
            });
        }
    }

    /// Mais uma rajada nos jatos desta roda, ou jatos novos se o que ela solta mudou.
    #[allow(clippy::too_many_arguments)]
    fn jorrar(
        &mut self,
        agora: f64,
        roda: Roda,
        g: &Golpe,
        tipo: T,
        d: &MaterialDef,
        molhado: bool,
        ralo: bool,
    ) {
        let dir = (g.normal + g.rumo).normalize_or(Vec3::Y);
        let lugar = g.ponto + g.normal * 0.01;
        for (camada, r) in receitas(g, tipo, d, molhado).into_iter().enumerate() {
            let cheio =
                self.jatos.iter().filter(|j| j.carro == roda.carro).count() >= JATOS_DO_CARRO;
            let atual = self.jatos.iter_mut().find(|j| {
                !j.parou
                    && (j.carro, j.qual, j.tipo, j.camada) == (roda.carro, roda.qual, tipo, camada)
            });
            if let Some(j) = atual {
                let k = g.forca / j.forca;
                let mesmo = j.ralo == ralo
                    && (1.0 / MESMA_FORCA..MESMA_FORCA).contains(&k)
                    && j.dir.dot(dir) > MESMO_RUMO;
                if mesmo || cheio {
                    j.rajadas.push_front((agora, lugar));
                    j.numero += 1;
                    continue;
                }
                j.parou = true;
            }
            if cheio {
                // sai o que já não solta nada há mais tempo; sem nenhum desses, esta camada fica de fora
                let parado = (self.jatos.iter()).position(|j| j.parou && j.carro == roda.carro);
                let Some(k) = parado else {
                    continue;
                };
                self.jatos.remove(k);
            }
            let mut def = r.def;
            if ralo {
                def.rajada = def.rajada.div_ceil(2);
            }
            self.conta += 1;
            self.jatos.push(Jato {
                def: Arc::new(def),
                estilo: r.estilo,
                carro: roda.carro,
                qual: roda.qual,
                tipo,
                camada,
                ralo,
                forca: g.forca,
                dir,
                gira: Quat::from_rotation_arc(Vec3::Y, dir),
                rajadas: [(agora, lugar)].into(),
                numero: 0,
                parou: false,
                chave: 0x7e59_1460_0000_0000 + self.conta,
            });
        }
    }

    pub(super) fn desenhar(&self, agora: f64, olho: Vec3, cena: &mut RenderScene) {
        let mut jatos: Vec<_> = self.jatos.iter().collect();
        if jatos.len() > JATOS {
            let longe = |j: &Jato| j.ultima().1.distance_squared(olho);
            jatos.sort_by(|a, b| longe(a).total_cmp(&longe(b)));
            jatos.truncate(JATOS);
        }
        cena.emissores
            .extend(jatos.into_iter().map(|j| EmissorCena {
                chave: j.chave,
                def: j.def.clone(),
                textura: None,
                transform: sim_core::Transform {
                    translation: j.ultima().1,
                    rotation: j.gira,
                    ..Default::default()
                },
                tempo: agora,
                ligado_em: None,
                desligado_em: None,
                rajadas: Vec::new(),
                seguidas: Some(Seguidas {
                    numero: j.numero,
                    quais: j.rajadas.iter().copied().collect(),
                }),
                estilo: j.estilo,
            }));
        cena.emissores
            .extend(self.rajadas.iter().map(|r| EmissorCena {
                chave: r.chave,
                def: r.def.clone(),
                textura: None,
                transform: sim_core::Transform {
                    translation: r.lugar,
                    rotation: r.gira,
                    ..Default::default()
                },
                tempo: agora,
                ligado_em: None,
                desligado_em: None,
                rajadas: vec![r.nasceu],
                seguidas: None,
                estilo: r.estilo,
            }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golpe(v: f32) -> Golpe {
        Golpe {
            de: De::Pe,
            ponto: Vec3::ZERO,
            normal: Vec3::Y,
            rumo: Vec3::ZERO,
            forca: forca_do_pe(v),
            raio: 0.05,
            solto: false,
            em_volta: false,
            roda: None,
        }
    }

    fn quantas(v: f32, tipo: T, d: &MaterialDef) -> u32 {
        receitas(&golpe(v), tipo, d, false)
            .iter()
            .map(|r| r.def.rajada)
            .sum()
    }

    /// Pisar devagar quase não levanta nada; correr levanta muito mais, e mais alto.
    #[test]
    fn a_quantidade_e_a_altura_saem_da_forca() {
        let lib = materials::MaterialRegistry::builtin();
        for nome in ["agua", "lama", "areia", "terra", "neve", "grama"] {
            let d = lib.get(lib.id(nome));
            let t = d.tipo_do_respingo();
            let [devagar, andando, correndo] = [0.7, 1.4, 5.0].map(|v| quantas(v, t, d));
            assert!(devagar <= 3, "{nome}: {devagar} devagar");
            assert!(
                correndo >= 3 * andando.max(2),
                "{nome}: {andando} andando, {correndo} correndo"
            );
            let alto = |v: f32| receitas(&golpe(v), t, d, false)[0].def.velocidade.1;
            assert!(alto(5.0) > 1.4 * alto(1.4), "{nome}");
        }
    }

    #[test]
    fn o_material_manda_na_quantidade_e_na_altura() {
        let lib = materials::MaterialRegistry::builtin();
        let mut d = lib.get(lib.id("areia")).clone();
        let normal = quantas(4.0, T::Graos, &d);
        d.respingo.quantidade = 2.0;
        assert!(quantas(4.0, T::Graos, &d) > normal * 3 / 2);
        d.respingo.quantidade = 0.0;
        assert_eq!(quantas(4.0, T::Graos, &d), 0);
    }

    /// Correndo, a pisada sai quando o pé que se vê chega ao lugar dela, e não antes.
    #[test]
    fn a_pisada_espera_o_pe_desenhado() {
        let a = Acontecimento {
            dados: [("rumo".to_string(), Value::Vec3(Vec3::X))].into(),
            ..Default::default()
        };
        let pos = Vec3::X;
        let pe = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        // ainda no ar, atrás, e avançando
        assert!(!chegou(pe(0.6, 0.25), None, pos, &a));
        assert!(!chegou(pe(0.75, 0.12), Some(pe(0.6, 0.25)), pos, &a));
        // no lugar, ou parado antes dele
        assert!(chegou(pe(0.97, 0.1), Some(pe(0.85, 0.12)), pos, &a));
        assert!(chegou(pe(0.8, 0.1), Some(pe(0.795, 0.1)), pos, &a));
    }

    /// A roda que segue no mesmo chão é um emissor só por camada, e o carro não passa do teto dele.
    #[test]
    fn a_roda_solta_de_um_emissor_que_anda() {
        let lib = materials::MaterialRegistry::builtin();
        let d = lib.get(lib.id("terra"));
        let mut r = Respingos::default();
        let aviso = |r: &mut Respingos, t: f64, qual, rumo: Vec3| {
            let g = Golpe {
                de: De::Roda,
                ponto: rumo * 12.0 * t as f32,
                rumo: rumo * -0.7,
                ..golpe(3.0)
            };
            let roda = Roda { carro: 7, qual };
            r.jorrar(t, roda, &g, T::Poeira, d, false, false);
        };
        for k in 0..20 {
            aviso(&mut r, f64::from(k) * AVISO, 0, Vec3::X);
        }
        assert_eq!(r.jatos.len(), 2, "poeira e torrões");
        assert_eq!((r.jatos[0].rajadas.len(), r.jatos[0].numero), (20, 19));
        for k in 20..80 {
            let a = k as f32;
            for qual in 0..4 {
                aviso(
                    &mut r,
                    f64::from(k) * AVISO,
                    qual,
                    Vec3::new(a.cos(), 0.0, a.sin()),
                );
            }
        }
        assert_eq!(r.jatos.len(), JATOS_DO_CARRO);
        let mut cena = RenderScene::default();
        r.desenhar(8.0, Vec3::ZERO, &mut cena);
        assert_eq!(cena.emissores.len(), JATOS_DO_CARRO);
    }

    #[test]
    fn metal_so_faisca_em_coisa_dura() {
        assert_eq!(contra(T::Faiscas, T::Po), T::Faiscas);
        assert_eq!(contra(T::Faiscas, T::Lascas), T::Nenhum);
        assert_eq!(contra(T::Lascas, T::Faiscas), T::Lascas);
        assert_eq!(contra(T::Lascas, T::Lama), T::Nenhum);
        assert_eq!(contra(T::Lama, T::Faiscas), T::Lama);
    }
}
