//! Malhas visuais da extração: o que é sólido deixa de ser nuvem de esferas.
//!
//! Cada partícula entra em no máximo uma malha, nesta ordem; as cobertas ficam marcadas em
//! [`RenderScene::covered`] e só aparecem no modo de depuração [`crate::VisualMode::Particulas`]:
//!
//! 1. **Corpos articulados** ([`corpos`]): a pele de [`bodies::skin_for_def`], com uma pose por osso.
//! 2. **Formas registradas**, refeitas uma vez pelo gerador da definição: construções
//!    ([`construcoes`]: uma pose por peça), árvores, rochas e formas SDF ([`plantas`]). Peça que
//!    perdeu a forma ou com menos de [`PECA_INTEIRA_MIN`] dos pontos vivos cai no item 4.
//! 3. **Folhas** ([`folhas`]): tufos repetidos por instância.
//! 4. **O resto** ([`soltos`]): pedaços de corpos com a superfície reconstruída, seguidos por uma
//!    pose; material solto como superfície contínua por blocos.
//!
//! O que está **fora do `Sim` principal** (congelado, agregado, em disco ou adormecido) entra pela
//! forma de repouso ou pela pose guardada, com malha completa perto e impostor longe ([`fora`]).
//!
//! As malhas não mudam depois de prontas (a GPU as guarda pela revisão) e são montadas fora da
//! thread do quadro ([`oficina`]): até ficarem prontas, aparecem as partículas ou a malha anterior.
//! Um quadro em regime só calcula poses. Líquidos e gases seguem outro caminho; no 2D nada muda.

mod arvore;
mod construcoes;
mod corpos;
mod folhas;
pub(super) mod fora;
mod mata;
pub(super) mod oficina;
mod plantas;
mod soltos;

pub use fora::{
    CEL_IMPOSTOR, DIST_FORA_DETALHE, DIST_FORA_MAX, DIST_IMPOSTOR_FINO, VERTICES_FORA_MAX,
    VERTICES_MATA_MAX,
};

use super::geometria::{self, Geo, hash01};
use super::{ExtractCache, ExtractOptions, MatVisual};
use crate::pendencias::{OQueFalta, Pendencias};
use crate::scene::{
    Dim, Finish, MaterialState, ObjetoCena, Pose, RenderParticle, RenderScene, SurfaceStyle,
    VisualMaterial, VisualMesh, VisualVertex,
};
use crate::surface::{SurfaceParams, mc_field, reconstruct_surface};
use generators::RockParams;
use generators::construcao::{FormaPeca, TipoPeca};
use glam::{IVec3, Mat3, Quat, Vec3};
use oficina::Oficina;
use sim_core::{Aabb, BodyId};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use world::EntityKind;
use world::quadro::{ForaDoSim, PecasQuadro, QuadroMundo, QuadroPar};

/// Entidade com partículas no `Sim`.
struct Viva<'a> {
    corpo: BodyId,
    transform: sim_core::Transform,
    particulas: &'a [u32],
    /// Vento por cima da pose, na planta em repouso.
    balanco: world::ext::repouso::Balanco,
}

