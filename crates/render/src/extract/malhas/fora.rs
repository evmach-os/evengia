//! Entidades fora do `Sim` principal no desenho: construções, árvores e rochas congeladas nas
//! regiões reduzidas, guardadas no resumo das regiões agregadas, gravadas em disco ou ainda
//! adormecidas (nunca construídas). Sem isto, o que fica fora da área ativa some do desenho.
//!
//! - **Construções paradas** (já construídas): cada peça na pose congelada, pelas últimas
//!   posições conhecidas dos pontos dela ([`world::build::PecaViva::ultimas`]). O corpo precisa
//!   estar guardado (num conjunto congelado de uma região reduzida ou no resumo de uma
//!   agregada) ou a entidade numa região gravada em disco; sem isso a construção foi destruída
//!   (ou se mexe no `Sim` de uma região reduzida, e aparece pelas partículas de lá). Quando só
//!   parte do corpo está guardada (peças queimadas antes de a construção sair do `Sim`), entram
//!   as peças com pelo menos [`super::PECA_INTEIRA_MIN`] dos pontos nas posições guardadas.
//! - **Troca de nível**: quem sai do `Sim` segue desenhado de lá, na última pose, até a malha daqui ficar
//!   pronta; quem volta segue daqui até a de lá ficar. A forma velha aparece até a nova chegar.
//! - **Adormecidas**: o gerador da definição refaz o asset uma vez (fica no cache) e as peças
//!   ficam no repouso. Árvores e rochas (adormecidas ou paradas) são desenhadas pela malha
//!   visual da definição no repouso (a mesma forma de perto, campo de distância da rocha).
//! - **Níveis por distância da câmera**: malha completa perto (construções até
//!   [`DIST_FORA_DETALHE`], dentro de [`super::VERTICES_PECAS_MAX`]); mais longe, um
//!   impostor de voxels (faces expostas das células ocupadas pelos pontos do repouso, cor média
//!   da célula), mais grosso além de [`DIST_IMPOSTOR_FINO`]; nada além de [`DIST_FORA_MAX`]
//!   (o terreno continua). Árvores não viram impostor: a copa rareia aos poucos ([`arvore`]). Impostores,
//!   árvores e rochas dividem [`VERTICES_FORA_MAX`]; o que não cabe fica de fora, das mais longe
//!   para as mais perto.
//! - **Árvores de cenário** (`arvore_cenario`): as de mesmos parâmetros partilham a malha, montada
//!   na origem, e saem num desenho só; o orçamento delas é [`VERTICES_MATA_MAX`].
//!
//! - **Água de cenário** (`agua_cenario`): a superfície da definição, no mesmo desenho dos lagos que
//!   dormem longe; aparece sempre.
//!
//! O material solto das regiões agregadas e em disco (terra) só existe como números no resumo
//! e não é desenhado. A água adormecida (rios e lagos longe, sem partículas no `Sim`) é
//! desenhada pela definição: o lago como o polígono do contorno no
//! nível dele, o rio como uma faixa pelos pontos (nível da água) com as larguras — o terreno
//! acima do nível esconde o que passa da margem.

use super::super::MatVisual;
use super::arvore::{self, Arvore, MAIS_SIMPLES, Vento};
use super::{
    Ctx, Oficina, PECA_INTEIRA_MIN, Saida, ajustar, chave_texto, desvio_max, fnv, geo_da_peca,
    malha_rocha, pano,
};
use crate::extract::geometria::{self, Geo};
use crate::scene::{
    Finish, Highlight, MaterialState, Pose, SurfaceMesh, SurfaceStyle, VisualMaterial, VisualMesh,
    VisualMeshKind, VisualVertex,
};
use crate::tarefas::Vez;
use generators::construcao::{FormaPeca, TipoPeca};
use generators::{GeneratorSpec, RockParams, TreeParams, TreeSpecies};
use glam::{Mat4, Quat, Vec3};
use materials::MaterialRegistry;
use rayon::prelude::*;
use sim_core::{Aabb, ParticleFlags, Phase, Transform};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use world::ext::rio::TrechoVivo;
use world::quadro::{EntidadeQuadro, ForaDoSim, QuadroMundo};
use world::{EntityKind, SceneEntity};

/// Árvores e rochas fora do `Sim` principal até esta distância da câmera, m, ganham a malha
/// completa (galhos e folhas, rocha); além disso, o impostor.
pub const DIST_FORA_DETALHE: f32 = 150.0;

/// Mais perto que isto a construção entra com a malha completa mesmo sem orçamento, m.
const SEMPRE_INTEIRA: f32 = 60.0;

/// Quanto mais perto a câmera precisa chegar para o impostor voltar à malha completa, m.
const FOLGA_DETALHE: f32 = 12.0;

/// Até esta distância, m, os impostores usam células de [`CEL_IMPOSTOR`]`[0]`; além, de
/// [`CEL_IMPOSTOR`]`[1]`.
pub const DIST_IMPOSTOR_FINO: f32 = 350.0;

/// Lado das células dos impostores de voxels (perto, longe), m.
pub const CEL_IMPOSTOR: [f32; 2] = [0.25, 0.7];

/// Além desta distância da câmera, m, as entidades fora do `Sim` principal não são desenhadas.
pub const DIST_FORA_MAX: f32 = 3000.0;

/// Orçamento de vértices por quadro dos impostores e das árvores e rochas fora do `Sim`
/// principal (as mais perto da câmera primeiro).
pub const VERTICES_FORA_MAX: usize = 1_000_000;

/// Orçamento de vértices por quadro das árvores de cenário. As malhas são partilhadas: não pesam na memória, só no
/// desenho.
pub const VERTICES_MATA_MAX: usize = 3_000_000;

/// Malha pronta (vértices no mundo).
#[derive(Default)]
struct Pronta {
    v: Vec<VisualVertex>,
    t: Vec<u32>,
}

/// Ponto do repouso (ou da pose congelada) para o impostor: posição, material (índice na
/// tabela da extração) e variação de tom.
#[derive(Clone, Copy)]
struct Amostra {
    p: Vec3,
    mat: u32,
    tom: f32,
}

/// Peça de construção fora do `Sim`: forma visual no repouso (mundo) e a pose congelada.
struct PecaFora {
    visual: generators::VisualPeca,
    material: String,
    mat: u32,
    repouso: Vec<Vec3>,
    /// Pose congelada dos pontos (`None` = o repouso).
    agora: Option<Vec<Vec3>>,
    raio: f32,
    /// Aparência com que saiu do `Sim`; sem ela, a do material.
    veste: Option<Veste>,
    /// Do repouso para a pose congelada: centro de lá, centro de cá e giro.
    leva: (Vec3, Vec3, Quat),
    /// Entortada além do que a forma dela aguenta: aparece como pedaço, pelos pontos, como no `Sim`.
    quebrada: bool,
}

impl PecaFora {
    /// Acha a pose congelada, como no `Sim`: só pelos pontos `sobrou` (de quem se perdeu, a última posição é velha) e
    /// a partir do giro com que ela saiu de lá (de longe demais o ajuste para no meio do caminho).
    fn pousar(&mut self, sobrou: &[bool]) {
        let Some(agora) = &self.agora else {
            return;
        };
        if self.visual.tipo == TipoPeca::Lona {
            // a grade dela precisa de todos os pontos
            if sobrou.contains(&false) {
                self.quebrar(sobrou);
            }
            return;
        }
        let (mut rel, la): (Vec<Vec3>, Vec<Vec3>) = (self.repouso.iter().zip(agora))
            .zip(sobrou)
            .filter(|x| *x.1)
            .map(|((r, a), _)| (*r, *a))
            .unzip();
        let c0 = rel.iter().copied().sum::<Vec3>() / rel.len().max(1) as f32;
        rel.iter_mut().for_each(|q| *q -= c0);
        let giro = self.veste.map_or(Quat::IDENTITY, |v| v.giro);
        let (c1, r, desvio) = ajustar(&rel, &la, giro);
        self.leva = (c0, c1, r);
        if desvio > desvio_max(self.raio) {
            self.quebrar(sobrou);
        }
    }

    /// Só os pontos que restam aparecem.
    fn quebrar(&mut self, sobrou: &[bool]) {
        self.quebrada = true;
        if let Some(agora) = &mut self.agora {
            let mut k = sobrou.iter();
            agora.retain(|_| k.next().is_none_or(|s| *s));
        }
    }
}

/// Entidade fora do `Sim` principal, montada. As malhas saem sob demanda.
#[derive(Default)]
struct EntFora {
    construcao: bool,
    centro: Vec3,
    /// Construções: peças que entram no desenho.
    pecas: Arc<Vec<PecaFora>>,
    completa: Option<Vec<Arc<VisualMesh>>>,
    impostores: [Option<Arc<VisualMesh>>; 2],
    amostras: Arc<Vec<Amostra>>,
    /// Árvores têm os próprios níveis, até o fim do alcance: nunca viram impostor.
    arvore: Option<Box<ArvoreFora>>,
    /// Malhas da forma anterior: desenhadas até as desta ficarem prontas.
    velha: Option<Box<Malhas>>,
    /// Desenhada como longe (a volta tem folga).
    longe: bool,
}

pub(super) struct ArvoreFora {
    pub(super) forma: Arvore,
    pub(super) poses: Vec<Pose>,
    limites: Aabb,
    vento: Vento,
}

/// Árvore de cenário posta na cena: usa a forma partilhada `forma`.
struct Plantada {
    /// Definição de onde ela saiu: outra, e a árvore é replantada.
    def: Arc<SceneEntity>,
    /// Chave da forma (`None` = parâmetros que não dão árvore).
    forma: Option<u64>,
    seed: u64,
    xf: Transform,
    /// Caixa no mundo, da forma já pronta.
    limites: Option<Aabb>,
    vento: Vento,
}

