//! O que a grade de ar de um fogo próximo precisa saber da cena: onde ela fica, o que é sólido e de onde sai gás.
//!
//! O ar em si é resolvido na placa (`ar_do_fogo.wgsl`). A grade fica parada no mundo enquanto o fogo couber nela.
//! Quando ele cresce, anda ou encontra outro, nasce uma grade nova, que continua do ar das antigas.

use super::chamas::ChamaCena;
use glam::Vec3;
use rayon::prelude::*;
use sim_core::{Aabb, ParticleFlags, Phase};
use std::sync::Arc;
use world::quadro::QuadroMundo;

/// Células da grade (x, y, z), iguais às do shader.
pub const GRADE: [usize; 3] = [40, 64, 40];
/// Fogos com ar próprio, no máximo, contando os que estão voltando ao campo parado.
pub const ARES_MAX: usize = 6;
/// Altura da chama sobre a distância em que o ar passa a valer a pena, em que deixa de valer, e até onde a grade
/// ainda existe, para a troca ser aos poucos.
const PERTO: f32 = 0.12;
const LONGE: f32 = 0.08;
const ACABA: f32 = 0.05;
/// Quem já tem ar só o perde para um fogo que apareça bem mais.
const APEGO: f32 = 1.3;

/// Grade de ar de um fogo.
#[derive(Clone, Debug, PartialEq)]
pub struct ArCena {
    /// Quem é, de um quadro para o outro.
    pub id: u64,
    /// Grades de que esta continua (0 = nenhuma).
    pub herda: [u64; 2],
    /// Canto mínimo, m.
    pub origem: Vec3,
    /// Lado da célula, m.
    pub celula: f32,
    /// Por célula, x primeiro, depois y e z: gás que sai dali e parede (0 ou 255).
    pub fonte: Arc<Vec<[u8; 2]>>,
    /// Vento, m/s.
    pub vento: Vec3,
    /// Altura da chama, amaciada no tempo, m.
    pub altura: f32,
    /// Importância entre os fogos: 0 aparece mais. `u32::MAX` = longe, já voltando ao campo parado.
    pub ordem: u32,
    /// Para que lado a luz da chama se afasta do que está encostado nela, m: colada numa parede, faria uma mancha.
    pub afasta: Vec3,
    /// Altura da beira da parede que perdeu o pé para este fogo, se há: ali a chama a cobre aos poucos.
    pub beira: Option<f32>,
    /// Volume das células que soltam gás, cada uma pesada pelo quanto solta, m³.
    pub volume: f32,
}

/// Quem arde: lugar, raio, W.
pub(super) type Ardente = (Vec3, f32, f32);

/// Grade viva.
#[derive(Debug)]
struct Vivo {
    id: u64,
    perfil: u16,
    origem: Vec3,
    celula: f32,
    /// Onde estava o que arde.
    fogo: Aabb,
    altura: f32,
    /// Perto o bastante para o ar valer.
    perto_agora: bool,
    /// Terreno e paredes, e o chão de que saíram.
    paredes: (u64, Arc<Vec<bool>>),
}

/// Grades de um quadro para o outro.
#[derive(Debug, Default)]
pub(super) struct Ares {
    vivos: Vec<Vivo>,
    proximo: u64,
}

/// Fogo que pede ar.
pub(super) struct Quer {
    /// Qual chama da cena.
    pub chama: usize,
    pub perfil: u16,
    pub fogo: Aabb,
    pub vento: Vec3,
    pub perto: f32,
    /// Quanto aparece na tela.
    pub visto: f32,
}

fn cruza(a: &Aabb, b: &Aabb, folga: f32) -> bool {
    a.min.cmple(b.max + folga).all() && b.min.cmple(a.max + folga).all()
}

fn cabe(dentro: &Aabb, origem: Vec3, h: f32) -> bool {
    let [nx, ny, nz] = GRADE;
    let fim = origem + Vec3::new(nx as f32, ny as f32, nz as f32) * h;
    dentro.min.cmpge(origem).all() && dentro.max.cmple(fim).all()
}

impl Ares {
    pub(super) fn limpar(&mut self) {
        self.vivos.clear();
    }