/// Medidas das malhas visuais da última extração.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshStats {
    /// Corpos com pele.
    pub bodies: usize,
    /// Vértices de pele deformados.
    pub skin_vertices: usize,
    /// Peças com forma registrada desenhadas.
    pub pieces: usize,
    /// Peças que perderam a forma (desenhadas pela superfície reconstruída).
    pub broken_pieces: usize,
    /// Peças de construções que ficaram fora do orçamento de vértices
    /// ([`VERTICES_PECAS_MAX`]) ou longe demais ([`DIST_MALHAS_PECAS`]): desenhadas pelas
    /// partículas.
    pub pieces_over_budget: usize,
    /// Segmentos de galho.
    pub tree_segments: usize,
    /// Rochas com malha do campo de distância.
    pub rocks: usize,
    /// Grupos rígidos desenhados pela superfície reconstruída.
    pub reconstructed_groups: usize,
    /// Conjuntos de sólidos sem grupo reconstruídos.
    pub reconstructed_solids: usize,
    /// Deles, os remontados nesta extração (as partículas mudaram; os outros vêm do cache).
    pub reconstructed_solids_rebuilt: usize,
    /// Formas SDF desenhadas pela malha do campo de distância (deformada pelas partículas).
    pub sdf_shapes: usize,
    /// Partículas de folha desenhadas como tufos.
    pub leaves: usize,
    /// Partículas cobertas por malhas.
    pub covered: usize,
    /// Triângulos das malhas visuais.
    pub triangles: usize,
    /// Entidades fora do `Sim` principal (congeladas, agregadas, em disco ou adormecidas)
    /// desenhadas.
    pub outside_entities: usize,
    /// Delas, com a malha completa (o resto por impostor).
    pub outside_full: usize,
    /// Delas, por impostor de voxels.
    pub outside_impostors: usize,
    /// Árvores mais simples do que a distância pede, para caberem no orçamento de vértices.
    pub outside_simplified: usize,
    /// Entidades fora do `Sim` principal que ficaram fora do orçamento de vértices.
    pub outside_over_budget: usize,
    /// Tempo das entidades fora do `Sim` principal (inclui montar as que mudaram), ms.
    pub outside_ms: f64,
    /// Tempo da pele (skinning + normais), ms.
    pub skin_ms: f64,
    /// Tempo das peças, árvores e rochas, ms.
    pub pieces_ms: f64,
    /// Tempo dos grupos reconstruídos, ms.
    pub groups_ms: f64,
    /// Tempo dos sólidos sem grupo e folhas, ms.
    pub solids_ms: f64,
    /// Tempo total das malhas, ms.
    pub total_ms: f64,
}

/// Fração mínima dos pontos de uma peça de construção ainda ligados a partículas vivas para ela
/// ser desenhada pela malha (abaixo disso, a superfície reconstruída do pedaço).
pub const PECA_INTEIRA_MIN: f32 = 0.5;

/// Construções do `Sim` a mais que esta distância da câmera, m, ficam com as partículas (e o nível
/// de detalhe do `world`).
pub const DIST_MALHAS_PECAS: f32 = 250.0;

/// Além desta distância, m, as peças de construção são caixas simples.
pub const DETALHE_PECAS: f32 = 45.0;

/// Orçamento de vértices por quadro das construções fora do `Sim` com malha completa (as mais perto
/// da câmera primeiro; as outras ficam com o impostor).
pub const VERTICES_PECAS_MAX: usize = 1_500_000;

/// Superfície de um grupo rígido no referencial de repouso (relativa à média das posições de
/// repouso).
struct MalhaGrupo {
    p: Vec<Vec3>,
    n: Vec<Vec3>,
    t: Vec<u32>,
    /// Partícula do grupo (posição na lista) mais próxima de cada vértice (cor e estado).
    perto: Vec<u32>,
}

/// Cache das malhas visuais (dentro do [`ExtractCache`]).
#[derive(Default)]
pub(crate) struct MalhasCache {
    corpos: corpos::Corpos,
    construcoes: construcoes::Construcoes,
    plantas: plantas::Plantas,
    folhas: folhas::Folhas,
    soltos: soltos::Soltos,
    fora: fora::Fora,
    mata: mata::Mata,
    render_de: Vec<u32>,
    stats: MeshStats,
}

impl MalhasCache {
    /// Grãos de material seco que corre, no quadro.
    pub(super) fn farelo(&self) -> &[RenderParticle] {
        &self.soltos.farelo
    }

    pub(super) fn pendentes(&self, p: &mut Pendencias) {
        for ((faltam, prontas), o_que) in [
            (self.construcoes.pendentes(), OQueFalta::Construcoes),
            (self.fora.pendentes(), OQueFalta::Construcoes),
            (self.corpos.pendentes(), OQueFalta::Corpos),
            (self.plantas.pendentes(), OQueFalta::Plantas),
            (self.mata.pendentes(), OQueFalta::Plantas),
            (self.soltos.pendentes(), OQueFalta::Soltos),
        ] {
            p.mais(faltam, prontas, o_que);
        }
    }
}

impl ExtractCache {
    /// Medidas das malhas visuais da última extração.
    pub fn mesh_stats(&self) -> MeshStats {
        self.malhas.stats
    }

    /// Esquece as malhas guardadas (pele, peças, grupos): a próxima extração refaz tudo.
    pub fn invalidate_meshes(&mut self) {
        self.malhas = MalhasCache::default();
    }
}