/// Forma partilhada, montada na origem.
struct Forma {
    params: Arc<TreeParams>,
    /// `None` por dentro = sem forma.
    pronta: Option<Option<Box<Arvore>>>,
}

/// Malha completa e impostores de uma forma.
#[derive(Default)]
struct Malhas {
    completa: Option<Vec<Arc<VisualMesh>>>,
    impostores: [Option<Arc<VisualMesh>>; 2],
}

impl EntFora {
    /// As malhas que esta forma tinha para mostrar; as da anterior, se ainda não tinha nenhuma.
    fn aposentar(self) -> Option<Box<Malhas>> {
        if self.completa.is_none() && self.impostores.iter().all(Option::is_none) {
            return self.velha;
        }
        Some(Box::new(Malhas {
            completa: self.completa,
            impostores: self.impostores,
        }))
    }

    fn tem_malha(&self) -> bool {
        self.arvore.is_some()
            || self.completa.is_some()
            || self.impostores.iter().any(Option::is_some)
            || self.velha.is_some()
    }
}

/// Aparência de uma peça quando saiu do `Sim` (molhada, queimada, congelada).
#[derive(Clone, Copy)]
pub(super) struct Veste {
    pub cor: [f32; 4],
    pub material: VisualMaterial,
    pub estado: MaterialState,
    pub inteira: bool,
    pub giro: Quat,
}

impl ArvoreFora {
    fn na_cena(&mut self, id: &str, c: &Ctx<'_>, s: &mut Saida<'_>, menos: usize) {
        let balanco = (c.q.entidade(id)).map_or_else(Default::default, |(_, x)| x.balanco);
        let vento = self.vento.seguir(&balanco, c.q.tempo_s);
        let d = c.distancia(&self.limites);
        let teto = (menos > 0).then(|| self.forma.teto_da_copa(d, menos));
        let ini = s.cena.poses.len();
        s.cena.poses.extend(self.poses.iter().map(|p| {
            let mut p = *p;
            p.estado[2] = vento.x;
            p.estado[3] = vento.z;
            p.params[3] = teto.unwrap_or(p.params[3]);
            p
        }));
        for m in self.forma.malhas_simples(d, menos) {
            s.objeto(m.clone(), ini, 1, self.limites, false);
        }
    }
}

/// O que a oficina entrega.
enum Feito {
    Forma(Option<Box<Arvore>>),
    Entidade(Box<EntFora>),
    Completa(Arc<VisualMesh>),
    Impostor(usize, Arc<VisualMesh>),
}

struct Guardada {
    chave: u64,
    ent: Option<EntFora>,
}

/// Montagens ao mesmo tempo: o resto dos núcleos fica para a simulação.
const EM_ANDAMENTO: usize = 4;

/// Entidades fora do `Sim` principal, entre quadros.
#[derive(Default)]
pub(super) struct Fora {
    ents: BTreeMap<String, Guardada>,
    plantadas: BTreeMap<String, Plantada>,
    formas: BTreeMap<u64, Forma>,
    oficina: Oficina<Feito>,
    /// Quantas, à distância do detalhe, ainda não têm a malha completa.
    faltam: usize,
    /// Maior falta de orçamento já avisada no registro.
    avisadas: usize,
    tabela: Option<(u64, Arc<Tabela>)>,
    aguas: Option<(ChaveDasAguas, Vec<Arc<SurfaceMesh>>)>,
    /// [`lagos_cobertos`], conferidos a cada [`CONFERE_LAGOS`] passos e quando muda o número de regiões reduzidas.
    cobertos: Option<((u64, usize), BTreeSet<String>)>,
    /// Águas de cenário: entidade e superfície.
    aguas_cenario: Option<((u64, u64), Vec<(String, Arc<SurfaceMesh>)>)>,
    /// Aparência das peças ao sair do `Sim`.
    vestes: BTreeMap<String, Arc<Vec<Veste>>>,
    /// Árvores e rochas que saíram do `Sim` caídas, roladas ou sem pedaços: onde estava cada partícula (NaN = nenhuma).
    deitadas: BTreeMap<String, Arc<Vec<Vec3>>>,
    /// Voltaram ao `Sim` e ainda não têm malha lá: continuam desenhadas daqui.
    seguras: BTreeSet<String>,
    ligada: bool,
}

/// Entidades, o que está fora do `Sim`, os trechos de rio com água simulada e as águas que aparecem por ela.
type ChaveDasAguas = (u64, u64, Vec<TrechoVivo>, BTreeSet<String>);

/// Aparência dos materiais, com dono próprio para as montagens à parte.
pub(super) struct Tabela {
    mats: Vec<MatVisual>,
    acab: Vec<Finish>,
    registro: Arc<MaterialRegistry>,
}

impl Tabela {
    fn mat(&self, k: u32) -> &MatVisual {
        self.mats.get(k as usize).unwrap_or(&self.mats[0])
    }

    fn acab(&self, k: u32) -> Finish {
        self.acab.get(k as usize).copied().unwrap_or(Finish::Liso)
    }

    /// Cor, material visual e estado (base do material, sem molhado nem queimado).
    fn aparencia(&self, k: u32, tom: f32) -> ([f32; 4], VisualMaterial) {
        let m = self.mat(k);
        (
            [m.color.x * tom, m.color.y * tom, m.color.z * tom, 1.0],
            VisualMaterial {
                roughness: m.roughness,
                emission: (m.emissive * 6.0).min(16.0),
                opacity: 1.0,
                state_tinted: true,
            },
        )
    }
}

/// O chão embaixo da caixa guarda a passagem de alguém.
fn lembra(m: &world::ext::memoria::Memoria, b: &Aabb) -> bool {
    use world::ext::memoria::BLOCO;
    if m.vazia() {
        return false;
    }
    let canto = |v: f32| (v / BLOCO).floor() as i32;
    (canto(b.min.x)..=canto(b.max.x))
        .any(|x| (canto(b.min.z)..=canto(b.max.z)).any(|z| m.blocos().contains_key(&(x, z))))
}

/// Índice de um material (pelo nome) na tabela da extração.
fn mat_de(reg: &MaterialRegistry, nome: &str) -> u32 {
    reg.id(nome).index() as u32
}

/// O tipo do gerador tem forma desenhável fora do `Sim`.
fn tipo_desenhavel(tipo: &str) -> bool {
    matches!(
        tipo,
        "arvore" | world::build::ARVORE_CENARIO | "rocha" | "construcao" | "spec"
    )
}

/// Chave da forma: muda quando a entidade é construída, guardada de outro jeito ou mexida.
fn chave(e: &EntidadeQuadro, o: &ForaDoSim) -> u64 {
    let mut h = 0xf0ca_0000_0000_0001u64;
    let Some(def) = e.def.as_deref() else {
        return h;
    };
    let t = def.transform;
    for v in [t.translation, t.scale] {
        fnv(&mut h, v.x.to_bits() as u64);
        fnv(&mut h, v.y.to_bits() as u64);
        fnv(&mut h, v.z.to_bits() as u64);
    }
    fnv(&mut h, t.rotation.y.to_bits() as u64);
    fnv(&mut h, t.rotation.w.to_bits() as u64);
    match o {
        ForaDoSim::Adormecida | ForaDoSim::Cenario => fnv(&mut h, 1),
        // ir para o disco ou voltar dele não muda a forma: só o que sobrou dela muda
        ForaDoSim::Guardada { posicoes, .. } => {
            fnv(&mut h, 2);
            fnv(&mut h, e.corpo.0 as u64);
            fnv(
                &mut h,
                posicoes.as_ref().map_or(u64::MAX, |p| p.len() as u64),
            );
            fnv(&mut h, e.pecas.as_ref().map_or(0, |p| p.revisao));
        }
    }
    h
}

/// Raio das partículas de uma peça pelo espaçamento da retícula do repouso (pontos a 2 raios).
fn raio_da_peca(rep: &[Vec3]) -> f32 {
    let Some(&p0) = rep.first() else {
        return 0.025;
    };
    let d = rep
        .iter()
        .skip(1)
        .take(64)
        .map(|q| q.distance(p0))
        .filter(|d| *d > 1e-5)
        .fold(f32::INFINITY, f32::min);
    if d.is_finite() {
        (d * 0.5).clamp(0.004, 0.2)
    } else {
        0.025
    }
}

/// Peças de uma construção parada (já construída), com as que sobreviveram.
fn pecas_paradas(
    materiais: &MaterialRegistry,
    pecas: &[world::build::PecaViva],
    posicoes: Option<&[Vec3]>,
    vestes: Option<&[Veste]>,
) -> Vec<PecaFora> {
    let agora_de = |p: &world::build::PecaViva| -> Option<Vec<Vec3>> {
        (p.ultimas.len() == p.repouso.len() && p.ultimas.iter().any(|q| *q != Vec3::ZERO))
            .then(|| p.ultimas.clone())
    };
    let vestes = vestes.filter(|v| v.len() == pecas.len());
    // corpo inteiro guardado (ou em disco sem nada sabido dele): todas as peças
    let todas = posicoes.is_none();
    let mut grade: BTreeMap<(i32, i32, i32), Vec<Vec3>> = BTreeMap::new();
    const CEL: f32 = 0.05;
    let chave = |q: Vec3| {
        let c = (q / CEL).floor();
        (c.x as i32, c.y as i32, c.z as i32)
    };
    for q in posicoes.unwrap_or_default() {
        grade.entry(chave(*q)).or_default().push(*q);
    }
    pecas
        .iter()
        .enumerate()
        .filter_map(|(k, p)| {
            let agora = agora_de(p);
            let pts = agora.as_deref().unwrap_or(&p.repouso);
            if pts.is_empty() {
                return None;
            }
            let raio = raio_da_peca(&p.repouso);
            // o ponto perdido antes de sair do `Sim` vem sem posição
            let mut sobrou: Vec<bool> = pts.iter().map(|q| q.is_finite()).collect();
            if !todas {
                let tol = raio * 0.5 + 1e-4;
                let achada = |q: &Vec3| {
                    let (cx, cy, cz) = chave(*q);
                    (-1..=1).any(|dx| {
                        (-1..=1).any(|dy| {
                            (-1..=1).any(|dz| {
                                grade
                                    .get(&(cx + dx, cy + dy, cz + dz))
                                    .is_some_and(|l| l.iter().any(|g| g.distance(*q) <= tol))
                            })
                        })
                    })
                };
                (sobrou.iter_mut().zip(pts)).for_each(|(s, q)| *s = *s && achada(q));
            }
            let achadas = sobrou.iter().filter(|s| **s).count();
            if (achadas as f32) < PECA_INTEIRA_MIN * pts.len() as f32 {
                return None;
            }
            let mut f = PecaFora {
                visual: p.visual.clone(),
                material: p.material.clone(),
                mat: mat_de(materiais, &p.material),
                repouso: p.repouso.clone(),
                agora,
                raio,
                veste: vestes.map(|v| v[k]).filter(|v| v.inteira),
                leva: (Vec3::ZERO, Vec3::ZERO, Quat::IDENTITY),
                quebrada: false,
            };
            f.pousar(&sobrou);
            Some(f)
        })
        .collect()
}

