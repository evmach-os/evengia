//! Extensão `"assets"`: geradores, importadores e marcadores no mundo.
//!
//! - Constrói `Gerador`, `Sdf` e `Asset` com [`crate::build`]: `EntityKind::Gerador{tipo,
//!   params}` vira o [`generators::GeneratorSpec`] tipado (Value → serde), `Sdf` vira
//!   [`generators::SdfNode`], `Asset{caminho}` passa pelo [`import::AssetDatabase`] do projeto
//!   (`.glb`, `.gltf`, `*.sdf.ron`, `*.gen.ron`, com cache em `.evengia/cache/particles`) ou é
//!   lido direto (`*.asset.ron`, `*.evpart`). Spawn com `ParticleAsset::spawn_with`, a
//!   transformação da entidade e um `BodyId` alocado no mundo. Compostos da biblioteca de
//!   materiais viram camadas por profundidade.
//! - Terreno: colisor heightfield + partículas de solo granular só na região ativa.
//! - Marcadores do arquivo (spawn, gatilho...) viram entidades `Marcador` filhas
//!   (`<id>/<nome>`); corpos articulados embutidos num asset viram entidades `Corpo` filhas
//!   (construídas pela extensão `corpos`).
//! - Observador de arquivos (`WorldOptions::recarga_a_quente`): quando um asset muda, as
//!   entidades que o usam são reconstruídas no fim do passo (cenas abertas que usam o asset
//!   recarregam na hora). [`World::reload_asset`] faz o mesmo sob pedido.
//! - Snapshot: quais arquivos cada entidade usa e as peças de cada construção.
//! - Peças de construção (gerador `construcao`): a forma visual de cada peça (tijolo, tábua,
//!   telha...) e as partículas dela no `Sim` ficam no estado da entidade
//!   ([`World::entity_pieces`], [`World::entity_piece_poses`]). O mapa é conferido a cada passo:
//!   partícula que morreu (queimou, saiu do mundo), mudou de corpo ou pulou para longe da última
//!   posição (índice reaproveitado) vira perdida; partículas da entidade que voltam com índices
//!   novos (níveis de detalhe) são religadas pela última posição conhecida de cada ponto (a
//!   mais próxima, a menos de meio raio).

use crate::WorldResult;
use crate::build::{self, BuildContext, Built, PecaViva};
use crate::ext::hash_bytes;
use crate::ext::materiais::MaterialsExtension;
use crate::scene::{EntityKind, ID_SEPARATOR, SceneEntity, SceneGame};
use crate::snapshot::EstadoAdiado;
use crate::value::Value;
use crate::world::{LiveEntity, World, WorldEvent, WorldExtension};
use import::{AssetChanged, AssetDatabase, AssetWatcher, ChangeKind};
use materials::Composite;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sim_core::{BodyId, Particles};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Nome da extensão (chave do blob no snapshot).
pub const NAME: &str = "assets";

/// Estado salvo no snapshot.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Estado {
    usos: BTreeMap<String, Vec<String>>,
    estruturados: BTreeSet<String>,
    /// Peças de construção por entidade.
    pecas: BTreeMap<String, Vec<PecaViva>>,
    /// O que cada construção exige do solver ([`generators::construcao::exigencia`]), medido inteira.
    exigencias: BTreeMap<String, f32>,
}

/// Estado dos snapshots de antes das exigências.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct EstadoV2 {
    usos: BTreeMap<String, Vec<String>>,
    estruturados: BTreeSet<String>,
    pecas: BTreeMap<String, Vec<PecaViva>>,
}

/// Estado dos snapshots antigos (sem peças).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct EstadoV1 {
    usos: BTreeMap<String, Vec<String>>,
    estruturados: BTreeSet<String>,
}