pub(super) fn fnv(h: &mut u64, v: u64) {
    *h ^= v;
    *h = h.wrapping_mul(0x0100_0000_01b3);
}

/// Chave de um id nas oficinas.
fn chave_texto(id: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325;
    id.bytes().for_each(|b| fnv(&mut h, u64::from(b)));
    h
}

/// O que as malhas usam das opções da extração.
pub(super) struct Pedido {
    camera: Option<Vec3>,
    /// Para onde a câmera olha.
    frente: Option<Vec3>,
    /// Espera as montagens (prints).
    esperar: bool,
    tapado: bool,
    max_montagens: usize,
    fora_da_area: bool,
}

impl Pedido {
    pub(super) fn de(o: &ExtractOptions<'_>) -> Self {
        Self {
            camera: o.camera_position,
            frente: o.camera_forward,
            esperar: o.esperar,
            tapado: o.tapado,
            max_montagens: o.outside_max_builds,
            fora_da_area: o.outside_active_area,
        }
    }
}

/// O quadro visto pelas malhas.
struct Ctx<'a> {
    par: &'a QuadroPar,
    q: &'a QuadroMundo,
    alpha: f32,
    camera: Option<Vec3>,
    frente: Option<Vec3>,
    /// Espera as montagens (prints).
    esperar: bool,
    tapado: bool,
    max_montagens: usize,
    mats: &'a [MatVisual],
    acab: &'a [Finish],
    /// Partículas da cena e o índice no `Sim` de cada uma.
    particulas: &'a [RenderParticle],
    indices: &'a [u32],
    /// Partícula do `Sim` → da cena (`u32::MAX` = não extraída).
    render_de: &'a [u32],
    /// Corpos já desenhados pela aparência.
    vestidos: &'a std::collections::BTreeSet<String>,
}

impl Ctx<'_> {
    #[inline]
    fn pos(&self, i: u32) -> Vec3 {
        self.par.particula(i, self.alpha)
    }

    fn viva(&self, i: u32) -> bool {
        self.q.particulas.viva(i)
    }

    /// Viva e ainda do corpo.
    fn do_corpo(&self, i: u32, corpo: BodyId) -> bool {
        self.viva(i) && self.q.particulas.corpo[i as usize] == corpo
    }

    fn raio(&self, i: u32) -> f32 {
        self.q.particulas.raio[i as usize]
    }

    fn cor_do_material(&self, nome: &str) -> Vec3 {
        let k = self.q.materiais.dado.id(nome).index();
        self.mats.get(k).unwrap_or(&self.mats[0]).color
    }

    fn mat(&self, i: u32) -> &MatVisual {
        let k = self.q.particulas.material[i as usize].index();
        self.mats.get(k).unwrap_or(&self.mats[0])
    }

    fn acabamento(&self, i: u32) -> Finish {
        let k = self.q.particulas.material[i as usize].index();
        self.acab.get(k).copied().unwrap_or(Finish::Liso)
    }

    fn da_cena(&self, i: u32) -> Option<&RenderParticle> {
        self.particulas
            .get(*self.render_de.get(i as usize)? as usize)
    }

    /// Cor, material visual e estado da partícula.
    fn aparencia(&self, i: u32) -> ([f32; 4], VisualMaterial, MaterialState) {
        self.da_cena(i).map_or(
            (
                [0.5, 0.5, 0.5, 1.0],
                VisualMaterial::default(),
                MaterialState::default(),
            ),
            |a| (a.color, a.material, a.state),
        )
    }

    /// Código do destaque (0 = nenhum).
    fn destaque(&self, i: u32) -> f32 {
        self.da_cena(i)
            .map_or(0.0, |a| f32::from(a.highlight.code()))
    }

    /// Aparência em degraus: variação que não se vê não refaz malha.
    fn resumo_aparencia(&self, i: u32) -> u64 {
        let Some(a) = self.da_cena(i) else {
            return 0;
        };
        let d = |v: f32| (v.clamp(0.0, 1.0) * 63.0 + 0.5) as u64;
        d(a.color[0])
            | d(a.color[1]) << 6
            | d(a.color[2]) << 12
            | d(a.state.wet) << 18
            | d(a.state.burnt) << 24
            | d(a.state.frozen) << 30
            | d(a.material.emission / 16.0) << 36
            | d(a.material.roughness) << 42
            | u64::from(a.highlight.code()) << 48
    }

    /// Veste a pose com a aparência da partícula `i` (a malha traz a cor neutra).
    fn vestir(&self, p: Pose, i: u32, tom: f32) -> Pose {
        let (c, mat, est) = self.aparencia(i);
        let mut p = p.com_aparencia(
            [c[0] * tom, c[1] * tom, c[2] * tom, 1.0],
            &mat,
            &est,
            crate::scene::Highlight::Nenhum,
        );
        p.params[3] = self.destaque(i);
        p
    }

    /// Caixa das partículas com folga.
    fn caixa(&self, ids: &[u32], folga: f32) -> Aabb {
        let mut b = Aabb::EMPTY;
        ids.iter().for_each(|&i| b.grow(self.pos(i)));
        Aabb::new(b.min - Vec3::splat(folga), b.max + Vec3::splat(folga))
    }

    /// Distância da câmera à caixa, m (0 sem câmera).
    fn distancia(&self, b: &Aabb) -> f32 {
        self.camera
            .map_or(0.0, |p| p.distance(p.clamp(b.min, b.max)))
    }
}