    /// Dá ar aos fogos de `quer`, dos que mais aparecem para os que menos aparecem.
    pub(super) fn dar(
        &mut self,
        quer: &[Quer],
        chamas: &mut [ChamaCena],
        ardem: &dyn Fn(u16) -> Vec<Ardente>,
        q: &QuadroMundo,
        passou: f32,
    ) {
        let mut velhos = std::mem::take(&mut self.vivos);
        let vale = |w: &Quer, v: &[Vivo]| {
            let tinha = v
                .iter()
                .any(|v| v.perto_agora && v.perfil == w.perfil && cruza(&v.fogo, &w.fogo, 0.1));
            w.visto * if tinha { APEGO } else { 1.0 }
        };
        let mut quer: Vec<(f32, &Quer)> = quer.iter().map(|w| (vale(w, &velhos), w)).collect();
        quer.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.chama.cmp(&b.1.chama)));
        let mut ordem = 0;
        for (_, w) in quer {
            if self.vivos.len() == ARES_MAX {
                break;
            }
            let c = &mut chamas[w.chama];
            let era: Vec<usize> = (0..velhos.len())
                .filter(|&k| velhos[k].perfil == w.perfil && cruza(&velhos[k].fogo, &w.fogo, 0.1))
                .collect();
            let razao = c.altura / w.perto.max(0.1);
            let tinha = era.iter().any(|&k| velhos[k].perto_agora);
            let perto_agora = razao >= if tinha { LONGE } else { PERTO };
            if !perto_agora && (era.is_empty() || razao < ACABA) {
                continue;
            }
            let antes = era.first().map(|&k| velhos[k].altura);
            let segue = 1.0 - (-passou / 0.5).exp();
            let altura = antes.map_or(c.altura, |a| a + (c.altura - a) * segue);
            // a chama balança e o ar entra pelos lados: a grade tem folga em volta
            let (lado, vento) = (0.3 * altura + 0.12, w.vento * 0.12 * altura.sqrt());
            let precisa = Aabb::new(
                w.fogo.min - Vec3::new(lado, 0.12, lado) + vento.min(Vec3::ZERO),
                w.fogo.max + Vec3::new(lado, 1.35 * altura, lado) + vento.max(Vec3::ZERO),
            );
            let t = precisa.max - precisa.min;
            let [nx, ny, nz] = GRADE.map(|n| (n - 2) as f32);
            let h = (t.x / nx).max(t.y / ny).max(t.z / nz);
            let mesmo = (era.len() == 1).then(|| era[0]).filter(|&k| {
                let v = &velhos[k];
                cabe(&precisa, v.origem, v.celula) && v.celula < 1.7 * h
            });
            let mut herda = [0; 2];
            let mut vivo = if let Some(k) = mesmo {
                velhos.swap_remove(k)
            } else {
                for (h, &k) in herda.iter_mut().zip(&era) {
                    *h = velhos[k].id;
                }
                // uma folga a mais: ela não troca a cada palmo que o fogo anda
                let h = ((h * 1.12).log2() * 4.0).ceil() / 4.0;
                let h = h.exp2();
                let sobra = Vec3::new(nx + 2.0, ny + 2.0, nz + 2.0) * h - t;
                let canto = precisa.min - sobra * Vec3::new(0.5, 0.0, 0.5);
                self.proximo += 1;
                Vivo {
                    id: self.proximo,
                    perfil: w.perfil,
                    origem: (canto / h).floor() * h,
                    celula: h,
                    fogo: w.fogo,
                    altura,
                    perto_agora,
                    paredes: (0, Arc::default()),
                }
            };
            for &k in era.iter().rev().filter(|_| mesmo.is_none()) {
                velhos.swap_remove(k);
            }
            (vivo.fogo, vivo.altura, vivo.perto_agora) = (w.fogo, altura, perto_agora);
            let lugar = if perto_agora { ordem } else { u32::MAX };
            ordem += u32::from(perto_agora);
            let chave = q.chao | 1;
            if vivo.paredes.0 != chave {
                vivo.paredes = (chave, Arc::new(paredes(q, vivo.origem, vivo.celula)));
            }
            let (fonte, solta, beira) = fonte(q, &vivo, &ardem(w.perfil));
            let fim = vivo.origem
                + Vec3::new(GRADE[0] as f32, GRADE[1] as f32, GRADE[2] as f32) * vivo.celula;
            // desenha onde a chama pode chegar, não a grade inteira
            let folga = Vec3::new(0.22, 0.0, 0.22) * altura + 0.06;
            c.caixa = Aabb::new(
                (w.fogo.min - folga + vento.min(Vec3::ZERO)).max(vivo.origem),
                (w.fogo.max + folga + Vec3::Y * 1.3 * altura + vento.max(Vec3::ZERO)).min(fim),
            );
            c.ar = Some(ArCena {
                ordem: lugar,
                beira,
                afasta: longe_da_parede(&fonte, &vivo, altura),
                volume: solta as f32 / 255.0 * vivo.celula.powi(3),
                id: vivo.id,
                herda,
                origem: vivo.origem,
                celula: vivo.celula,
                fonte: Arc::new(fonte),
                vento: w.vento,
                altura,
            });
            self.vivos.push(vivo);
        }
    }
}