/// Pose atual de uma peça de construção, para o `render` desenhar a malha.
#[derive(Clone, Debug, PartialEq)]
pub struct PosePeca {
    /// Índice da peça em [`World::entity_pieces`].
    pub indice: usize,
    /// Tipo (tijolo, telha, tábua...).
    pub tipo: generators::TipoPeca,
    /// Forma com as dimensões reais.
    pub forma: generators::FormaPeca,
    /// Material da peça.
    pub material: String,
    /// Centro atual da malha, m.
    pub centro: glam::Vec3,
    /// Orientação atual da malha.
    pub rotacao: glam::Quat,
    /// Pedra irregular (lascada).
    pub irregular: bool,
    /// Semente de variação visual.
    pub semente: u32,
    /// Fração dos pontos da peça ainda ligados a partículas vivas (1 = inteira; menos = parte
    /// queimou ou se perdeu).
    pub inteira: f32,
}

/// Extensão de assets e geradores.
pub struct AssetsExtension {
    db: Option<AssetDatabase>,
    observador: Option<AssetWatcher>,
    recarga: bool,
    estado: Estado,
    recarregadas: Vec<String>,
    erros: Vec<String>,
    /// Revisão das peças de cada construção (só para publicar; fora do snapshot).
    revisoes: BTreeMap<String, u64>,
    /// Corpos de construção que pediram subpassos (fora do snapshot: o `Sim` já leva os pedidos).
    pediram: BTreeMap<String, BodyId>,
    /// Construções sem ponto ligado nem partícula (só poupa trabalho; fora do snapshot).
    vazias: BTreeSet<String>,
}

/// Número novo de revisão das peças. Único no processo: um mundo refeito nunca repete a revisão
/// de outro.
fn nova_revisao() -> u64 {
    static PROXIMA: AtomicU64 = AtomicU64::new(1);
    PROXIMA.fetch_add(1, Ordering::Relaxed)
}

impl std::fmt::Debug for AssetsExtension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetsExtension")
            .field("banco", &self.db.as_ref().map(|d| d.root().to_path_buf()))
            .field("observando", &self.observador.is_some())
            .field("entidades", &self.estado.usos.len())
            .finish()
    }
}

impl AssetsExtension {
    /// Extensão para o projeto em `raiz` (sem projeto: geradores e `*.asset.ron` só com
    /// caminhos absolutos não funcionam; importa sem cache).
    pub fn new(raiz: Option<&Path>, recarga: bool) -> Self {
        let db = raiz.and_then(|r| match AssetDatabase::open(r) {
            Ok(d) => Some(d),
            Err(e) => {
                tracing::warn!("assets: banco do projeto indisponível: {e}");
                None
            }
        });
        Self {
            db,
            observador: None,
            recarga,
            estado: Estado::default(),
            recarregadas: Vec::new(),
            erros: Vec::new(),
            revisoes: BTreeMap::new(),
            pediram: BTreeMap::new(),
            vazias: BTreeSet::new(),
        }
    }

    /// Banco de assets do projeto.
    pub fn database(&self) -> Option<&AssetDatabase> {
        self.db.as_ref()
    }

