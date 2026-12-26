//! Montagem dos mundos das partidas e do campo de navegação.
//!
//! Os mundos têm exatamente as extensões da engine da `api` na configuração padrão (as padrão
//! do `world`, o runtime de jogo, a extensão `api` e a navegação da `api` quando ligada), para
//! que o replay gravado numa partida abra no editor (ou em qualquer [`api::Engine`] com a
//! configuração padrão) e reproduza com o mesmo hash.

use super::conhecimento::Conhecimento;
use super::estatico::{self, AnaliseEstatica};
use super::{ErroPlaytest, PlaytestConfig};
use api::ext::ApiExtension;
use game::{GameRules, GameRuntime};
use nav::{AgentProfile, FlowField, NavConfig, NavWorld, TabelaCustos};
use sim_core::{Aabb, BodyId, Dim, Vec3};
use std::path::{Path, PathBuf};
use world::{Project, Scene, Snapshot, ValueMap, World, WorldOptions};

/// Tamanho das regiões do campo de navegação, m.
const REGIAO_NAV: f32 = 32.0;
/// Máximo de colunas do campo de navegação (a célula cresce acima disso).
const COLUNAS_MAX: f32 = 400_000.0;

/// O que todas as partidas compartilham (só leitura).
pub(crate) struct Base {
    /// Pasta do projeto.
    pub raiz: PathBuf,
    /// Cena, relativa ao projeto.
    pub cena_rel: String,
    /// Cena autoral.
    pub cena: Scene<GameRules>,
    /// Estado inicial das partidas.
    pub snapshot: Snapshot,
    /// Campo de navegação do estado inicial.
    pub nav: NavWorld,
    /// Campo de fluxo até a posição inicial do jogador (o que é alcançável).
    pub alcance: Option<FlowField>,
    /// O que se sabe das regras.
    pub conhecimento: Conhecimento,
    /// Id do jogador.
    pub jogador: String,
    /// Posição inicial do jogador.
    pub inicio: Vec3,
    /// 2D ou 3D.
    pub dim: Dim,
    /// Área navegável considerada.
    pub area: Aabb,
    /// Velocidade do movimento simples do jogador, m/s.
    pub velocidade: f32,
    /// O jogador tem corpo articulado (anda pela marcha simulada).
    pub corpo: bool,
    /// Variáveis iniciais.
    pub vars_iniciais: ValueMap,
    /// Análise estática combinada (lógica + navegação).
    pub analise: AnaliseEstatica,
    /// Perfil de navegação.
    pub perfil: AgentProfile,
}

/// Opções de mundo iguais às da engine da `api` com a configuração padrão (a do editor):
/// extensões padrão do `world`, runtime de jogo, extensão `api` e, se a engine liga por padrão,
/// a navegação da `api`. Assim o replay de uma partida reproduz igual no editor.
pub(crate) fn opcoes_mundo(raiz: &Path, cena_rel: &str) -> WorldOptions<GameRules> {
    let padrao = api::EngineConfig::new(raiz, api::EngineMode::Headless);
    let mut opts = WorldOptions::for_project(raiz);
    opts.cena_caminho = Some(cena_rel.replace('\\', "/"));
    opts.padrao = padrao.padrao;
    opts.recarga_a_quente = false;
    opts.extensoes = vec![GameRuntime::boxed(), ApiExtension::boxed()];
    if let Some(n) = padrao.navegacao {
        opts.extensoes.push(api::NavExtension::boxed(n));
    }
    opts
}

/// Monta um mundo da cena (com a semente dada, se houver).
pub(crate) fn montar_mundo(
    raiz: &Path,
    mut cena: Scene<GameRules>,
    cena_rel: &str,
    seed: Option<u64>,
) -> Result<World<GameRules>, ErroPlaytest> {
    if let Some(s) = seed {
        cena.seed = s;
    }
    World::from_scene(cena, opcoes_mundo(raiz, cena_rel))
        .map_err(|e| ErroPlaytest::Mundo(e.to_string()))
}

/// Mundo de uma partida a partir do estado inicial comum.
pub(crate) fn mundo_do_snapshot(base: &Base) -> Result<World<GameRules>, ErroPlaytest> {
    World::from_snapshot(&base.snapshot, opcoes_mundo(&base.raiz, &base.cena_rel))
        .map_err(|e| ErroPlaytest::Mundo(e.to_string()))
}

/// Ponto no chão sob `p` (o piso da célula de navegação), ou `p` se não houver célula.
pub(crate) fn pes(nav: &NavWorld, p: Vec3) -> Vec3 {
    match nav.celula_em(p) {
        Some(c) => Vec3::new(p.x, c.piso, p.z),
        None => p,
    }
}

/// Área a navegar: os limites da simulação, ou a caixa das entidades e gatilhos com folga.
fn area_do_mundo(w: &World<GameRules>) -> Aabb {
    if let Some(b) = w.sim.config.bounds {
        return b;
    }
    let mut b = Aabb::EMPTY;
    for id in w.entities.keys() {
        if let Some(p) = w.entity_position(id) {
            b.grow(p);
        }
    }
    for g in game::regiao::todos_gatilhos(w) {
        let a = g.volume.aabb(w.scene.dim);
        b.grow(a.min);
        b.grow(a.max);
    }
    if b.min.x > b.max.x {
        b = Aabb::new(Vec3::splat(-20.0), Vec3::splat(20.0));
    }
    let folga = Vec3::new(8.0, 0.0, 8.0);
    Aabb::new(b.min - folga - Vec3::Y * 3.0, b.max + folga + Vec3::Y * 8.0)
}