/// Destino das malhas do quadro.
struct Saida<'a> {
    cena: &'a mut RenderScene,
    stats: &'a mut MeshStats,
}

impl Saida<'_> {
    fn cobrir(&mut self, c: &Ctx<'_>, i: u32) {
        if let Some(&r) = c.render_de.get(i as usize)
            && let Some(x) = self.cena.covered.get_mut(r as usize)
        {
            *x = true;
        }
    }

    /// Objeto com as poses de `ini` até o fim das da cena.
    fn objeto(
        &mut self,
        malha: Arc<VisualMesh>,
        ini: usize,
        instancias: u32,
        limites: Aabb,
        destaque: bool,
    ) {
        self.parte_do_objeto(malha, 0, ini, instancias, limites, destaque);
    }

    /// Como [`Self::objeto`], só com os primeiros `indices` da malha (0 = todos).
    fn parte_do_objeto(
        &mut self,
        malha: Arc<VisualMesh>,
        indices: u32,
        ini: usize,
        instancias: u32,
        limites: Aabb,
        destaque: bool,
    ) {
        let quantos = match indices {
            0 => malha.indices().len(),
            n => n as usize,
        };
        self.stats.triangles += quantos / 3 * instancias as usize;
        self.cena.objetos.push(ObjetoCena {
            malha,
            poses: ini as u32..self.cena.poses.len() as u32,
            instancias,
            indices,
            limites,
            destaque,
        });
    }

    /// Malha já no mundo, com a aparência nos vértices.
    fn malha_no_mundo(&mut self, malha: Arc<VisualMesh>, destaque: f32) {
        let Some(b) = malha.limites() else {
            return;
        };
        let ini = self.cena.poses.len();
        let mut p = Pose::default();
        p.params[3] = destaque;
        self.cena.poses.push(p);
        self.objeto(malha, ini, 1, b, destaque > 0.5);
    }
}

/// Vértices de cor neutra: a aparência vem da pose.
fn vertices_neutros(g: &Geo) -> impl Iterator<Item = VisualVertex> + '_ {
    let mat = VisualMaterial {
        roughness: 1.0,
        ..VisualMaterial::default()
    };
    (0..g.p.len()).map(move |k| {
        VisualVertex::new(
            g.p[k],
            g.n[k],
            g.l[k],
            [1.0; 4],
            g.f[k],
            &mat,
            &MaterialState::default(),
        )
    })
}