    /// Arquivos usados por uma entidade (relativos ao projeto).
    pub fn dependencies(&self, entidade: &str) -> &[String] {
        self.estado
            .usos
            .get(entidade)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Entidades que usam um arquivo (relativo ao projeto, com `/`).
    pub fn users_of(&self, caminho: &str) -> Vec<String> {
        let c = caminho.replace('\\', "/");
        self.estado
            .usos
            .iter()
            .filter(|(_, d)| d.contains(&c))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// A entidade foi construída com ligações ou grupos rígidos (objeto com forma).
    pub fn is_structured(&self, entidade: &str) -> bool {
        self.estado.estruturados.contains(entidade)
    }

    /// Entidades reconstruídas pela última recarga.
    pub fn last_reloaded(&self) -> &[String] {
        &self.recarregadas
    }

    /// Erros das últimas recargas.
    pub fn errors(&self) -> &[String] {
        &self.erros
    }

    /// Liga ou desliga o observador de arquivos.
    pub fn set_hot_reload(&mut self, ligado: bool) {
        self.recarga = ligado;
        if !ligado {
            self.observador = None;
        } else {
            self.start_watcher();
        }
    }

    fn start_watcher(&mut self) {
        if self.observador.is_some() {
            return;
        }
        if let Some(db) = &self.db {
            match db.watch(Duration::from_millis(150)) {
                Ok(w) => self.observador = Some(w),
                Err(e) => tracing::warn!("assets: observador de arquivos indisponível: {e}"),
            }
        }
    }

    /// Reage à mudança de um arquivo do projeto: recarrega no banco os assets afetados e pede
    /// a reconstrução das entidades que os usam. Devolve os ids pedidos.
    pub fn handle_change<G: SceneGame>(
        &mut self,
        world: &mut World<G>,
        ev: &AssetChanged,
    ) -> Vec<String> {
        let rel = ev.path.to_string_lossy().replace('\\', "/");
        let mut afetados: BTreeSet<String> = BTreeSet::new();
        afetados.insert(rel.clone());
        if let Some(db) = &self.db {
            for (p, r) in db.reload_changed(ev) {
                if let Err(e) = r {
                    self.erros.push(format!("{p}: {e}"));
                }
                afetados.insert(p);
            }
            if ev.kind == ChangeKind::Removido {
                db.invalidate(&rel);
            }
        }
        let mut ids: BTreeSet<String> = BTreeSet::new();
        for a in &afetados {
            ids.extend(self.users_of(a));
        }
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| world.entities.contains_key(id))
            .collect();
        for id in &ids {
            world.request_rebuild(id);
        }
        if !ids.is_empty() {
            world.emit(
                WorldEvent::new("asset.changed", NAME, "")
                    .with("caminho", rel.as_str())
                    .with(
                        "entidades",
                        Value::List(ids.iter().map(|s| Value::Text(s.clone())).collect()),
                    ),
            );
        }
        self.recarregadas.clone_from(&ids);
        ids
    }

    /// Cada construção pede para si os subpassos de que precisa, pelo peso que as ligações dela seguram:
    /// o resto da cena não paga, e dormindo ela não pede nada (o solver só conta quem está acordado).
    fn pedir_subpassos<G: SceneGame>(&mut self, world: &mut World<G>) {
        let presentes: BTreeMap<String, BodyId> = (self.estado.pecas.keys())
            .filter_map(|id| {
                let e = world.entities.get(id)?;
                (e.corpo.is_some() && !e.particulas.is_empty()).then(|| (id.clone(), e.corpo))
            })
            .collect();
        for (id, corpo) in &self.pediram {
            if presentes.get(id) != Some(corpo) {
                world.sim.definir_subpassos(*corpo, 0);
            }
        }
        self.pediram.retain(|id, c| presentes.get(id) == Some(c));
        let (g, dt) = (world.sim.config.gravity.length(), world.sim.config.dt);
        for (id, corpo) in presentes {
            let x = *self
                .estado
                .exigencias
                .entry(id.clone())
                .or_insert_with(|| generators::construcao::exigencia(&world.sim, corpo));
            let n = generators::construcao::subpassos(x, g, dt);
            // o que a cena já dá não precisa ser pedido
            let n = if n > world.sim.config.substeps { n } else { 0 };
            if world.sim.subpassos_de(corpo).unwrap_or(0) != n {
                world.sim.definir_subpassos(corpo, n);
            }
            if n > 0 {
                self.pediram.insert(id, corpo);
            } else {
                self.pediram.remove(&id);
            }
        }
    }

    fn composites<G: SceneGame>(world: &World<G>) -> BTreeMap<String, Composite> {
        world
            .extension::<MaterialsExtension>()
            .map(|m| m.composites().clone())
            .unwrap_or_default()
    }

    fn handles(e: &SceneEntity) -> bool {
        match &e.kind {
            EntityKind::Gerador { .. } | EntityKind::Sdf { .. } => true,
            EntityKind::Asset { caminho, .. } => !build::is_body_path(caminho),
            _ => false,
        }
    }
}

impl<G: SceneGame> WorldExtension<G> for AssetsExtension {
    fn name(&self) -> &str {
        NAME
    }

