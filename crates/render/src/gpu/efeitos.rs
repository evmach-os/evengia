//! Transparentes: ordem única de trás para frente entre água, gás, modelos, sprites e emissores,
//! e os lotes de partículas dos emissores.

use super::types::{EmissorUniform, RASTRO, SpriteInstance};
use crate::hibridos::{EmissorCena, SpriteCena};
use glam::{Quat, Vec3};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Range;

/// Máximo de partículas por lote de emissor.
const LOTE_MAX: u32 = 20_000;

/// O que um item transparente desenha (índice na lista do tipo).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tipo {
    Agua,
    Gas,
    Modelo,
    Sprite,
    Emissor,
    Chama,
}

/// Item transparente do quadro.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Item {
    /// Camada (só separa no 2D).
    pub camada: i32,
    /// Distância ao longo da vista, m.
    pub fundo: f32,
    pub tipo: Tipo,
    pub indice: u32,
}

/// Do mais longe para o mais perto; no 2D a camada manda e, no empate, a ordem da cena.
pub(crate) fn ordenar(itens: &mut [Item], plano: bool) {
    itens.sort_by(|a, b| {
        let camada = if plano {
            a.camada.cmp(&b.camada)
        } else {
            Ordering::Equal
        };
        camada
            .then(b.fundo.total_cmp(&a.fundo))
            .then(a.camada.cmp(&b.camada))
            .then((a.tipo as u8).cmp(&(b.tipo as u8)))
            .then(a.indice.cmp(&b.indice))
    });
}

/// Sequência de itens do mesmo tipo (posições na lista ordenada).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Lote {
    pub tipo: Tipo,
    pub itens: Range<usize>,
}

/// Divide a lista ordenada em lotes. `junta(a, b)` diz se dois sprites vizinhos usam a mesma
/// imagem; água, modelos e emissores saem um a um.
pub(crate) fn lotes(itens: &[Item], junta: impl Fn(u32, u32) -> bool) -> Vec<Lote> {
    let mut out: Vec<Lote> = Vec::new();
    for (k, i) in itens.iter().enumerate() {
        if let Some(l) = out.last_mut() {
            let continua = l.tipo == i.tipo
                && match i.tipo {
                    Tipo::Gas => true,
                    Tipo::Sprite => junta(itens[k - 1].indice, i.indice),
                    _ => false,
                };
            if continua {
                l.itens.end = k + 1;
                continue;
            }
        }
        out.push(Lote {
            tipo: i.tipo,
            itens: k..k + 1,
        });
    }
    out
}

/// Sprite na GPU.
pub(crate) fn sprite(s: &SpriteCena) -> SpriteInstance {
    SpriteInstance {
        centro: s.centro.extend(f32::from(s.destaque.code())).to_array(),
        direita: s
            .direita
            .extend(if s.voltado { 1.0 } else { 0.0 })
            .to_array(),
        cima: s.cima.extend(0.0).to_array(),
        uv: s.uv,
        cor: s.cor,
    }
}

/// Posições recentes dos emissores: a partícula nasce onde o emissor estava.
#[derive(Default)]
pub(crate) struct Rastros {
    pontos: BTreeMap<u64, (Vec<(f64, Vec3)>, u64)>,
    quadro: u64,
}

impl Rastros {
    pub(crate) fn comecar(&mut self) {
        self.quadro += 1;
        let q = self.quadro;
        self.pontos.retain(|_, (_, uso)| *uso + 2 > q);
    }