/// Spec do gerador de uma definição (árvore, rocha, construção).
fn spec_de(tipo: &str, params: &world::Value) -> Option<GeneratorSpec> {
    match tipo {
        "arvore" | world::build::ARVORE_CENARIO => params
            .deserialize_into::<TreeParams>()
            .ok()
            .filter(|p| tipo != "arvore" || p.especie.tem_particulas())
            .map(GeneratorSpec::Arvore),
        "rocha" => params
            .deserialize_into::<RockParams>()
            .ok()
            .map(GeneratorSpec::Rocha),
        "spec" => params.deserialize_into::<GeneratorSpec>().ok(),
        "construcao" => params
            .deserialize_into::<generators::ConstrucaoSpec>()
            .ok()
            .map(GeneratorSpec::Construcao),
        _ => None,
    }
}

/// Peças de uma construção adormecida: o gerador refaz o asset e as peças vão para o mundo pela
/// transformação da entidade (como na construção de verdade).
fn pecas_adormecidas(
    reg: &MaterialRegistry,
    spec: &generators::ConstrucaoSpec,
    t: &Transform,
) -> Vec<PecaFora> {
    let Ok((asset, _)) = spec.montar(Some(reg)) else {
        return Vec::new();
    };
    let s = (t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0;
    asset
        .pecas
        .iter()
        .map(|v| {
            let mut visual = v.clone();
            visual.centro = t.apply(v.centro);
            visual.rotacao = (t.rotation * v.rotacao).normalize();
            visual.forma = v.forma.escalada(s);
            let repouso: Vec<Vec3> = v
                .particulas
                .iter()
                .filter_map(|&k| asset.particles.get(k as usize).map(|p| t.apply(p.pos)))
                .collect();
            let raio = v
                .particulas
                .first()
                .and_then(|&k| asset.particles.get(k as usize))
                .map_or(0.025, |p| p.radius * s);
            let material = asset
                .materials
                .get(v.material as usize)
                .cloned()
                .unwrap_or_default();
            PecaFora {
                mat: mat_de(reg, &material),
                visual,
                material,
                repouso,
                agora: None,
                raio,
                veste: None,
                leva: (Vec3::ZERO, Vec3::ZERO, Quat::IDENTITY),
                quebrada: false,
            }
        })
        .collect()
}

/// Malha completa de uma construção (peças em paralelo, na ordem).
fn malha_construcao(pecas: &[PecaFora], ctx: &Tabela) -> Pronta {
    let feitas: Vec<Option<(Vec<VisualVertex>, Vec<u32>)>> = pecas
        .par_iter()
        .map(|pf| {
            let v = &pf.visual;
            let est = pf.veste.map_or_else(MaterialState::default, |x| x.estado);
            let vestida = |(cor, mat): ([f32; 4], VisualMaterial)| {
                pf.veste.map_or((cor, mat), |x| (x.cor, x.material))
            };
            let pts = pf.agora.as_deref().unwrap_or(&pf.repouso);
            if let (TipoPeca::Lona, FormaPeca::Pano { nx, nz, .. }) = (v.tipo, v.forma) {
                let (cor, mat) = vestida(ctx.aparencia(pf.mat, 1.0));
                return Some(pano(pts, nx, nz, cor, &mat, &est));
            }
            if pf.quebrada {
                let pontos: Vec<Amostra> = (pts.iter())
                    .map(|p| Amostra {
                        p: *p,
                        mat: pf.mat,
                        tom: 1.0,
                    })
                    .collect();
                let m = impostor(&pontos, 2.0 * pf.raio, ctx);
                return Some((m.v, m.t));
            }
            let inv = v.rotacao.inverse();
            let fisico = |meia: Vec3| -> Vec3 {
                let mut h = meia;
                for r in &pf.repouso {
                    h = h.max((inv * (*r - v.centro)).abs() + Vec3::splat(pf.raio));
                }
                h
            };
            let (geo, tom) = geo_da_peca(v, &pf.material, &fisico)?;
            let (cor, mat) = vestida(ctx.aparencia(pf.mat, tom));
            // pose congelada: repouso → agora (shape matching); adormecida: o repouso
            let (c0, c1, r) = pf.leva;
            let verts = (0..geo.p.len())
                .map(|k| {
                    let p = v.centro + v.rotacao * geo.p[k];
                    VisualVertex::new(
                        c1 + r * (p - c0),
                        r * (v.rotacao * geo.n[k]),
                        geo.l[k],
                        cor,
                        geo.f[k],
                        &mat,
                        &est,
                    )
                })
                .collect();
            Some((verts, geo.t))
        })
        .collect();
    let mut out = Pronta::default();
    for (v, t) in feitas.into_iter().flatten() {
        let base = out.v.len() as u32;
        out.v.extend_from_slice(&v);
        out.t.extend(t.iter().map(|i| i + base));
    }
    out
}

/// Árvore pela definição: a mesma forma de perto, com um nível por distância, e a cor de cada pose pelo
/// material. `deitada` diz onde ficou cada partícula da que caiu ou perdeu pedaço; sem ela, em pé.
pub(super) fn montar_arvore(
    p: &TreeParams,
    xf: &Transform,
    ctx: &Tabela,
    deitada: Option<&[Vec3]>,
) -> Option<ArvoreFora> {
    if p.especie == TreeSpecies::Coqueiro {
        // só existe como árvore de cenário, que é montada na origem
        let (forma, poses) =
            arvore::coqueiro::montar(p, |nome| ctx.mat(mat_de(&ctx.registro, nome)).color)?;
        let limites = forma.limites();
        return Some(ArvoreFora {
            forma,
            poses,
            limites,
            vento: Vento::default(),
        });
    }
    let t = generators::generate_tree(p).ok()?;
    let forma = arvore::montar(&t, p, xf)?;
    let mats: Vec<u32> = (t.asset.materials.iter())
        .map(|n| mat_de(&ctx.registro, n))
        .collect();
    let vestir = |pose: Pose, k: u32| {
        let m = t.asset.particles[k as usize].material as usize;
        let (cor, mat) = ctx.aparencia(mats.get(m).copied().unwrap_or(0), 1.0);
        pose.com_aparencia(cor, &mat, &MaterialState::default(), Highlight::Nenhum)
    };
    let razao = forma.razao(|nome| ctx.mat(mat_de(&ctx.registro, nome)).color);
    let deitada = deitada.filter(|d| d.len() == t.asset.particles.len());
    let (poses, limites) = match deitada {
        Some(d) => {
            let onde = |k: u32| Some(d[k as usize]).filter(|q| q.is_finite());
            let v = forma.poses(onde, vestir, |_| false, razao, Vec3::ZERO);
            if v.bons == 0 {
                return None;
            }
            let folga = Vec3::splat(1.2);
            let limites = Aabb::new(v.limites.min - folga, v.limites.max + folga);
            (v.poses, limites)
        }
        None => (forma.paradas(vestir, razao), forma.limites()),
    };
    Some(ArvoreFora {
        forma,
        poses,
        limites,
        vento: Vento::default(),
    })
}

/// Rocha no repouso pela definição: malha do campo de distância e os pontos do asset.
fn montar_rocha(
    reg: &MaterialRegistry,
    p: &RockParams,
    xf: &Transform,
    ctx: &Tabela,
    deitada: Option<&[Vec3]>,
) -> Option<(Vec<(VisualMeshKind, Pronta)>, Vec<Amostra>)> {
    let asset = GeneratorSpec::Rocha(p.clone()).build().ok()?;
    let mats: Vec<u32> = asset.materials.iter().map(|n| mat_de(reg, n)).collect();
    let mat0 = asset
        .particles
        .first()
        .and_then(|q| mats.get(q.material as usize))
        .copied()
        .unwrap_or(0);
    let escala = (xf.scale.x.abs() + xf.scale.y.abs() + xf.scale.z.abs()) / 3.0;
    // a que rolou: do repouso para onde parou
    let repouso: Vec<Vec3> = asset.particles.iter().map(|q| xf.apply(q.pos)).collect();
    let c0 = repouso.iter().copied().sum::<Vec3>() / repouso.len().max(1) as f32;
    let (c1, giro) = deitada
        .filter(|d| d.len() == repouso.len() && d.iter().all(|q| q.is_finite()))
        .map_or((c0, Quat::IDENTITY), |d| {
            let rel: Vec<Vec3> = repouso.iter().map(|q| *q - c0).collect();
            let (c1, r, _) = ajustar(&rel, d, Quat::IDENTITY);
            (c1, r)
        });
    let leva = |q: Vec3| c1 + giro * (q - c0);
    let geo: Geo = malha_rocha(p);
    let (cor, mat) = ctx.aparencia(mat0, 1.0);
    let est = MaterialState::default();
    let mut m = Pronta::default();
    for k in 0..geo.p.len() {
        m.v.push(VisualVertex::new(
            leva(xf.translation + xf.rotation * (geo.p[k] * escala)),
            giro * (xf.rotation * geo.n[k]),
            geo.l[k],
            cor,
            geo.f[k],
            &mat,
            &est,
        ));
    }
    m.t = geo.t;
    let amostras = asset
        .particles
        .iter()
        .map(|q| Amostra {
            p: leva(xf.apply(q.pos)),
            mat: mats.get(q.material as usize).copied().unwrap_or(mat0),
            tom: 1.0,
        })
        .collect();
    Some((vec![(VisualMeshKind::Rocha, m)], amostras))
}

/// O que é preciso para montar uma entidade (colhido do mundo; o resto roda em paralelo).
enum Entrada {
    /// Construção já construída: as peças vivas pela pose congelada.
    Parada(Vec<PecaFora>),
    /// Pela definição (adormecida, ou árvore/rocha parada).
    Gerar(GeneratorSpec, Transform, Option<Arc<Vec<Vec3>>>),
}

fn entrada(
    materiais: &MaterialRegistry,
    e: &EntidadeQuadro,
    o: &ForaDoSim,
    vestes: Option<&[Veste]>,
    deitada: Option<Arc<Vec<Vec3>>>,
) -> Option<Entrada> {
    let def = e.def.as_deref()?;
    let EntityKind::Gerador { tipo, params } = &def.kind else {
        return None;
    };
    if let (ForaDoSim::Guardada { posicoes, .. }, Some(p)) = (o, &e.pecas) {
        return Some(Entrada::Parada(pecas_paradas(
            materiais,
            &p.pecas,
            posicoes.as_deref(),
            vestes,
        )));
    }
    Some(Entrada::Gerar(
        spec_de(tipo, params)?,
        def.transform,
        deitada,
    ))
}

/// Monta a entidade (a malha completa das construções sai sob demanda). `None` sem forma
/// desenhável.
fn montar(reg: &MaterialRegistry, e: Entrada, ctx: &Tabela) -> Option<EntFora> {
    let mut ef = EntFora::default();
    let mut pecas = Vec::new();
    let mut amostras = Vec::new();
    let prontas =
        |m: Vec<(VisualMeshKind, Pronta)>| Some(m.into_iter().map(|(k, p)| malha(k, p)).collect());
    match e {
        Entrada::Parada(p) => {
            ef.construcao = true;
            pecas = p;
        }
        Entrada::Gerar(GeneratorSpec::Construcao(s), xf, _) => {
            ef.construcao = true;
            pecas = pecas_adormecidas(reg, &s, &xf);
        }
        Entrada::Gerar(GeneratorSpec::Arvore(p), xf, d) => {
            let a = montar_arvore(&p, &xf, ctx, d.as_deref().map(Vec::as_slice))?;
            ef.centro = (a.limites.min + a.limites.max) * 0.5;
            ef.arvore = Some(Box::new(a));
            return Some(ef);
        }
        Entrada::Gerar(GeneratorSpec::Rocha(p), xf, d) => {
            let (m, a) = montar_rocha(reg, &p, &xf, ctx, d.as_deref().map(Vec::as_slice))?;
            ef.completa = prontas(m);
            amostras = a;
        }
        Entrada::Gerar(..) => return None,
    }
    if ef.construcao {
        amostras = pecas
            .iter()
            .flat_map(|pf| {
                let tom = 1.0 + 0.1 * (geometria::hash01(pf.visual.semente, 17) - 0.5);
                pf.agora
                    .as_deref()
                    .unwrap_or(&pf.repouso)
                    .iter()
                    .filter(|p| p.is_finite())
                    .map(move |&p| Amostra {
                        p,
                        mat: pf.mat,
                        tom,
                    })
            })
            .collect();
    }
    if amostras.is_empty() {
        return None;
    }
    let (lo, hi) = amostras.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(lo, hi), a| (lo.min(a.p), hi.max(a.p)),
    );
    ef.centro = (lo + hi) * 0.5;
    ef.pecas = Arc::new(pecas);
    ef.amostras = Arc::new(amostras);
    Some(ef)
}