/// Monta as malhas visuais (chamada no fim da extração).
pub(super) fn extrair(
    par: &QuadroPar,
    alpha: f32,
    pedido: &Pedido,
    cache: &mut ExtractCache,
    cena: &mut RenderScene,
) {
    let t0 = Instant::now();
    cena.objetos.clear();
    cena.poses.clear();
    cena.covered.clear();
    cena.contornadas.clear();
    let q = &*par.atual;
    let mut mc = std::mem::take(&mut cache.malhas);
    let mut stats = MeshStats::default();
    if q.dim != Dim::D3 {
        mc.stats = stats;
        cache.malhas = mc;
        return;
    }
    cena.covered.resize(cena.particles.len(), false);
    let mut render_de = std::mem::take(&mut mc.render_de);
    render_de.clear();
    render_de.resize(q.particulas.len(), u32::MAX);
    for (r, &i) in cache.indices.iter().enumerate() {
        render_de[i as usize] = r as u32;
    }
    let particulas = std::mem::take(&mut cena.particles);
    let c = Ctx {
        par,
        q,
        alpha,
        camera: pedido.camera,
        frente: pedido.frente,
        esperar: pedido.esperar,
        tapado: pedido.tapado,
        max_montagens: pedido.max_montagens,
        mats: &cache.mats,
        acab: &cache.acab,
        particulas: &particulas,
        indices: &cache.indices,
        render_de: &render_de,
        vestidos: &cache.acervo.vestidos,
    };
    let mut s = Saida {
        cena,
        stats: &mut stats,
    };
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    mc.corpos.extrair(&c, &mut s);
    s.stats.skin_ms = ms(t);

    let t = Instant::now();
    let mut construcoes: Vec<(String, Arc<PecasQuadro>, bool)> = Vec::new();
    let mut plantas = Vec::new();
    for (e, estado) in q.entidades.lista.iter().zip(&q.estados) {
        // entrando no `Sim` em fatias: até acabar, vale a forma guardada (`fora`)
        let entrando = q.fora.contains_key(&e.id);
        if !estado.vivo || estado.particulas.vazia() || e.articulado.is_some() || entrando {
            continue;
        }
        if let Some(p) = e.pecas.as_ref().filter(|p| !p.pecas.is_empty()) {
            let d = pedido
                .camera
                .map_or(0.0, |c| c.distance(estado.pose.translation));
            if d <= DIST_MALHAS_PECAS {
                construcoes.push((e.id.clone(), p.clone(), estado.dormindo));
            } else {
                s.stats.pieces_over_budget += p.pecas.len();
            }
            continue;
        }
        if let Some(def) = e.def.as_deref()
            && matches!(
                def.kind,
                EntityKind::Gerador { .. } | EntityKind::Sdf { .. }
            )
        {
            let v = Viva {
                corpo: e.corpo,
                transform: estado.pose,
                particulas: estado.particulas.de(&q.indices),
                balanco: estado.balanco,
            };
            plantas.push((e.id.as_str(), v, &def.kind));
        }
    }
    mc.fora.comecar(pedido.fora_da_area);
    mc.construcoes
        .extrair(&c, &mut s, &construcoes, &mut mc.fora);
    mc.plantas.extrair(&c, &mut s, &plantas, &mut mc.fora);
    s.stats.pieces_ms = ms(t);

    let cenario = || q.fora.values().any(|o| *o == ForaDoSim::Cenario);
    if pedido.fora_da_area || cenario() {
        let t = Instant::now();
        mc.fora.extrair(&c, &mut s, !pedido.fora_da_area);
        s.stats.outside_ms = ms(t);
    }
    if !q.matas.is_empty() || mc.mata.pendentes().0 > 0 {
        let t = Instant::now();
        mc.mata.extrair(&c, &mut s, || mc.fora.tabela(&c));
        s.stats.outside_ms += ms(t);
    }

    let t = Instant::now();
    mc.folhas.extrair(&c, &mut s);
    mc.soltos.extrair(&c, &mut s);
    s.stats.solids_ms = ms(t);

    // objeto destacado tem contorno próprio; as partículas à mostra entram uma a uma (as do
    // material solto coberto já entraram em `soltos`)
    let RenderScene {
        contornadas,
        covered,
        ..
    } = &mut *cena;
    contornadas.extend(
        particulas
            .iter()
            .zip(&*covered)
            .enumerate()
            .filter(|(_, (p, coberta))| {
                p.highlight != crate::scene::Highlight::Nenhum && !**coberta
            })
            .map(|(r, _)| r as u32),
    );
    stats.covered = cena.covered.iter().filter(|&&x| x).count();
    stats.total_ms = ms(t0);
    cena.particles = particulas;
    mc.render_de = render_de;
    mc.stats = stats;
    cache.malhas = mc;
}