    fn build_entity_full(
        &mut self,
        world: &mut World<G>,
        e: &SceneEntity,
    ) -> Option<WorldResult<Built>> {
        if !Self::handles(e) {
            return None;
        }
        let compostos = Self::composites(world);
        let corpo = world.peek_body();
        let (pronto, separado) = match world.tomar_forma(e) {
            Some(f) => match f.tomar_corpo(corpo, world.sim.config.ambient_temperature) {
                Ok((b, set)) => (None, Some((b, set))),
                Err(a) => (Some(*a), None),
            },
            None => (None, None),
        };
        let r = if let Some((mut b, mut set)) = separado {
            if super::passagens::e_passagem(e) {
                super::passagens::fincar(&mut set, &world.sim);
            }
            let assentadas: Vec<glam::Vec3> = set.particles.iter().map(|p| p.pos).collect();
            let ids = world.receber_conjunto(set);
            for peca in &mut b.pecas {
                // onde a partícula entra de fato: a construção já vem assentada
                peca.ultimas = (peca.particulas.iter().zip(&peca.repouso))
                    .map(|(&i, x)| assentadas.get(i as usize).copied().unwrap_or(*x))
                    .collect();
                for i in &mut peca.particulas {
                    // fora do `Sim`: religa pela última posição quando as partículas entrarem
                    *i = ids
                        .as_ref()
                        .and_then(|ids| ids.get(*i as usize).copied())
                        .unwrap_or(u32::MAX);
                }
            }
            b.particulas = ids.unwrap_or_default();
            Ok(b)
        } else {
            let mut ctx = BuildContext {
                sim: &mut world.sim,
                registry: &world.materiais,
                raiz: world.raiz.as_deref(),
                db: self.db.as_ref(),
                composites: Some(&compostos),
                corpo,
                so_colisores: false,
                pronto,
                coleta: None,
            };
            build::build_entity(&mut ctx, e)
        };
        let mut b = match r {
            Ok(b) => b,
            Err(x) => return Some(Err(x)),
        };
        if b.corpo.is_some() {
            world.alloc_body();
        }
        // objeto com forma nascendo dentro de material solto (solo, água): desloca o material
        if b.estruturado && !b.particulas.is_empty() {
            let fora = world.deslocar_solto(&b.particulas);
            if fora > 0 {
                tracing::debug!(
                    "'{}': deslocou {fora} partícula(s) de material solto ao nascer",
                    e.id
                );
            }
        }
        // corpos articulados embutidos no asset → entidades filhas da extensão `corpos`
        for (k, def) in b.corpos.iter().enumerate() {
            let v = match Value::from_serialize(def) {
                Ok(v) => v,
                Err(x) => {
                    b.aviso = Some(format!("corpo {k} do asset não pôde ser lido: {x}"));
                    continue;
                }
            };
            let nome = if def.name.is_empty() {
                format!("corpo_{k}")
            } else {
                def.name.clone()
            };
            let mut f = SceneEntity::new(
                &format!("{}{ID_SEPARATOR}{nome}", e.id),
                EntityKind::Corpo {
                    def: v,
                    controlador: None,
                },
            );
            f.nome = nome;
            f.tags = vec!["importado".into()];
            b.filhos.push(f);
        }
        if b.dependencias.is_empty() {
            self.estado.usos.remove(&e.id);
        } else {
            self.estado
                .usos
                .insert(e.id.clone(), b.dependencias.clone());
        }
        if b.estruturado {
            self.estado.estruturados.insert(e.id.clone());
        } else {
            self.estado.estruturados.remove(&e.id);
        }
        if b.pecas.is_empty() {
            self.estado.pecas.remove(&e.id);
            self.estado.exigencias.remove(&e.id);
            self.revisoes.remove(&e.id);
        } else {
            self.estado
                .pecas
                .insert(e.id.clone(), std::mem::take(&mut b.pecas));
            // refeita: mede de novo quando as partículas estiverem todas no `Sim`
            self.estado.exigencias.remove(&e.id);
            self.revisoes.insert(e.id.clone(), nova_revisao());
            self.vazias.remove(&e.id);
        }
        Some(Ok(b))
    }

    fn on_build(&mut self, world: &mut World<G>) -> WorldResult<()> {
        self.pedir_subpassos(world);
        if self.recarga {
            self.start_watcher();
        }
        Ok(())
    }