/// Impostor de voxels: faces expostas das células ocupadas pelas amostras, com a cor média e
/// o acabamento do material mais comum da célula.
fn impostor(amostras: &[Amostra], cel: f32, ctx: &Tabela) -> Pronta {
    type Chave = (i32, i32, i32);
    let chave = |p: Vec3| -> Chave {
        let c = (p / cel).floor();
        (c.x as i32, c.y as i32, c.z as i32)
    };
    let mut pares: Vec<(Chave, u32)> = amostras
        .iter()
        .enumerate()
        .map(|(k, a)| (chave(a.p), k as u32))
        .collect();
    pares.sort_unstable();
    // células: chave, cor média, material da primeira amostra
    let mut celulas: Vec<(Chave, Vec3, u32)> = Vec::new();
    let mut k = 0;
    while k < pares.len() {
        let c = pares[k].0;
        let mut soma = Vec3::ZERO;
        let mut n = 0.0f32;
        let mat = amostras[pares[k].1 as usize].mat;
        while k < pares.len() && pares[k].0 == c {
            let a = &amostras[pares[k].1 as usize];
            soma += ctx.mat(a.mat).color * a.tom;
            n += 1.0;
            k += 1;
        }
        celulas.push((c, soma / n.max(1.0), mat));
    }
    let ocupada = |c: Chave| celulas.binary_search_by(|x| x.0.cmp(&c)).is_ok();
    // (direção, normal, u, v, canto em células)
    const FACES: [((i32, i32, i32), [f32; 3], [f32; 3], [f32; 3], [f32; 3]); 6] = [
        (
            (1, 0, 0),
            [1., 0., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 0., 0.],
        ),
        (
            (-1, 0, 0),
            [-1., 0., 0.],
            [0., 0., 1.],
            [0., 1., 0.],
            [0., 0., 0.],
        ),
        (
            (0, 1, 0),
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 0., 0.],
            [0., 1., 0.],
        ),
        (
            (0, -1, 0),
            [0., -1., 0.],
            [1., 0., 0.],
            [0., 0., 1.],
            [0., 0., 0.],
        ),
        (
            (0, 0, 1),
            [0., 0., 1.],
            [1., 0., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
        ),
        (
            (0, 0, -1),
            [0., 0., -1.],
            [0., 1., 0.],
            [1., 0., 0.],
            [0., 0., 0.],
        ),
    ];
    let est = MaterialState::default();
    let mut out = Pronta::default();
    for &((x, y, z), cor, mat) in &celulas {
        let m = Vec3::new(x as f32, y as f32, z as f32) * cel;
        let (_, vm) = ctx.aparencia(mat, 1.0);
        let fin = match ctx.acab(mat) {
            // folhas viram copa: acabamento liso com a cor média
            Finish::Folha => Finish::Liso,
            f => f,
        };
        let cor = [cor.x, cor.y, cor.z, 1.0];
        for (d, n, u, v, c0) in FACES {
            if ocupada((x + d.0, y + d.1, z + d.2)) {
                continue;
            }
            let (n, u, v) = (
                Vec3::from_array(n),
                Vec3::from_array(u) * cel,
                Vec3::from_array(v) * cel,
            );
            let c = m + Vec3::from_array(c0) * cel;
            let base = out.v.len() as u32;
            for p in [c, c + u, c + u + v, c + v] {
                out.v.push(VisualVertex::new(p, n, p, cor, fin, &vm, &est));
            }
            out.t
                .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    out
}

fn malha(kind: VisualMeshKind, p: Pronta) -> Arc<VisualMesh> {
    Arc::new(VisualMesh::nova(kind, p.v, Vec::new(), p.t))
}

fn vez(d: f32) -> Vez {
    if d <= DIST_FORA_DETALHE {
        Vez::Perto
    } else {
        Vez::Longe
    }
}

impl Fora {
    fn guardar(&mut self, esperar: bool) -> bool {
        let feitos = self.oficina.colher(esperar);
        let algum = !feitos.is_empty();
        for (k, sig, f) in feitos {
            let f = match f {
                Feito::Forma(a) => {
                    if let Some(x) = self.formas.get_mut(&k) {
                        x.pronta = Some(a);
                    }
                    continue;
                }
                f => f,
            };
            let Some((_, g)) = self.ents.iter_mut().find(|(id, _)| chave_texto(id) == k) else {
                continue;
            };
            match (f, &mut g.ent) {
                (Feito::Entidade(mut e), _) => {
                    if let Some(antes) = g.ent.take() {
                        e.longe = antes.longe;
                        e.velha = antes.aposentar();
                    }
                    // sem forma nova (a construção acabou), não há o que esperar
                    if e.amostras.is_empty() || e.completa.is_some() {
                        e.velha = None;
                    }
                    *g = Guardada {
                        chave: sig,
                        ent: Some(*e),
                    };
                }
                // malha de uma forma que já foi trocada: não serve
                _ if g.chave != sig => {}
                (Feito::Completa(m), Some(e)) => {
                    e.completa = Some(vec![m]);
                    e.velha = None;
                }
                (Feito::Impostor(n, m), Some(e)) => {
                    e.impostores[n] = Some(m);
                    if e.longe {
                        e.velha = None;
                    }
                }
                _ => {}
            }
        }
        algum
    }

    /// A aparência dos materiais de agora.
    pub(super) fn tabela(&mut self, c: &Ctx<'_>) -> Arc<Tabela> {
        let rev = c.q.materiais.revisao;
        match &self.tabela {
            Some((r, t)) if *r == rev => t.clone(),
            _ => {
                let t = Arc::new(Tabela {
                    mats: c.mats.to_vec(),
                    acab: c.acab.to_vec(),
                    registro: c.q.materiais.dado.clone(),
                });
                self.tabela = Some((rev, t.clone()));
                t
            }
        }
    }

    /// Começo do quadro: recebe o que ficou pronto.
    pub(super) fn comecar(&mut self, ligada: bool) {
        self.ligada = ligada;
        self.seguras.clear();
        self.guardar(false);
    }

    /// Já tem o que desenhar desta entidade (ou ela não é desenhada daqui).
    pub(super) fn pronta(&self, id: &str) -> bool {
        !self.ligada
            || self
                .ents
                .get(id)
                .and_then(|g| g.ent.as_ref())
                .is_some_and(|e| e.amostras.is_empty() || e.tem_malha())
    }

    /// Aparência das peças de uma construção que saiu do `Sim`.
    pub(super) fn vestir(&mut self, id: &str, v: Arc<Vec<Veste>>) {
        self.vestes.insert(id.to_owned(), v);
    }

    /// Uma árvore ou rocha saiu do `Sim` fora da forma da definição: vale onde estava cada partícula.
    pub(super) fn deitar(&mut self, id: &str, posicoes: &[Vec3]) {
        // NaN é diferente de si mesmo: compara os bits
        let igual = |v: &Arc<Vec<Vec3>>| {
            v.len() == posicoes.len()
                && (v.iter().zip(posicoes))
                    .all(|(a, b)| a.to_array().map(f32::to_bits) == b.to_array().map(f32::to_bits))
        };
        if !self.deitadas.get(id).is_some_and(igual) {
            (self.deitadas).insert(id.to_owned(), Arc::new(posicoes.to_vec()));
            self.ents.remove(id);
        }
    }

    /// Esta voltou ao `Sim` e ainda não tem malha lá: segue desenhada daqui, se houver o que desenhar.
    pub(super) fn segurar(&mut self, id: &str) -> bool {
        let tem = self.ligada
            && self
                .ents
                .get(id)
                .and_then(|g| g.ent.as_ref())
                .is_some_and(EntFora::tem_malha);
        if tem {
            self.seguras.insert(id.to_owned());
        }
        tem
    }

    /// `so_cenario`: o que saiu do `Sim` pela distância fica de fora.
    pub(super) fn extrair(&mut self, c: &Ctx<'_>, s: &mut Saida<'_>, so_cenario: bool) {
        let q = c.q;
        let agora = (q.passo / CONFERE_LAGOS, q.reduzidas.len());
        if !so_cenario && self.cobertos.as_ref().is_none_or(|(v, _)| *v != agora) {
            self.cobertos = Some((agora, lagos_cobertos(q)));
        }
        let mut presentes = (self.cobertos.as_ref()).map_or_else(BTreeSet::new, |(_, v)| v.clone());
        presentes.extend(
            (q.entidades.lista.iter().zip(&q.estados))
                .filter(|(e, x)| !x.particulas.vazia() && e_agua(e))
                .map(|(e, _)| e.id.clone()),
        );
        let (entidades, fora) = (q.entidades.revisao, q.fora.revisao);
        let revs = (entidades, fora, q.rios.clone(), presentes);
        if self.aguas.as_ref().is_none_or(|(r, _)| *r != revs) {
            let v = aguas_adormecidas(q, s.cena.liquid_style, &revs.3);
            self.aguas = Some((revs, v.into_iter().map(Arc::new).collect()));
        }
        if let Some((_, v)) = self.aguas.as_ref().filter(|_| !so_cenario) {
            s.cena.surfaces.extend(v.iter().cloned());
        }
        let revs = (q.entidades.revisao, q.materiais.revisao);
        if self.aguas_cenario.as_ref().is_none_or(|(r, _)| *r != revs) {
            self.aguas_cenario = Some((revs, aguas_de_cenario(c, s.cena.liquid_style)));
        }
        for (id, m) in self.aguas_cenario.iter().flat_map(|(_, v)| v) {
            if q.entidade(id).is_some_and(|(_, e)| e.vivo) {
                s.cena.surfaces.push(m.clone());
            }
        }
        let tabela = self.tabela(c);

        // candidatas, das mais perto para as mais longe
        let mut lista: Vec<(f32, &Arc<EntidadeQuadro>, &ForaDoSim)> = Vec::new();
        let mut mata: Vec<&Arc<EntidadeQuadro>> = Vec::new();
        for (id, o) in q.fora.iter() {
            if so_cenario && *o != ForaDoSim::Cenario {
                continue;
            }
            let Some((_, estado)) = q.entidade(id) else {
                continue;
            };
            let Some(e) = q.entidades.get(id).filter(|_| estado.vivo) else {
                continue;
            };
            let Some(def) = e.def.as_deref() else {
                continue;
            };
            if !matches!(&def.kind, EntityKind::Gerador { tipo, .. } if tipo_desenhavel(tipo)) {
                continue;
            }
            if *o == ForaDoSim::Cenario {
                mata.push(e);
                continue;
            }
            let centro = self
                .ents
                .get(id)
                .and_then(|g| g.ent.as_ref())
                .filter(|e| !e.amostras.is_empty() || e.arvore.is_some())
                .map_or(def.transform.translation, |e| e.centro);
            let d = c.camera.map_or(0.0, |p| p.distance(centro));
            if d <= DIST_FORA_MAX {
                lista.push((d, e, o));
            }
        }
        lista.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
        let vistas: BTreeSet<&str> = lista.iter().map(|(_, e, _)| e.id.as_str()).collect();
        self.ents
            .retain(|k, _| vistas.contains(k.as_str()) || self.seguras.contains(k));
        self.vestes.retain(|k, _| q.entidade(k).is_some());
        self.deitadas.retain(|k, _| q.entidade(k).is_some());

        let teto = if c.esperar || c.tapado {
            usize::MAX
        } else {
            match c.max_montagens {
                0 => EM_ANDAMENTO,
                n => n.min(EM_ANDAMENTO),
            }
        };
        for (d, e, o) in &lista {
            if self.oficina.em_andamento() >= teto {
                break;
            }
            let k = chave(e, o);
            let g = self.ents.entry(e.id.clone()).or_insert(Guardada {
                chave: 0,
                ent: None,
            });
            if g.chave != k || g.ent.is_none() {
                let (e, o, t) = ((*e).clone(), (*o).clone(), tabela.clone());
                let vestes = self.vestes.get(&e.id).cloned();
                let deitada = self.deitadas.get(&e.id).cloned();
                self.oficina
                    .pedir_na_vez(vez(*d), chave_texto(&e.id), k, move || {
                        let feita = entrada(
                            &t.registro,
                            &e,
                            &o,
                            vestes.as_deref().map(Vec::as_slice),
                            deitada,
                        )
                        .and_then(|x| montar(&t.registro, x, &t))
                        // sem forma: guarda vazia (não remonta a cada quadro)
                        .unwrap_or_default();
                        Feito::Entidade(Box::new(feita))
                    });
            }
        }
        if c.esperar {
            self.guardar(true);
        }
        for (d, e, _) in &lista {
            if let Some(ef) = self.ents.get_mut(&e.id).and_then(|g| g.ent.as_mut()) {
                let limite = DIST_FORA_DETALHE - if ef.longe { FOLGA_DETALHE } else { 0.0 };
                ef.longe = *d > limite;
            }
        }
        self.pedir_malhas(&lista, &tabela, teto);
        if c.esperar {
            self.guardar(true);
        }
        self.faltam = self.por_chegar(&lista);
        self.desenhar(&lista, c, s);
        self.plantar(&mata, &tabela, teto, c, s);
    }

    /// Árvores de cenário: as de mesmos parâmetros usam a mesma malha, então saem num desenho só, e cada uma
    /// custa duas poses.
    fn plantar(
        &mut self,
        mata: &[&Arc<EntidadeQuadro>],
        tabela: &Arc<Tabela>,
        teto: usize,
        c: &Ctx<'_>,
        s: &mut Saida<'_>,
    ) {
        if self.plantadas.len() != mata.len()
            || !mata.iter().all(|e| self.plantadas.contains_key(&e.id))
        {
            let ids: BTreeSet<&str> = mata.iter().map(|e| e.id.as_str()).collect();
            self.plantadas.retain(|k, _| ids.contains(k.as_str()));
        }
        let mut mudou = false;
        let mut lista: Vec<(f32, &str)> = Vec::with_capacity(mata.len());
        for e in mata {
            let Some(def) = &e.def else {
                continue;
            };
            let antes = self.plantadas.get(&e.id);
            if antes.is_none_or(|p| !Arc::ptr_eq(&p.def, def)) {
                let vento = antes.map_or_else(Vento::default, |p| p.vento);
                mudou = true;
                let params = match &def.kind {
                    EntityKind::Gerador { params, .. } => params.deserialize_into::<TreeParams>(),
                    _ => continue,
                };
                let params = params.ok().map(Arc::new);
                let forma = params.as_ref().map(|p| chave_texto(&format!("{p:?}")));
                let seed = params.as_ref().map_or(0, |p| p.seed);
                if let (Some(f), Some(params)) = (forma, params) {
                    self.formas.entry(f).or_insert(Forma {
                        params,
                        pronta: None,
                    });
                }
                self.plantadas.insert(
                    e.id.clone(),
                    Plantada {
                        def: def.clone(),
                        forma,
                        seed,
                        xf: def.transform,
                        limites: None,
                        vento,
                    },
                );
            }
            let pe = def.transform.translation;
            let d = c.camera.map_or(0.0, |p| p.distance(pe));
            if d <= DIST_FORA_MAX {
                lista.push((d, e.id.as_str()));
            }
        }
        if mudou {
            let usadas: BTreeSet<u64> = self.plantadas.values().filter_map(|p| p.forma).collect();
            self.formas.retain(|k, _| usadas.contains(k));
        }
        lista.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));

        // as formas que faltam, das árvores mais perto para as mais longe
        if self.formas.values().any(|f| f.pronta.is_none()) {
            for (d, id) in &lista {
                if self.oficina.em_andamento() >= teto {
                    break;
                }
                let Some(k) = self.plantadas[*id].forma else {
                    continue;
                };
                let Some(f) = self.formas.get(&k).filter(|f| f.pronta.is_none()) else {
                    continue;
                };
                let (p, t) = (f.params.clone(), tabela.clone());
                self.oficina.pedir_na_vez(vez(*d), k, k, move || {
                    let a = montar_arvore(&p, &Transform::IDENTITY, &t, None);
                    Feito::Forma(a.map(|a| Box::new(a.forma.partilhada(&a.poses))))
                });
            }
            if c.esperar {
                self.guardar(true);
            }
        }

        // o que cada uma pede na forma mais simples fica guardado: nenhuma some por falta de orçamento
        let mut faltam = 0;
        let mut prontas: Vec<(&str, &Arvore)> = Vec::with_capacity(lista.len());
        for (_, id) in &lista {
            let Some(k) = self.plantadas[*id].forma else {
                continue;
            };
            match self.formas.get(&k).map(|f| &f.pronta) {
                Some(Some(Some(a))) => prontas.push((id, a)),
                Some(None) if !self.oficina.falhou(k, k) => faltam += 1,
                _ => {}
            }
        }
        self.faltam += faltam;
        let mut reserva: usize = (prontas.iter())
            .map(|(_, a)| a.vertices(0.0, MAIS_SIMPLES))
            .sum();
        let mut orc = VERTICES_MATA_MAX.max(reserva);
        for (id, a) in prontas {
            let Some(p) = self.plantadas.get_mut(id) else {
                continue;
            };
            let m =
                Mat4::from_scale_rotation_translation(p.xf.scale, p.xf.rotation, p.xf.translation);
            let limites = *(p.limites).get_or_insert_with(|| {
                let b = a.limites();
                let mut out = Aabb::EMPTY;
                for k in 0..8 {
                    let lado = |bit: usize, a: f32, b: f32| if k & bit == 0 { a } else { b };
                    out.grow(m.transform_point3(Vec3::new(
                        lado(1, b.min.x, b.max.x),
                        lado(2, b.min.y, b.max.y),
                        lado(4, b.min.z, b.max.z),
                    )));
                }
                out
            });
            let d = c.distancia(&limites);
            reserva -= a.vertices(0.0, MAIS_SIMPLES);
            let livre = orc - reserva;
            let menos = (0..MAIS_SIMPLES)
                .find(|&k| a.vertices(d, k) <= livre)
                .unwrap_or(MAIS_SIMPLES);
            orc -= a.vertices(d, menos);
            s.stats.outside_simplified += usize::from(menos > 0);
            let balanco = (c.q.entidade(id)).map_or_else(Default::default, |(_, x)| x.balanco);
            // o balanço da malha é o do tamanho em que ela foi montada
            let vento = p.vento.seguir(&balanco, c.q.tempo_s) * p.xf.scale.y;
            let mut pose = Pose::nova(m);
            pose.estado[2] = vento.x;
            pose.estado[3] = vento.z;
            if menos > 0 {
                pose.params[3] = a.teto_da_copa(d, menos);
            }
            // só onde o chão lembra de alguém: nos outros o shader nem procura
            let pisado = a.abre_passagem() && lembra(&c.q.memoria, &limites);
            for malha in a.malhas_simples(d, menos) {
                let mut pose = pose;
                if malha.kind() == VisualMeshKind::Copa {
                    let t = Arvore::tom_no_lugar(p.seed, p.xf.translation);
                    pose.cor = [t.x, t.y, t.z, 1.0];
                }
                if pisado {
                    pose.cor[3] = 2.0;
                }
                let ini = s.cena.poses.len();
                s.cena.poses.push(pose);
                s.objeto(malha.clone(), ini, 1, limites, false);
            }
            s.stats.outside_full += 1;
            s.stats.outside_entities += 1;
        }
    }

    /// Construções à distância do detalhe ainda sem a malha completa.
    fn por_chegar(&self, lista: &[(f32, &Arc<EntidadeQuadro>, &ForaDoSim)]) -> usize {
        lista
            .iter()
            .take_while(|(d, ..)| *d <= DIST_FORA_DETALHE)
            .filter(|(_, e, o)| match self.ents.get(&e.id) {
                Some(g) if self.oficina.falhou(chave_texto(&e.id), g.chave) => false,
                Some(Guardada { ent: Some(ef), .. }) => {
                    ef.construcao && !ef.amostras.is_empty() && ef.completa.is_none()
                }
                _ => !self.oficina.falhou(chave_texto(&e.id), chave(e, o)),
            })
            .count()
    }

    /// (faltam, prontas) em volta da câmera.
    pub(super) fn pendentes(&self) -> (usize, usize) {
        (self.faltam, self.oficina.feitas())
    }

    /// Manda montar a malha do nível que cada entidade pede.
    fn pedir_malhas(
        &mut self,
        lista: &[(f32, &Arc<EntidadeQuadro>, &ForaDoSim)],
        tabela: &Arc<Tabela>,
        teto: usize,
    ) {
        for (d, e, _) in lista {
            if self.oficina.em_andamento() >= teto {
                return;
            }
            let Some(g) = self.ents.get(&e.id) else {
                continue;
            };
            let Some(ef) = g.ent.as_ref().filter(|x| !x.amostras.is_empty()) else {
                continue;
            };
            let k = chave_texto(&e.id);
            if ef.construcao && ef.completa.is_none() && !ef.longe {
                let (p, t) = (ef.pecas.clone(), tabela.clone());
                self.oficina.pedir_na_vez(vez(*d), k, g.chave, move || {
                    Feito::Completa(malha(VisualMeshKind::Peca, malha_construcao(&p, &t)))
                });
                continue;
            }
            let n = usize::from(*d > DIST_IMPOSTOR_FINO);
            if ef.longe && ef.impostores[n].is_none() {
                let (a, t) = (ef.amostras.clone(), tabela.clone());
                self.oficina.pedir_na_vez(vez(*d), k, g.chave, move || {
                    let p = impostor(&a, CEL_IMPOSTOR[n], &t);
                    Feito::Impostor(n, malha(VisualMeshKind::Reconstruida, p))
                });
            }
        }
    }

    fn desenhar(
        &mut self,
        lista: &[(f32, &Arc<EntidadeQuadro>, &ForaDoSim)],
        c: &Ctx<'_>,
        s: &mut Saida<'_>,
    ) {
        let (mut orc_pecas, mut orc_fora) = (super::VERTICES_PECAS_MAX, VERTICES_FORA_MAX);
        // o que as árvores pedem na forma mais simples fica guardado para elas: nenhuma some
        let minimo = |a: &ArvoreFora| a.forma.vertices(0.0, MAIS_SIMPLES);
        let mut reserva: usize = (lista.iter())
            .filter_map(|(_, e, _)| self.ents.get(&e.id)?.ent.as_ref()?.arvore.as_deref())
            .map(minimo)
            .sum();
        for id in &self.seguras {
            let Some(ef) = self.ents.get_mut(id).and_then(|g| g.ent.as_mut()) else {
                continue;
            };
            if let Some(a) = &mut ef.arvore {
                a.na_cena(id, c, s, 0);
                s.stats.outside_full += 1;
                s.stats.outside_entities += 1;
                continue;
            }
            let velha = ef.velha.as_ref();
            let completa = ef.completa.as_ref();
            let imp = ef.impostores.iter().flatten().next();
            if let Some(ms) = completa.or(velha.and_then(|v| v.completa.as_ref())) {
                for m in ms {
                    orc_pecas = orc_pecas.saturating_sub(m.vertices().len());
                    s.malha_no_mundo(m.clone(), 0.0);
                }
                s.stats.pieces += ef.pecas.iter().filter(|p| !p.quebrada).count();
                s.stats.outside_full += 1;
            } else if let Some(m) = imp {
                s.malha_no_mundo(m.clone(), 0.0);
                s.stats.outside_impostors += 1;
            }
            s.stats.outside_entities += 1;
        }
        for (d, e, _) in lista {
            let Some(ef) = self.ents.get_mut(&e.id).and_then(|g| g.ent.as_mut()) else {
                continue;
            };
            if let Some(a) = &mut ef.arvore {
                let limites = a.limites;
                let d = c.distancia(&limites);
                reserva -= minimo(a);
                let livre = orc_fora.saturating_sub(reserva);
                let menos = (0..MAIS_SIMPLES)
                    .find(|&k| a.forma.vertices(d, k) <= livre)
                    .unwrap_or(MAIS_SIMPLES);
                let v = a.forma.vertices(d, menos);
                if v > orc_fora {
                    s.stats.outside_over_budget += 1;
                    continue;
                }
                orc_fora -= v;
                s.stats.outside_simplified += usize::from(menos > 0);
                a.na_cena(&e.id, c, s, menos);
                s.stats.outside_full += 1;
                s.stats.outside_entities += 1;
                continue;
            }
            let n = usize::from(*d > DIST_IMPOSTOR_FINO);
            // o nível certo; enquanto ele não chega, o da forma anterior, e por fim o que houver
            let perto = !ef.longe;
            let da_velha = |v: &Malhas| v.impostores[n].clone().or(v.impostores[1 - n].clone());
            let imp = ef.impostores[n]
                .clone()
                .or_else(|| ef.velha.as_deref().and_then(da_velha))
                .or_else(|| ef.impostores[1 - n].clone());
            let completa = ef
                .completa
                .as_ref()
                .or_else(|| ef.velha.as_ref().and_then(|v| v.completa.as_ref()))
                .filter(|_| perto || imp.is_none())
                .filter(|m| {
                    let v: usize = m.iter().map(|m| m.vertices().len()).sum();
                    let orc = if ef.construcao {
                        &mut orc_pecas
                    } else {
                        &mut orc_fora
                    };
                    let guardado = if ef.construcao { 0 } else { reserva };
                    let cabe = v + guardado <= *orc || (ef.construcao && *d < SEMPRE_INTEIRA);
                    if cabe {
                        *orc = orc.saturating_sub(v);
                    }
                    cabe
                });
            if let Some(ms) = completa {
                ms.iter().for_each(|m| s.malha_no_mundo(m.clone(), 0.0));
                s.stats.outside_full += 1;
                s.stats.outside_entities += 1;
                s.stats.pieces += ef.pecas.iter().filter(|p| !p.quebrada).count();
            } else if let Some(m) = imp {
                if m.vertices().len() + reserva > orc_fora {
                    s.stats.outside_over_budget += 1;
                    continue;
                }
                orc_fora -= m.vertices().len();
                s.malha_no_mundo(m.clone(), 0.0);
                s.stats.outside_impostors += 1;
                s.stats.outside_entities += 1;
            }
        }
        let fora = s.stats.outside_over_budget;
        if fora > self.avisadas {
            self.avisadas = fora;
            tracing::warn!(
                "{fora} de {} entidades fora da simulação sem lugar no orçamento de {VERTICES_FORA_MAX} vértices, \
                 mesmo na forma mais simples: não aparecem",
                lista.len()
            );
        }
    }
}

