//! Sólidos sem forma registrada: pedaços de corpos (rígidos entre si) e material solto.
//!
//! - **Corpos**: as partículas são separadas em pedaços ligados por contato; cada um ganha a
//!   superfície reconstruída, que segue o pedaço por uma pose enquanto ele guarda a forma. Só o
//!   pedaço que se deforma ou perde partículas é refeito, fora da thread do quadro, e o antigo
//!   continua na tela até o novo chegar.
//! - **Material solto** (terra, areia, neve, entulho): superfície contínua por blocos
//!   ([`crate::agua::Blocos`]).

use super::{Ctx, MalhaGrupo, Oficina, Saida, ajustar, fnv, mais_perto, malha_de_grupo};
use crate::agua::{Blocos, Ponto};
use crate::campo::colunas::Colunas;
use crate::scene::{
    Finish, MaterialState, ParticleKind, Pose, RenderParticle, SurfaceVertex, VisualMaterial,
    VisualMesh, VisualMeshKind, VisualVertex,
};
use crate::surface::SurfaceParams;
use glam::{IVec3, Quat, Vec3};
use rayon::prelude::*;
use sim_core::Aabb;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// Desvio (× raio) a partir do qual um pedaço perdeu a forma.
const FOLGA_FORMA: f32 = 0.35;

/// Máximo de partículas de um corpo com superfície reconstruída.
const PARTICULAS_MAX: usize = 80_000;

struct Pedaco {
    ids: Vec<u32>,
    /// Repouso relativo à média.
    rel: Vec<Vec3>,
    /// Superfície relativa à média; `perto` indexa `ids`.
    base: MalhaGrupo,
    caixa: Aabb,
    rot: Quat,
    pose: Pose,
    malha: Option<(u64, Arc<VisualMesh>)>,
    /// Esperando substituto.
    velho: bool,
}

/// Resultado de uma tarefa: pedaços com superfície e partículas que ficaram sem.
struct Partes {
    pedacos: Vec<Pedaco>,
    graos: Vec<u32>,
}

#[derive(Default)]
struct Corpo {
    pedacos: Vec<Pedaco>,
    graos: BTreeSet<u32>,
}

/// Material seco que corre a mais disto vira grãos; abaixo de [`PAROU`], volta ao monte, m/s.
const CORRE: f32 = 0.7;
const PAROU: f32 = 0.25;

/// Molhado a partir disto não escorre em grãos.
const UMIDO: f32 = 0.4;

/// Teto de grãos desenhados.
const GRAOS_MAX: usize = 60_000;