    fn on_restore(&mut self, world: &mut World<G>) {
        self.pediram = (self.estado.exigencias.keys())
            .filter_map(|id| {
                let corpo = world.entities.get(id)?.corpo;
                world
                    .sim
                    .subpassos_de(corpo)
                    .is_some()
                    .then(|| (id.clone(), corpo))
            })
            .collect();
        if self.recarga {
            self.start_watcher();
        }
    }

    fn on_step(&mut self, world: &mut World<G>) {
        for id in manter_pecas(&mut self.estado.pecas, &mut self.vazias, world) {
            self.revisoes.insert(id, nova_revisao());
        }
        self.revisoes
            .retain(|id, _| self.estado.pecas.contains_key(id));
        self.pedir_subpassos(world);
        let eventos = match &self.observador {
            Some(w) => w.drain(),
            None => return,
        };
        for ev in eventos {
            self.handle_change(world, &ev);
        }
    }

    fn save_state(&self) -> Result<Vec<u8>, String> {
        postcard::to_allocvec(&self.estado).map_err(|e| e.to_string())
    }

    fn capturar(&self) -> EstadoAdiado {
        let estado = self.estado.clone();
        EstadoAdiado::depois(move || {
            let b = postcard::to_allocvec(&estado).map_err(|e| e.to_string());
            let h = hash_bytes(b.as_deref().unwrap_or_default());
            (b, Some(h))
        })
    }

    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.estado = match postcard::from_bytes::<Estado>(bytes) {
            Ok(e) => e,
            // snapshot de antes das peças de construção
            Err(e) => {
                if let Ok(v2) = postcard::from_bytes::<EstadoV2>(bytes) {
                    Estado {
                        usos: v2.usos,
                        estruturados: v2.estruturados,
                        pecas: v2.pecas,
                        exigencias: BTreeMap::new(),
                    }
                } else if let Ok(v1) = postcard::from_bytes::<EstadoV1>(bytes) {
                    Estado {
                        usos: v1.usos,
                        estruturados: v1.estruturados,
                        ..Estado::default()
                    }
                } else {
                    return Err(e.to_string());
                }
            }
        };
        self.vazias.clear();
        self.revisoes = self
            .estado
            .pecas
            .keys()
            .map(|id| (id.clone(), nova_revisao()))
            .collect();
        Ok(())
    }

    fn state_hash(&self) -> Option<u64> {
        let b = postcard::to_allocvec(&self.estado).unwrap_or_default();
        Some(hash_bytes(&b))
    }
}

/// A partícula `i` de um ponto que estava em `antes` continua sendo a dele: viva, do mesmo corpo e perto de onde estava
/// (um índice reaproveitado por outra partícula da entidade aparece em outro lugar).
fn mesma_particula(p: &Particles, i: u32, corpo: BodyId, antes: glam::Vec3, dt: f32) -> bool {
    let k = i as usize;
    let perto =
        (p.pos[k] - antes).length() <= 2.0 * p.vel[k].length() * dt + 0.5 * p.radius[k] + 1e-4;
    p.is_alive(i) && (!corpo.is_some() || p.body[k] == corpo) && perto
}

/// Confere o mapa peça → partículas de cada construção: atualiza a última posição dos pontos
/// vivos, marca como perdidos os que morreram ou mudaram de dono e religa, pela última posição
/// conhecida, as partículas da entidade que apareceram com índices novos (níveis de detalhe).
/// Devolve as construções cujo mapa mudou.
///
/// `vazias` só poupa trabalho: construções sem partícula nenhuma no `Sim` (região longe) cujos pontos
/// já estão todos marcados como perdidos.
fn manter_pecas<G: SceneGame>(
    pecas: &mut BTreeMap<String, Vec<PecaViva>>,
    vazias: &mut BTreeSet<String>,
    world: &World<G>,
) -> Vec<String> {
    pecas.retain(|id, _| world.entities.contains_key(id));
    vazias.retain(|id| {
        pecas.contains_key(id)
            && world
                .entities
                .get(id)
                .is_some_and(|e| e.particulas.is_empty())
    });
    let p = &world.sim.particles;
    let dt = world.sim.config.dt;
    let mut vivas: Vec<(&String, &mut Vec<PecaViva>, &LiveEntity)> = pecas
        .iter_mut()
        .filter(|(id, _)| !vazias.contains(*id))
        .filter_map(|(id, lista)| Some((id, lista, world.entities.get(id)?)))
        .collect();
    // cada construção só mexe no próprio mapa
    let passo = world.sim.step_index;
    let feitas: Vec<(bool, usize)> = vivas
        .par_iter_mut()
        .enumerate()
        // cada construção tenta religar num passo diferente
        .map(|(k, (_, lista, le))| manter_construcao(lista, le, p, dt, passo + k as u64))
        .collect();
    let mut mudadas = Vec::new();
    for ((id, _, le), (mudou, ligadas)) in vivas.iter().zip(feitas) {
        if mudou {
            mudadas.push((*id).clone());
        }
        if ligadas == 0 && le.particulas.is_empty() {
            vazias.insert((*id).clone());
        }
    }
    mudadas
}