/// Desvio, na horizontal, que afasta o meio da chama do que há de sólido na altura da luz dela.
fn longe_da_parede(fonte: &[[u8; 2]], v: &Vivo, altura: f32) -> Vec3 {
    let [nx, ny, nz] = GRADE;
    let meio = (v.fogo.min + v.fogo.max) * 0.5;
    let y = ((v.fogo.max.y + 0.35 * altura - v.origem.y) / v.celula) as usize;
    let alcance = 0.45 * altura.min(1.2);
    let mut soma = Vec3::ZERO;
    let mut perto = f32::INFINITY;
    for z in 0..nz {
        for x in 0..nx {
            let k = (z * ny + y.min(ny - 1)) * nx + x;
            let mut d = meio - centro(k, v.origem, v.celula);
            d.y = 0.0;
            let l = d.length();
            if fonte[k][1] > 0 && l < alcance && l > 1e-3 {
                soma += d / (l * l);
                perto = perto.min(l);
            }
        }
    }
    if perto.is_infinite() {
        return Vec3::ZERO;
    }
    soma.normalize_or_zero() * (alcance - perto)
}

fn centro(k: usize, origem: Vec3, h: f32) -> Vec3 {
    let [nx, ny, _] = GRADE;
    let c = Vec3::new(
        (k % nx) as f32,
        ((k / nx) % ny) as f32,
        (k / (nx * ny)) as f32,
    );
    origem + (c + 0.5) * h
}

/// Células dentro do terreno e das paredes.
fn paredes(q: &QuadroMundo, origem: Vec3, h: f32) -> Vec<bool> {
    let [nx, ny, nz] = GRADE;
    let lado = Vec3::new(nx as f32, ny as f32, nz as f32) * h;
    let (meio, raio) = (origem + lado * 0.5, lado.length() * 0.5);
    let perto: Vec<_> = (q.terreno.iter())
        .map(|c| &c.shape)
        .filter(|c| {
            matches!(c, sim_core::Collider::Heightfield(_))
                || !c.out_of_reach(meio) && c.signed_distance(meio).0 <= raio
        })
        .collect();
    (0..nx * ny * nz)
        .into_par_iter()
        .with_min_len(4096)
        .map(|k| {
            let x = centro(k, origem, h);
            (perto.iter()).any(|c| !c.out_of_reach(x) && c.signed_distance(x).0 < 0.0)
        })
        .collect()
}

/// Visita as células a até `r` de `x`.
fn em_volta(x: Vec3, r: f32, origem: Vec3, h: f32, mut f: impl FnMut(usize)) {
    let [nx, ny, nz] = GRADE;
    let g = (x - origem) / h - 0.5;
    let r = r / h;
    let fim = Vec3::new((nx - 1) as f32, (ny - 1) as f32, (nz - 1) as f32);
    let (a, b) = ((g - r).ceil().max(Vec3::ZERO), (g + r).floor().min(fim));
    if a.cmpgt(b).any() {
        // menor que uma célula: a que o contém
        let c = g.round();
        if c.cmpge(Vec3::ZERO).all() && c.cmple(fim).all() {
            f((c.z as usize * ny + c.y as usize) * nx + c.x as usize);
        }
        return;
    }
    for z in a.z as usize..=b.z as usize {
        for y in a.y as usize..=b.y as usize {
            for x in a.x as usize..=b.x as usize {
                if (Vec3::new(x as f32, y as f32, z as f32) - g).length_squared() <= r * r {
                    f((z * ny + y) * nx + x);
                }
            }
        }
    }
}