/// Número fixo, 0..1, de cada partícula e uso.
fn acaso(i: u32, k: u32) -> f32 {
    let mut h = (i.wrapping_mul(0x9e37_79b9) ^ k.wrapping_mul(0x85eb_ca6b)).wrapping_add(k);
    h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
    h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

/// Grãos parados em volta de uma partícula sem monte: pedrinhas de quatro faces, rentes ao chão.
fn espalhar(g: &Grao, quantos: u32, v: &mut Vec<VisualVertex>, t: &mut Vec<u32>) {
    for k in 0..quantos {
        let a = |j: u32| acaso(g.id, 100 + k * 6 + j);
        let ang = a(0) * std::f32::consts::TAU;
        let longe = g.raio * 2.1 * a(1).sqrt();
        let r = g.raio * (0.1 + 0.12 * a(2));
        // mais altos no meio: um punhado, não um disco
        let alto = -g.raio + r + g.raio * 0.5 * (1.0 - longe / (2.1 * g.raio)) * a(3);
        let c = g.pos + Vec3::new(ang.cos() * longe, alto, ang.sin() * longe);
        let tom = 0.82 + 0.36 * a(4);
        let cor = [g.cor[0] * tom, g.cor[1] * tom, g.cor[2] * tom, g.cor[3]];
        let giro = Quat::from_rotation_y(a(5) * std::f32::consts::TAU);
        let base = v.len() as u32;
        for n in [
            Vec3::new(1.0, -0.6, 0.0),
            Vec3::new(-0.5, -0.6, 0.87),
            Vec3::new(-0.5, -0.6, -0.87),
            Vec3::new(0.0, 1.0, 0.0),
        ] {
            let n = giro * n.normalize();
            let p = c + n * r;
            v.push(VisualVertex::new(
                p,
                // grão pequeno recebe a luz do monte, não a da própria face
                (n + Vec3::Y).normalize(),
                p,
                cor,
                g.acabamento,
                &g.material,
                &g.estado,
            ));
        }
        t.extend([0, 3, 1, 1, 3, 2, 2, 3, 0].map(|i| base + i));
    }
}

/// Pó no lugar de uma partícula: ciscos que mal se veem e, se corre, uma nuvem rala.
fn empoeirar(i: u32, p: &RenderParticle, out: &mut Vec<RenderParticle>) {
    let ini = out.len();
    esfarelar(i, p, 9, out);
    for g in &mut out[ini..] {
        g.radius *= 0.35;
    }
    let forca = ((p.velocidade.length() - 0.4) / 2.5).clamp(0.0, 1.0);
    if forca > 0.0 {
        let mut n = *p;
        n.kind = ParticleKind::Gas;
        n.radius = p.radius * (1.2 + forca);
        n.material.opacity = 0.05 + 0.13 * forca;
        out.push(n);
    }
}

/// Grãos finos no lugar de uma partícula de areia que cai: posições e tamanhos fixos por partícula,
/// para não tremerem.
fn esfarelar(i: u32, p: &RenderParticle, quantos: u32, out: &mut Vec<RenderParticle>) {
    for g in 0..quantos {
        let a = |k| acaso(i, g * 5 + k);
        let (z, ang) = (a(0) * 2.0 - 1.0, a(1) * std::f32::consts::TAU);
        let c = (1.0 - z * z).sqrt();
        let dir = Vec3::new(c * ang.cos(), z, c * ang.sin());
        let tom = 0.82 + 0.36 * a(3);
        let mut n = *p;
        // espalhados também ao longo do caminho
        n.position += dir * p.radius * 1.35 * a(2).cbrt() + p.velocidade * (a(4) - 0.5) * 0.016;
        n.radius = p.radius * (0.13 + 0.15 * a(3));
        n.color = [
            p.color[0] * tom,
            p.color[1] * tom,
            p.color[2] * tom,
            p.color[3],
        ];
        out.push(n);
    }
}

#[derive(Default)]
pub(super) struct Soltos {
    /// Partículas secas correndo.
    correndo: Vec<bool>,
    /// Grãos do quadro.
    pub(super) farelo: Vec<RenderParticle>,
    corpos: BTreeMap<u64, Corpo>,
    oficina: Oficina<Partes>,
    /// Corpo de cada partícula neste quadro (`u64::MAX` = nenhum).
    dono: Vec<u64>,
    /// Grupo rígido de cada partícula (0 = nenhum) e a revisão de onde saiu.
    grupo_de: Vec<u32>,
    grupos_revisao: u64,
    terra: Blocos<Grao>,
    graos: Vec<Grao>,
}

/// Separa pontos em pedaços ligados por contato (grade; ordem pelo menor índice). `grupos` = grupo
/// rígido de cada um: dois grupos encostados são pedaços diferentes.
fn ligar(pos: &[Vec3], raios: &[f32], grupos: &[u32]) -> Vec<Vec<u32>> {
    let maior = raios.iter().copied().fold(1e-4, f32::max);
    let cel = maior * 2.7;
    let chave = |p: Vec3| (p / cel).floor().as_ivec3();
    let mut grade: HashMap<IVec3, Vec<u32>> = HashMap::new();
    for (k, p) in pos.iter().enumerate() {
        grade.entry(chave(*p)).or_default().push(k as u32);
    }
    let mut visto = vec![false; pos.len()];
    let mut out = Vec::new();
    for ini in 0..pos.len() {
        if std::mem::replace(&mut visto[ini], true) {
            continue;
        }
        let mut grupo = vec![ini as u32];
        let mut k = 0;
        while k < grupo.len() {
            let a = grupo[k] as usize;
            k += 1;
            let c = chave(pos[a]);
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let Some(l) = grade.get(&(c + IVec3::new(dx, dy, dz))) else {
                            continue;
                        };
                        for &b in l {
                            let lim = (raios[a] + raios[b as usize]) * 1.35;
                            if !visto[b as usize]
                                && grupos[a] == grupos[b as usize]
                                && pos[a].distance_squared(pos[b as usize]) <= lim * lim
                            {
                                visto[b as usize] = true;
                                grupo.push(b);
                            }
                        }
                    }
                }
            }
        }
        grupo.sort_unstable();
        out.push(grupo);
    }
    out
}

