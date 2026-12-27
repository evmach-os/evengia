//! Confere onde os personagens de uma cena nascem e os pontos por onde são mandados andar: dentro de
//! parede, tábua ou pedra, a física expulsa o que está no lugar com violência; alto demais, o personagem
//! cai em cima do que houver.
//!
//! Só o que está perto dos personagens é construído, num mundo à parte, com os mesmos construtores do
//! jogo. É caro para rodar a cada edição: entra em `evengia validar`, não na validação ao vivo.

use super::{EntityKind, PersonagemDef, Rota, Scene, SceneEntity, SceneGame, TipoCorpo};
use crate::diag::{Diagnostic, SourceLocator};
use crate::error::WorldResult;
use crate::ext::DefaultExtensions;
use crate::prefab::{PrefabLibrary, resolve_scene};
use crate::world::{World, WorldOptions};
use glam::Vec3;
use materials::MaterialRegistry;
use std::collections::BTreeSet;
use std::path::Path;

/// Distância horizontal, m, em que uma construção ou objeto pode alcançar um personagem.
const ALCANCE: f32 = 14.0;
/// Personagens a menos disto, m, são conferidos no mesmo mundo.
const GRUPO: f32 = 40.0;
/// Quanto a cápsula pode encostar sem contar como dentro, m.
const FOLGA: f32 = 0.05;
/// Queda, m, acima da qual nascer no ar é provavelmente engano.
pub const QUEDA: f32 = 3.0;

/// Mundo só com o que está perto de alguns pontos, para perguntar se um corpo cabe neles.
pub struct Arredores<G: SceneGame> {
    mundo: World<G>,
    solidos: BTreeSet<String>,
    chaos: BTreeSet<String>,
}

fn longe(e: &SceneEntity, pontos: &[Vec3], alcance: f32) -> bool {
    let p = e.transform.translation;
    pontos
        .iter()
        .all(|q| (*q - p).truncate_y().length() > alcance)
}

trait Horizontal {
    fn truncate_y(self) -> Vec3;
}

impl Horizontal for Vec3 {
    fn truncate_y(self) -> Vec3 {
        Vec3::new(self.x, 0.0, self.z)
    }
}

/// A entidade entra no mundo de conferência?
fn interessa(e: &SceneEntity, pontos: &[Vec3]) -> bool {
    match &e.kind {
        EntityKind::Gerador { tipo, .. } => match tipo.as_str() {
            // chão e paredes estáticas podem ser do tamanho do mundo
            "plano" | "caixa_estatica" | "mapa_alturas" => true,
            "agua" | "agua_cenario" => false,
            _ => !longe(e, pontos, ALCANCE * maior_escala(e)),
        },
        EntityKind::Sdf { .. } | EntityKind::Asset { .. } => {
            !longe(e, pontos, ALCANCE * maior_escala(e))
        }
        EntityKind::Modelo(m) => {
            m.personagem.is_none()
                && m.fisica.as_ref().is_some_and(|f| {
                    // cenário inteiro num modelo só: a origem não diz onde ele está
                    !f.sensor
                        && (f.tipo == TipoCorpo::Estatico
                            || !longe(e, pontos, ALCANCE * maior_escala(e)))
                })
        }
        _ => false,
    }
}

fn maior_escala(e: &SceneEntity) -> f32 {
    e.transform.scale.abs().max_element().max(1.0)
}

impl<G: SceneGame> Arredores<G> {
    /// Constrói o que está perto de `pontos`. `entidades` já vem sem prefabs (ver
    /// [`resolve_scene`]); `extras` entram sempre (os próprios personagens).
    fn construir(
        cena: &Scene<G>,
        entidades: &[SceneEntity],
        extras: &BTreeSet<String>,
        pontos: &[Vec3],
        raiz: Option<&Path>,
        materiais: &MaterialRegistry,
    ) -> WorldResult<Self> {
        let mut c = cena.clone();
        c.game = G::default();
        c.referencias.clear();
        c.camera_ativa = None;
        c.entidades = entidades
            .iter()
            .filter(|e| extras.contains(&e.id) || interessa(e, pontos))
            .cloned()
            .collect();
        let solidos = c
            .entidades
            .iter()
            .filter(|e| !extras.contains(&e.id))
            .map(|e| e.id.clone())
            .collect();
        let chaos = c
            .entidades
            .iter()
            .filter(|e| {
                matches!(&e.kind, EntityKind::Gerador { tipo, .. }
                    if tipo == "plano" || tipo == "mapa_alturas")
            })
            .map(|e| e.id.clone())
            .collect();
        let mundo = World::from_scene(
            c,
            WorldOptions {
                raiz: raiz.map(Path::to_path_buf),
                materiais: Some(materiais.clone()),
                padrao: DefaultExtensions {
                    lod: false,
                    ..DefaultExtensions::all()
                },
                ..WorldOptions::default()
            },
        )?;
        Ok(Self {
            mundo,
            solidos,
            chaos,
        })
    }