/// Paredes e gás de cada célula. O gás sai para as células livres encostadas no que arde, quase todo para cima: por
/// baixo e pelos lados ele escapa pouco, e o que escapa sobe colado na peça. Devolve também a soma do gás, sem o da
/// beira de parede, e a altura dessa beira.
fn fonte(q: &QuadroMundo, v: &Vivo, ardem: &[Ardente]) -> (Vec<[u8; 2]>, u32, Option<f32>) {
    let [nx, ny, nz] = GRADE;
    let (o, h) = (v.origem, v.celula);
    let fim = o + Vec3::new(nx as f32, ny as f32, nz as f32) * h;
    let mut saida: Vec<[u8; 2]> = (v.paredes.1.iter())
        .map(|p| [0, if *p { 255 } else { 0 }])
        .collect();
    let p = &q.particulas;
    let mut solidas: Vec<usize> = (0..p.len())
        .into_par_iter()
        .with_min_len(8192)
        .filter(|&i| {
            let x = p.pos[i];
            x.cmpge(o - 0.2).all()
                && x.cmple(fim + 0.2).all()
                && p.fase[i] == Phase::Solid
                && !p.sinais[i].contains(ParticleFlags::DEAD)
                && !p.sinais[i].contains(ParticleFlags::NO_COLLIDE)
        })
        .collect();
    // parede para o vão: também a que é fina demais para a grade segurar o ar nela
    let mut parede = vec![false; saida.len()];
    let folha = |i: usize| {
        (p.material.get(i)).is_some_and(|m| q.materiais.get(*m).queima.area_por_kg > 0.0)
    };
    if !ardem.is_empty() {
        for &i in solidas.iter().filter(|&&i| !folha(i)) {
            em_volta(p.pos[i], p.raio[i] * 1.15, o, h, |k| parede[k] = true);
            // a célula em que ela está, sempre: a grade não casa com o passo das partículas, e falhas parecem vãos
            let c = ((p.pos[i] - o) / h).floor();
            let fim = Vec3::new(nx as f32, ny as f32, nz as f32);
            if c.cmpge(Vec3::ZERO).all() && c.cmplt(fim).all() {
                parede[(c.z as usize * ny + c.y as usize) * nx + c.x as usize] = true;
            }
        }
    }
    // folha e palha fina deixam o ar passar
    solidas.retain(|&i| p.raio[i] > 0.4 * h);
    for i in solidas {
        em_volta(p.pos[i], p.raio[i] * 1.15, o, h, |k| saida[k][1] = 255);
    }
    let mut calor = vec![0f32; saida.len()];
    let mut quentes = Vec::new();
    for &(x, r, w) in ardem {
        let mut casas = 0;
        em_volta(x, r * 1.15, o, h, |_| casas += 1);
        em_volta(x, r * 1.15, o, h, |k| {
            if calor[k] == 0.0 {
                quentes.push(k);
            }
            calor[k] += w / casas as f32;
        });
    }
    quentes.sort_unstable();
    quentes.dedup();
    let mut sai = vec![0f32; saida.len()];
    let mut livres = Vec::new();
    for k in quentes {
        let c = [k % nx, (k / nx) % ny, k / (nx * ny)];
        for (dx, dy, dz, parte) in VIZINHAS {
            let (x, y, z) = (c[0] as i32 + dx, c[1] as i32 + dy, c[2] as i32 + dz);
            if x < 1
                || y < 1
                || z < 1
                || x > nx as i32 - 2
                || y > ny as i32 - 2
                || z > nz as i32 - 2
            {
                continue;
            }
            let j = (z as usize * ny + y as usize) * nx + x as usize;
            if saida[j][1] == 0 {
                if sai[j] == 0.0 {
                    livres.push(j);
                }
                sai[j] += calor[k] * parte;
            }
        }
    }
    if livres.is_empty() {
        return (saida, 0, None);
    }
    livres.sort_unstable();
    let soma: f32 = livres.iter().map(|&j| sai[j]).sum();
    let quadrados: f32 = livres.iter().map(|&j| sai[j] * sai[j]).sum();
    // média pesada pelo próprio gás: as células fracas não baixam a régua
    let cheia = 0.9 * quadrados / soma;
    for j in livres {
        saida[j][0] = ((sai[j] / cheia).min(1.0) * 255.0 + 0.5) as u8;
    }
    let solta = saida.iter().map(|f| u32::from(f[0])).sum();
    // o gás da beira se soma ao resto, que sai como antes
    let (vertem, beira) = vertem(&parede, &v.paredes.1, &calor, h);
    for (j, parte) in vertem {
        if saida[j][1] == 0 {
            saida[j][0] = saida[j][0].max((parte * 255.0 + 0.5) as u8);
        }
    }
    (saida, solta, beira.map(|y| o.y + y * h))
}