fn partir(ids: &[u32], pos: &[Vec3], raios: &[f32], grupos: &[u32]) -> Partes {
    let mut graos = Vec::new();
    let feitos: Vec<(Vec<u32>, Option<Pedaco>)> = ligar(pos, raios, grupos)
        .into_par_iter()
        .map(|g| {
            let quais: Vec<u32> = g.iter().map(|&k| ids[k as usize]).collect();
            if g.len() < 3 {
                return (quais, None);
            }
            let p: Vec<Vec3> = g.iter().map(|&k| pos[k as usize]).collect();
            let r: Vec<f32> = g.iter().map(|&k| raios[k as usize]).collect();
            let base = malha_de_grupo(&p, &r);
            if base.p.is_empty() {
                return (quais, None);
            }
            let media = p.iter().copied().sum::<Vec3>() / p.len() as f32;
            let mut caixa = Aabb::EMPTY;
            base.p.iter().for_each(|q| caixa.grow(*q));
            let pedaco = Pedaco {
                ids: quais,
                rel: p.iter().map(|q| *q - media).collect(),
                base,
                caixa,
                rot: Quat::IDENTITY,
                pose: Pose::rigida(Quat::IDENTITY, media),
                malha: None,
                velho: false,
            };
            (Vec::new(), Some(pedaco))
        })
        .collect();
    let mut pedacos = Vec::new();
    for (soltas, p) in feitos {
        graos.extend(soltas);
        pedacos.extend(p);
    }
    Partes { pedacos, graos }
}

/// Partícula de material solto.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grao {
    pub id: u32,
    pub pos: Vec3,
    pub raio: f32,
    pub cor: [f32; 4],
    pub material: VisualMaterial,
    pub estado: MaterialState,
    pub acabamento: Finish,
    /// Seco e em grãos.
    solta: bool,
}

impl Ponto for Grao {
    type Malha = VisualMesh;
    const BLOCO: i32 = 56;
    const EM_GRAOS: bool = true;
    const FOLGA_GRADE: usize = crate::campo::FOLGA_MONTE;

    fn em_graos(&self) -> bool {
        self.solta
    }

    fn firmeza(&self) -> f32 {
        // vira lama com 0,8, e já perto disso (da chuva, com 0,68) é barro mole: a borda volta antes à forma que
        // a lama tem
        1.0 - ((self.estado.wet - 0.45) / 0.2).clamp(0.0, 1.0)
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

    fn mudou(&self, d: &Self) -> bool {
        let longe = |a: f32, b: f32| (a - b).abs() > 0.04;
        self.raio != d.raio
            || self.acabamento != d.acabamento
            || (0..3).any(|k| longe(self.cor[k], d.cor[k]))
            || longe(self.estado.wet, d.estado.wet)
            || longe(self.estado.burnt, d.estado.burnt)
            || longe(self.estado.frozen, d.estado.frozen)
            || (self.material.emission - d.material.emission).abs() > 0.2
    }

    fn resumo(&self) -> u32 {
        self.cor[0].to_bits()
            ^ self.cor[1].to_bits().rotate_left(9)
            ^ self.estado.wet.to_bits().rotate_left(17)
            ^ self.material.emission.to_bits().rotate_left(25)
    }

    fn malha(
        v: Vec<SurfaceVertex>,
        t: Vec<u32>,
        pontos: &[Self],
        ids: &[u32],
        params: &SurfaceParams,
        graos: &[(u32, u32)],
        beira: &[f32],
        _colunas: Option<&Colunas>,
    ) -> Option<Arc<VisualMesh>> {
        let ps: Vec<Vec3> = ids.iter().map(|&i| pontos[i as usize].pos).collect();
        let vs: Vec<Vec3> = v.iter().map(|x| Vec3::from_array(x.position)).collect();
        let perto = mais_perto(&vs, &ps, params.kernel_radius);
        let mut vertices: Vec<VisualVertex> = v
            .iter()
            .zip(perto)
            .enumerate()
            .map(|(i, (x, k))| {
                let g = &pontos[ids[k as usize] as usize];
                let p = Vec3::from_array(x.position);
                // alfa negativo: quanto ele se pinta como o terreno
                let como_o_chao = beira.get(i).copied().unwrap_or(0.0);
                let [r, v, b, _] = g.cor;
                VisualVertex::new(
                    p,
                    Vec3::from_array(x.normal),
                    p,
                    [r, v, b, -como_o_chao],
                    g.acabamento,
                    &g.material,
                    &g.estado,
                )
            })
            .collect();
        let mut t = t;
        for &(i, n) in graos {
            espalhar(&pontos[i as usize], n, &mut vertices, &mut t);
        }
        Some(Arc::new(VisualMesh::nova(
            VisualMeshKind::Reconstruida,
            vertices,
            Vec::new(),
            t,
        )))
    }
}

impl Soltos {
    /// (faltam, prontos): só conta quem ainda não tem forma nenhuma; o resto se refaz enquanto se mexe.
    pub(super) fn pendentes(&self) -> (usize, usize) {
        let faltam = match self.oficina.em_andamento() {
            0 => 0,
            n => (self.corpos.values())
                .filter(|c| c.pedacos.is_empty())
                .count()
                .min(n),
        };
        (faltam, self.corpos.len() - faltam)
    }

