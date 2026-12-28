//! Entrada em fatias: um corpo grande (construção, árvore, rocha) entra no `Sim` principal com um
//! teto de partículas por passo.
//!
//! Enquanto entra, as partículas ficam **inertes** (sem colisão, sem movimento, sem dono) e o estado
//! verdadeiro continua guardado aqui: a entidade segue "fora do `Sim`" para o render e para os níveis
//! de detalhe. No passo da última fatia, todas recebem o estado guardado e as ligações e grupos
//! nascem completos. Se um jogador ou corpo que se move está por perto, colisores provisórios seguram
//! o lugar desde antes do primeiro passo de física. A fila anda só por passos e vai no snapshot.

use crate::ext::passagens::PassagensExtension;
use crate::scene::{EntityKind, SceneGame, TipoCorpo};
use crate::world::{World, WorldEvent};
use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use sim_core::{Aabb, BodyId, Collider, StaticCollider};
use sim_lod::PreservedSet;
use std::collections::BTreeMap;

/// Partículas que entram por passo, no máximo (padrão).
pub const TETO_PADRAO: u32 = 4000;

/// Distância à caixa do corpo em que alguém pede colisores provisórios, m. Cobre o que se anda num
/// passo, com folga.
const PERTO: f32 = 4.0;

/// Colisores provisórios por corpo, no máximo.
const COLISORES_MAX: usize = 64;

/// Corpo (ou corpos ligados entre si) entrando no `Sim`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Entrada {
    set: PreservedSet,
    /// Partículas inertes já no `Sim`, na ordem do conjunto.
    ids: Vec<u32>,
    /// Colisores provisórios.
    colisores: Vec<StaticCollider>,
    /// Recém-construído: ao terminar, desloca o material solto onde nasceu.
    deslocar: bool,
}

impl Entrada {
    pub(crate) fn corpos(&self) -> &[BodyId] {
        &self.set.bodies
    }

    pub(crate) fn centro(&self) -> Vec3 {
        self.set.centro()
    }

    pub(crate) fn conjunto(&self) -> &PreservedSet {
        &self.set
    }

    /// Posições guardadas de um dos corpos.
    pub(crate) fn do_corpo(&self, corpo: BodyId) -> Vec<Vec3> {
        self.set
            .particles
            .iter()
            .filter(|p| p.body == corpo)
            .map(|p| p.pos)
            .collect()
    }

    fn caixa(&self) -> Aabb {
        let mut c = Aabb::EMPTY;
        for p in &self.set.particles {
            c.grow(p.pos - Vec3::splat(p.radius));
            c.grow(p.pos + Vec3::splat(p.radius));
        }
        c
    }

    /// Caixas justas em volta da matéria, por célula de uma grade que engrossa até caberem em
    /// [`COLISORES_MAX`]: paredes e piso seguram, os vãos continuam livres.
    fn provisorios(&self, material: impl Fn(&str) -> sim_core::MaterialId) -> Vec<StaticCollider> {
        let mut lado = 0.5f32;
        loop {
            let mut celulas: BTreeMap<(i32, i32, i32), (Aabb, u16)> = BTreeMap::new();
            for p in &self.set.particles {
                let c = (p.pos / lado).floor();
                let e = celulas
                    .entry((c.x as i32, c.y as i32, c.z as i32))
                    .or_insert((Aabb::EMPTY, p.material));
                e.0.grow(p.pos - Vec3::splat(p.radius));
                e.0.grow(p.pos + Vec3::splat(p.radius));
            }
            if celulas.len() > COLISORES_MAX {
                lado *= 1.5;
                continue;
            }
            return celulas
                .into_values()
                .map(|(b, m)| StaticCollider {
                    shape: Collider::Box {
                        center: b.center(),
                        half: (b.max - b.min) * 0.5,
                        rotation: Quat::IDENTITY,
                    },
                    material: material(
                        self.set
                            .palette
                            .get(m as usize)
                            .map_or("", |x| x.name.as_str()),
                    ),
                })
                .collect();
        }
    }
}

/// Distância de um ponto a uma caixa.
fn distancia(b: &Aabb, p: Vec3) -> f32 {
    p.clamp(b.min, b.max).distance(p)
}

impl<G: SceneGame> World<G> {
    /// Corpos entrando no `Sim` em fatias.
    pub fn entradas_pendentes(&self) -> usize {
        self.entradas.len()
    }