/// Quanto uma peça de partículas de raio `raio` pode sair da forma e ainda contar como inteira, m.
fn desvio_max(raio: f32) -> f32 {
    raio * 0.8 + 0.01
}

/// Pose (centro, rotação) que leva `repouso` (relativo à média) às posições atuais; devolve
/// também o maior desvio (perda de forma).
fn ajustar(repouso: &[Vec3], agora: &[Vec3], palpite: Quat) -> (Vec3, Quat, f32) {
    let n = repouso.len().min(agora.len()).max(1);
    let c1 = agora.iter().copied().sum::<Vec3>() / n as f32;
    let mut a = Mat3::ZERO;
    for (q, p) in repouso.iter().zip(agora) {
        a += Mat3::from_cols(
            *p * q.x - c1 * q.x,
            *p * q.y - c1 * q.y,
            *p * q.z - c1 * q.z,
        );
    }
    let r = bodies::geom::extract_rotation(&a, palpite, 10);
    let mut desvio = 0.0f32;
    for (q, p) in repouso.iter().zip(agora) {
        desvio = desvio.max((c1 + r * *q - *p).length());
    }
    (c1, r, desvio)
}

/// Lona: grade `nx × nz` de partículas (linha z, coluna x) desenhada pelas posições atuais,
/// dos dois lados.
fn pano(
    p: &[Vec3],
    nx: u32,
    nz: u32,
    cor: [f32; 4],
    mat: &VisualMaterial,
    est: &MaterialState,
) -> (Vec<VisualVertex>, Vec<u32>) {
    let (nx, nz) = (nx as usize, nz as usize);
    if nx < 2 || nz < 2 || p.len() < nx * nz {
        return (Vec::new(), Vec::new());
    }
    let mut geo = Geo::default();
    geo.p.extend_from_slice(&p[..nx * nz]);
    geo.n.resize(nx * nz, Vec3::Y);
    for k in 0..nz {
        for i in 0..nx {
            geo.l.push(Vec3::new(i as f32 * 0.05, k as f32 * 0.05, 0.0));
        }
    }
    geo.f.resize(nx * nz, Finish::Tecido);
    for k in 0..nz - 1 {
        for i in 0..nx - 1 {
            let a = (k * nx + i) as u32;
            let b = a + 1;
            let c = a + nx as u32;
            let d = c + 1;
            geo.t.extend([a, c, d, a, d, b]);
        }
    }
    geo.normais();
    let verts = (0..geo.p.len())
        .map(|k| VisualVertex::new(geo.p[k], geo.n[k], geo.l[k], cor, Finish::Tecido, mat, est))
        .collect();
    (verts, geo.t)
}

/// Superfície reconstruída de um conjunto de partículas (posições relativas à média) com o
/// índice da partícula mais próxima de cada vértice.
fn malha_de_grupo(pos: &[Vec3], raios: &[f32]) -> MalhaGrupo {
    let n = pos.len().max(1);
    let media = pos.iter().copied().sum::<Vec3>() / n as f32;
    let rel: Vec<Vec3> = pos.iter().map(|p| *p - media).collect();
    let r = (raios.iter().sum::<f32>() / raios.len().max(1) as f32).max(0.003);
    let params = SurfaceParams {
        cell_size: r * 0.55,
        kernel_radius: r * 2.8,
        iso: 0.45,
        max_grid_points: 1_500_000,
    };
    let (sm, _) = reconstruct_surface(&rel, raios, &params, SurfaceStyle::default());
    let (sv, st) = soldar(sm.vertices, sm.indices);
    let sm = crate::scene::SurfaceMesh {
        vertices: sv,
        indices: st,
        style: sm.style,
    };
    let mut p: Vec<Vec3> = sm
        .vertices
        .iter()
        .map(|v| Vec3::from_array(v.position))
        .collect();
    // tira as ondulações das esferas (Taubin: suaviza sem encolher) e refaz as normais
    taubin(&mut p, &sm.indices, 6);
    let nrm = normais_de(&p, &sm.indices);
    let perto = mais_perto(&p, &rel, r * 3.0);
    MalhaGrupo {
        p,
        n: nrm,
        t: sm.indices,
        perto,
    }
}