    fn guardar(&mut self, esperar: bool) {
        for (k, _, partes) in self.oficina.colher(esperar) {
            if let Some(c) = self.corpos.get_mut(&k) {
                c.pedacos.retain(|p| !p.velho);
                c.pedacos.extend(partes.pedacos);
                c.graos = partes.graos.into_iter().collect();
            }
        }
    }

    pub(super) fn extrair(&mut self, c: &Ctx<'_>, s: &mut Saida<'_>) {
        self.guardar(false);
        if self.grupos_revisao != c.q.grupos.revisao || self.grupo_de.len() != c.q.particulas.len()
        {
            self.grupos_revisao = c.q.grupos.revisao;
            self.grupo_de.clear();
            self.grupo_de.resize(c.q.particulas.len(), 0);
            for (k, g) in c.q.grupos.iter().enumerate() {
                for &i in &g.particles {
                    if let Some(x) = self.grupo_de.get_mut(i as usize) {
                        *x = k as u32 + 1;
                    }
                }
            }
        }
        // quem sobrou das outras formas
        self.dono.clear();
        self.dono.resize(c.q.particulas.len(), u64::MAX);
        self.graos.clear();
        let mut conjuntos: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
        self.correndo.resize(c.q.particulas.len(), false);
        self.farelo.clear();
        let mut correm: Vec<usize> = Vec::new();
        for (r, &i) in c.indices.iter().enumerate() {
            if s.cena.covered[r] {
                continue;
            }
            let rp = &c.particulas[r];
            let corpo = c.q.particulas.corpo[i as usize];
            // granular de um corpo continua em grãos; o solto vira superfície contínua
            let solto = !corpo.is_some();
            if !(rp.kind == ParticleKind::Solido || rp.kind == ParticleKind::Granular && solto) {
                continue;
            }
            // pó no ar, ou ainda preso a um corpo que se desfaz
            let mv = &c.mats[c.q.particulas.material[i as usize]
                .index()
                .min(c.mats.len() - 1)];
            let po = mv.po;
            if (solto && mv.solta_grao || po) && self.corre(c, i, rp) || po && !solto {
                if po {
                    empoeirar(i, rp, &mut self.farelo);
                } else {
                    correm.push(r);
                }
                s.cobrir(c, i);
                continue;
            }
            if solto {
                self.graos.push(Grao {
                    id: i,
                    pos: rp.position,
                    raio: rp.radius,
                    cor: rp.color,
                    material: rp.material,
                    estado: rp.state,
                    acabamento: if mv.solta_grao {
                        Finish::Graos
                    } else {
                        c.acabamento(i)
                    },
                    solta: mv.solta_grao && rp.state.wet < UMIDO,
                });
            } else {
                let k = u64::from(corpo.0);
                self.dono[i as usize] = k;
                conjuntos.entry(k).or_default().push(i);
            }
        }
        let quantos = (GRAOS_MAX / correm.len().max(1)).clamp(1, 9) as u32;
        for &r in &correm {
            esfarelar(c.indices[r], &c.particulas[r], quantos, &mut self.farelo);
        }
        conjuntos.retain(|_, ids| (3..=PARTICULAS_MAX).contains(&ids.len()));
        self.corpos.retain(|k, _| conjuntos.contains_key(k));
        self.pedir(c, &conjuntos);
        if c.esperar {
            self.guardar(true);
        }
        for (k, corpo) in &mut self.corpos {
            for p in &mut corpo.pedacos {
                desenhar(p, *k, &self.dono, c, s);
            }
        }
        self.terra(c, s);
    }