/// Margem de uma água de cenário no mundo; `None` se a entidade não é uma, ou não tem forma.
fn margem_da_agua(e: &EntidadeQuadro) -> Option<(generators::AguaCenario, Vec<Vec3>)> {
    let def = e.def.as_deref()?;
    let EntityKind::Gerador { tipo, params } = &def.kind else {
        return None;
    };
    if tipo != world::build::AGUA_CENARIO {
        return None;
    }
    let a: generators::AguaCenario = params.deserialize_into().ok()?;
    let m = a.margem().ok()?;
    let t = def.transform;
    let v = m
        .iter()
        .map(|p| t.apply(Vec3::new(p.x, 0.0, p.y)))
        .collect();
    Some((a, v))
}

/// Material e margem, no mundo, de cada água de cenário.
pub(in crate::extract) fn margens_das_aguas(q: &QuadroMundo) -> Vec<(String, Vec<Vec3>)> {
    (q.entidades.lista.iter())
        .filter_map(|e| margem_da_agua(e))
        .map(|(a, m)| (a.material, m))
        .collect()
}

/// Caixas das águas de cenário: a planície em volta da cena conta com elas, como com os modelos.
pub(in crate::extract) fn caixas_das_aguas(q: &QuadroMundo) -> Vec<Aabb> {
    (q.fora.iter())
        .filter(|(_, o)| **o == ForaDoSim::Cenario)
        .filter_map(|(id, _)| margem_da_agua(q.entidades.get(id)?))
        .map(|(_, m)| {
            m.iter().fold(Aabb::EMPTY, |mut b, p| {
                b.grow(*p);
                b
            })
        })
        .collect()
}

