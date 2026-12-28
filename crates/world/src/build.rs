//! Construção das entidades da cena na simulação, com os geradores e importadores da engine.
//!
//! Extensões ([`crate::WorldExtension::build_entity_full`]) têm a primeira chance de construir
//! cada entidade; a extensão padrão `assets` ([`crate::ext::assets`]) usa este módulo com o
//! banco de assets do projeto (cache) e os compostos da biblioteca de materiais. Sem ela, o
//! mundo cai em [`build_entity`] sem cache.
//!
//! Entidades tratadas aqui:
//!
//! - `Gerador` com `tipo`:
//!   - `plano`/`chao` (`altura`, `material`, `normal`), `caixa_estatica` (`meia`, `material`),
//!     `mapa_alturas` (`celula`, `nx`, `nz`, `alturas`, `material`) → colisores estáticos;
//!   - `bloco` (`tamanho`, `material`, `raio`, `fase`, `temperatura`, `umidade`, `ligado`,
//!     `rigidez`, `quebra`, `rigido`) → retícula de partículas ([`generators::LatticeBuilder`]);
//!   - `terreno` → [`generators::TerrainSpec`] (mapa de alturas + camadas de solo): colisor
//!     heightfield e, na `regiao_ativa`, partículas granulares de solo (as que molham e viram
//!     lama). Coordenadas relativas à posição da entidade;
//!   - `arvore` → [`generators::TreeParams`], `rocha` → [`generators::RockParams`], `sdf` →
//!     [`generators::SdfSpec`], `spec` → [`generators::GeneratorSpec`] (mapa de uma variante,
//!     ex. `{"Arvore": {...}}`), `arquivo` (`caminho` de um `*.gen.ron` ou `*.sdf.ron`);
//!   - `construcao` → [`generators::ConstrucaoSpec`] (casa, ponte, parede, telhado...: peças
//!     reais ligadas por ligantes; as peças colidem entre si e ganham a massa real delas).
//!
//!   Os parâmetros são lidos do [`Value`] pelo serde do tipo do gerador (campos ausentes ficam
//!   no padrão); `temperatura`, `umidade`, `velocidade` e `importante` valem para todos.
//! - `Sdf { forma, material }`: [`generators::SdfNode`] em três formas aceitas — a árvore
//!   tipada (`{"Caixa": {"meias": ...}}`), um mapa com `forma` + opções (`espacamento`,
//!   `ligacao`, `limites`, `camadas`, `centralizar`...) ou o formato curto das cenas antigas
//!   (`{"tipo": "caixa", "meia": ..., "raio_particula": 0.1, "rigido": true}`), convertido para
//!   `SdfNode`. O `material` pode ser um composto da biblioteca (camadas por profundidade).
//! - `Asset { caminho, materiais }`: `*.asset.ron` (um [`ParticleAsset`] em RON), `*.evpart`
//!   (cache binário), `*.glb`/`*.gltf`/`*.sdf.ron`/`*.gen.ron` pelo `import` (com cache no banco
//!   de assets quando houver); corpos (`*.osim`, `*.mhm`, `*.body.ron`) são da extensão
//!   `corpos`. Marcadores do arquivo voltam em [`Built::marcadores`].
//!
//! No modo 2D os volumes são fatiados no plano da simulação.

use crate::diag::Diagnostic;
use crate::error::{WorldError, WorldResult};
use crate::scene::{EntityKind, ID_SEPARATOR, SceneEntity, inverse_apply};
use crate::value::{Value, ValueMap};
use bodies::BodyDef;
use generators::{
    BondOptions, DepthLayers, GeneratorSpec, LatticeBuilder, LatticeCell, Marker, MaterialFill,
    ParticleAsset, RockParams, SdfFillOptions, SdfNode, SdfSpec, SpawnOptions, TerrainSpec,
    TreeParams,
};
use glam::{Quat, Vec3};
use import::AssetDatabase;
use materials::{Composite, MaterialRegistry};
use serde::{Deserialize, Serialize};
use sim_core::{
    BodyId, Collider, Dim, Heightfield, ParticleFlags, Phase, Sim, StaticCollider, Transform,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// Resultado da construção de uma entidade.
#[derive(Clone, Debug, Default)]
pub struct Built {
    /// Partículas criadas.
    pub particulas: Vec<u32>,
    /// Colisores estáticos acrescentados.
    pub colisores: Vec<StaticCollider>,
    /// Aviso (tipo sem construtor, extensão desligada...).
    pub aviso: Option<String>,
    /// Corpo dono das partículas (`NONE` = material solto, sem corpo).
    pub corpo: BodyId,
    /// Marcadores do asset (espaço do mundo).
    pub marcadores: Vec<Marker>,
    /// Corpos articulados contidos no asset (espaço do mundo), para a extensão de corpos.
    pub corpos: Vec<BodyDef>,
    /// Arquivos do projeto usados (relativos, com `/`), para recarregar quando mudarem.
    pub dependencias: Vec<String>,
    /// As partículas têm ligações ou grupos rígidos (objeto com forma, não material solto).
    pub estruturado: bool,
    /// Entidades filhas a criar junto (marcadores do asset, corpos embutidos).
    pub filhos: Vec<SceneEntity>,
    /// Peças de construção (tijolo, tábua, telha...) com as partículas de cada uma no `Sim`
    /// (gerador `construcao`); a extensão `assets` guarda no estado da entidade.
    pub pecas: Vec<PecaViva>,
}

/// Peça de construção viva numa entidade: a forma visual (para o `render` desenhar a malha) e
/// as partículas dela no `Sim`, com a posição de repouso de cada uma. A pose atual da malha
/// sai das partículas ([`PecaViva::pose`]); o mapa peça → partículas é mantido pela extensão
/// `assets` quando partículas morrem (fogo) ou voltam com índices novos (níveis de detalhe).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PecaViva {
    /// Forma visual com `centro` e `rotacao` de repouso em espaço do mundo (no spawn);
    /// `visual.particulas` são os índices no asset da construção.
    pub visual: generators::VisualPeca,
    /// Nome do material da peça.
    pub material: String,
    /// Partícula do `Sim` de cada ponto da peça (`u32::MAX` = perdida: queimou, saiu do mundo).
    pub particulas: Vec<u32>,
    /// Posição de repouso de cada ponto em espaço do mundo (no spawn).
    pub repouso: Vec<Vec3>,
    /// Últimas posições conhecidas de cada ponto (para religar a peça quando as partículas
    /// voltam com índices novos); fora do snapshot.
    #[serde(skip)]
    pub ultimas: Vec<Vec3>,
}

impl PecaViva {
    /// Pontos ainda ligados a partículas vivas.
    pub fn vivas(&self, sim: &Sim) -> usize {
        self.particulas
            .iter()
            .filter(|&&i| i != u32::MAX && sim.particles.is_alive(i))
            .count()
    }

    /// Pose atual da malha visual (centro, rotação), pelas partículas vivas da peça (shape
    /// matching do repouso para o atual). `None` se nenhuma partícula sobrou.
    pub fn pose(&self, sim: &Sim) -> Option<(Vec3, glam::Quat)> {
        let mut rep = Vec::with_capacity(self.particulas.len());
        let mut agora = Vec::with_capacity(self.particulas.len());
        for (k, &i) in self.particulas.iter().enumerate() {
            if i != u32::MAX && sim.particles.is_alive(i) && k < self.repouso.len() {
                rep.push(self.repouso[k]);
                agora.push(sim.particles.pos[i as usize]);
            }
        }
        if rep.is_empty() {
            return None;
        }
        let (t, r) = generators::construcao::pose_da_peca(&rep, &agora);
        Some((
            t + r * self.visual.centro,
            (r * self.visual.rotacao).normalize(),
        ))
    }
}

/// Peças vivas de uma construção recém-criada: forma visual em espaço do mundo e partículas
/// do `Sim` (índices do spawn) com a posição de repouso (a do spawn).
pub fn construction_pieces(
    asset: &ParticleAsset,
    spawn: &generators::SpawnedAsset,
    sim: &Sim,
    t: &sim_core::Transform,
) -> Vec<PecaViva> {
    let s = (t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0;
    asset
        .pecas
        .iter()
        .map(|v| {
            let mut visual = v.clone();
            visual.centro = t.apply(v.centro);
            visual.rotacao = (t.rotation * v.rotacao).normalize();
            visual.forma = v.forma.escalada(s);
            let particulas: Vec<u32> = v
                .particulas
                .iter()
                .map(|&k| spawn.particles.get(k as usize).copied().unwrap_or(u32::MAX))
                .collect();
            let repouso: Vec<Vec3> = particulas
                .iter()
                .zip(&v.particulas)
                .map(|(&i, &k)| {
                    if i != u32::MAX && sim.particles.is_alive(i) {
                        sim.particles.pos[i as usize]
                    } else {
                        asset
                            .particles
                            .get(k as usize)
                            .map(|p| t.apply(p.pos))
                            .unwrap_or(Vec3::ZERO)
                    }
                })
                .collect();
            PecaViva {
                material: asset
                    .materials
                    .get(v.material as usize)
                    .cloned()
                    .unwrap_or_default(),
                visual,
                ultimas: repouso.clone(),
                particulas,
                repouso,
            }
        })
        .collect()
}

/// O que a construção precisa do mundo.
pub struct BuildContext<'a> {
    /// Simulação.
    pub sim: &'a mut Sim,
    /// Materiais.
    pub registry: &'a MaterialRegistry,
    /// Pasta do projeto.
    pub raiz: Option<&'a Path>,
    /// Banco de assets do projeto (cache de importação); `None` = importa sem cache.
    pub db: Option<&'a AssetDatabase>,
    /// Compostos da biblioteca de materiais (camadas por profundidade).
    pub composites: Option<&'a BTreeMap<String, Composite>>,
    /// Corpo das partículas novas.
    pub corpo: BodyId,
    /// Só refaz colisores (mover entidade): não cria partículas.
    pub so_colisores: bool,
    /// Forma da entidade já gerada fora do passo ([`gerar_forma`]).
    pub pronto: Option<ParticleAsset>,
    /// Só gerar: a forma preparada sai aqui e nada entra na simulação.
    pub coleta: Option<&'a mut Option<ParticleAsset>>,
}