/// Índice (em `pos`) da partícula mais próxima de cada vértice (grade de lado `cel`).
fn mais_perto(vertices: &[Vec3], pos: &[Vec3], cel: f32) -> Vec<u32> {
    let chave = |q: Vec3| (q / cel).floor().as_ivec3();
    let mut grade: HashMap<IVec3, Vec<u32>> = HashMap::new();
    for (i, q) in pos.iter().enumerate() {
        grade.entry(chave(*q)).or_default().push(i as u32);
    }
    vertices
        .iter()
        .map(|v| {
            let c = chave(*v);
            let mut melhor = (f32::INFINITY, 0u32);
            for raio in 1..4 {
                for dx in -raio..=raio {
                    for dy in -raio..=raio {
                        for dz in -raio..=raio {
                            for &i in grade
                                .get(&(c + IVec3::new(dx, dy, dz)))
                                .into_iter()
                                .flatten()
                            {
                                let d = pos[i as usize].distance_squared(*v);
                                // no empate, o menor índice
                                if d < melhor.0 || d == melhor.0 && i < melhor.1 {
                                    melhor = (d, i);
                                }
                            }
                        }
                    }
                }
                if melhor.0.is_finite() {
                    break;
                }
            }
            melhor.1
        })
        .collect()
}

/// Suavização de Taubin (λ = 0,5, μ = −0,53) pelos vizinhos de cada vértice.
fn taubin(p: &mut [Vec3], tris: &[u32], iteracoes: u32) {
    let n = p.len();
    let mut viz: Vec<Vec<u32>> = vec![Vec::new(); n];
    for t in tris.as_chunks::<3>().0 {
        for k in 0..3 {
            let (a, b) = (t[k] as usize, t[(k + 1) % 3]);
            if a < n && (b as usize) < n && !viz[a].contains(&b) {
                viz[a].push(b);
                viz[b as usize].push(a as u32);
            }
        }
    }
    let mut tmp = p.to_vec();
    for it in 0..iteracoes * 2 {
        let f = if it % 2 == 0 { 0.5 } else { -0.53 };
        for i in 0..n {
            let v = &viz[i];
            tmp[i] = if v.is_empty() {
                p[i]
            } else {
                let m = v.iter().map(|&j| p[j as usize]).sum::<Vec3>() / v.len() as f32;
                p[i] + (m - p[i]) * f
            };
        }
        p.copy_from_slice(&tmp);
    }
}

/// Solda vértices de posição idêntica (o marching cubes em fatias paralelas duplica os
/// vértices das faces entre fatias): sem isso a suavização abre frestas e a luz vaza.
fn soldar(
    verts: Vec<crate::scene::SurfaceVertex>,
    tris: Vec<u32>,
) -> (Vec<crate::scene::SurfaceVertex>, Vec<u32>) {
    let mut mapa: std::collections::HashMap<[u32; 3], u32> =
        std::collections::HashMap::with_capacity(verts.len());
    let mut novo = Vec::with_capacity(verts.len());
    let mut remap = Vec::with_capacity(verts.len());
    for v in &verts {
        let k = v.position.map(f32::to_bits);
        let i = *mapa.entry(k).or_insert_with(|| {
            novo.push(*v);
            (novo.len() - 1) as u32
        });
        remap.push(i);
    }
    let mut t = Vec::with_capacity(tris.len());
    for tri in tris.as_chunks::<3>().0 {
        let (a, b, c) = (
            remap[tri[0] as usize],
            remap[tri[1] as usize],
            remap[tri[2] as usize],
        );
        if a != b && b != c && a != c {
            t.extend([a, b, c]);
        }
    }
    (novo, t)
}

/// Normais por área dos triângulos.
fn normais_de(p: &[Vec3], tris: &[u32]) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; p.len()];
    for t in tris.as_chunks::<3>().0 {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        let f = (p[b] - p[a]).cross(p[c] - p[a]);
        n[a] += f;
        n[b] += f;
        n[c] += f;
    }
    n.iter().map(|x| x.normalize_or(Vec3::Y)).collect()
}