/// Superfícies das águas de cenário, na cor do líquido de cada uma. `agua` = o estilo da água.
fn aguas_de_cenario(c: &Ctx<'_>, agua: SurfaceStyle) -> Vec<(String, Arc<SurfaceMesh>)> {
    let q = c.q;
    (q.entidades.lista.iter())
        .filter_map(|e| {
            let (a, margem) = margem_da_agua(e)?;
            let i = (q.materiais.defs().iter()).position(|d| d.name == a.material);
            let style = i.and_then(|i| c.mats.get(i)).map_or(agua, |m| {
                let (tint, absorption) = crate::scene::volume_do_liquido(m.color, m.opacity);
                SurfaceStyle::Liquido { tint, absorption }
            });
            let normal = e.def.as_deref()?.transform.rotation * Vec3::Y;
            let planta: Vec<glam::Vec2> =
                margem.iter().map(|p| glam::Vec2::new(p.x, p.z)).collect();
            let m = SurfaceMesh {
                vertices: (margem.iter())
                    .map(|p| crate::scene::SurfaceVertex {
                        position: p.to_array(),
                        normal: normal.to_array(),
                    })
                    .collect(),
                // virado para cima (anti-horário visto de cima)
                indices: (orelhas(&planta).iter())
                    .flat_map(|t| [t[0], t[2], t[1]])
                    .collect(),
                style,
            };
            Some((e.id.clone(), Arc::new(m)))
        })
        .collect()
}