/// Passos entre duas tentativas de religar pontos perdidos de uma construção que tem outros ligados:
/// quem volta de longe volta inteiro e é religado na hora.
const PERIODO_RELIGAR: u64 = 16;

/// Religa de uma vez a construção que voltou inteira: as partículas dela vêm na ordem em que nasceram, a mesma dos
/// pontos das peças. Só vale se cada uma está onde o ponto estava (a menos de meio raio, onde não cabe outra).
fn religar_em_ordem(lista: &mut [PecaViva], le: &LiveEntity, p: &Particles) -> bool {
    let pontos = || (lista.iter()).flat_map(|q| q.ultimas.iter());
    let no_lugar = |(x, &i): (&glam::Vec3, &u32)| {
        let k = i as usize;
        p.is_alive(i)
            && (!le.corpo.is_some() || p.body[k] == le.corpo)
            && (p.pos[k] - *x).length() <= 0.5 * p.radius[k]
    };
    if pontos().count() != le.particulas.len() || !pontos().zip(&le.particulas).all(no_lugar) {
        return false;
    }
    let mut ids = le.particulas.iter();
    for peca in lista {
        for ((i, x), &novo) in peca
            .particulas
            .iter_mut()
            .zip(&mut peca.ultimas)
            .zip(&mut ids)
        {
            *i = novo;
            *x = p.pos[novo as usize];
        }
    }
    true
}

/// Uma construção de [`manter_pecas`]: se o mapa mudou e quantos pontos estão ligados.
fn manter_construcao(
    lista: &mut [PecaViva],
    le: &LiveEntity,
    p: &Particles,
    dt: f32,
    passo: u64,
) -> (bool, usize) {
    let corpo = le.corpo;
    let mut ligadas = 0usize;
    let mut mudou = false;
    let mut perdidas = false;
    for peca in lista.iter_mut() {
        if peca.ultimas.len() != peca.particulas.len() {
            peca.ultimas = peca.repouso.clone();
            peca.ultimas.resize(peca.particulas.len(), glam::Vec3::ZERO);
        }
        for (k, i) in peca.particulas.iter_mut().enumerate() {
            if *i == u32::MAX {
                perdidas = true;
                continue;
            }
            if mesma_particula(p, *i, corpo, peca.ultimas[k], dt) {
                peca.ultimas[k] = p.pos[*i as usize];
                ligadas += 1;
            } else {
                *i = u32::MAX;
                perdidas = true;
                mudou = true;
            }
        }
    }
    // partículas da entidade fora do mapa: voltaram com índices novos → religa
    let tentar = mudou || ligadas == 0 || passo.is_multiple_of(PERIODO_RELIGAR);
    if !perdidas || le.particulas.len() <= ligadas || !tentar {
        return (mudou, ligadas);
    }
    if ligadas == 0 && religar_em_ordem(lista, le, p) {
        return (true, le.particulas.len());
    }
    let mut no_mapa: BTreeSet<u32> = BTreeSet::new();
    for peca in lista.iter() {
        no_mapa.extend(peca.particulas.iter().copied().filter(|&i| i != u32::MAX));
    }
    let novas: Vec<u32> = le
        .particulas
        .iter()
        .copied()
        .filter(|i| !no_mapa.contains(i) && p.is_alive(*i))
        .collect();
    if novas.is_empty() {
        return (mudou, ligadas);
    }
    let cel = 0.1f32;
    let chave = |x: glam::Vec3| {
        let c = (x / cel).floor();
        (c.x as i32, c.y as i32, c.z as i32)
    };
    let mut grade: BTreeMap<(i32, i32, i32), Vec<u32>> = BTreeMap::new();
    for &i in &novas {
        grade.entry(chave(p.pos[i as usize])).or_default().push(i);
    }
    let mut usadas: BTreeSet<u32> = BTreeSet::new();
    for peca in lista.iter_mut() {
        for k in 0..peca.particulas.len() {
            if peca.particulas[k] != u32::MAX {
                continue;
            }
            let alvo = peca.ultimas[k];
            let (cx, cy, cz) = chave(alvo);
            let mut melhor: Option<(f32, u32)> = None;
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let Some(v) = grade.get(&(cx + dx, cy + dy, cz + dz)) else {
                            continue;
                        };
                        for &j in v {
                            if usadas.contains(&j) {
                                continue;
                            }
                            let d = (p.pos[j as usize] - alvo).length();
                            if d <= 0.5 * p.radius[j as usize]
                                && melhor.is_none_or(|(b, bj)| d < b || (d == b && j < bj))
                            {
                                melhor = Some((d, j));
                            }
                        }
                    }
                }
            }
            if let Some((_, j)) = melhor {
                usadas.insert(j);
                peca.particulas[k] = j;
                peca.ultimas[k] = p.pos[j as usize];
            }
        }
    }
    (mudou || !usadas.is_empty(), ligadas + usadas.len())
}