    /// Constrói o que está perto de `pontos` numa cena.
    pub fn novo(
        cena: &Scene<G>,
        prefabs: &mut PrefabLibrary<G>,
        pontos: &[Vec3],
        raiz: Option<&Path>,
        materiais: &MaterialRegistry,
    ) -> WorldResult<Self> {
        let r = resolve_scene(cena, prefabs)?;
        Self::construir(
            cena,
            &r.entidades,
            &BTreeSet::new(),
            pontos,
            raiz,
            materiais,
        )
    }

    /// Entidade sólida dentro da qual um personagem com os pés em `pes` estaria. O que fica abaixo do
    /// degrau que ele sobe não conta.
    pub fn dentro_de(&self, pes: Vec3, p: &PersonagemDef) -> Option<String> {
        let raio = (p.raio - FOLGA).max(0.02);
        let baixo = p.degrau.max(0.0) + raio;
        let alto = (p.altura - raio).max(baixo);
        let n = ((alto - baixo) / raio).ceil().max(1.0) as u32;
        (0..=n).find_map(|k| {
            let c = pes + Vec3::Y * (baixo + (alto - baixo) * k as f32 / n as f32);
            // terreno e caixas estáticas: o eixo do corpo está dentro
            for s in &self.mundo.sim.colliders {
                if s.shape.signed_distance(c).0 < FOLGA {
                    return Some(
                        self.mundo
                            .entities
                            .values()
                            .find(|e| e.colisores.contains(s))
                            .map_or_else(|| "o terreno".to_string(), |e| e.id.clone()),
                    );
                }
            }
            self.mundo
                .sobreposicao(c, raio)
                .into_iter()
                .find(|id| self.solidos.contains(id))
        })
    }

    /// Altura do apoio embaixo de `pes`, m (`None` = nada embaixo).
    pub fn apoio(&self, pes: Vec3, ignorar: &[&str]) -> Option<f32> {
        self.mundo
            .raio(pes + Vec3::Y * 0.5, Vec3::NEG_Y, 5000.0, ignorar)
            .map(|a| a.ponto.y)
    }

    /// Ponto do terreno em (x, z), se não há nada por cima dele (telhado, árvore, pedra).
    pub fn chao_livre(&self, x: f32, z: f32) -> Option<Vec3> {
        let topo = self.mundo.sim.config.bounds.map_or(1000.0, |b| b.max.y);
        let a = self
            .mundo
            .raio(Vec3::new(x, topo, z), Vec3::NEG_Y, 5000.0, &[])?;
        self.chaos.contains(&a.entidade).then_some(a.ponto)
    }

    /// Onde a entidade ficou depois de assentada (`no_chao`).
    fn posicao(&self, id: &str) -> Option<Vec3> {
        self.mundo.entities.get(id).map(|e| e.transform.translation)
    }
}