/// Vão, e parede em cima dele, que fazem a chama sair pelo vão, m. Nem o que fica debaixo de um assoalho nem lenha
/// empilhada chegam a isso.
const VAO: f32 = 0.65;
const VERGA: f32 = 0.45;
/// Até onde do vão, na horizontal, o fogo ainda sai por ele, m.
const ALCANCE_DO_VAO: f32 = 0.6;

/// Células encostadas na beira de baixo de uma parede que perdeu o pé para o fogo, e quanto do gás sai por ali: a
/// chama passa por baixo dela e sobe rente às duas faces, em vez de sumir atrás da beira. E a altura da beira, em
/// células.
fn vertem(
    parede: &[bool],
    chao: &[bool],
    calor: &[f32],
    h: f32,
) -> (Vec<(usize, f32)>, Option<f32>) {
    let [nx, ny, nz] = GRADE;
    let cel = |m: f32| (m / h).ceil() as usize;
    let (vao, verga, r) = (cel(VAO), cel(VERGA), cel(ALCANCE_DO_VAO));
    let ha = |x: usize, y: usize, z: usize| parede[(z * ny + y) * nx + x];
    // a beira de cada coluna: a primeira parede alta, se embaixo dela só há vão (janela tem peitoril)
    let mut beiras = Vec::new();
    for z in 1..nz - 1 {
        for x in 1..nx - 1 {
            let (mut livre, mut cheio) = (0, 0);
            for y in 0..ny - 1 {
                // o vão se conta do chão para cima
                if chao[(z * ny + y) * nx + x] {
                    (livre, cheio) = (0, 0);
                    continue;
                }
                if !ha(x, y, z) {
                    livre = if cheio > 0 { 1 } else { livre + 1 };
                    cheio = 0;
                    continue;
                }
                cheio += 1;
                if cheio == verga {
                    if livre >= vao && y + 1 > verga {
                        beiras.push([x, y + 1 - verga, z]);
                    }
                    break;
                }
            }
        }
    }
    let total: f32 = calor.iter().sum();
    let mut saida = Vec::new();
    let (mut altura, mut peso) = (0.0, 0.0);
    for &[x, y, z] in &beiras {
        // galho e poste não são parede
        let vizinhas = (beiras.iter())
            .filter(|b| b[0].abs_diff(x) + b[2].abs_diff(z) <= 2 && b[1].abs_diff(y) <= 1)
            .count();
        if vizinhas < 3 {
            continue;
        }
        let mut perto = 0.0;
        for zz in z.saturating_sub(r)..=(z + r).min(nz - 1) {
            for yy in 0..y {
                let l = (zz * ny + yy) * nx;
                perto +=
                    (calor[l + x.saturating_sub(r)..=l + (x + r).min(nx - 1)].iter()).sum::<f32>();
            }
        }
        let parte = (4.0 * perto / total).min(1.0);
        if parte < 0.05 {
            continue;
        }
        altura += parte * y as f32;
        peso += parte;
        for (xx, zz) in [(x - 1, z), (x + 1, z), (x, z - 1), (x, z + 1)] {
            for (yy, quanto) in [(y - 1, 0.6), (y, 1.0), (y + 1, 0.6)] {
                if !ha(xx, yy, zz) {
                    saida.push(((zz * ny + yy) * nx + xx, parte * quanto));
                }
            }
        }
    }
    (saida, (peso > 0.0).then(|| altura / peso))
}