impl<G: SceneGame> World<G> {
    /// Anota onde está agora cada ponto das construções. Antes de tirar partículas do `Sim`: o ponto de uma peça em
    /// movimento só é achado de novo na posição exata em que foi guardado. O que já se perdeu fica sem posição (NaN): a
    /// última conhecida é velha, e no lugar dela pode haver outra partícula da mesma construção.
    pub(super) fn anotar_pecas(&mut self) {
        let Some(mut pecas) = self
            .extension_mut::<AssetsExtension>()
            .map(|a| std::mem::take(&mut a.estado.pecas))
        else {
            return;
        };
        let (p, dt) = (&self.sim.particles, self.sim.config.dt);
        for (id, lista) in &mut pecas {
            let Some(e) = (self.entities.get(id)).filter(|e| {
                // a que ainda está entrando tem pontos por chegar
                !e.particulas.is_empty()
                    && !self.entradas.iter().any(|x| x.corpos().contains(&e.corpo))
            }) else {
                continue;
            };
            for peca in lista {
                for (i, x) in peca.particulas.iter().zip(&mut peca.ultimas) {
                    *x = if *i != u32::MAX && mesma_particula(p, *i, e.corpo, *x, dt) {
                        p.pos[*i as usize]
                    } else {
                        glam::Vec3::NAN
                    };
                }
            }
        }
        if let Some(a) = self.extension_mut::<AssetsExtension>() {
            a.estado.pecas = pecas;
        }
    }

    /// Extensão de assets, se instalada.
    pub fn assets_extension(&self) -> Option<&AssetsExtension> {
        self.extension::<AssetsExtension>()
    }

    /// Peças de construção da entidade `id` (gerador `construcao`): forma visual com o repouso
    /// em espaço do mundo, partículas do `Sim` de cada ponto (`u32::MAX` = perdido) e posição
    /// de repouso de cada ponto. `None` se a entidade não é uma construção (ou a extensão
    /// `assets` não está instalada).
    pub fn entity_pieces(&self, id: &str) -> Option<&[PecaViva]> {
        self.assets_extension()?
            .estado
            .pecas
            .get(id)
            .map(Vec::as_slice)
    }

    /// Revisão das peças da entidade `id`: muda quando o mapa peça → partículas muda.
    pub fn pieces_revision(&self, id: &str) -> Option<u64> {
        self.assets_extension()?.revisoes.get(id).copied()
    }