    /// Registra a posição atual e devolve o rastro, do mais novo ao mais velho.
    fn seguir(&mut self, e: &EmissorCena) -> [[f32; 4]; RASTRO] {
        let agora = e.transform.translation;
        let (v, uso) = self.pontos.entry(e.chave).or_default();
        *uso = self.quadro;
        // tempo voltou (desfazer, recomeço): o rastro antigo não vale
        if v.last().is_some_and(|(t, _)| *t > e.tempo) {
            v.clear();
        }
        let vida = f64::from(e.def.vida.0.max(e.def.vida.1).max(0.01));
        let passo = vida / (RASTRO - 3) as f64;
        // o penúltimo fica fixo e o último acompanha o emissor, até valer um ponto novo
        let n = v.len();
        if n >= 2 && v[n - 1].0 - v[n - 2].0 < passo {
            v[n - 1] = (e.tempo, agora);
        } else {
            v.push((e.tempo, agora));
        }
        if v.len() > RASTRO {
            v.remove(0);
        }
        let mut out = [[0.0; 4]; RASTRO];
        for k in 0..RASTRO {
            let (t, p) = v[v.len().saturating_sub(1 + k)];
            out[k] = p.extend((e.tempo - t).max(0.0) as f32).to_array();
        }
        out
    }

    /// Lotes do emissor neste instante: a emissão contínua e uma por rajada viva.
    pub(crate) fn lotes(&mut self, e: &EmissorCena) -> Vec<EmissorUniform> {
        let d = &e.def;
        let rastro = match &e.seguidas {
            // cada rajada sai do lugar dela
            Some(s) => std::array::from_fn(|k| {
                let quais = &s.quais[..s.quais.len().min(RASTRO)];
                let (t, p) = (quais.get(k).or(quais.last())).copied().unwrap_or_default();
                p.extend((e.tempo - t) as f32).to_array()
            }),
            None => self.seguir(e),
        };
        let (vida0, vida1) = (
            d.vida.0.min(d.vida.1).max(0.01),
            d.vida.0.max(d.vida.1).max(0.01),
        );
        let solta = u32::from(!e.estilo.em_ordem());
        let base = EmissorUniform {
            rastro,
            rotacao: e.transform.rotation.normalize().to_array(),
            vida_vel: [vida0, vida1, d.velocidade.0, d.velocidade.1],
            forma: [
                d.cone.clamp(0.0, 180.0).to_radians().cos(),
                d.raio.max(0.0),
                -9.81 * d.gravidade,
                d.arrasto.max(0.0),
            ],
            tamanho: [
                d.tamanho.0,
                d.tamanho.1,
                if d.aditivo { 1.0 } else { 0.0 },
                if e.textura.is_some() { 1.0 } else { 0.0 },
            ],
            cor_inicio: d.cor_inicio,
            cor_fim: d.cor_fim,
            tempo: [0.0; 4],
            conta: [0, RASTRO as u32, 0, solta],
            estilo: e.estilo.para_o_shader(),
        };
        let semente = (e.chave ^ (e.chave >> 32)) as u32;
        let mut out = Vec::new();
        if let Some(ini) = e.ligado_em.filter(|_| d.taxa > 0.0) {
            let taxa = f64::from(d.taxa);
            let ligado = e.tempo - ini;
            // quanto tempo a emissão durou até agora
            let mut ate = e.desligado_em.map_or(ligado, |f| (f - ini).min(ligado));
            if d.duracao > 0.0 {
                ate = ate.min(f64::from(d.duracao));
            }
            if ligado >= 0.0 && ate >= 0.0 {
                let ultima = (ate * taxa).floor();
                let idade = ligado - ultima / taxa;
                let vivas = (f64::from(vida1) - idade) * taxa;
                let n = (vivas.floor() + 1.0).clamp(0.0, ultima + 1.0) as u32;
                if n > 0 && idade < f64::from(vida1) {
                    out.push(EmissorUniform {
                        tempo: [idade as f32, (1.0 / taxa) as f32, 0.0, 0.0],
                        conta: [
                            semente.wrapping_add(ultima as u64 as u32),
                            RASTRO as u32,
                            n.min(LOTE_MAX),
                            solta,
                        ],
                        ..base
                    });
                }
            }
        }
        if let Some(s) = &e.seguidas {
            let quantas = s.quais.len().min(RASTRO) as u32;
            if d.rajada > 0 && quantas > 0 {
                out.push(EmissorUniform {
                    tempo: [0.0, 0.0, 0.0, d.rajada as f32],
                    conta: [
                        semente.wrapping_add(s.numero.wrapping_mul(d.rajada)),
                        RASTRO as u32,
                        (quantas * d.rajada).min(LOTE_MAX),
                        solta,
                    ],
                    ..base
                });
            }
            return out;
        }
        for t in &e.rajadas {
            let idade = e.tempo - t;
            if d.rajada == 0 || !(0.0..f64::from(vida1)).contains(&idade) {
                continue;
            }
            let s = (t.to_bits() ^ (t.to_bits() >> 32)) as u32;
            out.push(EmissorUniform {
                tempo: [idade as f32, 0.0, 0.0, 0.0],
                conta: [
                    semente.wrapping_add(s.wrapping_mul(0x9e37_79b9)),
                    RASTRO as u32,
                    d.rajada.min(LOTE_MAX),
                    solta,
                ],
                ..base
            });
        }
        out
    }
}