/// Corpo provisório de uma forma gerada fora do mundo (trocado pelo de verdade ao entrar).
const CORPO_PROVISORIO: BodyId = BodyId(u32::MAX);

/// Temperatura provisória de quem nasce na do ambiente: a do momento é escrita ao entrar, e o
/// resultado não depende de quando a forma foi gerada.
const AMBIENTE_PROVISORIO: f32 = -271.337;

/// Forma de uma entidade gerada sem tocar no mundo.
#[derive(Clone, Debug)]
pub struct FormaPronta {
    /// Partículas e ligações, no espaço da entidade.
    pub asset: ParticleAsset,
    /// Objeto com forma já colocado e pintado: o que a construção devolveria (com partículas em
    /// índices do conjunto) e o conjunto. `None` = material solto, que depende do que já há no lugar.
    pub corpo: Option<(Built, sim_lod::PreservedSet)>,
}

impl FormaPronta {
    /// Assume o corpo e a temperatura de verdade e entrega a construção e o conjunto.
    pub(crate) fn tomar_corpo(
        self,
        corpo: BodyId,
        ambiente: f32,
    ) -> Result<(Built, sim_lod::PreservedSet), Box<ParticleAsset>> {
        let Some((mut b, mut set)) = self.corpo else {
            return Err(Box::new(self.asset));
        };
        set.trocar_corpo(CORPO_PROVISORIO, corpo);
        for p in &mut set.particles {
            if p.temperature == AMBIENTE_PROVISORIO {
                p.temperature = ambiente;
            }
        }
        b.corpo = corpo;
        Ok((b, set))
    }
}

/// A entidade pode ter a forma gerada à parte: gerador de objeto ou SDF, em 3D.
pub(crate) fn forma_separavel(e: &SceneEntity) -> bool {
    match &e.kind {
        EntityKind::Sdf { .. } => true,
        EntityKind::Gerador { tipo, .. } => matches!(
            tipo.as_str(),
            "arvore" | "rocha" | "sdf" | "spec" | "arquivo" | "construcao" | "construção"
        ),
        _ => false,
    }
}

/// Gera a forma de uma entidade de gerador ou SDF sem tocar no mundo: serve em qualquer thread.
/// `None` = a entidade não tem forma única a gerar (terreno, colisores, assets) ou os parâmetros
/// têm erro, que aparece na construção.
pub fn gerar_forma(
    config: sim_core::SimConfig,
    registry: &MaterialRegistry,
    raiz: Option<&Path>,
    composites: &BTreeMap<String, Composite>,
    e: &SceneEntity,
    pinturas: &[SceneEntity],
) -> Option<FormaPronta> {
    let mut sim = Sim::new(sim_core::SimConfig {
        ambient_temperature: AMBIENTE_PROVISORIO,
        ..config
    });
    sim.materials = registry.table();
    let mut forma = None;
    let mut ctx = BuildContext {
        composites: Some(composites),
        coleta: Some(&mut forma),
        ..BuildContext::new(&mut sim, registry, raiz, CORPO_PROVISORIO)
    };
    build_entity(&mut ctx, e).ok()?;
    let asset = forma?;
    if !forma_separavel(e) || sim.config.dim != Dim::D3 {
        return Some(FormaPronta { asset, corpo: None });
    }
    let mut ctx = BuildContext {
        composites: Some(composites),
        pronto: Some(asset.clone()),
        ..BuildContext::new(&mut sim, registry, raiz, CORPO_PROVISORIO)
    };
    let b = build_entity(&mut ctx, e).ok()?;
    let inteiro = b.estruturado && b.corpos.is_empty() && !b.particulas.is_empty();
    let corpo = inteiro.then(|| {
        for p in pinturas {
            apply_painting(&mut sim, registry, p, Some(&b.particulas));
        }
        let mut set = sim_lod::PreservedSet::capture(&sim, registry, &b.particulas);
        if crate::assento::assenta(e) {
            assentar(&sim.config, registry, raiz, composites, e, &asset, &mut set);
        }
        (b, set)
    });
    Some(FormaPronta { asset, corpo })
}

/// Leva o conjunto da construção `e` à pose de repouso, se ela se apoia só na própria fundação.
fn assentar(
    config: &sim_core::SimConfig,
    registry: &MaterialRegistry,
    raiz: Option<&Path>,
    composites: &BTreeMap<String, Composite>,
    e: &SceneEntity,
    asset: &ParticleAsset,
    set: &mut sim_lod::PreservedSet,
) {
    let giro = e.transform.rotation;
    // inclinada, o peso puxa para outro lado: a conta é a dela
    let em_pe = (giro * Vec3::Y - Vec3::Y).length() < 1e-4;
    let mut base = e.clone();
    base.transform.translation = Vec3::ZERO;
    if em_pe {
        base.transform.rotation = Quat::IDENTITY;
    }
    let mut sim = crate::assento::sim_a_parte(config);
    sim.materials = registry.table();
    let mut ctx = BuildContext {
        composites: Some(composites),
        pronto: Some(asset.clone()),
        ..BuildContext::new(&mut sim, registry, raiz, CORPO_PROVISORIO)
    };
    if build_entity(&mut ctx, &base).is_err() {
        return;
    }
    // pintada de outro material, o peso é outro: ela assenta à vista
    let mesmas = sim.particles.len() == set.particles.len()
        && (set.particles.iter().zip(&sim.particles.inv_mass)).all(|(p, w)| p.inv_mass == *w);
    if mesmas {
        crate::assento::assentar(
            set,
            sim,
            CORPO_PROVISORIO,
            |v| {
                if em_pe { giro * v } else { v }
            },
        );
    }
}

impl<'a> BuildContext<'a> {
    /// Contexto sem banco de assets nem compostos.
    pub fn new(
        sim: &'a mut Sim,
        registry: &'a MaterialRegistry,
        raiz: Option<&'a Path>,
        corpo: BodyId,
    ) -> Self {
        Self {
            sim,
            registry,
            raiz,
            db: None,
            composites: None,
            corpo,
            so_colisores: false,
            pronto: None,
            coleta: None,
        }
    }

    /// Só gerando: guarda a forma e diz para parar por aqui.
    fn coletar(&mut self, a: &ParticleAsset) -> bool {
        match self.coleta.as_deref_mut() {
            Some(c) => {
                *c = Some(a.clone());
                true
            }
            None => false,
        }
    }
}

/// Converte um composto da biblioteca de materiais (`*.composite.ron`) nas camadas por
/// profundidade dos geradores. A comparação do composto é estrita (`d < máx.`), a das camadas é
/// `d <= máx.`: o limite vira o maior `f32` abaixo dele; a camada sem limite vai até o infinito.
pub fn composite_to_layers(c: &Composite) -> DepthLayers {
    let mut l = DepthLayers::new();
    for camada in &c.layers {
        let max = camada
            .max_depth
            .map(f32::next_down)
            .unwrap_or(f32::INFINITY);
        l = l.with(
            max,
            materials::strip_mb_prefix(&camada.material).to_string(),
        );
    }
    l
}

/// Troca, num asset, cada material da paleta que é um composto pelo material da camada na
/// profundidade de cada partícula. Devolve quantas partículas mudaram.
pub fn apply_composites(
    asset: &mut ParticleAsset,
    composites: &BTreeMap<String, Composite>,
) -> usize {
    if composites.is_empty() {
        return 0;
    }
    let camadas: Vec<Option<DepthLayers>> = asset
        .materials
        .iter()
        .map(|m| {
            composites
                .get(materials::strip_mb_prefix(m))
                .map(composite_to_layers)
        })
        .collect();
    if camadas.iter().all(Option::is_none) {
        return 0;
    }
    let mut n = 0;
    for i in 0..asset.particles.len() {
        let p = asset.particles[i];
        if let Some(Some(l)) = camadas.get(p.material as usize) {
            let nome = l.material_at(p.depth).to_string();
            asset.particles[i].material = asset.material_index(&nome);
            n += 1;
        }
    }
    n
}

/// Troca materiais da paleta pelo nome (`materiais` das entidades `Asset`).
pub fn swap_materials(asset: &mut ParticleAsset, trocas: &BTreeMap<String, String>) {
    for m in &mut asset.materials {
        let base = materials::strip_mb_prefix(m).to_string();
        if let Some(n) = trocas.get(m.as_str()).or_else(|| trocas.get(&base)) {
            *m = n.clone();
        }
    }
}

fn phase_from_text(s: &str, padrao: Phase) -> Phase {
    match s {
        "liquido" | "líquido" | "liquid" => Phase::Liquid,
        "gas" | "gás" => Phase::Gas,
        "solido" | "sólido" | "solid" => Phase::Solid,
        _ => padrao,
    }
}

/// Opções de spawn comuns a todos os geradores (lidas dos parâmetros).
#[derive(Clone, Copy, Debug, Default)]
struct SpawnParams {
    temperatura: Option<f32>,
    umidade: f32,
    velocidade: Vec3,
    importante: bool,
    /// Arbusto: ver [`ParticleFlags::RAMAGEM`].
    ramagem: bool,
}

impl SpawnParams {
    fn from_value(v: &Value) -> Self {
        Self {
            temperatura: v.get("temperatura").and_then(Value::as_f32),
            umidade: v.get_f32("umidade", 0.0),
            velocidade: v.get_vec3("velocidade", Vec3::ZERO),
            importante: v.get_bool("importante", false),
            ramagem: false,
        }
    }
}