/// Confere os personagens e as rotas de uma cena válida. Uma cena que não monta não dá aviso aqui: a
/// validação comum já diz por quê.
pub fn conferir_personagens<G: SceneGame>(
    cena: &Scene<G>,
    texto: Option<&str>,
    arquivo: &str,
    raiz: Option<&Path>,
    materiais: &MaterialRegistry,
    prefabs: &mut PrefabLibrary<G>,
) -> Vec<Diagnostic> {
    let Ok(r) = resolve_scene(cena, prefabs) else {
        return Vec::new();
    };
    let de = |id: &str| -> Option<&PersonagemDef> {
        let e = r.entidades.iter().find(|e| e.id == id)?;
        match &e.kind {
            EntityKind::Modelo(m) => m.personagem.as_ref(),
            _ => None,
        }
    };
    let personagens: Vec<(&SceneEntity, &PersonagemDef)> = r
        .entidades
        .iter()
        .filter_map(|e| match &e.kind {
            EntityKind::Modelo(m) => Some((e, m.personagem.as_ref()?)),
            _ => None,
        })
        .collect();
    let rotas: Vec<Rota> = r.game.rotas();
    let loc = texto.map(SourceLocator::new);
    let onde = |id: &str| {
        let topo = id.split(super::ID_SEPARATOR).next().unwrap_or(id);
        loc.as_ref()
            .and_then(|l| l.field_value("id", topo, 0))
            .unwrap_or((0, 0))
    };
    // o que conferir: (posição autoral, personagem que nasce ou rota e ponto)
    enum Item<'a> {
        Nasce(&'a SceneEntity, &'a PersonagemDef),
        Ponto(&'a Rota, usize, PersonagemDef),
    }
    let mut itens: Vec<(Vec3, Item)> = personagens
        .iter()
        .map(|(e, p)| (e.transform.translation, Item::Nasce(e, p)))
        .collect();
    for rota in &rotas {
        let p = rota
            .entidade
            .as_deref()
            .and_then(de)
            .cloned()
            .unwrap_or_default();
        for (k, q) in rota.pontos.iter().enumerate() {
            itens.push((*q, Item::Ponto(rota, k, p.clone())));
        }
    }
    let mut avisos = Vec::new();
    while let Some(centro) = itens.first().map(|i| i.0) {
        let (grupo, resto): (Vec<_>, Vec<_>) = itens
            .into_iter()
            .partition(|i| (i.0 - centro).truncate_y().length() <= GRUPO);
        itens = resto;
        let pontos: Vec<Vec3> = grupo.iter().map(|i| i.0).collect();
        let extras: BTreeSet<String> = grupo
            .iter()
            .filter_map(|(_, i)| match i {
                Item::Nasce(e, _) => Some(e.id.clone()),
                Item::Ponto(..) => None,
            })
            .collect();
        let Ok(a) = Arredores::construir(cena, &r.entidades, &extras, &pontos, raiz, materiais)
        else {
            continue;
        };
        let todos: Vec<&str> = extras.iter().map(String::as_str).collect();
        for (autoral, item) in &grupo {
            match item {
                Item::Nasce(e, p) => {
                    let pes = a.posicao(&e.id).unwrap_or(*autoral);
                    if let Some(s) = a.dentro_de(pes, p) {
                        avisos.push(Diagnostic::aviso(
                            arquivo,
                            onde(&e.id),
                            "personagem-dentro-de-solido",
                            format!("o personagem '{}' nasce dentro de '{s}'", e.id),
                        ));
                    } else if cena.dim == sim_core::Dim::D3
                        && let Some(y) = a.apoio(pes, &todos)
                        && pes.y - y > QUEDA
                    {
                        let dica = if e.tags.iter().any(|t| t == crate::world::TAG_NO_CHAO) {
                            ": com a etiqueta `no_chao`, a altura é a folga sobre o chão, não a \
                             altura no mundo"
                        } else {
                            ""
                        };
                        avisos.push(Diagnostic::aviso(
                            arquivo,
                            onde(&e.id),
                            "personagem-no-ar",
                            format!(
                                "o personagem '{}' nasce {:.1} m acima do que está embaixo dele{dica}",
                                e.id,
                                pes.y - y
                            ),
                        ));
                    }
                }
                Item::Ponto(rota, k, p) => {
                    // a rota costuma vir com a altura aproximada: vale se couber nela ou no chão
                    let no_chao = a.apoio(*autoral, &todos).map(|y| autoral.with_y(y));
                    if let Some(s) = a.dentro_de(*autoral, p)
                        && no_chao.is_none_or(|q| a.dentro_de(q, p).is_some())
                    {
                        avisos.push(Diagnostic::aviso(
                            arquivo,
                            onde(&rota.id),
                            "rota-dentro-de-solido",
                            format!(
                                "o ponto {} da rota '{}' fica dentro de '{s}'",
                                k + 1,
                                rota.id
                            ),
                        ));
                    }
                }
            }
        }
    }
    avisos
}