fn e_agua(e: &EntidadeQuadro) -> bool {
    (e.def.as_deref())
        .is_some_and(|d| matches!(&d.kind, EntityKind::Gerador { tipo, .. } if tipo == "agua"))
}

/// De quantos em quantos passos se confere que lagos têm a água de volta.
const CONFERE_LAGOS: u64 = 30;

/// Lagos de até [`LAGO_PEQUENO`] cuja água, de volta de longe como partículas soltas, sem dono, cobre quase todo o
/// contorno: aparecem por ela. Com a folha plana da definição por cima, a beira do contorno seria um degrau no meio d'água.
fn lagos_cobertos(q: &QuadroMundo) -> BTreeSet<String> {
    /// Lado da caixa, m, que o maior deles ocupa.
    const LAGO_PEQUENO: f32 = 60.0;
    const COBERTO: f32 = 0.7;
    let mut out = BTreeSet::new();
    for (e, estado) in q.entidades.lista.iter().zip(&q.estados) {
        let Some(def) = e.def.as_deref().filter(|_| estado.particulas.vazia()) else {
            continue;
        };
        let EntityKind::Gerador { tipo, params } = &def.kind else {
            continue;
        };
        if tipo != "agua" || params.get_str("tipo", "lago") != "lago" {
            continue;
        }
        let t = def.transform.translation;
        let Some(lista) = params.get("contorno").and_then(world::Value::as_list) else {
            continue;
        };
        let pts: Vec<glam::Vec2> = (lista.iter().filter_map(world::Value::as_vec3))
            .map(|p| glam::Vec2::new(t.x + p.x, t.z + p.z))
            .collect();
        let (a, b) = pts.iter().fold(
            (glam::Vec2::INFINITY, glam::Vec2::NEG_INFINITY),
            |(a, b), p| (a.min(*p), b.max(*p)),
        );
        let n = (b - a).ceil();
        if pts.len() < 3 || n.max_element() > LAGO_PEQUENO {
            continue;
        }
        // quadrados de um metro, com ou sem água
        let (nx, nz) = (n.x.max(1.0) as usize, n.y.max(1.0) as usize);
        let mut com = vec![false; nx * nz];
        for p in std::iter::once(&q.particulas).chain(q.reduzidas.iter().map(|r| &*r.particulas)) {
            for ((p, fase), sinais) in p.pos.iter().zip(&p.fase).zip(&p.sinais) {
                let d = glam::Vec2::new(p.x, p.z) - a;
                let dentro = d.min_element() >= 0.0 && d.x < nx as f32 && d.y < nz as f32;
                let viva = *fase == Phase::Liquid && !sinais.contains(ParticleFlags::DEAD);
                if viva && dentro && (p.y - t.y).abs() < 1.0 {
                    com[d.y as usize * nx + d.x as usize] = true;
                }
            }
        }
        let no_contorno = |p: glam::Vec2| {
            let mut dentro = false;
            for (k, a) in pts.iter().enumerate() {
                let b = pts[(k + 1) % pts.len()];
                if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y)
                {
                    dentro = !dentro;
                }
            }
            dentro
        };
        let (mut cabem, mut cobertos) = (0, 0);
        for (i, com) in com.iter().enumerate() {
            if no_contorno(a + glam::Vec2::new((i % nx) as f32 + 0.5, (i / nx) as f32 + 0.5)) {
                cabem += 1;
                cobertos += usize::from(*com);
            }
        }
        if cabem > 0 && cobertos as f32 >= COBERTO * cabem as f32 {
            out.insert(e.id.clone());
        }
    }
    out
}