    /// A partícula é material seco correndo? Com histerese, para não alternar na beira do monte.
    fn corre(&mut self, c: &Ctx<'_>, i: u32, rp: &RenderParticle) -> bool {
        let x = &mut self.correndo[i as usize];
        let lim = if *x { PAROU } else { CORRE };
        *x = rp.kind == ParticleKind::Granular
            && rp.state.wet < UMIDO
            && c.q.particulas.vel[i as usize].length_squared() > lim * lim;
        *x
    }

    /// Confere os pedaços e manda refazer o que mudou.
    fn pedir(&mut self, c: &Ctx<'_>, conjuntos: &BTreeMap<u64, Vec<u32>>) {
        for (&k, ids) in conjuntos {
            let corpo = self.corpos.entry(k).or_default();
            let dono = &self.dono;
            corpo.pedacos.par_iter_mut().for_each(|p| {
                if !p.ids.iter().all(|&i| dono[i as usize] == k) {
                    p.velho = true;
                    return;
                }
                let agora: Vec<Vec3> = p.ids.iter().map(|&i| c.pos(i)).collect();
                let (c1, r, desvio) = ajustar(&p.rel, &agora, p.rot);
                p.rot = r;
                p.pose = Pose::rigida(r, c1);
                p.velho |= desvio > c.raio(p.ids[0]) * FOLGA_FORMA + 0.002;
            });
            let servidas: BTreeSet<u32> = corpo
                .pedacos
                .iter()
                .filter(|p| !p.velho)
                .flat_map(|p| p.ids.iter().copied())
                .collect();
            let livres: Vec<u32> = ids
                .iter()
                .copied()
                .filter(|i| !servidas.contains(i))
                .collect();
            // grãos que já se sabe que não formam superfície não pedem outra tentativa
            let algum_velho = corpo.pedacos.iter().any(|p| p.velho);
            if livres.is_empty() || !algum_velho && livres.iter().all(|i| corpo.graos.contains(i)) {
                continue;
            }
            let pos: Vec<Vec3> = livres.iter().map(|&i| c.pos(i)).collect();
            let raios: Vec<f32> = livres.iter().map(|&i| c.raio(i)).collect();
            let grupos: Vec<u32> = livres
                .iter()
                .map(|&i| self.grupo_de.get(i as usize).copied().unwrap_or(0))
                .collect();
            self.oficina
                .pedir(k, c.q.passo, move || partir(&livres, &pos, &raios, &grupos));
        }
    }