    /// Põe um conjunto na fila. Começa a entrar no próximo passo, antes da física.
    pub(crate) fn enfileirar_entrada(&mut self, set: PreservedSet, deslocar: bool) {
        if !set.is_empty() {
            self.entradas.push(Entrada {
                set,
                ids: Vec::new(),
                colisores: Vec::new(),
                deslocar,
            });
        }
    }

    /// Uma fatia: chamada no começo de cada passo.
    pub(crate) fn avancar_entradas(&mut self) {
        if self.entradas.is_empty() {
            return;
        }
        let moveis = self.quem_se_move();
        // na passagem, os corpos rígidos já se apoiam nas partículas guardadas; os colisores provisórios, mais grossos
        // que o vão entre os parapeitos, jogariam para fora quem está em cima dela
        let passagens = self.extension::<PassagensExtension>();
        let de_passagem: Vec<BodyId> = (passagens.into_iter())
            .flat_map(|p| p.todas())
            .filter_map(|(id, _)| Some(self.entities.get(id)?.corpo))
            .collect();
        let articulados = if de_passagem.is_empty() {
            Vec::new()
        } else {
            (self.entities.values())
                .filter(|e| e.vivo && e.tipo == "corpo")
                .filter_map(|e| self.entity_position(&e.id))
                .collect()
        };
        let mut resta = match self.teto_entrada {
            0 => usize::MAX,
            n => n as usize,
        };
        let mut fila = std::mem::take(&mut self.entradas);
        let mut prontas = Vec::new();
        let mut k = 0;
        while k < fila.len() {
            let e = &mut fila[k];
            resta -= e
                .set
                .inserir_inertes(&mut self.sim, &self.materiais, &mut e.ids, resta);
            if e.ids.len() == e.set.len() {
                prontas.push(fila.remove(k));
                continue;
            }
            if e.colisores.is_empty() {
                let caixa = e.caixa();
                let quem = if e.corpos().iter().any(|b| de_passagem.contains(b)) {
                    &articulados
                } else {
                    &moveis
                };
                if quem.iter().any(|p| distancia(&caixa, *p) <= PERTO) {
                    e.colisores = e.provisorios(|m| self.materiais.id(m));
                    self.sim.colliders.extend(e.colisores.iter().cloned());
                }
            }
            k += 1;
        }
        self.entradas = fila;
        for e in prontas {
            self.terminar_entrada(e);
        }
    }

    /// Posições de jogadores, personagens e corpos que se movem.
    pub(crate) fn quem_se_move(&self) -> Vec<Vec3> {
        self.entities
            .values()
            .filter(|e| {
                e.vivo
                    && (e.tipo == "corpo"
                        || e.tags
                            .iter()
                            .any(|t| crate::ext::lod::PLAYER_TAGS.contains(&t.as_str()))
                        || match self.defs.get(&e.id).map(|d| &d.kind) {
                            Some(EntityKind::Modelo(m)) => {
                                m.personagem.is_some()
                                    || m.veiculo.is_some()
                                    || m.fisica
                                        .as_ref()
                                        .is_some_and(|f| f.tipo != TipoCorpo::Estatico)
                            }
                            Some(EntityKind::Sprite(s)) => {
                                s.personagem.is_some()
                                    || s.fisica
                                        .as_ref()
                                        .is_some_and(|f| f.tipo != TipoCorpo::Estatico)
                            }
                            _ => false,
                        })
            })
            .filter_map(|e| self.entity_position(&e.id))
            .collect()
    }

    fn tirar_provisorios(&mut self, e: &Entrada) {
        for c in &e.colisores {
            self.sim.retirar_colisor_provisorio(c);
        }
    }