/// Campo de navegação do mundo na área dada (corpos articulados ficam de fora: eles andam).
pub(crate) fn construir_nav(w: &World<GameRules>, area: Aabb) -> Result<NavWorld, ErroPlaytest> {
    let mut cfg = NavConfig::default();
    let tam = area.size();
    let colunas = if w.scene.dim == Dim::D3 {
        (tam.x.max(1.0) * tam.z.max(1.0)) / (cfg.celula * cfg.celula)
    } else {
        tam.x.max(1.0) / cfg.celula
    };
    if colunas > COLUNAS_MAX {
        cfg.celula *= (colunas / COLUNAS_MAX).sqrt();
    }
    for e in w.entities.values() {
        if e.tipo == "corpo" && e.corpo != BodyId::NONE {
            cfg.ignorar_corpos.insert(e.corpo);
        }
    }
    let mut nav = NavWorld::for_sim(
        &w.sim,
        REGIAO_NAV,
        cfg,
        &TabelaCustos::default(),
        &w.materiais,
    )
    .map_err(|e| ErroPlaytest::Navegacao(e.to_string()))?;
    nav.build_area(&w.sim, area);
    Ok(nav)
}

/// Velocidade do movimento simples que vale para o jogador (4 m/s sem declaração).
fn velocidade_do_jogador(w: &World<GameRules>, jogador: &str) -> f32 {
    let tags = w
        .entities
        .get(jogador)
        .map(|e| e.tags.clone())
        .unwrap_or_default();
    w.game
        .movimento
        .iter()
        .find(|m| {
            m.entidade
                .as_deref()
                .map(|e| e.strip_prefix('/').unwrap_or(e))
                .is_some_and(|e| e == jogador || e == "@jogador")
                || m.tag.as_ref().is_some_and(|t| tags.contains(t))
        })
        .map(|m| m.velocidade)
        .unwrap_or(4.0)
}

/// Lê o projeto e a cena, monta o estado inicial, o campo de navegação, o conhecimento das
/// regras e a análise estática.
pub(crate) fn preparar(cfg: &PlaytestConfig) -> Result<Base, ErroPlaytest> {
    let (projeto, _) =
        Project::open(&cfg.projeto).map_err(|e| ErroPlaytest::Projeto(e.to_string()))?;
    let cena_rel = cfg
        .cena
        .clone()
        .unwrap_or_else(|| projeto.manifesto.cena_inicial.clone())
        .replace('\\', "/");
    let cena: Scene<GameRules> = match &cfg.cena_em_memoria {
        Some(c) => c.clone(),
        None => {
            let arquivo = projeto
                .resolve(&cena_rel)
                .map_err(|e| ErroPlaytest::Projeto(e.to_string()))?;
            Scene::load(&arquivo).map_err(|e| ErroPlaytest::Projeto(e.to_string()))?
        }
    };
    let mut w = montar_mundo(&projeto.raiz, cena.clone(), &cena_rel, cfg.seed_mundo)?;
    w.step_n(cfg.passos_aquecimento);
    let snapshot = w
        .snapshot("playtest:base")
        .map_err(|e| ErroPlaytest::Mundo(e.to_string()))?;
    let jogador = match &cfg.jogador {
        Some(j) => j.clone(),
        None => game::regiao::jogador_id(&w).ok_or_else(|| {
            ErroPlaytest::Jogador(
                "a cena não declara jogador (game.jogador) nem tem entidade com a etiqueta 'jogador'"
                    .into(),
            )
        })?,
    };
    let inicio = w.entity_position(&jogador).ok_or_else(|| {
        ErroPlaytest::Jogador(format!("o jogador '{jogador}' não está no mundo ao abrir"))
    })?;
    let area = area_do_mundo(&w);
    let nav = construir_nav(&w, area)?;
    let perfil = cfg.perfil.clone();
    let alcance = FlowField::build(&nav, pes(&nav, inicio), &perfil, None).ok();
    let conhecimento = Conhecimento::do_mundo(&w, &jogador);
    let analise = estatico::analisar(&w, &nav, alcance.as_ref(), &conhecimento, &perfil, inicio);
    Ok(Base {
        raiz: projeto.raiz.clone(),
        cena_rel,
        cena,
        velocidade: velocidade_do_jogador(&w, &jogador),
        corpo: game::regiao::tem_corpo(&w, &jogador),
        vars_iniciais: w.vars.as_map().clone(),
        dim: w.scene.dim,
        snapshot,
        nav,
        alcance,
        conhecimento,
        jogador,
        inicio,
        area,
        analise,
        perfil,
    })
}

impl Base {
    /// O ponto (no chão) é alcançável a partir do início do jogador.
    pub(crate) fn alcancavel(&self, p: Vec3) -> bool {
        match &self.alcance {
            Some(f) => f.custo(&self.nav, pes(&self.nav, p)).is_some(),
            None => false,
        }
    }
}