/// Superfícies de água das entidades `agua` que não aparecem pelas partículas (adormecidas, em regiões
/// agregadas ou em disco), no estilo `estilo`.
fn aguas_adormecidas(
    q: &QuadroMundo,
    estilo: SurfaceStyle,
    presentes: &BTreeSet<String>,
) -> Vec<SurfaceMesh> {
    use crate::scene::SurfaceVertex;
    let mut vs: Vec<SurfaceVertex> = Vec::new();
    let mut is: Vec<u32> = Vec::new();
    let cima = [0.0, 1.0, 0.0];
    for e in &q.entidades.lista {
        let Some(def) = e.def.as_deref() else {
            continue;
        };
        let EntityKind::Gerador { tipo, params } = &def.kind else {
            continue;
        };
        if tipo != "agua" {
            continue;
        }
        if presentes.contains(&e.id) {
            continue;
        }
        let t = def.transform.translation;
        let lista = |k: &str| -> Vec<Vec3> {
            params
                .get(k)
                .and_then(world::Value::as_list)
                .map(|l| l.iter().filter_map(world::Value::as_vec3).collect())
                .unwrap_or_default()
        };
        match params.get_str("tipo", "lago") {
            "lago" => {
                let nivel = t.y;
                let pts: Vec<glam::Vec2> = lista("contorno")
                    .iter()
                    .map(|p| glam::Vec2::new(t.x + p.x, t.z + p.z))
                    .collect();
                if pts.len() < 3 {
                    continue;
                }
                let base = vs.len() as u32;
                for p in &pts {
                    vs.push(SurfaceVertex {
                        position: [p.x, nivel, p.y],
                        normal: cima,
                    });
                }
                for [a, b, c] in orelhas(&pts) {
                    // virado para cima (anti-horário visto de cima)
                    is.extend([base + a, base + c, base + b]);
                }
            }
            "rio" => {
                let pts: Vec<Vec3> = lista("pontos").iter().map(|p| t + *p).collect();
                if pts.len() < 2 {
                    continue;
                }
                let larg: Vec<f32> = params
                    .get("larguras")
                    .and_then(world::Value::as_list)
                    .map(|l| l.iter().filter_map(world::Value::as_f32).collect())
                    .unwrap_or_default();
                let largura =
                    |i: usize| larg.get(i).or(larg.last()).copied().unwrap_or(2.0).max(0.2);
                let rio: Vec<(Vec3, f32)> = (pts.iter().enumerate())
                    .map(|(i, p)| (*p, largura(i)))
                    .collect();
                let vivo = q.rios.iter().find(|r| r.id == e.id).map(|r| (r.de, r.ate));
                for pts in fora_do_trecho(&rio, vivo) {
                    let base = vs.len() as u32;
                    for (i, (p, l)) in pts.iter().enumerate() {
                        let a = pts[i.saturating_sub(1)].0;
                        let b = pts[(i + 1).min(pts.len() - 1)].0;
                        let dir = glam::Vec2::new(b.x - a.x, b.z - a.z).normalize_or(glam::Vec2::X);
                        let lado = glam::Vec2::new(-dir.y, dir.x) * (l * 0.5);
                        for s in [-1.0f32, 1.0] {
                            vs.push(SurfaceVertex {
                                position: [p.x + lado.x * s, p.y, p.z + lado.y * s],
                                normal: cima,
                            });
                        }
                    }
                    for i in 0..pts.len() as u32 - 1 {
                        let (a0, a1, b0, b1) = (
                            base + 2 * i,
                            base + 2 * i + 1,
                            base + 2 * i + 2,
                            base + 2 * i + 3,
                        );
                        // dois triângulos, os dois lados (a ordem depende do sentido do rio)
                        is.extend([a0, b0, a1, a1, b0, b1, a0, a1, b0, a1, b1, b0]);
                    }
                }
            }
            _ => {}
        }
    }
    if is.is_empty() {
        return Vec::new();
    }
    vec![SurfaceMesh {
        vertices: vs,
        indices: is,
        style: estilo,
    }]
}

/// Os pedaços de um rio (meio e largura de cada ponto) fora do trecho com água simulada, em metros ao longo dele.
fn fora_do_trecho(rio: &[(Vec3, f32)], vivo: Option<(f32, f32)>) -> Vec<Vec<(Vec3, f32)>> {
    let Some((de, ate)) = vivo else {
        return vec![rio.to_vec()];
    };
    let (mut antes, mut depois) = (Vec::new(), Vec::new());
    let mut s = 0.0f32;
    for (k, &(p, l)) in rio.iter().enumerate() {
        if k > 0 {
            let (a, la) = rio[k - 1];
            let passo = glam::Vec2::new(p.x - a.x, p.z - a.z).length();
            let em = |x: f32| {
                let t = (x - s) / passo.max(1e-6);
                (a.lerp(p, t), la + (l - la) * t)
            };
            if s < de && s + passo >= de {
                antes.push(em(de));
            }
            if s < ate && s + passo >= ate {
                depois.push(em(ate));
            }
            s += passo;
        }
        if s < de {
            antes.push((p, l));
        } else if s > ate {
            depois.push((p, l));
        }
    }
    [antes, depois]
        .into_iter()
        .filter(|x| x.len() > 1)
        .collect()
}

/// Triangulação de um polígono simples por orelhas (índices no polígono).
fn orelhas(p: &[glam::Vec2]) -> Vec<[u32; 3]> {
    let area: f32 = (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    let mut idx: Vec<u32> = (0..p.len() as u32).collect();
    if area < 0.0 {
        idx.reverse();
    }
    let cruz = |a: glam::Vec2, b: glam::Vec2, c: glam::Vec2| (b - a).perp_dot(c - a);
    let mut out = Vec::new();
    let mut guarda = 0;
    while idx.len() > 3 && guarda < 10_000 {
        guarda += 1;
        let n = idx.len();
        let mut cortou = false;
        for k in 0..n {
            let (ia, ib, ic) = (idx[(k + n - 1) % n], idx[k], idx[(k + 1) % n]);
            let (a, b, c) = (p[ia as usize], p[ib as usize], p[ic as usize]);
            if cruz(a, b, c) <= 0.0 {
                continue;
            }
            let dentro = idx.iter().any(|&j| {
                if j == ia || j == ib || j == ic {
                    return false;
                }
                let q = p[j as usize];
                cruz(a, b, q) > 0.0 && cruz(b, c, q) > 0.0 && cruz(c, a, q) > 0.0
            });
            if dentro {
                continue;
            }
            out.push([ia, ib, ic]);
            idx.remove(k);
            cortou = true;
            break;
        }
        if !cortou {
            break;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    } else {
        // polígono degenerado: leque do que sobrou
        for k in 1..idx.len().saturating_sub(1) {
            out.push([idx[0], idx[k], idx[k + 1]]);
        }
    }
    out
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::{ExtractCache, ExtractOptions, RenderScene};
    use world::{Scene, Value, World, WorldOptions};

    /// Duas extrações, com o que está longe desligado: o cenário aparece mesmo assim.
    fn desenhar(entidades: Vec<SceneEntity>) -> (World, RenderScene) {
        let mut c: Scene = Scene::new("cenario", sim_core::Dim::D3);
        c.entidades = entidades;
        let w: World = World::from_scene(c, WorldOptions::default()).expect("mundo");
        let opts = ExtractOptions {
            camera_position: Some(Vec3::new(2.0, 1.5, 4.0)),
            esperar: true,
            outside_active_area: false,
            ..Default::default()
        };
        let mut cache = ExtractCache::new();
        crate::extract_scene(&w, &opts, &mut cache);
        let s = crate::extract_scene(&w, &opts, &mut cache);
        (w, s)
    }

    fn gerador(id: &str, tipo: &str, params: Value) -> SceneEntity {
        SceneEntity::new(
            id,
            EntityKind::Gerador {
                tipo: tipo.into(),
                params,
            },
        )
    }

    /// Só a superfície, no nível da entidade e virada para cima: nem partícula nem corpo.
    #[test]
    fn agua_de_cenario_e_so_superficie() {
        let a = generators::AguaCenario {
            raio: 10.0,
            ..Default::default()
        };
        let onde = Vec3::new(3.0, -0.9, 0.0);
        let a = Value::from_serialize(&a).expect("parâmetros");
        let mar = gerador("mar", world::build::AGUA_CENARIO, a).at(onde);
        let (w, s) = desenhar(vec![mar]);
        assert_eq!((w.sim.particles.len(), w.sim.colliders.len()), (0, 0));
        assert_eq!(s.surfaces.len(), 1);
        let m = &s.surfaces[0];
        assert_eq!(m.style, s.liquid_style, "outra cor que não a da água");
        assert!(m.vertices.iter().all(|v| v.position[1] == -0.9));
        let p = |i: u32| Vec3::from_array(m.vertices[i as usize].position);
        let mut area = 0.0;
        for t in m.indices.chunks(3) {
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(n.y > 0.0, "triângulo virado para baixo");
            area += n.y * 0.5;
        }
        assert!(
            (area / (std::f32::consts::PI * 100.0) - 1.0).abs() < 0.02,
            "{area}"
        );
    }

    /// Coqueiros iguais partilham a malha: madeira e copa de cada um, em duas poses.
    #[test]
    fn coqueiros_iguais_partilham_a_malha() {
        let p = TreeParams {
            especie: TreeSpecies::Coqueiro,
            idade_anos: 10.0,
            ..Default::default()
        };
        let p = Value::from_serialize(&p).expect("parâmetros");
        let tipo = world::build::ARVORE_CENARIO;
        let v = (0..6)
            .map(|k| gerador(&format!("c{k}"), tipo, p.clone()).at(Vec3::X * k as f32))
            .collect();
        let (w, s) = desenhar(v);
        assert_eq!((w.sim.particles.len(), w.sim.colliders.len()), (0, 6));
        assert_eq!((s.objetos.len(), s.poses.len()), (12, 12));
        let malhas: BTreeSet<u64> = s.objetos.iter().map(|o| o.malha.revisao()).collect();
        assert_eq!(malhas.len(), 2);
    }

    #[test]
    fn rio_abre_espaco_para_o_trecho_simulado() {
        let rio: Vec<(Vec3, f32)> = (0..5)
            .map(|k| (Vec3::X * (k as f32 * 8.0), 4.0 + k as f32))
            .collect();
        assert_eq!(fora_do_trecho(&rio, None), vec![rio.clone()]);
        let x = |v: &[(Vec3, f32)]| v.iter().map(|p| p.0.x).collect::<Vec<_>>();
        let p = fora_do_trecho(&rio, Some((10.0, 24.0)));
        assert_eq!(
            p.iter().map(|v| x(v)).collect::<Vec<_>>(),
            [vec![0.0, 8.0, 10.0], vec![24.0, 32.0]]
        );
        assert!((p[0][2].1 - 5.25).abs() < 1e-5);
        // trecho na ponta: sobra um pedaço só
        assert_eq!(fora_do_trecho(&rio, Some((-1.0, 12.0))).len(), 1);
    }
}