fn gen_err(id: &str, e: impl std::fmt::Display) -> WorldError {
    WorldError::Mundo(format!("'{id}': {e}"))
}

/// Coordenada z local (no espaço da entidade) do plano da simulação 2D.
fn local_plane_z(sim: &Sim, t: &Transform) -> f32 {
    let p = Vec3::new(t.translation.x, t.translation.y, sim.config.plane_z);
    inverse_apply(t, p).z
}

/// Prepara o asset para a simulação: compostos, trocas de material e fatia 2D.
fn prepare_asset(
    ctx: &BuildContext,
    asset: &mut ParticleAsset,
    t: &Transform,
    trocas: &BTreeMap<String, String>,
) {
    if !trocas.is_empty() {
        swap_materials(asset, trocas);
    }
    if let Some(c) = ctx.composites {
        apply_composites(asset, c);
    }
    if ctx.sim.config.dim == Dim::D2 {
        let r = asset
            .particles
            .iter()
            .map(|p| p.radius)
            .fold(0.0f32, f32::max)
            .max(1e-3);
        let z = local_plane_z(ctx.sim, t);
        // já plano (gerado com `plano_z`): só achata
        let ja_plano = asset
            .particles
            .iter()
            .all(|p| (p.pos.z - z).abs() <= r * 1.01);
        if !ja_plano {
            *asset = asset.slice_plane(z, r);
        }
    }
}

/// Coloca um asset preparado na simulação e preenche `out`.
fn spawn_into(
    ctx: &mut BuildContext,
    asset: &ParticleAsset,
    t: &Transform,
    sp: SpawnParams,
    out: &mut Built,
) {
    let estruturado = !asset.links.is_empty() || !asset.shape_groups.is_empty();
    let mut flags = ParticleFlags::NONE;
    if sp.ramagem {
        flags.insert(ParticleFlags::RAMAGEM);
    }
    if sp.importante {
        flags.insert(ParticleFlags::IMPORTANT);
    }
    let opts = SpawnOptions {
        velocity: sp.velocidade,
        temperature: sp.temperatura,
        moisture: sp.umidade,
        extra_flags: flags,
        // material solto (solo, areia, água) colide entre si; objetos ligados não
        self_collide: !estruturado,
        fuel_from_mass: true,
    };
    // material solto fica sem corpo: é "mundo" (os níveis de detalhe fundem e agregam como
    // material); objetos com forma ganham o corpo da entidade (identidade preservada)
    let corpo = if estruturado || sp.importante {
        ctx.corpo
    } else {
        BodyId::NONE
    };
    // material solto (água, solo, areia) não nasce onde já há partículas — outra água que se
    // encosta nesta, solo, pedras, construções: duas partículas no mesmo lugar são separadas
    // pelo solver a dezenas de m/s e o material "explode" no primeiro quadro
    let filtrado;
    let asset = if estruturado {
        asset
    } else {
        match without_occupied(ctx.sim, asset, t) {
            Some(a) => {
                filtrado = a;
                &filtrado
            }
            None => asset,
        }
    };
    let s = asset.spawn_with(ctx.sim, ctx.registry, t, corpo, &opts);
    out.particulas = s.particles;
    out.corpo = if out.particulas.is_empty() {
        BodyId::NONE
    } else {
        corpo
    };
    out.marcadores = s.markers;
    out.corpos = s.bodies;
    out.estruturado = estruturado;
}

// ---------------------------------------------------------------------------------------------
// SDF
// ---------------------------------------------------------------------------------------------

/// Parâmetros de uma entidade `Sdf` no formato tipado (mapa com `forma`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SdfEntityParams {
    /// Forma.
    pub forma: SdfNode,
    /// Espaçamento das partículas, m.
    pub espacamento: f32,
    /// Ligações.
    pub ligacao: BondOptions,
    /// Limites extras (formas ilimitadas).
    pub limites: Option<sim_core::Aabb>,
    /// Camadas por profundidade (no lugar do material único da entidade).
    pub camadas: Option<DepthLayers>,
    /// Centraliza a retícula na caixa da forma (como nas cenas antigas) em vez de alinhá-la
    /// a múltiplos do espaçamento.
    pub centralizar: bool,
    /// Fase inicial (`solido`, `liquido`, `gas`; vazio = a do material).
    pub fase: String,
    /// Temperatura inicial, °C.
    pub temperatura: Option<f32>,
    /// Umidade inicial.
    pub umidade: f32,
    /// Partículas marcadas como importantes (identidade preservada nos níveis de detalhe).
    pub importante: bool,
}

impl Default for SdfEntityParams {
    fn default() -> Self {
        Self {
            forma: SdfNode::default(),
            espacamento: 0.1,
            ligacao: BondOptions::default(),
            limites: None,
            camadas: None,
            centralizar: false,
            fase: String::new(),
            temperatura: None,
            umidade: 0.0,
            importante: false,
        }
    }
}

/// Converte o formato curto das cenas antigas (`{"tipo": "caixa", "meia": ...}`) num
/// [`SdfNode`]. Primitivas: `esfera` (`raio`), `caixa` (`meia`, `arredondamento`), `cilindro`
/// (`raio`, `altura`), `capsula` (`raio`, `altura`), `elipsoide` (`raios`), `toro`
/// (`raio_maior`, `raio_menor`); operações: `uniao`, `intersecao` (`filhos`), `uniao_suave`
/// (`k`, `filhos`), `subtracao` (`a`, `b`). Todas aceitam `pos` (deslocamento).
pub fn legacy_sdf_node(forma: &Value) -> Result<SdfNode, String> {
    let tipo = forma.get_str("tipo", "");
    let filhos = |chave: &str| -> Result<Vec<SdfNode>, String> {
        forma
            .get(chave)
            .and_then(Value::as_list)
            .ok_or_else(|| format!("'{tipo}' precisa de '{chave}'"))?
            .iter()
            .map(legacy_sdf_node)
            .collect()
    };
    let no = match tipo {
        "esfera" => SdfNode::Esfera {
            raio: forma.get_f32("raio", 0.5),
        },
        "caixa" => SdfNode::Caixa {
            meias: forma.get_vec3("meia", Vec3::splat(0.5)),
            arredondamento: forma.get_f32("arredondamento", 0.0),
        },
        "cilindro" => SdfNode::Cilindro {
            raio: forma.get_f32("raio", 0.5),
            meia_altura: forma.get_f32("altura", 1.0) * 0.5,
        },
        "capsula" => {
            let h = forma.get_f32("altura", 1.0) * 0.5;
            SdfNode::Capsula {
                a: Vec3::new(0.0, -h, 0.0),
                b: Vec3::new(0.0, h, 0.0),
                raio: forma.get_f32("raio", 0.25),
            }
        }
        "elipsoide" => SdfNode::Elipsoide {
            raios: forma.get_vec3("raios", Vec3::splat(0.5)),
        },
        "toro" => SdfNode::Toro {
            raio_maior: forma.get_f32("raio_maior", 0.5),
            raio_menor: forma.get_f32("raio_menor", 0.1),
        },
        "uniao" => SdfNode::Uniao(filhos("filhos")?),
        "intersecao" => SdfNode::Intersecao(filhos("filhos")?),
        "uniao_suave" => SdfNode::UniaoSuave {
            k: forma.get_f32("k", 0.1),
            filhos: filhos("filhos")?,
        },
        "subtracao" => {
            let a = forma.get("a").ok_or("'subtracao' precisa de 'a'")?;
            let b = forma.get("b").ok_or("'subtracao' precisa de 'b'")?;
            SdfNode::Subtracao {
                base: Box::new(legacy_sdf_node(a)?),
                menos: vec![legacy_sdf_node(b)?],
            }
        }
        outro => return Err(format!("primitiva SDF desconhecida '{outro}'")),
    };
    Ok(match forma.get("pos").and_then(Value::as_vec3) {
        Some(p) if p != Vec3::ZERO => SdfNode::Transformada {
            translacao: p,
            rotacao_graus: Vec3::ZERO,
            escala: 1.0,
            filho: Box::new(no),
        },
        _ => no,
    })
}

/// Lê a forma de uma entidade `Sdf` (três formatos aceitos; ver o módulo).
pub fn parse_sdf_entity(forma: &Value) -> Result<SdfEntityParams, String> {
    if forma.get("tipo").is_some() {
        let no = legacy_sdf_node(forma)?;
        let r = forma.get_f32("raio_particula", 0.05).max(1e-3);
        let rigido = forma.get_bool("rigido", false);
        let ligado = forma.get_bool("ligado", false);
        let rigidez = forma.get_f32("rigidez", if rigido { 1.0 } else { 0.9 });
        let quebra = forma.get_f32("quebra", f32::INFINITY);
        let ligacao = if rigido {
            BondOptions::none().with_shape_group(rigidez, forma.get_bool("fratura", false))
        } else if ligado {
            if quebra.is_finite() {
                BondOptions::breakable(rigidez, quebra)
            } else {
                BondOptions::soft(rigidez)
            }
        } else {
            BondOptions::none()
        };
        return Ok(SdfEntityParams {
            forma: no,
            espacamento: 2.0 * r,
            ligacao,
            centralizar: true,
            fase: forma.get_str("fase", "").to_string(),
            temperatura: forma.get("temperatura").and_then(Value::as_f32),
            umidade: forma.get_f32("umidade", 0.0),
            importante: forma.get_bool("importante", false),
            ..SdfEntityParams::default()
        });
    }
    if forma.get("forma").is_some() {
        return forma
            .deserialize_into::<SdfEntityParams>()
            .map_err(|e| format!("parâmetros SDF inválidos: {e}"));
    }
    let no = forma
        .deserialize_into::<SdfNode>()
        .map_err(|e| format!("forma SDF inválida: {e}"))?;
    Ok(SdfEntityParams {
        forma: no,
        ..SdfEntityParams::default()
    })
}