/// Para onde o gás de uma célula sai, e quanto.
const VIZINHAS: [(i32, i32, i32, f32); 15] = [
    (0, 0, 0, 1.0),
    (0, 1, 0, 1.0),
    (1, 1, 0, 0.8),
    (-1, 1, 0, 0.8),
    (0, 1, 1, 0.8),
    (0, 1, -1, 0.8),
    (1, 0, 0, 0.35),
    (-1, 0, 0, 0.35),
    (0, 0, 1, 0.35),
    (0, 0, -1, 0.35),
    (0, -1, 0, 0.1),
    (1, -1, 0, 0.08),
    (-1, -1, 0, 0.08),
    (0, -1, 1, 0.08),
    (0, -1, -1, 0.08),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn vivo() -> Vivo {
        let [nx, ny, nz] = GRADE;
        Vivo {
            id: 1,
            perfil: 0,
            origem: Vec3::ZERO,
            celula: 0.03,
            fogo: Aabb::EMPTY,
            altura: 1.0,
            perto_agora: true,
            paredes: (1, Arc::new(vec![false; nx * ny * nz])),
        }
    }

    #[test]
    fn a_chama_sai_pelo_vao_que_o_fogo_abriu() {
        let [nx, ny, nz] = GRADE;
        let h = 0.05;
        // chão que arde atrás de uma parede sem pé
        let monta = |pe: usize, topo: usize, fundo: usize| {
            let mut g = vec![false; nx * ny * nz];
            let mut calor = vec![0.0; g.len()];
            let chao: Vec<bool> = (0..g.len()).map(|k| (k / nx) % ny < fundo).collect();
            for x in 0..nx {
                for y in pe..topo {
                    g[(20 * ny + y) * nx + x] = true;
                }
                for z in 10..18 {
                    calor[(z * ny + 2) * nx + x] = 1.0;
                }
            }
            vertem(&g, &chao, &calor, h)
        };
        let (v, beira) = monta(14, 50, 0);
        assert_eq!(beira, Some(14.0));
        let fora = v.iter().filter(|(k, _)| k / (nx * ny) == 21).count();
        assert!(fora >= 3 * (nx - 2), "{fora} células na face de fora");
        assert!(v.iter().all(|(k, _)| ((k / nx) % ny).abs_diff(14) <= 1));
        // só o porão de um assoalho
        assert!(monta(14, 50, 5).0.is_empty());
        // parede inteira até o chão, ou só uma tora no alto: nada muda
        assert!(monta(0, 50, 0).0.is_empty());
        assert!(monta(14, 18, 0).0.is_empty());
    }

    #[test]
    fn o_gas_sai_mais_por_cima_que_por_baixo() {
        let mut q = QuadroMundo::default();
        let x = Vec3::new(0.6, 0.6, 0.6);
        let p = &mut q.particulas;
        p.pos.push(x);
        p.vel.push(Vec3::ZERO);
        p.raio.push(0.1);
        p.fase.push(Phase::Solid);
        p.sinais.push(ParticleFlags::BURNING);
        let (f, _, _) = fonte(&q, &vivo(), &[(x, 0.1, 1000.0)]);
        let soma = |acima: bool| {
            (f.iter().enumerate())
                .filter(|(k, _)| (centro(*k, Vec3::ZERO, 0.03).y > x.y) == acima)
                .map(|(_, v)| u32::from(v[0]))
                .sum::<u32>()
        };
        assert!(
            soma(true) > 2 * soma(false),
            "{} e {}",
            soma(true),
            soma(false)
        );
        assert!(
            f.iter().all(|v| v[0] == 0 || v[1] == 0),
            "saiu gás de dentro da peça"
        );
    }
}