fn pcg(v: u32) -> u32 {
    let e = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    let w = ((e >> ((e >> 28) + 4)) ^ e).wrapping_mul(277_803_737);
    (w >> 22) ^ w
}

/// `hash1u` de `common.wgsl`.
fn sorteio(v: u32) -> f32 {
    pcg(v) as f32 * (1.0 / 4_294_967_295.0)
}

/// Centro da partícula `k` de um lote, ou `None` se ela não está viva. A mesma conta de
/// `vs_emissor`, só para a ordem de desenho.
fn centro_da_particula(u: &EmissorUniform, k: u32, plano: bool) -> Option<Vec3> {
    let continua = u.tempo[1] > 0.0;
    let cada = u.tempo[3] as u32;
    let (idade, s) = if let Some(r) = k.checked_div(cada) {
        let s = u.conta[0].wrapping_sub(r * cada).wrapping_add(k % cada);
        (u.rastro[r as usize][3], s)
    } else {
        let s = if continua {
            u.conta[0].wrapping_sub(k)
        } else {
            u.conta[0].wrapping_add(k)
        };
        (u.tempo[0] + k as f32 * u.tempo[1], s)
    };
    let s = s.wrapping_mul(8);
    let h = |n: u32| sorteio(s.wrapping_add(n));
    let misto = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let vida = misto(u.vida_vel[0], u.vida_vel[1], h(0));
    if idade < 0.0 || idade >= vida {
        return None;
    }
    let tau = std::f32::consts::TAU;
    let [cone, raio, gravidade, arrasto] = u.forma;
    let mut dir = {
        let phi = h(1) * tau;
        let c = misto(1.0, cone, h(2));
        let seno = (1.0 - c * c).max(0.0).sqrt();
        Vec3::new(seno * phi.cos(), c, seno * phi.sin())
    };
    if plano {
        let a = cone.clamp(-1.0, 1.0).acos() * (h(2) * 2.0 - 1.0);
        dir = Vec3::new(a.sin(), a.cos(), 0.0);
    }
    let coroa = u.estilo[1] > 0.5 && !plano;
    let phi = h(1) * tau;
    if coroa {
        let c = (cone + (h(2) - 0.5) * 0.22).clamp(0.0, 1.0);
        let seno = (1.0 - c * c).sqrt();
        dir = Vec3::new(seno * phi.cos(), c, seno * phi.sin());
    }
    let rotacao = Quat::from_array(u.rotacao);
    let dir = rotacao * dir;
    let cz = h(4) * 2.0 - 1.0;
    let az = h(5) * tau;
    let sz = (1.0 - cz * cz).max(0.0).sqrt();
    let mut ini = Vec3::new(sz * az.cos(), sz * az.sin(), cz) * (raio * h(3).cbrt());
    if plano {
        ini.z = 0.0;
    }
    if coroa {
        ini = rotacao * Vec3::new(phi.cos(), 0.0, phi.sin()) * (raio * (0.8 + 0.4 * h(3)));
    }
    let v0 = dir * misto(u.vida_vel[2], u.vida_vel[3], h(6));
    let g = Vec3::Y * gravidade;
    let desloc = if arrasto > 1e-3 {
        let q = (1.0 - (-arrasto * idade).exp()) / arrasto;
        v0 * q + g * ((idade - q) / arrasto)
    } else {
        v0 * idade + g * (idade * idade * 0.5)
    };
    if u.estilo[2] > 0.5 && (ini + desloc).dot(rotacao * Vec3::Y) < -0.01 {
        return None;
    }
    // onde o emissor estava quando ela nasceu
    let ponto = |r: &[f32; 4]| Vec3::new(r[0], r[1], r[2]);
    let fim = u.rastro.iter().position(|r| idade <= r[3]);
    let origem = match fim {
        Some(0) => ponto(&u.rastro[0]),
        Some(i) => {
            let (a, b) = (&u.rastro[i - 1], &u.rastro[i]);
            let t = ((idade - a[3]) / (b[3] - a[3]).max(1e-5)).clamp(0.0, 1.0);
            ponto(a).lerp(ponto(b), t)
        }
        None => ponto(&u.rastro[RASTRO - 1]),
    };
    Some(origem + ini + desloc)
}