    /// Pose atual de cada peça de construção da entidade `id` que ainda tem partícula viva
    /// (centro e rotação da malha visual, pelas partículas da peça), em ordem de peça.
    pub fn entity_piece_poses(&self, id: &str) -> Vec<PosePeca> {
        let Some(pecas) = self.entity_pieces(id) else {
            return Vec::new();
        };
        pecas
            .iter()
            .enumerate()
            .filter_map(|(indice, peca)| {
                let (centro, rotacao) = peca.pose(&self.sim)?;
                let n = peca.particulas.len().max(1);
                Some(PosePeca {
                    indice,
                    tipo: peca.visual.tipo,
                    forma: peca.visual.forma,
                    material: peca.material.clone(),
                    centro,
                    rotacao,
                    irregular: peca.visual.irregular,
                    semente: peca.visual.semente,
                    inteira: peca.vivas(&self.sim) as f32 / n as f32,
                })
            })
            .collect()
    }

    /// Um arquivo do projeto mudou (o editor salvou, um script reescreveu): recarrega o asset
    /// e reconstrói agora as entidades que o usam. Devolve os ids reconstruídos.
    pub fn reload_asset(&mut self, caminho: &str) -> Vec<String> {
        let ev = AssetChanged {
            path: PathBuf::from(caminho.replace('\\', "/")),
            kind: if self.raiz.as_ref().is_some_and(|r| r.join(caminho).exists()) {
                ChangeKind::Alterado
            } else {
                ChangeKind::Removido
            },
        };
        let ids = self
            .with_extension::<AssetsExtension, _>(|a, w| a.handle_change(w, &ev))
            .unwrap_or_default();
        self.process_rebuilds();
        ids
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn abrir(bytes: &[u8]) -> Result<Estado, String> {
        let mut e = AssetsExtension::new(None, false);
        WorldExtension::<()>::load_state(&mut e, bytes)?;
        Ok(e.estado)
    }

    #[test]
    fn estado_de_antes_das_exigencias_abre() {
        let mut v2 = EstadoV2::default();
        v2.usos.insert("a".into(), vec!["x.glb".into()]);
        v2.estruturados.insert("casa".into());
        v2.pecas.insert("casa".into(), Vec::new());
        let e = abrir(&postcard::to_allocvec(&v2).expect("bytes")).expect("v2");
        assert_eq!((e.usos, e.estruturados), (v2.usos, v2.estruturados));
        assert!(e.pecas.contains_key("casa") && e.exigencias.is_empty());
        // o atual volta igual, com a exigência medida
        let mut novo = AssetsExtension::new(None, false);
        novo.estado.exigencias.insert("casa".into(), 12.5);
        let b = WorldExtension::<()>::save_state(&novo).expect("bytes");
        assert_eq!(abrir(&b).expect("atual").exigencias["casa"], 12.5);
    }

    /// `EVENGIA_SAVES=<pasta>`: as peças de todo save real chegam iguais às que o programa antigo lia.
    #[test]
    #[ignore = "precisa de saves reais"]
    fn saves_reais_guardam_as_pecas() {
        let pasta = std::env::var("EVENGIA_SAVES").expect("EVENGIA_SAVES");
        let (mut abertos, mut com_pecas, mut pecas) = (0, 0, 0);
        for a in std::fs::read_dir(pasta).expect("pasta").flatten() {
            let s = match crate::snapshot::Snapshot::load(&a.path()) {
                Ok(s) => s,
                Err(e) => {
                    println!("não é desta versão: {}: {e}", a.path().display());
                    continue;
                }
            };
            abertos += 1;
            let Some(b) = s.dados.extensoes.get(NAME) else {
                continue;
            };
            let e = abrir(b).unwrap_or_else(|x| panic!("{}: {x}", a.path().display()));
            if let Ok(v2) = postcard::from_bytes::<EstadoV2>(b) {
                assert_eq!(v2.pecas, e.pecas, "{}", a.path().display());
            }
            com_pecas += usize::from(!e.pecas.is_empty());
            pecas += e.pecas.values().map(Vec::len).sum::<usize>();
        }
        println!("{abertos} abertos, {com_pecas} com construções, {pecas} peças");
        assert!(abertos > 0);
    }
}