/// Desloca a forma para a retícula ficar centrada na caixa dela (como o preenchimento das
/// cenas antigas). Devolve (forma deslocada, deslocamento a somar nas partículas).
fn centered(no: &SdfNode, s: f32) -> (SdfNode, Vec3) {
    let Some(b) = no.compile().bounds() else {
        return (no.clone(), Vec3::ZERO);
    };
    let ext = (b.max - b.min).max(Vec3::ZERO);
    let n = (ext / s + Vec3::splat(1e-4)).floor().max(Vec3::ONE);
    let inicio = b.min + (ext - (n - Vec3::ONE) * s) * 0.5;
    let delta = inicio - (inicio / s).floor() * s;
    (
        SdfNode::Transformada {
            translacao: -delta,
            rotacao_graus: Vec3::ZERO,
            escala: 1.0,
            filho: Box::new(no.clone()),
        },
        delta,
    )
}

fn build_sdf(
    ctx: &mut BuildContext,
    e: &SceneEntity,
    forma: &Value,
    material: &str,
    out: &mut Built,
) -> WorldResult<()> {
    let p = parse_sdf_entity(forma).map_err(|m| gen_err(&e.id, m))?;
    let t = e.transform;
    let escala = ((t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0).max(1e-6);
    let s = (p.espacamento / escala).max(1e-4);
    let fill = match (&p.camadas, ctx.composites.and_then(|c| c.get(material))) {
        (Some(l), _) => MaterialFill::Camadas(l.clone()),
        (None, Some(c)) => MaterialFill::Camadas(composite_to_layers(c)),
        (None, None) => MaterialFill::Unico(material.to_string()),
    };
    let plano = (ctx.sim.config.dim == Dim::D2).then(|| local_plane_z(ctx.sim, &t));
    let (no, delta) = if p.centralizar {
        centered(&p.forma, s)
    } else {
        (p.forma.clone(), Vec3::ZERO)
    };
    let opts = SdfFillOptions {
        nome: e.id.clone(),
        ligacao: p.ligacao,
        limites: p.limites,
        plano_z: plano.map(|z| z - delta.z),
        ..SdfFillOptions::default()
    };
    let asset = match ctx.pronto.take() {
        Some(a) => a,
        None => {
            let mut asset =
                generators::sdf_to_asset(&no, s, &fill, &opts).map_err(|m| gen_err(&e.id, m))?;
            let fase_padrao = |nome: &str| {
                ctx.registry
                    .get(ctx.registry.id(nome))
                    .physics
                    .default_phase
            };
            for i in 0..asset.particles.len() {
                asset.particles[i].pos += delta;
                let nome = asset.material_name(i).to_string();
                asset.particles[i].phase = phase_from_text(&p.fase, fase_padrao(&nome));
            }
            prepare_asset(ctx, &mut asset, &t, &BTreeMap::new());
            asset
        }
    };
    if ctx.coletar(&asset) {
        return Ok(());
    }
    let sp = SpawnParams {
        temperatura: p.temperatura,
        umidade: p.umidade,
        velocidade: Vec3::ZERO,
        importante: p.importante,
        ramagem: false,
    };
    spawn_into(ctx, &asset, &t, sp, out);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Geradores
// ---------------------------------------------------------------------------------------------

/// Retícula de partículas numa caixa (gerador `bloco`), centrada e com `n` = ⌊tamanho / 2r⌋
/// partículas por eixo.
fn block_asset(
    params: &Value,
    t: &Transform,
    registry: &MaterialRegistry,
    plano: Option<f32>,
) -> ParticleAsset {
    let d2 = plano.is_some();
    let nome_mat = params.get_str("material", "terra");
    let tamanho = params.get_vec3("tamanho", Vec3::ONE);
    let raio = params.get_f32("raio", 0.05).max(1e-3);
    let escala = ((t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0).max(1e-6);
    let passo = 2.0 * raio / escala;
    let fase_padrao = registry.get(registry.id(nome_mat)).physics.default_phase;
    let fase = phase_from_text(params.get_str("fase", ""), fase_padrao);
    let n = (tamanho / passo + Vec3::splat(1e-4)).floor().max(Vec3::ONE);
    let nz = if d2 { 1 } else { n.z as i32 };
    let origem = -(n - Vec3::ONE) * passo * 0.5;
    let origem = match plano {
        Some(z) => Vec3::new(origem.x, origem.y, z),
        None => origem,
    };
    let meia = tamanho * 0.5;
    let mut b = LatticeBuilder::new("bloco", origem, passo);
    let mi = b.material(nome_mat);
    for k in 0..nz {
        for j in 0..n.y as i32 {
            for i in 0..n.x as i32 {
                let c = [i, j, k];
                let mut p = b.center(c);
                if d2 {
                    p.z = 0.0;
                }
                let d = (meia - p.abs()).min_element().max(0.0);
                b.set(
                    c,
                    LatticeCell {
                        depth: d,
                        material: mi,
                        phase: fase,
                        radius: raio / escala,
                        tag: 0,
                    },
                );
            }
        }
    }
    let rigidez = params.get_f32("rigidez", 0.9);
    let quebra = params.get_f32("quebra", f32::INFINITY);
    let mut ligacao = if params.get_bool("ligado", false) {
        if quebra.is_finite() {
            BondOptions::breakable(rigidez, quebra)
        } else {
            BondOptions::soft(rigidez)
        }
    } else {
        BondOptions::none()
    };
    if params.get_bool("rigido", false) {
        ligacao = ligacao.with_shape_group(rigidez.max(0.5), params.get_bool("fratura", false));
    }
    b.finish_with_bonds(&ligacao)
}

fn static_collider(
    e: &SceneEntity,
    params: &Value,
    reg: &MaterialRegistry,
) -> WorldResult<Option<StaticCollider>> {
    let t = &e.transform;
    let tipo = match &e.kind {
        EntityKind::Gerador { tipo, .. } => tipo.as_str(),
        _ => return Ok(None),
    };
    Ok(Some(match tipo {
        "plano" | "chao" => {
            let material = reg.id(params.get_str("material", "terra"));
            let altura = params.get_f32("altura", 0.0);
            let normal = (t.rotation * params.get_vec3("normal", Vec3::Y)).normalize_or(Vec3::Y);
            let ponto = t.translation + normal * altura;
            StaticCollider {
                shape: Collider::Plane {
                    normal,
                    offset: normal.dot(ponto),
                },
                material,
            }
        }
        "caixa_estatica" => {
            let material = reg.id(params.get_str("material", "pedra"));
            let meia = params.get_vec3("meia", Vec3::splat(0.5)) * t.scale.abs();
            StaticCollider {
                shape: Collider::Box {
                    center: t.translation,
                    half: meia,
                    rotation: t.rotation,
                },
                material,
            }
        }
        "mapa_alturas" => {
            let material = reg.id(params.get_str("material", "terra"));
            let nx = params.get("nx").and_then(Value::as_i64).unwrap_or(2).max(2) as u32;
            let nz = params.get("nz").and_then(Value::as_i64).unwrap_or(2).max(2) as u32;
            let alturas: Vec<f32> = params
                .get("alturas")
                .and_then(Value::as_list)
                .map(|l| l.iter().filter_map(Value::as_f32).collect())
                .unwrap_or_default();
            if alturas.len() != (nx * nz) as usize {
                return Err(WorldError::Mundo(format!(
                    "'{}': mapa_alturas com {} alturas, esperado nx*nz = {}",
                    e.id,
                    alturas.len(),
                    nx * nz
                )));
            }
            StaticCollider {
                shape: Collider::Heightfield(Heightfield {
                    origin: t.translation,
                    cell: params.get_f32("celula", 1.0).max(1e-3),
                    nx,
                    nz,
                    heights: alturas.iter().map(|h| h * t.scale.y).collect(),
                }),
                material,
            }
        }
        _ => return Ok(None),
    }))
}

/// Terreno: colisor (rocha rebaixada na região ativa) e solo granular em partículas.
fn build_terrain(
    ctx: &mut BuildContext,
    e: &SceneEntity,
    mut spec: TerrainSpec,
    sp: SpawnParams,
    out: &mut Built,
) -> WorldResult<()> {
    let t = e.transform.translation;
    spec.parametros.origem += t;
    for p in spec
        .parametros
        .leitos
        .iter_mut()
        .flat_map(|l| &mut l.pontos)
    {
        *p += t;
    }
    if let Some(r) = &mut spec.regiao_ativa {
        r.min += t;
        r.max += t;
    }
    if ctx.sim.config.dim == Dim::D2 {
        spec.parametros.perfil_2d = true;
        spec.parametros.plano_z = ctx.sim.config.plane_z;
    }
    let terreno = generators::Terrain::generate(&spec.parametros).map_err(|m| gen_err(&e.id, m))?;
    let espacamento = spec.espacamento_solo.max(1e-3);
    out.colisores.push(match &spec.regiao_ativa {
        Some(r) => terreno.collider_with_active_region(r, espacamento, ctx.registry),
        None => terreno.collider(ctx.registry),
    });
    if ctx.so_colisores {
        return Ok(());
    }
    if spec.regiao_ativa.is_some() {
        spec.espacamento_solo = espacamento;
        let mut solo = spec.soil(&terreno);
        if let Some(c) = ctx.composites {
            apply_composites(&mut solo, c);
        }
        spawn_into(ctx, &solo, &Transform::IDENTITY, sp, out);
    }
    Ok(())
}

fn build_spec(
    ctx: &mut BuildContext,
    e: &SceneEntity,
    mut spec: GeneratorSpec,
    mut sp: SpawnParams,
    out: &mut Built,
) -> WorldResult<()> {
    spec.migrate().map_err(|m| gen_err(&e.id, m))?;
    let t = e.transform;
    let plano = (ctx.sim.config.dim == Dim::D2).then(|| local_plane_z(ctx.sim, &t));
    match &mut spec {
        GeneratorSpec::Terreno(ts) => {
            let ts = ts.clone();
            return build_terrain(ctx, e, ts, sp, out);
        }
        GeneratorSpec::Arvore(p) => {
            sp.ramagem = p.especie.arbusto();
            if p.plano_z.is_none() {
                p.plano_z = plano;
            }
        }
        GeneratorSpec::Rocha(p) => {
            if p.plano_z.is_none() {
                p.plano_z = plano;
            }
        }
        GeneratorSpec::Sdf(s) => {
            if s.plano_z.is_none() {
                s.plano_z = plano;
            }
        }
        GeneratorSpec::Construcao(c) => {
            let c = c.clone();
            return build_construcao(ctx, e, c, sp, out);
        }
    }
    if ctx.so_colisores {
        return Ok(());
    }
    let asset = match ctx.pronto.take() {
        Some(a) => a,
        None => {
            let mut a = spec.build().map_err(|m| gen_err(&e.id, m))?;
            prepare_asset(ctx, &mut a, &t, &BTreeMap::new());
            a
        }
    };
    if ctx.coletar(&asset) {
        return Ok(());
    }
    spawn_into(ctx, &asset, &t, sp, out);
    Ok(())
}

/// Construção de peças ligadas por ligantes ([`generators::construcao`]): partículas no corpo da
/// entidade mas colidindo entre si (as peças se apoiam umas nas outras) e com a massa real de
/// cada peça; os ligantes vêm do registro de materiais do mundo.
fn build_construcao(
    ctx: &mut BuildContext,
    e: &SceneEntity,
    mut spec: generators::ConstrucaoSpec,
    sp: SpawnParams,
    out: &mut Built,
) -> WorldResult<()> {
    let t = e.transform;
    let d2 = ctx.sim.config.dim == Dim::D2;
    if d2 && spec.plano_z.is_none() {
        spec.plano_z = Some(local_plane_z(ctx.sim, &t));
    }
    if ctx.so_colisores {
        return Ok(());
    }
    let asset = match ctx.pronto.take() {
        Some(a) => a,
        None => {
            let (mut a, _) = spec
                .montar(Some(ctx.registry))
                .map_err(|m| gen_err(&e.id, m))?;
            prepare_asset(ctx, &mut a, &t, &BTreeMap::new());
            a
        }
    };
    if ctx.coletar(&asset) {
        return Ok(());
    }
    let mut flags = ParticleFlags::NONE;
    if sp.importante {
        flags.insert(ParticleFlags::IMPORTANT);
    }
    let opts = SpawnOptions {
        velocity: sp.velocidade,
        temperature: sp.temperatura,
        moisture: sp.umidade,
        extra_flags: flags,
        self_collide: true,
        fuel_from_mass: true,
    };
    let s = asset.spawn_with(ctx.sim, ctx.registry, &t, ctx.corpo, &opts);
    let escala = (t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0;
    generators::construcao::ajustar_massas(&asset, &s, ctx.sim, d2, escala);
    out.pecas = construction_pieces(&asset, &s, ctx.sim, &t);
    out.corpo = if s.particles.is_empty() {
        BodyId::NONE
    } else {
        ctx.corpo
    };
    out.particulas = s.particles;
    out.marcadores = s.markers;
    out.corpos = s.bodies;
    out.estruturado = true;
    Ok(())
}

/// Gerador da árvore que só enfeita: a mesma forma da `arvore`, sem partículas. Não corta, não queima, não cai.
pub const ARVORE_CENARIO: &str = "arvore_cenario";

/// Gerador da água que só enfeita: uma superfície com o visual da `agua`, sem partículas nem corpo.
pub const AGUA_CENARIO: &str = "agua_cenario";

/// Gerador que só o desenho conhece: nunca terá partículas.
pub fn so_cenario(tipo: &str) -> bool {
    tipo == ARVORE_CENARIO || tipo == AGUA_CENARIO
}

/// Gerador da mata por área: muitas árvores de cenário numa entidade só ([`crate::ext::mata`]).
pub const MATA: &str = "mata";

/// Tronco parado de uma árvore de cenário: cápsula da origem dela até onde começa a copa. A copa e os galhos
/// não têm corpo, então não seguram câmera nem bala. O desenho reconhece a cápsula pela ponta `a`, que é a
/// origem da árvore, e não a mostra por cima da casca.
pub(crate) fn tronco_de_cenario(
    p: &TreeParams,
    t: &Transform,
) -> Result<Collider, generators::GenError> {
    /// Copa que começa no chão ainda precisa parar quem bate nela.
    const MINIMO_M: f32 = 2.0;
    /// A cápsula é reta e o estipe do coqueiro faz curva: ela vai só até onde alguém alcança.
    const ESTIPE_M: f32 = 2.5;
    let e = generators::grow_tree(p)?;
    let tronco = || e.segments.iter().filter(|s| s.order == 0);
    let topo = tronco().map(|s| s.b.y).fold(0.0, f32::max);
    let copa = (e.segments.iter().filter(|s| s.order > 0))
        .map(|s| s.a.y)
        .fold(topo, f32::min);
    let copa = if p.especie == generators::TreeSpecies::Coqueiro {
        ESTIPE_M
    } else {
        copa
    };
    let alto = copa.max(MINIMO_M).min(topo * 0.8);
    // o segmento em que a altura cai; o raio é o do meio do trecho, porque o tronco afina
    let em = |y: f32| {
        tronco()
            .find(|s| s.b.y >= y)
            .or_else(|| tronco().next_back())
    };
    let fim = em(alto).map_or(Vec3::Y * alto, |s| {
        let f = (alto - s.a.y) / (s.b.y - s.a.y).max(1e-6);
        s.a.lerp(s.b, f.clamp(0.0, 1.0))
    });
    let raio = em(alto * 0.5).map_or(e.dbh * 0.5, |s| s.ra);
    let escala = (t.scale.x.abs() + t.scale.y.abs() + t.scale.z.abs()) / 3.0;
    Ok(Collider::Capsule {
        a: t.translation,
        b: t.apply(fim),
        radius: raio * escala,
    })
}

fn build_generator(
    ctx: &mut BuildContext,
    e: &SceneEntity,
    tipo: &str,
    params: &Value,
    out: &mut Built,
) -> WorldResult<()> {
    if let Some(c) = static_collider(e, params, ctx.registry)? {
        out.colisores.push(c);
        return Ok(());
    }
    let sp = SpawnParams::from_value(params);
    let de = |m: String| gen_err(&e.id, format!("parâmetros de '{tipo}' inválidos: {m}"));
    match tipo {
        "bloco" => {
            if ctx.so_colisores {
                return Ok(());
            }
            let plano =
                (ctx.sim.config.dim == Dim::D2).then(|| local_plane_z(ctx.sim, &e.transform));
            let mut asset = block_asset(params, &e.transform, ctx.registry, plano);
            prepare_asset(ctx, &mut asset, &e.transform, &BTreeMap::new());
            spawn_into(ctx, &asset, &e.transform, sp, out);
            Ok(())
        }
        "terreno" => {
            let spec: TerrainSpec = params.deserialize_into().map_err(|x| de(x.to_string()))?;
            build_terrain(ctx, e, spec, sp, out)
        }
        "arvore" => {
            let p: TreeParams = params.deserialize_into().map_err(|x| de(x.to_string()))?;
            build_spec(ctx, e, GeneratorSpec::Arvore(p), sp, out)
        }
        ARVORE_CENARIO => {
            let p: TreeParams = params.deserialize_into().map_err(|x| de(x.to_string()))?;
            // o arbusto não segura ninguém: quem passa abre caminho
            if params.get_bool("colisor", !p.especie.arbusto()) {
                out.colisores.push(StaticCollider {
                    shape: tronco_de_cenario(&p, &e.transform).map_err(|m| gen_err(&e.id, m))?,
                    material: (ctx.registry).id(p.material_casca.as_deref().unwrap_or("casca")),
                });
            }
            Ok(())
        }
        AGUA_CENARIO => {
            let p: generators::AguaCenario =
                params.deserialize_into().map_err(|x| de(x.to_string()))?;
            p.margem().map_err(|m| gen_err(&e.id, m))?;
            Ok(())
        }
        MATA => {
            let p: generators::mata::MataParams =
                params.deserialize_into().map_err(|x| de(x.to_string()))?;
            p.validar().map_err(|m| gen_err(&e.id, m))?;
            if ctx.sim.config.dim != Dim::D3 {
                out.aviso = Some("a mata só existe em 3D".into());
            }
            Ok(())
        }
        "rocha" => {
            let p: RockParams = params.deserialize_into().map_err(|x| de(x.to_string()))?;
            build_spec(ctx, e, GeneratorSpec::Rocha(p), sp, out)
        }
        "sdf" => {
            let p: SdfSpec = params.deserialize_into().map_err(|x| de(x.to_string()))?;
            build_spec(ctx, e, GeneratorSpec::Sdf(p), sp, out)
        }
        "agua" => build_water(ctx, e, params, sp, out),
        "spec" => {
            let p: GeneratorSpec = params.deserialize_into().map_err(|x| de(x.to_string()))?;
            build_spec(ctx, e, p, sp, out)
        }
        "construcao" | "construção" => {
            let p: generators::ConstrucaoSpec =
                params.deserialize_into().map_err(|x| de(x.to_string()))?;
            build_spec(ctx, e, GeneratorSpec::Construcao(p), sp, out)
        }
        "arquivo" => {
            let caminho = params
                .get("caminho")
                .and_then(Value::as_str)
                .ok_or_else(|| de("falta 'caminho'".into()))?
                .to_string();
            let texto = read_project_text(ctx.raiz, &caminho, &e.id)?;
            out.dependencias.push(caminho.replace('\\', "/"));
            let spec = if caminho.ends_with(".sdf.ron") {
                GeneratorSpec::Sdf(SdfSpec::from_ron(&texto).map_err(|m| gen_err(&e.id, m))?)
            } else {
                GeneratorSpec::from_ron(&texto).map_err(|m| gen_err(&e.id, m))?
            };
            build_spec(ctx, e, spec, sp, out)
        }
        outro => {
            out.aviso = Some(format!(
                "gerador '{outro}' não existe (tipos: plano, caixa_estatica, mapa_alturas, bloco, terreno, arvore, arvore_cenario, mata, rocha, agua, agua_cenario, sdf, spec, arquivo, construcao)"
            ));
            Ok(())
        }
    }
}

/// Colunas (x, z, fundo, topo) de água de um gerador `agua`, sem limite de quantidade.
fn water_columns(
    tipo: &str,
    params: &Value,
    t: Vec3,
    s: f32,
    chao: &dyn Fn(f32, f32) -> f32,
    caixa: Option<sim_core::Aabb>,
    plano: Option<f32>,
) -> Result<Vec<(f32, f32, f32, f32)>, String> {
    let lista = |k: &str| -> Vec<Vec3> {
        params
            .get(k)
            .and_then(Value::as_list)
            .map(|l| l.iter().filter_map(Value::as_vec3).collect())
            .unwrap_or_default()
    };
    // retângulo (x0, z0, x1, z1) a varrer e teste por ponto
    let (x0, z0, x1, z1, dentro): (
        f32,
        f32,
        f32,
        f32,
        Box<dyn Fn(f32, f32) -> Option<(f32, f32)>>,
    ) = match tipo {
        "lago" => {
            let pts: Vec<glam::Vec2> = lista("contorno")
                .iter()
                .map(|p| glam::Vec2::new(t.x + p.x, t.z + p.z))
                .collect();
            if pts.len() < 3 {
                return Err("lago precisa de 'contorno' com 3 ou mais pontos".into());
            }
            let nivel = t.y;
            let prof = params.get_f32("profundidade_max", f32::INFINITY).max(0.05);
            let mn = pts
                .iter()
                .fold(glam::Vec2::splat(f32::INFINITY), |a, p| a.min(*p));
            let mx = pts
                .iter()
                .fold(glam::Vec2::splat(f32::NEG_INFINITY), |a, p| a.max(*p));
            let regiao = crate::scene::Region::Poligono {
                pontos: pts,
                y_min: f32::NEG_INFINITY,
                y_max: f32::INFINITY,
            };
            (
                mn.x,
                mn.y,
                mx.x,
                mx.y,
                Box::new(move |x, z| {
                    if !regiao.contains(Vec3::new(x, 0.0, z)) {
                        return None;
                    }
                    let fundo = chao(x, z).max(nivel - prof);
                    (fundo < nivel).then_some((fundo, nivel))
                }),
            )
        }
        "rio" => {
            let pts: Vec<Vec3> = lista("pontos").iter().map(|p| t + *p).collect();
            if pts.len() < 2 {
                return Err("rio precisa de 'pontos' com 2 ou mais pontos".into());
            }
            let larg: Vec<f32> = params
                .get("larguras")
                .and_then(Value::as_list)
                .map(|l| l.iter().filter_map(Value::as_f32).collect())
                .unwrap_or_default();
            let largura = |i: usize| larg.get(i).or(larg.last()).copied().unwrap_or(2.0);
            let prof = params.get_f32("profundidade", 0.4).max(0.05);
            let wmax = (0..pts.len()).map(largura).fold(0.5f32, f32::max);
            let mn = pts
                .iter()
                .fold(Vec3::splat(f32::INFINITY), |a, p| a.min(*p));
            let mx = pts
                .iter()
                .fold(Vec3::splat(f32::NEG_INFINITY), |a, p| a.max(*p));
            let segs: Vec<(glam::Vec2, glam::Vec2, f32, f32)> = pts
                .windows(2)
                .enumerate()
                .map(|(i, w)| {
                    (
                        glam::Vec2::new(w[0].x, w[0].z),
                        glam::Vec2::new(w[1].x, w[1].z),
                        largura(i),
                        largura(i + 1),
                    )
                })
                .collect();
            (
                mn.x - wmax,
                mn.z - wmax,
                mx.x + wmax,
                mx.z + wmax,
                Box::new(move |x, z| {
                    let q = glam::Vec2::new(x, z);
                    let perto = segs.iter().any(|(a, b, wa, wb)| {
                        let ab = *b - *a;
                        let u = ((q - *a).dot(ab) / ab.length_squared().max(1e-9)).clamp(0.0, 1.0);
                        let w = wa + (wb - wa) * u;
                        (q - (*a + ab * u)).length() <= w * 0.5
                    });
                    if !perto {
                        return None;
                    }
                    let fundo = chao(x, z);
                    Some((fundo, fundo + prof))
                }),
            )
        }
        "caixa" | "volume" => {
            let m = params.get_vec3("meia", Vec3::splat(0.5));
            let (y0, y1) = (t.y - m.y, t.y + m.y);
            (
                t.x - m.x,
                t.z - m.z,
                t.x + m.x,
                t.z + m.z,
                Box::new(move |_, _| Some((y0, y1))),
            )
        }
        outro => {
            return Err(format!(
                "água do tipo '{outro}' não existe (lago, rio, caixa)"
            ));
        }
    };
    let (mut x0, mut z0, mut x1, mut z1) = (x0, z0, x1, z1);
    if let Some(b) = caixa {
        // meio espaçamento de folga: uma partícula com o centro no limite fica metade fora da
        // caixa e a parede a empurra para dentro no primeiro quadro
        let m = s * 0.5;
        x0 = x0.max(b.min.x + m);
        x1 = x1.min(b.max.x - m);
        z0 = z0.max(b.min.z + m);
        z1 = z1.min(b.max.z - m);
    }
    let mut out = Vec::new();
    let (k0, k1) = match plano {
        Some(_) => (0, 0),
        None => ((z0 / s).ceil() as i64, (z1 / s).floor() as i64),
    };
    let (i0, i1) = ((x0 / s).ceil() as i64, (x1 / s).floor() as i64);
    for k in k0..=k1 {
        let z = plano.unwrap_or(k as f32 * s);
        for i in i0..=i1 {
            let x = i as f32 * s;
            if let Some((mut y0, mut y1)) = dentro(x, z) {
                if let Some(b) = caixa {
                    y0 = y0.max(b.min.y);
                    y1 = y1.min(b.max.y - s * 0.5);
                }
                if y1 - y0 >= s * 0.5 {
                    out.push((x, z, y0, y1));
                }
            }
        }
    }
    Ok(out)
}

/// Cópia do asset sem as partículas que cairiam em cima de partículas que já existem
/// (`None`: nenhuma cai, use o original).
fn without_occupied(sim: &Sim, asset: &ParticleAsset, t: &Transform) -> Option<ParticleAsset> {
    if asset.particles.is_empty() || sim.particles.alive_count() == 0 {
        return None;
    }
    let pos: Vec<Vec3> = asset.particles.iter().map(|p| t.apply(p.pos)).collect();
    let (mut mn, mut mx) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let mut rmax = 0.0f32;
    for (p, a) in pos.iter().zip(&asset.particles) {
        mn = mn.min(*p);
        mx = mx.max(*p);
        rmax = rmax.max(a.radius * t.scale.max_element().abs());
    }
    let ocupado = Ocupacao::of(sim, mn, mx, rmax.max(0.05), &[]);
    let escala = t.scale.max_element().abs();
    let manter: Vec<bool> = pos
        .iter()
        .zip(&asset.particles)
        .map(|(p, a)| !ocupado.colide(*p, a.radius * escala))
        .collect();
    let fora = manter.iter().filter(|m| !**m).count();
    if fora == 0 {
        return None;
    }
    tracing::debug!(
        "'{}': {fora} partícula(s) não nasceram por já haver partículas no lugar",
        asset.name
    );
    let mut a = asset.clone();
    let mut k = 0;
    a.particles.retain(|_| {
        k += 1;
        manter[k - 1]
    });
    Some(a)
}

/// Material solto (sem corpo, não gasoso) que as partículas `novas` de um objeto com forma
/// ocupam: o objeto o desloca ao nascer (uma pedra posta na terra, a lenha da fogueira, uma
/// casa assentada no chão). Quem chama tira as partículas das listas das entidades e as remove.
pub fn displaced_loose(sim: &Sim, novas: &[u32]) -> Vec<u32> {
    let ps = &sim.particles;
    let mut novas_ord = novas.to_vec();
    novas_ord.sort_unstable();
    let (mut mn, mut mx) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
    let mut rmax = 0.0f32;
    for &i in &novas_ord {
        if ps.is_alive(i) {
            mn = mn.min(ps.pos[i as usize]);
            mx = mx.max(ps.pos[i as usize]);
            rmax = rmax.max(ps.radius[i as usize]);
        }
    }
    if !(mn.cmple(mx).all()) {
        return Vec::new();
    }
    // grade das partículas novas; testa as soltas da caixa contra ela
    let mut grade = Ocupacao {
        cel: rmax.max(0.05) * 4.0,
        celulas: BTreeMap::new(),
    };
    for &i in &novas_ord {
        if ps.is_alive(i) && !ps.flags[i as usize].contains(ParticleFlags::NO_COLLIDE) {
            let p = ps.pos[i as usize];
            let c = (p / grade.cel).floor().as_ivec3();
            grade
                .celulas
                .entry((c.x, c.y, c.z))
                .or_default()
                .push((p, ps.radius[i as usize]));
        }
    }
    let folga = Vec3::splat(rmax + 0.5);
    let (mn, mx) = (mn - folga, mx + folga);
    let mut fora = Vec::new();
    for i in 0..ps.len() {
        let k = i as u32;
        if !ps.is_alive(k)
            || ps.body[i] != BodyId::NONE
            || ps.phase[i] == Phase::Gas
            || ps.flags[i].contains(ParticleFlags::NO_COLLIDE)
            || novas_ord.binary_search(&k).is_ok()
        {
            continue;
        }
        let p = ps.pos[i];
        if p.cmplt(mn).any() || p.cmpgt(mx).any() {
            continue;
        }
        if grade.colide(p, ps.radius[i]) {
            fora.push(k);
        }
    }
    fora
}

/// Partículas vivas da simulação numa região, numa grade de células (para saber se um ponto
/// novo cairia em cima de uma delas).
struct Ocupacao {
    cel: f32,
    celulas: BTreeMap<(i32, i32, i32), Vec<(Vec3, f32)>>,
}

impl Ocupacao {
    /// Partículas vivas e colidíveis da simulação dentro da caixa `mn..mx` (com folga), fora
    /// as de `ignorar` (ordenado).
    fn of(sim: &sim_core::Sim, mn: Vec3, mx: Vec3, s: f32, ignorar: &[u32]) -> Self {
        let mut celulas = BTreeMap::new();
        let cel = s.max(0.05) * 2.0;
        if !(mn.cmple(mx).all()) {
            return Self { cel, celulas };
        }
        let folga = Vec3::splat(s + 0.5);
        let (mn, mx) = (mn - folga, mx + folga);
        let ps = &sim.particles;
        for i in 0..ps.len() {
            if !ps.is_alive(i as u32)
                || ps.flags[i].contains(ParticleFlags::NO_COLLIDE)
                || ignorar.binary_search(&(i as u32)).is_ok()
            {
                continue;
            }
            let p = ps.pos[i];
            if p.cmplt(mn).any() || p.cmpgt(mx).any() {
                continue;
            }
            let c = (p / cel).floor().as_ivec3();
            celulas
                .entry((c.x, c.y, c.z))
                .or_default()
                .push((p, ps.radius[i]));
        }
        Self { cel, celulas }
    }

    /// Um ponto de raio `r` cairia dentro de uma partícula que já existe (com 10% de tolerância,
    /// o encosto normal entre vizinhas não conta).
    fn colide(&self, p: Vec3, r: f32) -> bool {
        if self.celulas.is_empty() {
            return false;
        }
        let c = (p / self.cel).floor().as_ivec3();
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(v) = self.celulas.get(&(c.x + dx, c.y + dy, c.z + dz))
                        && v.iter().any(|(q, rq)| q.distance(p) < (r + rq) * 0.9)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Parâmetro do gerador `agua`, tipo `rio`: velocidade da água, m/s. Com ele, o rio é desenhado inteiro e só o
/// trecho perto de quem passa tem água simulada ([`crate::ext::rio`]).
pub const RIO_CORRENTE: &str = "corrente";

/// Gerador `agua`: lagos (`contorno` em volta da posição da entidade, nível = altura dela,
/// `profundidade_max`), trechos de rio (`pontos`, `larguras`, `profundidade`) e caixas
/// (`meia`), cheios de partículas líquidas do fundo (o que estiver embaixo: terreno, colisores)
/// até a superfície. `espacamento` (padrão 0,25 m) cresce sozinho se passar de
/// `max_particulas` (padrão 20 000); só o que estiver dentro dos limites da simulação. Com `nivelada`,
/// as camadas são contadas da superfície para baixo, iguais em todas as colunas, e nenhuma partícula nasce
/// dentro do barranco; depois a água assenta à parte, sobre o terreno, e abre parada.
fn build_water(
    ctx: &mut BuildContext,
    e: &SceneEntity,
    params: &Value,
    sp: SpawnParams,
    out: &mut Built,
) -> WorldResult<()> {
    if ctx.so_colisores {
        return Ok(());
    }
    let tipo = params.get_str("tipo", "lago");
    if tipo == "rio" && ctx.sim.config.dim == Dim::D3 && params.get_f32(RIO_CORRENTE, 0.0) > 0.0 {
        return Ok(());
    }
    let material = params.get_str("material", "agua").to_string();
    let maximo = params
        .get("max_particulas")
        .and_then(Value::as_i64)
        .unwrap_or(20_000)
        .max(1) as usize;
    let terreno = crate::ext::lod::ColliderTerrain::from_sim(ctx.sim);
    let chao = |x: f32, z: f32| sim_lod::TerrainHeight::height_at(&terreno, x, z);
    let plano = (ctx.sim.config.dim == Dim::D2).then_some(ctx.sim.config.plane_z);
    let caixa = ctx.sim.config.bounds;
    let t = e.transform.translation;
    let mut s = params.get_f32("espacamento", 0.25).max(0.02);
    let mut colunas = Vec::new();
    for _ in 0..8 {
        colunas = water_columns(tipo, params, t, s, &chao, caixa, plano)
            .map_err(|m| gen_err(&e.id, m))?;
        let n: usize = colunas
            .iter()
            .map(|(_, _, y0, y1)| ((y1 - y0) / s).round().max(1.0) as usize)
            .sum();
        if n <= maximo {
            break;
        }
        s *= (n as f32 / maximo as f32).cbrt().max(1.05);
    }
    let nivelada = params.get("nivelada").and_then(Value::as_bool) == Some(true);
    let mut asset = ParticleAsset::new(&e.id);
    let mi = asset.material_index(&material);
    let mut n = 0usize;
    'colunas: for (x, z, y0, y1) in colunas {
        let camadas = if nivelada {
            ((y1 - y0) / s + 1e-3) as usize
        } else {
            ((y1 - y0) / s).round().max(1.0) as usize
        };
        // da superfície para baixo, a camada de baixo sobe com o que não completa um espaçamento
        let y0 = if nivelada {
            y1 - camadas as f32 * s
        } else {
            y0
        };
        for k in 0..camadas {
            if n >= maximo {
                break 'colunas;
            }
            let y = y0 + (k as f32 + 0.5) * s;
            asset.particles.push(generators::AssetParticle {
                pos: Vec3::new(x, y, z),
                radius: s * 0.5,
                material: mi,
                phase: Phase::Liquid,
                depth: (y1 - y).max(0.0),
            });
            n += 1;
        }
    }
    if nivelada {
        asset.particles.retain(|p| {
            let anel = |d: f32| {
                let queda = s * 0.5 - (s * s * 0.25 - d * d).sqrt();
                (0..8).any(|k| {
                    let (sen, cos) = (k as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                    chao(p.pos.x + d * cos, p.pos.z + d * sen) - queda > p.pos.y - s * 0.5 + 1e-3
                })
            };
            plano.is_some() || !(1..=4).any(|k| anel(s * 0.12 * k as f32))
        });
        crate::assento::assentar_agua(ctx.sim, ctx.registry, &mut asset);
    }
    let corpo = ctx.corpo;
    ctx.corpo = BodyId::NONE;
    spawn_into(ctx, &asset, &Transform::IDENTITY, sp, out);
    ctx.corpo = corpo;
    out.corpo = BodyId::NONE;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------------------------

fn read_project_text(raiz: Option<&Path>, caminho: &str, id: &str) -> WorldResult<String> {
    let Some(raiz) = raiz else {
        return Err(WorldError::Mundo(format!(
            "'{id}': '{caminho}' precisa da pasta do projeto"
        )));
    };
    let arquivo = crate::project::paths::ProjectPaths::new(raiz).resolve(caminho)?;
    crate::format::read_text(&arquivo)
}

/// O caminho é de um corpo articulado (tratado pela extensão `corpos`).
pub fn is_body_path(caminho: &str) -> bool {
    let c = caminho.to_lowercase();
    c.ends_with(".body.ron") || c.ends_with(".osim") || c.ends_with(".mhm")
}

/// Carrega o asset de partículas de um caminho do projeto (sem aplicar trocas): `*.asset.ron`,
/// `*.evpart` ou qualquer formato do `import` (pelo banco de assets, com cache, quando houver).
pub fn load_asset(
    raiz: Option<&Path>,
    db: Option<&AssetDatabase>,
    caminho: &str,
    id: &str,
) -> WorldResult<Arc<ParticleAsset>> {
    let lower = caminho.to_lowercase();
    if lower.ends_with(".asset.ron") {
        let texto = read_project_text(raiz, caminho, id)?;
        let a: ParticleAsset = crate::format::from_ron_str(&texto, caminho)?;
        a.validate().map_err(|m| gen_err(id, m))?;
        return Ok(Arc::new(a));
    }
    let Some(raiz) = raiz else {
        return Err(WorldError::Mundo(format!(
            "'{id}': asset '{caminho}' precisa da pasta do projeto"
        )));
    };
    let abs = crate::project::paths::ProjectPaths::new(raiz).resolve(caminho)?;
    if lower.ends_with(".evpart") {
        let b = std::fs::read(&abs).map_err(|e| WorldError::io(&abs, e))?;
        return import::decode_asset(&b)
            .map(Arc::new)
            .map_err(|m| gen_err(id, m));
    }
    if import::source_kind(&abs).is_none() {
        return Err(WorldError::Mundo(format!(
            "'{id}': formato de asset não reconhecido em '{caminho}'"
        )));
    }
    match db {
        Some(db) => db.load(caminho).map_err(|m| gen_err(id, m)),
        None => import::import_file(&abs, &import::ImportOptions::default())
            .map(Arc::new)
            .map_err(|m| gen_err(id, m)),
    }
}

fn build_asset(
    ctx: &mut BuildContext,
    e: &SceneEntity,
    caminho: &str,
    trocas: &BTreeMap<String, String>,
    out: &mut Built,
) -> WorldResult<()> {
    if is_body_path(caminho) {
        out.aviso = Some(format!(
            "'{caminho}' é um corpo articulado: precisa da extensão de corpos"
        ));
        return Ok(());
    }
    if ctx.so_colisores {
        return Ok(());
    }
    let asset = load_asset(ctx.raiz, ctx.db, caminho, &e.id)?;
    out.dependencias.push(caminho.replace('\\', "/"));
    let mut asset = (*asset).clone();
    prepare_asset(ctx, &mut asset, &e.transform, trocas);
    spawn_into(ctx, &asset, &e.transform, SpawnParams::default(), out);
    Ok(())
}

/// Entidades filhas para os marcadores de um asset (`<id>/<nome do marcador>`). As
/// propriedades viram números ou booleanos quando o texto for um.
pub fn marker_entities(pai: &SceneEntity, marcadores: &[Marker]) -> Vec<SceneEntity> {
    let mut usados = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for m in marcadores {
        let base: String = m
            .name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let base = if base.is_empty() {
            "marcador".to_string()
        } else {
            base
        };
        let mut nome = base.clone();
        let mut k = 2;
        while !usados.insert(nome.clone()) {
            nome = format!("{base}_{k}");
            k += 1;
        }
        let mut props = ValueMap::new();
        for (k, v) in &m.props {
            props.insert(k.clone(), text_to_value(v));
        }
        let mut e = SceneEntity::new(
            &format!("{}{ID_SEPARATOR}{nome}", pai.id),
            EntityKind::Marcador {
                tipo: if m.kind.is_empty() {
                    "marcador".into()
                } else {
                    m.kind.clone()
                },
                props,
            },
        )
        .with_transform(m.transform);
        e.nome = m.name.clone();
        e.tags = vec!["importado".into()];
        out.push(e);
    }
    out
}

fn text_to_value(t: &str) -> Value {
    if let Ok(i) = t.parse::<i64>() {
        Value::Int(i)
    } else if let Ok(f) = t.parse::<f64>() {
        Value::Float(f)
    } else if t == "true" || t == "false" {
        Value::Bool(t == "true")
    } else {
        Value::Text(t.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Entrada
// ---------------------------------------------------------------------------------------------

/// Constrói uma entidade (geradores, SDF, assets). Corpos articulados e prefabs não são
/// daqui (corpos: extensão `corpos`; prefabs são expandidos antes).
pub fn build_entity(ctx: &mut BuildContext, e: &SceneEntity) -> WorldResult<Built> {
    let mut out = Built::default();
    match &e.kind {
        EntityKind::Gerador { tipo, params } => build_generator(ctx, e, tipo, params, &mut out)?,
        EntityKind::Sdf { forma, material } => {
            if !ctx.so_colisores {
                build_sdf(ctx, e, forma, material, &mut out)?;
            }
        }
        EntityKind::Asset { caminho, materiais } => {
            build_asset(ctx, e, caminho, materiais, &mut out)?
        }
        EntityKind::Corpo { .. } => {
            out.aviso = Some("corpo articulado precisa da extensão de corpos (bodies)".into());
        }
        EntityKind::Prefab { .. } => {
            return Err(WorldError::Mundo(format!(
                "'{}': prefab precisa ser expandido antes",
                e.id
            )));
        }
        EntityKind::Camera(_)
        | EntityKind::Fonte(_)
        | EntityKind::PinturaMaterial { .. }
        | EntityKind::Marcador { .. }
        | EntityKind::Luz(_)
        | EntityKind::Modelo(_)
        | EntityKind::Sprite(_)
        | EntityKind::Emissor(_) => {}
    }
    if !out.marcadores.is_empty() {
        out.filhos = marker_entities(e, &out.marcadores);
    }
    Ok(out)
}

/// Constrói uma entidade sem banco de assets nem compostos (compatibilidade com a API
/// anterior). Prefira [`build_entity`] com um [`BuildContext`].
pub fn build_builtin(
    sim: &mut Sim,
    reg: &MaterialRegistry,
    raiz: Option<&Path>,
    e: &SceneEntity,
    corpo: BodyId,
) -> WorldResult<Built> {
    let mut ctx = BuildContext::new(sim, reg, raiz, corpo);
    build_entity(&mut ctx, e)
}

/// Registro de materiais de um mundo: biblioteca padrão embutida, a pasta da biblioteca da
/// engine (se dada) e `<projeto>/materiais` (que substitui pelo nome), pelo carregador do crate
/// `materials`. Problemas viram diagnósticos.
pub fn load_materials(
    raiz: Option<&Path>,
    biblioteca: Option<&Path>,
) -> (MaterialRegistry, Vec<Diagnostic>) {
    let lib = crate::ext::materiais::load_library(raiz, biblioteca);
    let diags = crate::ext::materiais::library_diagnostics(&lib, raiz);
    (lib.registry().clone(), diags)
}

/// Pinta material nas partículas sólidas dentro da região de uma entidade `PinturaMaterial`
/// (inclusive o solo granular do terreno). Sem `apenas`, pinta só material solto: a estrada e o leito do rio são do
/// chão, e a casa, a ponte ou a árvore em cima deles continua do que é feita. Com `apenas`, quem autorou escolheu o
/// que muda, e vale para tudo. Devolve quantas mudaram.
pub fn apply_painting(
    sim: &mut Sim,
    reg: &MaterialRegistry,
    e: &SceneEntity,
    alvo: Option<&[u32]>,
) -> u32 {
    let EntityKind::PinturaMaterial {
        regiao,
        material,
        apenas,
    } = &e.kind
    else {
        return 0;
    };
    let novo = reg.id(material);
    let filtro = apenas.as_ref().map(|a| reg.id(a));
    let caixa = regiao.world_aabb(&e.transform);
    let mut n = 0;
    let todos: Vec<u32>;
    let lista: &[u32] = match alvo {
        Some(l) => l,
        None => {
            todos = sim.particles.alive().collect();
            &todos
        }
    };
    for &i in lista {
        let k = i as usize;
        if !sim.particles.is_alive(i) || sim.particles.phase[k] != Phase::Solid {
            continue;
        }
        let p = sim.particles.pos[k];
        if !caixa.contains(p) && sim.config.dim == Dim::D3 {
            continue;
        }
        let muda = match filtro {
            Some(f) => sim.particles.material[k] == f,
            None => !sim.particles.body[k].is_some(),
        };
        if !muda {
            continue;
        }
        let p_teste = if sim.config.dim == Dim::D2 {
            Vec3::new(p.x, p.y, e.transform.translation.z)
        } else {
            p
        };
        if regiao.contains_world(&e.transform, p_teste) {
            sim.particles.material[k] = novo;
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod testes {
    use super::*;
    use generators::AssetParticle;
    use sim_core::builders::particle_of;
    use sim_core::particle::ParticleDesc;
    use sim_core::scenes;

    fn bloco(nome: &str, material: &str, x0: f32, n: usize, r: f32) -> ParticleAsset {
        let mut a = ParticleAsset::new(nome);
        let mi = a.material_index(material);
        for i in 0..n {
            for k in 0..n {
                a.particles.push(AssetParticle {
                    pos: Vec3::new(x0 + i as f32 * 2.0 * r, r, k as f32 * 2.0 * r),
                    radius: r,
                    material: mi,
                    phase: Phase::Liquid,
                    depth: 0.0,
                });
            }
        }
        a
    }

    /// Dois blocos de água que se encostam pela metade: o segundo só nasce onde o primeiro não
    /// está (dividem o volume em vez de nascer um dentro do outro).
    #[test]
    fn agua_nao_nasce_sobre_agua() {
        let mut s = scenes::empty(Dim::D3, 1);
        let agua = s.mats.water;
        let r = 0.1;
        let primeiro = bloco("a", "agua", 0.0, 10, r);
        for p in &primeiro.particles {
            s.sim.spawn_particle(ParticleDesc {
                pos: p.pos,
                radius: r,
                ..particle_of(&s.sim, agua, BodyId::NONE)
            });
        }
        // começa na metade do primeiro (x = 1,0) e vai até x = 2,8
        let segundo = bloco("b", "agua", 1.0, 10, r);
        let f = without_occupied(&s.sim, &segundo, &Transform::IDENTITY)
            .expect("metade do segundo cai em cima do primeiro");
        assert_eq!(
            f.particles.len(),
            50,
            "fica só a metade que não se sobrepõe"
        );
        assert!(f.particles.iter().all(|p| p.pos.x > 1.85));
        // um bloco longe não perde nada
        let longe = bloco("c", "agua", 10.0, 4, r);
        assert!(without_occupied(&s.sim, &longe, &Transform::IDENTITY).is_none());
    }

    /// Uma pedra que nasce dentro do solo solto desloca o solo que ocupa (e só ele).
    #[test]
    fn objeto_desloca_material_solto() {
        let mut s = scenes::empty(Dim::D3, 1);
        let solo = s.mats.soil;
        let r = 0.1;
        let mut soltas = Vec::new();
        for i in 0..10 {
            for k in 0..10 {
                soltas.push(s.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(i as f32 * 2.0 * r, r, k as f32 * 2.0 * r),
                    radius: r,
                    ..particle_of(&s.sim, solo, BodyId::NONE)
                }));
            }
        }
        // "pedra" de 3 x 3 partículas de corpo, no meio do solo (x, z de 0,8 a 1,2)
        let pedra_corpo = BodyId(7);
        let pedra_mat = s.mats.metal;
        let mut pedra = Vec::new();
        for i in 0..3 {
            for k in 0..3 {
                pedra.push(s.sim.spawn_particle(ParticleDesc {
                    pos: Vec3::new(0.8 + i as f32 * 2.0 * r, r, 0.8 + k as f32 * 2.0 * r),
                    radius: r,
                    ..particle_of(&s.sim, pedra_mat, pedra_corpo)
                }));
            }
        }
        let fora = displaced_loose(&s.sim, &pedra);
        assert_eq!(fora.len(), 9, "desloca o solo exatamente sob a pedra");
        assert!(fora.iter().all(|i| soltas.contains(i)));
        assert!(fora.iter().all(|i| !pedra.contains(i)));
    }
}