/// Acrescenta a `out` as partículas vivas do lote na ordem de desenho e devolve quantas. O
/// aditivo e as soltas ([`crate::hibridos::EstiloGota::em_ordem`]) não dependem da ordem; o resto vai da mais longe para a mais perto.
pub(crate) fn ordem_do_lote(
    u: &EmissorUniform,
    plano: bool,
    olho: Vec3,
    frente: Vec3,
    chaves: &mut Vec<(f32, u32)>,
    out: &mut Vec<u32>,
) -> u32 {
    let n = u.conta[2];
    if u.conta[3] == 1 && u.tempo[3] > 0.0 {
        // a mais velha nasceu mais longe ou mais perto que a mais nova: basta isso
        let [novo, velho] = [0, RASTRO - 1].map(|i| Vec3::from_slice(&u.rastro[i]).dot(frente));
        if velho > novo {
            out.extend((0..n).rev());
        } else {
            out.extend(0..n);
        }
        return n;
    }
    if u.tamanho[2] > 0.5 || u.conta[3] == 1 {
        out.extend(0..n);
        return n;
    }
    chaves.clear();
    chaves.extend((0..n).filter_map(|k| {
        let p = centro_da_particula(u, k, plano)?;
        Some(((p - olho).dot(frente), k))
    }));
    // empate (2D): a mais velha atrás
    let mais_velha = |a: u32, b: u32| b.cmp(&a);
    chaves.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| mais_velha(a.1, b.1)));
    out.extend(chaves.iter().map(|c| c.1));
    chaves.len() as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use world::scene::EmissorDef;

    fn item(tipo: Tipo, indice: u32, fundo: f32, camada: i32) -> Item {
        Item {
            camada,
            fundo,
            tipo,
            indice,
        }
    }

    #[test]
    fn do_mais_longe_para_o_mais_perto() {
        let mut v = vec![
            item(Tipo::Gas, 0, 5.0, 0),
            item(Tipo::Modelo, 0, 8.0, 0),
            item(Tipo::Gas, 1, 9.0, 0),
            item(Tipo::Sprite, 0, 1.0, 7),
            item(Tipo::Sprite, 1, 20.0, -3),
        ];
        ordenar(&mut v, false);
        let f: Vec<f32> = v.iter().map(|i| i.fundo).collect();
        assert_eq!(f, vec![20.0, 9.0, 8.0, 5.0, 1.0]);
    }

    #[test]
    fn no_plano_a_camada_manda() {
        let mut v = vec![
            item(Tipo::Sprite, 0, 1.0, 2),
            item(Tipo::Sprite, 1, 1.0, 0),
            item(Tipo::Sprite, 2, 1.0, 0),
            item(Tipo::Gas, 0, 9.0, 1),
        ];
        ordenar(&mut v, true);
        let i: Vec<(i32, u32)> = v.iter().map(|i| (i.camada, i.indice)).collect();
        assert_eq!(i, vec![(0, 1), (0, 2), (1, 0), (2, 0)]);
    }

    #[test]
    fn lotes_juntam_so_vizinhos_iguais() {
        let v = [
            item(Tipo::Gas, 0, 9.0, 0),
            item(Tipo::Gas, 1, 8.0, 0),
            item(Tipo::Modelo, 0, 7.0, 0),
            item(Tipo::Gas, 2, 6.0, 0),
            item(Tipo::Sprite, 0, 5.0, 0),
            item(Tipo::Sprite, 1, 4.0, 0),
            item(Tipo::Sprite, 2, 3.0, 0),
        ];
        let l = lotes(&v, |a, b| a / 2 == b / 2);
        let r: Vec<Range<usize>> = l.into_iter().map(|l| l.itens).collect();
        assert_eq!(r, vec![0..2, 2..3, 3..4, 4..6, 6..7]);
    }

    fn emissor(tempo: f64) -> EmissorCena {
        EmissorCena {
            chave: 9,
            def: Arc::new(EmissorDef {
                taxa: 10.0,
                vida: (1.0, 2.0),
                rajada: 30,
                ..Default::default()
            }),
            textura: None,
            transform: Default::default(),
            tempo,
            ligado_em: Some(0.0),
            desligado_em: None,
            rajadas: Vec::new(),
            seguidas: None,
            estilo: Default::default(),
        }
    }

    #[test]
    fn emissao_continua_enche_e_acaba() {
        let mut r = Rastros::default();
        r.comecar();
        assert_eq!(r.lotes(&emissor(0.0))[0].conta[2], 1);
        assert_eq!(r.lotes(&emissor(0.55))[0].conta[2], 6);
        let cheio = r.lotes(&emissor(50.0))[0].conta[2];
        assert!((20..=21).contains(&cheio));
        let mut e = emissor(12.5);
        e.desligado_em = Some(11.0);
        let l = r.lotes(&e);
        assert!((l[0].tempo[0] - 1.5).abs() < 1e-4 && l[0].conta[2] <= 6);
        e.tempo = 14.0;
        assert!(r.lotes(&e).is_empty());
    }

    #[test]
    fn rajada_vive_o_tempo_dela() {
        let mut r = Rastros::default();
        r.comecar();
        let mut e = emissor(5.0);
        e.ligado_em = None;
        e.rajadas = vec![1.0, 4.5, 6.0];
        let l = r.lotes(&e);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].conta[2], l[0].tempo[1]), (30, 0.0));
    }

    #[test]
    fn rastro_guarda_onde_nasceu() {
        let mut r = Rastros::default();
        for k in 0..60 {
            r.comecar();
            let mut e = emissor(f64::from(k) * 0.1);
            e.transform.translation = Vec3::X * k as f32 * 0.1;
            let u = r.lotes(&e)[0];
            // idade crescente e posição = tempo do nascimento
            assert!(u.rastro.windows(2).all(|w| w[0][3] <= w[1][3]));
            for p in u.rastro {
                assert!((p[0] + p[3] - k as f32 * 0.1).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn fumaca_sai_de_tras_para_frente() {
        let mut r = Rastros::default();
        r.comecar();
        let mut e = emissor(30.0);
        e.def = Arc::new(EmissorDef {
            taxa: 200.0,
            vida: (1.0, 2.0),
            velocidade: (1.0, 3.0),
            cone: 180.0,
            arrasto: 0.5,
            ..Default::default()
        });
        let u = r.lotes(&e)[0];
        let (olho, frente) = (Vec3::new(0.0, 0.0, 9.0), Vec3::NEG_Z);
        let (mut chaves, mut ordem) = (Vec::new(), Vec::new());
        let n = ordem_do_lote(&u, false, olho, frente, &mut chaves, &mut ordem);
        assert_eq!(n as usize, ordem.len());
        // só as vivas, sem repetir
        assert!(n > 200 && n < u.conta[2]);
        let mut unicas = ordem.clone();
        unicas.sort_unstable();
        unicas.dedup();
        assert_eq!(unicas.len(), ordem.len());
        let fundo: Vec<f32> = ordem
            .iter()
            .map(|&k| {
                let p = centro_da_particula(&u, k, false).expect("viva");
                (p - olho).dot(frente)
            })
            .collect();
        assert!(fundo.windows(2).all(|w| w[0] >= w[1]));
        // vista do outro lado, a ordem se inverte
        let mut volta = Vec::new();
        ordem_do_lote(&u, false, -olho, -frente, &mut chaves, &mut volta);
        volta.reverse();
        let iguais = volta.iter().zip(&ordem).filter(|(a, b)| a == b).count();
        assert!(iguais * 10 > ordem.len() * 9);
    }

    #[test]
    fn aditivo_nao_gasta_com_ordem() {
        let mut r = Rastros::default();
        r.comecar();
        let mut u = r.lotes(&emissor(50.0))[0];
        u.tamanho[2] = 1.0;
        let (mut chaves, mut ordem) = (Vec::new(), vec![7]);
        let n = ordem_do_lote(&u, false, Vec3::ZERO, Vec3::X, &mut chaves, &mut ordem);
        assert_eq!(ordem, std::iter::once(7).chain(0..n).collect::<Vec<_>>());
    }

    /// As rajadas de uma roda saem num desenho só, cada uma do lugar e com a idade dela.
    #[test]
    fn seguidas_saem_cada_uma_do_seu_lugar() {
        let mut e = emissor(10.0);
        e.ligado_em = None;
        e.def = Arc::new(EmissorDef {
            rajada: 5,
            vida: (2.0, 2.0),
            velocidade: (0.0, 0.0),
            raio: 0.1,
            gravidade: 0.0,
            ..Default::default()
        });
        e.estilo.uma_cor = true;
        let quais: Vec<_> = (0..4)
            .map(|k| (9.9 - 0.1 * f64::from(k), Vec3::X * -3.0 * k as f32))
            .collect();
        e.seguidas = Some(crate::hibridos::Seguidas { numero: 8, quais });
        let l = Rastros::default().lotes(&e);
        assert_eq!((l.len(), l[0].conta[2]), (1, 20));
        for k in 0..20 {
            let p = centro_da_particula(&l[0], k, false).expect("viva");
            assert!(
                p.distance(Vec3::X * -3.0 * (k / 5) as f32) < 0.11,
                "{k}: {p}"
            );
        }
        // a mais nova passa a segunda sem trocar as partículas dela
        let antes = centro_da_particula(&l[0], 2, false);
        if let Some(s) = &mut e.seguidas {
            s.numero += 1;
            s.quais.insert(0, (10.0, Vec3::X * 3.0));
        }
        let l = Rastros::default().lotes(&e);
        assert_eq!(centro_da_particula(&l[0], 7, false), antes);
    }

    /// A coroa sai de um anel e abre por igual; a gota some ao voltar à água de onde saiu.
    #[test]
    fn coroa_abre_em_anel_e_some_na_agua() {
        let mut e = emissor(0.0);
        e.ligado_em = None;
        e.rajadas = vec![0.0];
        e.def = Arc::new(EmissorDef {
            rajada: 40,
            vida: (2.0, 2.0),
            velocidade: (2.0, 2.0),
            cone: 40.0,
            raio: 0.1,
            gravidade: 1.0,
            ..Default::default()
        });
        e.estilo = crate::hibridos::EstiloGota {
            coroa: true,
            piso: true,
            ..Default::default()
        };
        let vivas = |t: f64| -> Vec<Vec3> {
            let mut r = Rastros::default();
            r.comecar();
            let mut e = e.clone();
            e.tempo = t;
            let u = r.lotes(&e)[0];
            (0..40)
                .filter_map(|k| centro_da_particula(&u, k, false))
                .collect()
        };
        let longe = |p: &Vec3| p.with_y(0.0).length();
        let sai = vivas(0.0);
        assert_eq!(sai.len(), 40);
        assert!(sai.iter().all(|p| (0.079..0.121).contains(&longe(p))));
        assert!(vivas(0.1).iter().all(|p| p.y > 0.05 && longe(p) > 0.15));
        // 2 m/s para cima voltam em 0,4 s
        assert!(vivas(0.6).is_empty());
    }
}