    fn terminar_entrada(&mut self, mut e: Entrada) {
        self.tirar_provisorios(&e);
        e.set.ativar(&mut self.sim, &self.materiais, &mut e.ids);
        if e.deslocar {
            self.deslocar_solto(&e.ids);
        }
        let mut por_corpo: BTreeMap<BodyId, Vec<u32>> = BTreeMap::new();
        for (p, i) in e.set.particles.iter().zip(&e.ids) {
            por_corpo.entry(p.body).or_default().push(*i);
        }
        let mut prontas = Vec::new();
        for v in self.entities.values_mut().filter(|v| v.corpo.is_some()) {
            if let Some(ids) = por_corpo.remove(&v.corpo) {
                v.particulas = ids;
                prontas.push(v.id.clone());
            }
        }
        for id in prontas {
            self.emit(WorldEvent::new("scene.entity_ready", &id, &id));
        }
        let mut caixa = e.caixa();
        caixa.min -= Vec3::splat(0.1);
        caixa.max += Vec3::splat(0.1);
        if self.continuar_repouso(&e.ids) {
            // quem estava apoiado nos colisores provisórios acorda; a que entrou, não
            let mut novas = e.ids;
            novas.sort_unstable();
            let p = &self.sim.particles;
            let em_volta: Vec<u32> = (p.alive())
                .filter(|&i| {
                    self.sim.dormindo(i)
                        && caixa.contains(p.pos[i as usize])
                        && novas.binary_search(&i).is_err()
                })
                .collect();
            self.sim.acordar_particulas(&em_volta);
        } else {
            self.sim.acordar_regiao(caixa);
        }
    }

    /// Um corpo que acaba de entrar assentado segue dormindo, se nada além da própria fundação o segura: o que
    /// encosta no terreno acorda e confere o chão, que pode ter mudado. Devolve se segue dormindo.
    pub(crate) fn continuar_repouso(&mut self, ids: &[u32]) -> bool {
        use sim_core::ParticleFlags as F;
        let p = &self.sim.particles;
        let fixa = |k: usize| p.inv_mass[k] <= 0.0 || p.flags[k].contains(F::FIXED);
        let (mut presa, mut livres) = (false, Vec::new());
        for &i in ids {
            let k = i as usize;
            if fixa(k) {
                presa = true;
            } else if p.flags[k].contains(F::SLEEPING) {
                livres.push(i);
            } else {
                return false;
            }
        }
        if !presa || livres.is_empty() || !self.sim.config.sono {
            return false;
        }
        if self.sim.encosta_em_colisor(&livres) {
            self.sim.acordar_particulas(ids);
            return false;
        }
        self.sim.continuar_dormindo_juntas(ids);
        true
    }

    /// Material solto onde um objeto com forma acabou de nascer sai do lugar.
    pub(crate) fn deslocar_solto(&mut self, novas: &[u32]) -> usize {
        let mut fora = crate::build::displaced_loose(&self.sim, novas);
        if fora.is_empty() {
            return 0;
        }
        fora.sort_unstable();
        // sai das listas das entidades antes de morrer, para que os índices livres não fiquem na
        // lista de ninguém
        for e in self.entities.values_mut() {
            if !e.particulas.is_empty() {
                e.particulas.retain(|i| fora.binary_search(i).is_err());
            }
        }
        self.sim.despawn_particles(&fora);
        fora.len()
    }

    /// Termina agora todas as entradas (mundo parado que precisa ficar pronto).
    pub fn concluir_entradas(&mut self) {
        for mut e in std::mem::take(&mut self.entradas) {
            e.set
                .inserir_inertes(&mut self.sim, &self.materiais, &mut e.ids, usize::MAX);
            self.terminar_entrada(e);
        }
    }

    /// Termina agora a entrada do corpo dado (alguém vai mexer nele).
    pub(crate) fn concluir_entrada_de(&mut self, corpo: BodyId) {
        if let Some(k) = self
            .entradas
            .iter()
            .position(|e| corpo.is_some() && e.set.bodies.contains(&corpo))
        {
            let mut e = self.entradas.remove(k);
            e.set
                .inserir_inertes(&mut self.sim, &self.materiais, &mut e.ids, usize::MAX);
            self.terminar_entrada(e);
        }
    }

    /// Desfaz as entradas cujo centro passa no filtro e devolve os conjuntos inteiros (a região saiu
    /// do nível ativo antes do fim, ou a entidade foi removida).
    pub(crate) fn recolher_entradas(&mut self, f: impl Fn(&Entrada) -> bool) -> Vec<PreservedSet> {
        let (saem, ficam): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.entradas).into_iter().partition(f);
        self.entradas = ficam;
        saem.into_iter()
            .map(|e| {
                self.tirar_provisorios(&e);
                e.set.retirar_inertes(&mut self.sim, &e.ids);
                e.set
            })
            .collect()
    }
}