    fn terra(&mut self, c: &Ctx<'_>, s: &mut Saida<'_>) {
        // um raio só para todos, arredondado: a grade fica parada
        let raio = if self.graos.is_empty() {
            0.05
        } else {
            let m = self.graos.iter().map(|g| g.raio).sum::<f32>() / self.graos.len() as f32;
            (m / 0.005).round().max(1.0) * 0.005
        };
        // núcleo de quase 3 raios: abaixo disso aparece a grade das partículas, como uma barra de
        // chocolate; o relevo fino da terra é do acabamento
        let params = SurfaceParams {
            cell_size: raio * 0.7,
            kernel_radius: raio * 3.5,
            iso: 0.42,
            max_grid_points: 3_000_000,
        };
        self.terra
            .atualizar(&self.graos, &params, &s.cena.solidos, c.esperar);
        s.stats.reconstructed_solids_rebuilt += self.terra.medidas().refeitos;
        for m in self.terra.blocos() {
            s.stats.reconstructed_solids += 1;
            s.malha_no_mundo(m.clone(), 0.0);
        }
        // cobre só quem continua solto e já está na superfície pronta
        for g in &self.graos {
            self.dono[g.id as usize] = u64::MAX - 1;
        }
        for g in self.terra.presentes() {
            if self.dono.get(g.id as usize) == Some(&(u64::MAX - 1)) {
                s.cobrir(c, g.id);
                if c.destaque(g.id) > 0.5 {
                    // a superfície é de todos: só as partículas pedidas entram no contorno
                    s.cena.contornadas.push(c.render_de[g.id as usize]);
                }
            }
        }
    }
}

fn desenhar(p: &mut Pedaco, corpo: u64, dono: &[u64], c: &Ctx<'_>, s: &mut Saida<'_>) {
    let do_corpo = |i: u32| dono.get(i as usize) == Some(&corpo);
    if p.velho && p.ids.iter().filter(|&&i| do_corpo(i)).count() * 2 < p.ids.len() {
        return;
    }
    let mut sig = 0xcbf2_9ce4_8422_2325u64;
    for &i in &p.ids {
        fnv(&mut sig, c.resumo_aparencia(i));
    }
    if p.malha.as_ref().is_none_or(|(x, _)| *x != sig) {
        let b = &p.base;
        let v = (0..b.p.len())
            .into_par_iter()
            .with_min_len(512)
            .map(|k| {
                let i = p.ids[b.perto[k] as usize];
                let (cor, mat, est) = c.aparencia(i);
                VisualVertex::new(b.p[k], b.n[k], b.p[k], cor, c.acabamento(i), &mat, &est)
            })
            .collect();
        let tipo = if c.acabamento(p.ids[0]) == Finish::Pedra {
            VisualMeshKind::Rocha
        } else {
            VisualMeshKind::Reconstruida
        };
        let m = VisualMesh::nova(tipo, v, Vec::new(), b.t.clone());
        p.malha = Some((sig, Arc::new(m)));
    }
    let Some((_, m)) = &p.malha else {
        return;
    };
    let destaque = p.ids.iter().map(|&i| c.destaque(i)).fold(0.0, f32::max);
    let ini = s.cena.poses.len();
    let mut pose = p.pose;
    pose.params[3] = destaque;
    s.cena.poses.push(pose);
    let mut b = Aabb::EMPTY;
    for k in 0..8 {
        let q = Vec3::new(
            if k & 1 == 0 {
                p.caixa.min.x
            } else {
                p.caixa.max.x
            },
            if k & 2 == 0 {
                p.caixa.min.y
            } else {
                p.caixa.max.y
            },
            if k & 4 == 0 {
                p.caixa.min.z
            } else {
                p.caixa.max.z
            },
        );
        b.grow(pose.aplicar(q));
    }
    s.objeto(m.clone(), ini, 1, b, destaque > 0.5);
    s.stats.reconstructed_groups += 1;
    for &i in p.ids.iter().filter(|&&i| do_corpo(i)) {
        s.cobrir(c, i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dois_blocos_viram_dois_pedacos() {
        let mut pos = Vec::new();
        for bloco in 0..2 {
            for k in 0..64 {
                let q = Vec3::new((k % 4) as f32, (k / 4 % 4) as f32, (k / 16) as f32);
                pos.push(q * 0.1 + Vec3::X * bloco as f32 * 2.0);
            }
        }
        pos.push(Vec3::Y * 9.0);
        let raios = vec![0.05; pos.len()];
        let ids: Vec<u32> = (100..100 + pos.len() as u32).collect();
        let p = partir(&ids, &pos, &raios, &vec![0; pos.len()]);
        assert_eq!(p.pedacos.len(), 2);
        assert_eq!(p.pedacos[1].ids, (164..228).collect::<Vec<u32>>());
        assert_eq!(p.graos, vec![228]);
        assert!(p.pedacos.iter().all(|p| !p.base.t.is_empty()));
        // o primeiro bloco são dois grupos rígidos encostados
        let mut grupos = vec![0; pos.len()];
        grupos[..32].fill(1);
        grupos[32..64].fill(2);
        assert_eq!(partir(&ids, &pos, &raios, &grupos).pedacos.len(), 3);
    }
}