/// Malha do campo de distância de uma rocha (espaço do asset).
fn malha_rocha(p: &RockParams) -> Geo {
    let sdf = generators::rock_sdf(p).compile();
    let meia = (p.tamanho * 0.5).abs() * 1.25 + Vec3::splat(0.05);
    let cel = (p.tamanho.abs().min_element() / 36.0).clamp(0.004, 0.08);
    let lo = -meia;
    let dims = [
        ((2.0 * meia.x) / cel).ceil() as usize + 1,
        ((2.0 * meia.y) / cel).ceil() as usize + 1,
        ((2.0 * meia.z) / cel).ceil() as usize + 1,
    ];
    let mut campo = vec![0f32; dims[0] * dims[1] * dims[2]];
    for z in 0..dims[2] {
        for y in 0..dims[1] {
            for x in 0..dims[0] {
                let q = lo + Vec3::new(x as f32, y as f32, z as f32) * cel;
                campo[(z * dims[1] + y) * dims[0] + x] = -sdf.eval(q);
            }
        }
    }
    let (vs, t) = mc_field(&campo, dims, lo, cel, 0.0);
    let (vs, t) = soldar(vs, t);
    let mut g = Geo {
        p: vs.iter().map(|v| Vec3::from_array(v.position)).collect(),
        n: vs.iter().map(|v| Vec3::from_array(v.normal)).collect(),
        l: Vec::new(),
        f: Vec::new(),
        t,
    };
    g.l = g.p.clone();
    g.f = vec![Finish::Pedra; g.p.len()];
    g
}

/// Geometria de uma peça de construção no referencial dela (centro na origem, eixos da peça) e a
/// variação de tom. `fisico(meia)` devolve a caixa física da peça (retícula + raio das
/// partículas), que tijolo e bloco ocupam inteira. `None` para lona e formas sem malha.
fn geo_da_peca(
    v: &generators::VisualPeca,
    mat_nome: &str,
    fisico: &dyn Fn(Vec3) -> Vec3,
) -> Option<(Geo, f32)> {
    let semente = v.semente;
    let var = |amp: f32| 1.0 + amp * (hash01(semente, 17) - 0.5) * 2.0;
    let fin_mat = Finish::for_material(mat_nome);
    Some(match (v.tipo, v.forma) {
        (_, FormaPeca::Pano { .. }) => return None,
        (TipoPeca::Tora | TipoPeca::Pilar, FormaPeca::Cilindro { raio, meia_altura }) => (
            geometria::tronco_cone(
                -meia_altura,
                meia_altura,
                raio,
                raio,
                14,
                if v.tipo == TipoPeca::Tora {
                    Finish::Casca
                } else {
                    Finish::Madeira
                },
                Some(Finish::Madeira),
            ),
            var(0.06),
        ),
        (_, FormaPeca::Cilindro { raio, meia_altura }) => (
            geometria::tronco_cone(
                -meia_altura,
                meia_altura,
                raio,
                raio,
                12,
                if fin_mat == Finish::Liso {
                    Finish::Madeira
                } else {
                    fin_mat
                },
                Some(Finish::Madeira),
            ),
            var(0.06),
        ),
        (TipoPeca::Tijolo, FormaPeca::Caixa { meia }) => (
            geometria::caixa(
                fisico(meia),
                Finish::Alvenaria,
                0.1,
                0.0,
                None,
                Some(hash01(semente, 5) * 10.0),
            ),
            var(0.09),
        ),
        (TipoPeca::BlocoPedra, FormaPeca::Caixa { meia }) => (
            geometria::caixa(
                if v.irregular { meia } else { fisico(meia) },
                Finish::Pedra,
                if v.irregular { 0.35 } else { 0.1 },
                0.0,
                v.irregular.then_some(semente),
                None,
            ),
            var(0.1),
        ),
        (TipoPeca::Telha, FormaPeca::Caixa { meia }) => {
            let fin = if fin_mat == Finish::Pedra {
                Finish::Pedra
            } else {
                Finish::Telha
            };
            let curva = if fin == Finish::Telha {
                meia.x.min(meia.z) * 0.35
            } else {
                0.0
            };
            (
                geometria::caixa(meia, fin, 0.2, curva, None, None),
                var(0.1),
            )
        }
        (_, FormaPeca::Caixa { meia }) => {
            let fin = match fin_mat {
                Finish::Liso | Finish::Casca => Finish::Madeira,
                f => f,
            };
            (
                geometria::caixa(meia, fin, 0.08, 0.0, None, None),
                var(0.07),
            )
        }
    })
}
